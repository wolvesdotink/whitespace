//! The email address of an account and the mails of the hub, from the request
//! to the provider: section 7 of `docs/decisions/0016-sign-in.md`.

use std::collections::HashSet;
use std::io;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, ThreadId};
use std::time::SystemTime;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{AppState, CancellationToken, Mail, MailError, MailFuture, MailSender, TaskExit};
use ws_crypto::SigningKey;
use ws_protocol::identity::{RecoveryAddress, RecoveryConsent, recovery_address_hash};
use ws_protocol::limits::NEW_DEVICE_SECS;
use ws_protocol::{AccountId, UnixTime};

use super::common::{
    Account, Hub, Reply, b64, deletion, device_key, hex, key_id, revocation, root_key,
};
use super::{Gate, Gates};
use crate::email_key::{Address, EmailKey, Language};
use crate::env::Env;
use crate::mail_queue::{AppUrl, MailsPerDay, delete_expired, run, send_next};
use crate::store::emails::{DAY, HOUR, Notice, tell_of_payout_bank};

pub(super) const MIRA: &str = "Mira.North@mail.example";
pub(super) const OTHER: &str = "mira@other.example";
const MINUTE: u64 = 60;

/// A mail as the provider got it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Letter {
    pub(super) to: String,
    pub(super) subject: String,
    pub(super) text: String,
    id: [u8; 16],
    written_at: SystemTime,
}

impl Letter {
    /// The code in it.
    pub(super) fn code(&self) -> String {
        let mut words = self.text.split(|c: char| !c.is_ascii_digit());
        let code = words.find(|word| word.len() == 8);
        code.unwrap_or_else(|| panic!("{}", self.text)).to_owned()
    }
}

/// A provider that keeps what it gets, also what it refuses. The first mail
/// waits at the gate.
#[derive(Clone, Default)]
pub(super) struct Provider(Arc<Mutex<(Vec<Letter>, bool)>>, Option<Arc<Gate>>);

impl Provider {
    fn refuse(&self, refuses: bool) {
        self.0.lock().unwrap().1 = refuses;
    }

    fn take(&self) -> Vec<Letter> {
        std::mem::take(&mut self.0.lock().unwrap().0)
    }
}

impl MailSender for Provider {
    fn send<'a>(&'a self, mail: Mail<'a>) -> MailFuture<'a> {
        Box::pin(async move {
            let is_first = self.0.lock().unwrap().0.is_empty();
            if let Some(gate) = self.1.as_ref().filter(|_| is_first) {
                gate.wait().await;
            }
            let mut held = self.0.lock().unwrap();
            held.0.push(Letter {
                to: mail.to.to_owned(),
                subject: mail.subject.to_owned(),
                text: mail.text.to_owned(),
                id: mail.id,
                written_at: mail.written_at,
            });
            if held.1 {
                return Err(MailError {
                    step: "handing over",
                    status: Some(451),
                });
            }
            Ok(())
        })
    }
}

/// What a root key says: the address of the account, and whether it opens the
/// way back. `None` is no address.
pub(super) type Says<'a> = Option<(&'a str, bool)>;

pub(super) fn way_back(address: &str) -> Says<'_> {
    Some((address, true))
}

pub(super) fn notices_only(address: &str) -> Says<'_> {
    Some((address, false))
}

/// A hub that keeps addresses, and the worker beside it.
pub(super) struct Post {
    /// How many consents there are. The next one has a higher number.
    consents: AtomicU32,
    pub(super) hub: Hub,
    provider: Provider,
    pub(super) state: AppState,
    pub(super) env: Env,
}

pub(super) fn key() -> EmailKey {
    EmailKey::from_random_bytes(&[9; 32])
}

impl Post {
    pub(super) async fn open(pool: PgPool) -> Self {
        Self::open_with(pool, None).await
    }

    /// One whose module stops at the points that `gates` arms.
    pub(super) async fn open_with(pool: PgPool, gates: Option<Arc<Gates>>) -> Self {
        let hub = Hub::start_with(pool.clone(), |identity, verifier| {
            let identity = identity.with_email_key(Some(key()));
            let identity = match gates {
                Some(gates) => identity.with_hooks(gates),
                None => identity,
            };
            (identity, verifier)
        })
        .await;
        let provider = Provider::default();
        Self {
            consents: AtomicU32::new(0),
            state: AppState::new(pool)
                .with_mail_sender(provider.clone())
                .with_extension(AppUrl("https://app.example".to_owned())),
            env: Env::new(hub.clock.clone()).with_email_key(Some(key())),
            provider,
            hub,
        }
    }

    /// What the worker sends now.
    pub(super) async fn deliver(&self) -> Vec<Letter> {
        while send_next(&self.state, &self.env).await.unwrap() {}
        self.provider.take()
    }

    pub(super) async fn signed(
        &self,
        (method, path): (&str, &str),
        body: &Value,
        account: &Account,
        device: &SigningKey,
    ) -> Reply {
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        let request = self
            .hub
            .signed_request(method, path, body, device, account.id);
        self.hub.send(request).await
    }

    async fn ask_from(&self, account: &Account, device: &SigningKey, address: &str) -> Reply {
        let body = json!({"address": address, "language": "de"});
        let route = ("POST", "/identity/email/codes");
        self.signed(route, &body, account, device).await
    }

    async fn ask(&self, account: &Account, address: &str) -> Reply {
        self.ask_from(account, &account.device, address).await
    }

    /// What the root key of `account` says now, as the body of a request.
    pub(super) fn says(&self, account: &Account, says: Says<'_>) -> Value {
        let number = self.consents.load(Ordering::Relaxed) + 1;
        self.says_with(number, &account.root, account, says)
    }

    /// The first that `root` says, which is to be the root key of `account`.
    pub(super) fn says_by(&self, root: &SigningKey, account: &Account, says: Says<'_>) -> Value {
        self.says_with(1, root, account, says)
    }

    fn says_with(
        &self,
        number: u32,
        root: &SigningKey,
        account: &Account,
        says: Says<'_>,
    ) -> Value {
        let salt = self.consents.fetch_add(1, Ordering::Relaxed);
        let salt = [u8::try_from(salt).unwrap(); 32];
        let address = says.map_or(RecoveryAddress::None, |(address, way_back)| {
            let hash = recovery_address_hash(&salt, address).unwrap();
            if way_back {
                RecoveryAddress::WayBack(hash)
            } else {
                RecoveryAddress::NoticesOnly(hash)
            }
        });
        let (hub, now) = (self.hub.audience, UnixTime::from_secs(self.hub.now()));
        let consent = RecoveryConsent::new(hub, account.id, number, address, now).unwrap();
        let mut body = json!({"consent": b64(consent.sign(root).unwrap().as_bytes())});
        if says.is_some() {
            body["salt"] = b64(&salt).into();
        }
        body
    }

    pub(super) async fn put(&self, account: &Account, body: &Value) -> Reply {
        let route = ("PUT", "/identity/email");
        self.signed(route, body, account, &account.device).await
    }

    /// Gives `code` back for the way back with `address`.
    async fn confirm(&self, account: &Account, address: &str, code: &str) -> Reply {
        let mut body = self.says(account, way_back(address));
        body["code"] = code.into();
        self.put(account, &body).await
    }

    /// Sends a change of the root key with what the new one says, or nothing.
    pub(super) async fn change(&self, account: &Account, change: &[u8], says: &Value) -> Reply {
        let path = format!("/identity/accounts/{}/root-key-changes", account.hex());
        let mut body = json!({"change": b64(change)});
        if !says.is_null() {
            body["email_consent"] = says["consent"].clone();
            body["email_salt"] = says["salt"].clone();
        }
        self.signed(("POST", &path), &body, account, &account.device)
            .await
    }

    pub(super) async fn read(&self, account: &Account, device: &SigningKey) -> Reply {
        let route = ("GET", "/identity/email");
        self.signed(route, &Value::Null, account, device).await
    }

    /// Somebody who did not sign in asks.
    pub(super) async fn stranger(&self, address: &str) -> Reply {
        let body = json!({"address": address, "language": "en"});
        self.hub.post("/identity/email-requests", body).await
    }

    /// Gives `account` the address. Returns what went out, the code left out.
    pub(super) async fn give(&self, account: &Account, address: &str) -> Vec<Letter> {
        self.ask(account, address)
            .await
            .assert_status(StatusCode::ACCEPTED);
        let letters = self.deliver().await;
        let [letter] = &letters[..] else {
            panic!("{letters:?}");
        };
        self.confirm(account, address, &letter.code())
            .await
            .assert_status(StatusCode::NO_CONTENT);
        self.deliver().await
    }

    pub(super) async fn rows(&self, table: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) FROM identity.{table}"
        )))
        .fetch_one(&self.hub.pool)
        .await
        .unwrap()
    }
}

pub(super) fn subjects(letters: &[Letter]) -> Vec<&str> {
    letters.iter().map(|letter| &*letter.subject).collect()
}

#[sqlx::test(migrations = false)]
async fn an_account_gets_the_address_whose_code_it_gives_back(pool: PgPool) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    let nothing = json!({"email": null, "consent": null, "consented_on": null});
    let read = post.read(&account, &account.device).await;
    assert_eq!(read.assert_status(StatusCode::OK), &nothing);

    // Twice in one second: the second one counts.
    for _ in 0..2 {
        post.ask(&account, MIRA)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    let letters = post.deliver().await;
    assert_eq!(
        subjects(&letters),
        ["Dein Code, um diese Adresse zu bestätigen"]
    );
    assert_eq!(letters[0].to, MIRA);
    let code = letters[0].code();
    let wrong = if code == "00000000" {
        "00000001"
    } else {
        "00000000"
    };
    let refused = post.confirm(&account, MIRA, wrong).await;
    refused.assert_refused(StatusCode::FORBIDDEN, "email_code_wrong");
    // The answer to the first one may be lost.
    let mut body = post.says(&account, way_back(MIRA));
    body["code"] = code.into();
    for _ in 0..2 {
        let done = post.put(&account, &body).await;
        done.assert_status(StatusCode::NO_CONTENT);
    }

    let today = post.hub.now() / DAY;
    let held = json!({
        "email": {"address": MIRA, "language": "de", "confirmed_on": today, "salt": body["salt"]},
        "consent": body["consent"],
        "consented_on": today,
    });
    let read = post.read(&account, &account.device).await;
    assert_eq!(read.assert_status(StatusCode::OK), &held);
    let lines = post.hub.export_lines(&account).await;
    let exported = lines.iter().find(|line| line["kind"] == "email");
    assert_eq!(exported.unwrap()["data"], held);
    assert_eq!(post.deliver().await, []);
}

#[sqlx::test(migrations = false)]
async fn a_code_ends_with_the_next_one_with_time_and_with_wrong_tries(pool: PgPool) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    let over = |reply: Reply| reply.assert_refused(StatusCode::CONFLICT, "email_code_over");
    over(post.confirm(&account, MIRA, "12345678").await);

    let mut codes = Vec::new();
    for _ in 0..2 {
        post.ask(&account, MIRA).await;
        codes.push(post.deliver().await[0].code());
        post.hub.clock.advance(MINUTE);
    }
    let reply = post.confirm(&account, MIRA, &codes[0]).await;
    reply.assert_refused(StatusCode::FORBIDDEN, "email_code_wrong");
    post.hub.clock.advance(9 * MINUTE);
    over(post.confirm(&account, MIRA, &codes[1]).await);

    post.hub.clock.advance(HOUR);
    post.ask(&account, MIRA).await;
    let code = post.deliver().await[0].code();
    for _ in 0..4 {
        let reply = post.confirm(&account, MIRA, "1").await;
        reply.assert_refused(StatusCode::FORBIDDEN, "email_code_wrong");
    }
    over(post.confirm(&account, MIRA, "1").await);
    over(post.confirm(&account, MIRA, &code).await);
    assert_eq!(post.rows("emails").await, 0);
}

/// Somebody who asks for a person's address again and again must not take the
/// codes that this person asks for on their own device.
#[sqlx::test(migrations = false)]
async fn a_stranger_uses_up_only_the_codes_of_strangers(pool: PgPool) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    post.give(&account, MIRA).await;

    // 3 in an hour and 10 in a day, whatever the letters' case.
    let mut sent = Vec::new();
    for _ in 0..5 {
        for address in [MIRA, "mira.north@MAIL.example", MIRA, MIRA] {
            post.stranger(address)
                .await
                .assert_status(StatusCode::ACCEPTED);
        }
        sent.push(post.deliver().await.len());
        post.hub.clock.advance(HOUR);
    }
    assert_eq!(sent, [3, 3, 3, 1, 0]);

    // 3 in an hour and 5 in a day. The first one was hours ago.
    for _ in 0..3 {
        post.ask(&account, OTHER)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    let waits = post.ask(&account, OTHER).await;
    waits.assert_refused(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
    assert_eq!(waits.headers["retry-after"], "3600");
    // The two before the last are over, so nobody gets them.
    assert_eq!(post.deliver().await.len(), 1);
    post.hub.clock.advance(HOUR);
    post.ask(&account, OTHER)
        .await
        .assert_status(StatusCode::ACCEPTED);
    let waits = post.ask(&account, OTHER).await;
    waits.assert_refused(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
}

#[sqlx::test(migrations = false)]
async fn only_the_mailbox_learns_whether_an_account_has_the_address(pool: PgPool) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    post.give(&account, MIRA).await;

    let mut answers = HashSet::new();
    let mut letters = Vec::new();
    for address in [MIRA, OTHER, OTHER] {
        let reply = post.stranger(address).await;
        answers.insert(format!("{reply:?}"));
        letters.extend(post.deliver().await);
    }
    assert_eq!(answers.len(), 1, "{answers:?}");
    // The one to a mailbox without an account goes out once a day.
    assert_eq!(
        subjects(&letters),
        [
            "Your code to get back into your account",
            "No Whitespace account has this address"
        ]
    );

    // The code for the way back confirms no address.
    post.ask(&account, OTHER).await;
    let code = letters[0].code();
    let reply = post.confirm(&account, OTHER, &code).await;
    reply.assert_refused(StatusCode::FORBIDDEN, "email_code_wrong");
}

#[sqlx::test(migrations = false)]
async fn the_mailbox_hears_of_a_new_device_a_new_root_key_and_the_end(pool: PgPool) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    let device = device_key();
    post.hub.add_device(&account, &device).await;
    assert_eq!(post.deliver().await, [], "it has no address yet");
    post.give(&account, OTHER).await;
    post.hub.clock.advance(HOUR);

    let changed = post.give(&account, MIRA).await;
    assert_eq!(subjects(&changed), ["Deine Adresse wurde ersetzt"]);
    assert_eq!(changed[0].to, OTHER);
    // The same address again is no change.
    assert_eq!(post.give(&account, MIRA).await, []);

    let next = device_key();
    post.hub.add_device(&account, &next).await;
    let root = root_key();
    let kept = [&account.device, &device, &next];
    let change = post.hub.root_key_change(&account, &root, None, &kept, &[]);
    let consent = post.says_by(&root, &account, way_back(MIRA));
    for _ in 0..2 {
        // The repeat tells nobody again.
        let reply = post.change(&account, &change, &consent).await;
        assert!(reply.status.is_success(), "{reply:?}");
    }
    let letters = post.deliver().await;
    assert_eq!(
        subjects(&letters),
        [
            "Ein neues Gerät hat sich angemeldet",
            "Dein Konto hat einen neuen Schlüssel"
        ]
    );

    let account = Account { root, ..account };
    post.hub.add_device(&account, &device_key()).await;
    post.ask(&account, OTHER).await;
    let end = deletion(
        &account.root,
        account.id,
        &post.hub.audience,
        post.hub.now(),
    );
    let reply = post.hub.delete(&account, &end).await;
    assert!(reply.status.is_success(), "{reply:?}");
    let left: Vec<Option<Vec<u8>>> = sqlx::query_scalar("SELECT account FROM identity.mails")
        .fetch_all(&post.hub.pool)
        .await
        .unwrap();
    assert_eq!(left, [None], "only the last mail, which names no account");
    assert_eq!(post.rows("emails").await, 0);
    assert_eq!(post.rows("email_codes").await, 0);
    assert_eq!(post.rows("recovery_consents").await, 0);
    let letters = post.deliver().await;
    assert_eq!(subjects(&letters), ["Dein Konto wurde gelöscht"]);
    assert_eq!(letters[0].to, MIRA);
    assert_eq!(post.rows("mails").await, 0);
}

#[sqlx::test(migrations = false)]
async fn the_mailbox_hears_of_another_bank_and_until_when_nothing_goes_there(pool: PgPool) {
    let post = Post::open(pool.clone()).await;
    let (mira, other) = (
        post.hub.create_account().await,
        post.hub.create_account().await,
    );
    let nobody = AccountId::from_bytes([0xaa; 16]);
    post.give(&mira, MIRA).await;
    // 21 February and 7 March 2026, 09:06, whenever the mail is written.
    let times = (UnixTime::from_secs(1_771_664_760), 1_772_874_360);
    for (notice, subject) in [
        (Notice::PayoutBank, "Dein Geld geht an ein neues Bankkonto"),
        (
            Notice::OrganisationPayoutBank,
            "Deine Organisation hat ein neues Bankkonto für Geld",
        ),
    ] {
        // One without an address and one that is gone keep it from nobody.
        let told = [nobody, other.id, mira.id];
        let told = tell_of_payout_bank(&pool, &post.env, &told, notice, times);
        told.await.unwrap();
        let letters = post.deliver().await;
        assert_eq!(subjects(&letters), [subject]);
        let until = "Vor dem 7. März 2026 um 09:06 Uhr UTC geht kein Geld dorthin.";
        assert!(letters[0].text.contains(until), "{}", letters[0].text);
        let found = "Whitespace hat es am 21. Februar 2026 um 09:06 Uhr UTC";
        assert!(letters[0].text.contains(found), "{}", letters[0].text);
        assert_eq!(letters[0].to, MIRA);
    }
}

#[sqlx::test(migrations = false)]
async fn the_root_key_says_what_the_address_is_for(pool: PgPool) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    let early = post.says(&account, way_back(MIRA));
    post.give(&account, MIRA).await;

    let body = post.says(&account, notices_only(MIRA));
    for _ in 0..2 {
        let done = post.put(&account, &body).await;
        done.assert_status(StatusCode::NO_CONTENT);
    }
    post.stranger(MIRA).await;
    let letters = post.deliver().await;
    assert_eq!(
        subjects(&letters),
        [
            "Der Weg zurück per Mail ist aus",
            "This address opens no way back"
        ]
    );

    let body = post.says(&account, None);
    let done = post.put(&account, &body).await;
    done.assert_status(StatusCode::NO_CONTENT);
    let letters = post.deliver().await;
    assert_eq!(subjects(&letters), ["Deine Adresse wurde entfernt"]);
    assert_eq!(letters[0].to, MIRA);
    let read = post.read(&account, &account.device).await;
    let today = post.hub.now() / DAY;
    let nothing = json!({"email": null, "consent": body["consent"], "consented_on": today});
    assert_eq!(read.assert_status(StatusCode::OK), &nothing);

    // An old yes never beats a later no, and nothing comes back without a code.
    let reply = post.put(&account, &early).await;
    reply.assert_refused(StatusCode::CONFLICT, "broken_chain");
    let body = post.says(&account, way_back(MIRA));
    let reply = post.put(&account, &body).await;
    reply.assert_refused(StatusCode::CONFLICT, "email_consent_wrong");
}

/// Whoever gets at the root key for a moment could otherwise give the account
/// their own address in silence, and take it 14 days later.
#[sqlx::test(migrations = false)]
async fn what_the_root_key_signs_wakes_the_others_and_reaches_the_old_address(pool: PgPool) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    post.give(&account, MIRA).await;
    assert_eq!(post.wakes().await, 1, "the first address");
    let other = device_key();
    post.hub.add_device(&account, &other).await;
    let (paused, _) = post.hub.add_paused_device(&account).await;
    for _ in 0..20 {
        post.hub.add_device(&account, &device_key()).await;
    }
    assert_eq!(post.deliver().await.len(), 20, "all that a day has");

    let mark = async |device: &SigningKey| {
        let path = format!("/identity/accounts/{}/keys", account.hex());
        let read = post.signed(("GET", &path), &Value::Null, &account, device);
        read.await.assert_status(StatusCode::OK)["email_mark"].clone()
    };
    let mut marks = vec![mark(&other).await];
    for (says, subject) in [
        (notices_only(MIRA), "Der Weg zurück per Mail ist aus"),
        (way_back(MIRA), "Der Weg zurück per Mail ist an"),
        (way_back(OTHER), "Deine Adresse wurde ersetzt"),
        (None, "Deine Adresse wurde entfernt"),
    ] {
        let mut body = post.says(&account, says);
        let mut to = MIRA;
        if says == way_back(OTHER) {
            post.ask(&account, OTHER).await;
            body["code"] = post.deliver().await[0].code().into();
        } else if says.is_none() {
            to = OTHER;
        }
        let before = post.wakes().await;
        for _ in 0..2 {
            // The repeat tells nobody again.
            let done = post.put(&account, &body).await;
            done.assert_status(StatusCode::NO_CONTENT);
        }
        let letters = post.deliver().await;
        assert_eq!(subjects(&letters), [subject]);
        assert_eq!(letters[0].to, to);
        assert_eq!(post.wakes().await, before + 1, "{subject}");
        marks.push(mark(&other).await);
    }
    // Each is another one, and a blocked device does not learn that there is any.
    assert!(marks.iter().all(Value::is_string), "{marks:?}");
    let different: HashSet<_> = marks.iter().map(Value::to_string).collect();
    assert_eq!(different.len(), marks.len());
    assert!(mark(&paused).await.is_null());
}

/// Switching needs no code, so one account could otherwise fill the queue of
/// the hub, or somebody's mailbox.
#[sqlx::test(migrations = false)]
async fn a_day_has_ten_mails_for_the_switch_and_they_hide_no_other(pool: PgPool) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    post.give(&account, MIRA).await;
    let switch = async |says| {
        let body = post.says(&account, says);
        let done = post.put(&account, &body).await;
        done.assert_status(StatusCode::NO_CONTENT);
    };
    for turn in 1..=11 {
        let is_on = turn % 2 == 0;
        switch(Some((MIRA, is_on))).await;
        let sent = usize::from(turn <= 10);
        assert_eq!(post.deliver().await.len(), sent, "switch {turn}");
        // The other devices hear of it all the same.
        assert_eq!(post.wakes().await, turn + 1, "switch {turn}");
    }
    let read = post.read(&account, &account.device).await;
    let email = &read.assert_status(StatusCode::OK)["email"];
    assert_eq!(email["address"], MIRA);

    post.hub.add_device(&account, &device_key()).await;
    let letters = post.deliver().await;
    assert_eq!(subjects(&letters), ["Ein neues Gerät hat sich angemeldet"]);
    let letters = post.give(&account, OTHER).await;
    assert_eq!(subjects(&letters), ["Deine Adresse wurde ersetzt"]);
    // An address that goes and comes again begins no new number.
    switch(None).await;
    let letters = post.deliver().await;
    assert_eq!(subjects(&letters), ["Deine Adresse wurde entfernt"]);
    post.give(&account, MIRA).await;
    switch(notices_only(MIRA)).await;
    assert_eq!(post.deliver().await.len(), 0);

    post.hub.clock.advance(DAY);
    switch(way_back(MIRA)).await;
    assert_eq!(post.deliver().await.len(), 1, "the next day");
}

/// A hub that could give an account an address without its root key could take
/// the account.
#[sqlx::test(migrations = false)]
async fn an_address_counts_only_as_the_root_key_signed_it(pool: PgPool) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    post.ask(&account, MIRA).await;
    let code = post.deliver().await[0].code();

    let with_code = |mut body: Value| {
        body["code"] = code.clone().into();
        body
    };
    let mut no_salt = post.says(&account, way_back(MIRA));
    no_salt.as_object_mut().unwrap().remove("salt");
    for (body, status, refusal) in [
        (
            with_code(post.says_by(&root_key(), &account, way_back(MIRA))),
            StatusCode::FORBIDDEN,
            "wrong_signer",
        ),
        (
            with_code(post.says(&account, way_back(OTHER))),
            StatusCode::CONFLICT,
            "email_consent_wrong",
        ),
        (with_code(no_salt), StatusCode::BAD_REQUEST, "malformed"),
        (
            with_code(post.says(&account, None)),
            StatusCode::BAD_REQUEST,
            "malformed",
        ),
    ] {
        let reply = post.put(&account, &body).await;
        reply.assert_refused(status, refusal);
    }
    let body = with_code(post.says(&account, way_back(MIRA)));
    let done = post.put(&account, &body).await;
    done.assert_status(StatusCode::NO_CONTENT);
}

#[sqlx::test(migrations = false)]
async fn a_new_root_key_signs_for_the_same_address_and_choice(pool: PgPool) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    post.give(&account, MIRA).await;
    let root = root_key();
    let kept = [&account.device];
    let change = post.hub.root_key_change(&account, &root, None, &kept, &[]);
    for (says, status, refusal) in [
        (Value::Null, StatusCode::CONFLICT, "email_consent_missing"),
        (
            post.says_by(&root, &account, way_back(OTHER)),
            StatusCode::CONFLICT,
            "email_consent_wrong",
        ),
        (
            post.says_by(&root, &account, notices_only(MIRA)),
            StatusCode::CONFLICT,
            "email_consent_wrong",
        ),
        (
            post.says(&account, way_back(MIRA)),
            StatusCode::FORBIDDEN,
            "wrong_signer",
        ),
        // Otherwise the address could never change again under this root key.
        (
            post.says_with(u32::MAX, &root, &account, way_back(MIRA)),
            StatusCode::CONFLICT,
            "broken_chain",
        ),
    ] {
        let reply = post.change(&account, &change, &says).await;
        reply.assert_refused(status, refusal);
    }
    let says = post.says_by(&root, &account, way_back(MIRA));
    let done = post.change(&account, &change, &says).await;
    done.assert_status(StatusCode::CREATED);
    let account = Account { root, ..account };
    let read = post.read(&account, &account.device).await;
    let read = read.assert_status(StatusCode::OK);
    assert_eq!(read["consent"], says["consent"]);
    assert_eq!(read["email"]["address"], MIRA);
    assert_eq!(read["email"]["salt"], says["salt"]);

    // A fault of the hub keeps nobody from the change. The way back is off then.
    sqlx::query("UPDATE identity.emails SET sealed = salt")
        .execute(&post.hub.pool)
        .await
        .unwrap();
    let last = root_key();
    let change = post
        .hub
        .root_key_change(&account, &last, Some(&change), &[&account.device], &[]);
    let done = post.change(&account, &change, &Value::Null).await;
    done.assert_status(StatusCode::CREATED);
    assert_eq!(post.rows("recovery_consents").await, 0);
    // A new address takes the place of one that does not open.
    let account = Account {
        root: last,
        ..account
    };
    post.ask(&account, MIRA).await;
    let code = post.deliver().await.last().unwrap().code();
    let done = post.confirm(&account, MIRA, &code).await;
    done.assert_status(StatusCode::NO_CONTENT);
}

/// A thief's new device paused the owner's, which may not read the address then
/// and replaces the root key all the same.
#[sqlx::test(migrations = false)]
async fn a_paused_device_replaces_the_root_key_and_the_way_back_is_off(pool: PgPool) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    post.give(&account, MIRA).await;
    let thief = device_key();
    post.hub.add_device(&account, &thief).await;
    let own = key_id(&account.device);
    let paused = revocation(&account.root, account.id, own, post.hub.now());
    let request = post.hub.revocation_request(&account, &paused, &thief);
    let reply = post.hub.send(request).await;
    reply.assert_status(StatusCode::ACCEPTED);
    let read = post.read(&account, &account.device).await;
    read.assert_refused(StatusCode::FORBIDDEN, "device_paused");

    let root = root_key();
    let kept = [&account.device];
    let first = post
        .hub
        .root_key_change(&account, &root, None, &kept, &[&thief]);
    // What it brings all the same is checked.
    let says = post.says_by(&root, &account, notices_only(MIRA));
    let reply = post.change(&account, &first, &says).await;
    reply.assert_refused(StatusCode::CONFLICT, "email_consent_wrong");
    let done = post.change(&account, &first, &Value::Null).await;
    done.assert_status(StatusCode::CREATED);

    // The pause is over, and the address is there without a word of the root key.
    let account = Account { root, ..account };
    let read = post.read(&account, &account.device).await;
    let read = read.assert_status(StatusCode::OK);
    assert_eq!(read["email"]["address"], MIRA);
    assert!(read["consent"].is_null(), "{read}");
    // No later change turns the way back on.
    let next = root_key();
    let second = post
        .hub
        .root_key_change(&account, &next, Some(&first), &[&account.device], &[]);
    let says = post.says_by(&next, &account, way_back(MIRA));
    let reply = post.change(&account, &second, &says).await;
    reply.assert_refused(StatusCode::CONFLICT, "email_consent_wrong");
    let says = post.says_by(&next, &account, notices_only(MIRA));
    let done = post.change(&account, &second, &says).await;
    done.assert_status(StatusCode::CREATED);
}

#[sqlx::test(migrations = false)]
async fn a_new_device_reads_the_address_and_a_paused_one_does_not(pool: PgPool) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    post.give(&account, MIRA).await;
    let (paused, _) = post.hub.add_paused_device(&account).await;
    let new = device_key();
    post.hub.add_device(&account, &new).await;

    let read = post.read(&account, &new).await;
    assert_eq!(read.assert_status(StatusCode::OK)["email"]["address"], MIRA);
    let read = post.read(&account, &paused).await;
    read.assert_refused(StatusCode::FORBIDDEN, "device_paused");
    let asked = post.ask_from(&account, &paused, OTHER).await;
    asked.assert_refused(StatusCode::FORBIDDEN, "device_paused");
    let asked = post.ask_from(&account, &new, OTHER).await;
    asked.assert_refused(StatusCode::FORBIDDEN, "device_too_new");
    post.hub.clock.advance(NEW_DEVICE_SECS);
    post.ask_from(&account, &new, OTHER)
        .await
        .assert_status(StatusCode::ACCEPTED);
}

#[sqlx::test(migrations = false)]
async fn a_mail_goes_out_again_as_the_same_one_until_its_end(pool: PgPool) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    post.give(&account, MIRA).await;
    post.provider.refuse(true);
    post.hub.add_device(&account, &device_key()).await;
    post.ask(&account, OTHER).await;
    let first = post.deliver().await;
    assert_eq!(first.len(), 2);
    assert_eq!(post.deliver().await, [], "each waits for its next try");
    post.hub.clock.advance(MINUTE);
    assert_eq!(post.deliver().await, first);

    // The code is over, the notice is not.
    post.hub.clock.advance(10 * MINUTE);
    delete_expired(&post.hub.pool, &post.env).await.unwrap();
    assert_eq!(post.rows("mails").await, 1);
    post.provider.refuse(false);
    assert_eq!(post.deliver().await, first[..1]);
    assert_eq!(post.rows("mails").await, 0);

    post.provider.refuse(true);
    post.hub.add_device(&account, &device_key()).await;
    post.hub.clock.advance(3 * DAY);
    delete_expired(&post.hub.pool, &post.env).await.unwrap();
    assert_eq!(post.rows("mails").await, 0);
    let dropped: Vec<(String, i32)> = sqlx::query_as(
        "SELECT kind, dropped FROM identity.mail_days WHERE dropped > 0 ORDER BY kind",
    )
    .fetch_all(&post.hub.pool)
    .await
    .unwrap();
    assert_eq!(dropped, [("code".into(), 1), ("new_device".into(), 1)]);
    assert_eq!(post.rows("email_codes").await, 0);
}

/// With one mail that stops every other, a thief's device would go unnoticed.
#[sqlx::test(migrations = false)]
async fn a_mail_that_a_worker_cannot_write_waits_and_stops_no_other(pool: PgPool) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    post.give(&account, MIRA).await;
    post.hub.add_device(&account, &device_key()).await;
    let other = EmailKey::from_random_bytes(&[8; 32]);
    let env = Env::new(post.hub.clock.clone()).with_email_key(Some(other));
    while send_next(&post.state, &env).await.unwrap() {}
    post.hub.add_device(&account, &device_key()).await;
    assert_eq!(post.deliver().await.len(), 1);
    post.hub.clock.advance(2 * MINUTE);
    assert_eq!(post.deliver().await.len(), 1);
}

/// Two at once would send every mail twice.
#[sqlx::test(migrations = false)]
async fn two_workers_send_each_mail_once(pool: PgPool) {
    let post = Post::open(pool.clone()).await;
    let account = post.hub.create_account().await;
    post.give(&account, MIRA).await;
    for _ in 0..6 {
        post.hub.add_device(&account, &device_key()).await;
    }
    // The provider still has the first one while the others look.
    let gate = Arc::new(Gate::new());
    let slow = Provider(post.provider.0.clone(), Some(Arc::clone(&gate)));
    let state = AppState::new(pool).with_mail_sender(slow);
    let env = post.env.clone();
    let first = tokio::spawn(async move { send_next(&state, &env).await.unwrap() });
    gate.reached().await;
    let worker = || async { while send_next(&post.state, &post.env).await.unwrap() {} };
    tokio::join!(worker(), worker(), worker());
    gate.release();
    assert!(first.await.unwrap());
    let letters = post.provider.take();
    let ids: HashSet<_> = letters.iter().map(|letter| letter.id).collect();
    assert_eq!((letters.len(), ids.len()), (6, 6));
}

#[sqlx::test(migrations = false)]
async fn a_worker_that_stops_ends_the_mail_under_way(pool: PgPool) {
    let post = Post::open(pool.clone()).await;
    let account = post.hub.create_account().await;
    post.give(&account, MIRA).await;
    for _ in 0..2 {
        post.hub.add_device(&account, &device_key()).await;
    }
    let gate = Arc::new(Gate::new());
    let slow = Provider(post.provider.0.clone(), Some(Arc::clone(&gate)));
    let state = AppState::new(pool).with_mail_sender(slow);
    let stop = CancellationToken::new();
    let worker = tokio::spawn(run(post.env.clone(), state, stop.clone()));
    gate.reached().await;
    stop.cancel();
    gate.release();
    assert_eq!(worker.await.unwrap(), TaskExit::ShutDown);
    assert_eq!(post.provider.take().len(), 1);
    assert_eq!(post.rows("mails").await, 1, "the next one waits");
}

#[sqlx::test(migrations = false)]
async fn at_the_ceiling_codes_stay_and_notices_go(pool: PgPool) {
    let mut post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    post.give(&account, MIRA).await;
    let per_day = MailsPerDay(NonZeroU32::new(2).unwrap());
    post.state = post.state.clone().with_extension(per_day);

    // The first code of the day was the one for the address.
    for _ in 0..3 {
        post.stranger(MIRA).await;
    }
    // These have a ceiling of their own.
    for address in [OTHER, "nobody@other.example"] {
        post.stranger(address).await;
    }
    post.hub.add_device(&account, &device_key()).await;
    let letters = post.deliver().await;
    let mut subjects = subjects(&letters);
    subjects.sort_unstable();
    assert_eq!(
        subjects,
        [
            "Ein neues Gerät hat sich angemeldet",
            "No Whitespace account has this address",
            "Your code to get back into your account"
        ]
    );
    assert_eq!(post.rows("mails").await, 0);

    // A code that did not go out is good for nothing.
    post.ask(&account, OTHER).await;
    assert_eq!(post.deliver().await, []);
    let reply = post.confirm(&account, OTHER, "12345678").await;
    reply.assert_refused(StatusCode::CONFLICT, "email_code_over");

    // Who heard nothing at the ceiling hears it on the next day.
    post.hub.clock.advance(DAY - post.hub.now() % DAY);
    post.stranger("nobody@other.example").await;
    assert_eq!(post.deliver().await.len(), 1);
    post.hub.clock.advance(DAY);
    post.stranger(MIRA).await;
    assert_eq!(post.deliver().await.len(), 1);
}

/// Keeps the log lines of one thread in memory: those of the other tests in this
/// process name the same addresses.
#[derive(Clone)]
struct Log(Arc<Mutex<Vec<u8>>>, ThreadId);

impl io::Write for Log {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        if thread::current().id() == self.1 {
            let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            held.extend_from_slice(line);
        }
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The hash by which the hub finds an address stays out of the log too: whoever
/// has the log and the key could try addresses, and it tells which requests
/// belong together.
#[sqlx::test(migrations = false)]
async fn neither_the_database_nor_the_log_shows_an_address_or_a_code(pool: PgPool) {
    let log = Log(Arc::default(), thread::current().id());
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    // With one for this thread alone, a place in the code that another thread
    // reached first would stay silent.
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    post.give(&account, MIRA).await;
    post.provider.refuse(true);
    post.hub.add_device(&account, &device_key()).await;
    post.stranger(MIRA).await;
    post.stranger("not an address of mira.north").await;
    post.ask(&account, OTHER).await;
    let code = post.deliver().await.last().unwrap().code();
    post.confirm(&account, OTHER, "00000000").await;

    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_schema || '.' || table_name FROM information_schema.tables
         WHERE table_schema NOT IN ('pg_catalog', 'information_schema')",
    )
    .fetch_all(&post.hub.pool)
    .await
    .unwrap();
    let mut stored = String::new();
    for table in tables {
        let rows: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT t::text FROM {table} t"
        )))
        .fetch_all(&post.hub.pool)
        .await
        .unwrap();
        stored.push_str(&rows.join("\n"));
    }
    let logged = log.0.lock().unwrap().clone();
    let logged = String::from_utf8_lossy(&logged).to_lowercase();
    assert!(logged.contains("a mail did not go out"), "{logged}");
    assert!(logged.contains("identity.email_codes"), "{logged}");

    for address in [MIRA, OTHER] {
        let lower = address.to_lowercase();
        let search = key().search(&Address::read(address, Language::German).unwrap());
        assert!(stored.contains(&hex(&search)), "the search looks right");
        for needle in [
            lower.clone(),
            hex(address.as_bytes()),
            hex(lower.as_bytes()),
        ] {
            assert!(!stored.to_lowercase().contains(&needle), "{needle} stored");
            assert!(!logged.contains(&needle), "{needle} logged");
        }
        for needle in [hex(&search), format!("{search:?}")] {
            assert!(!logged.contains(&needle), "{needle} logged");
        }
    }
    for text in [&stored, &*logged] {
        assert!(!text.contains(&code) && !text.contains("mira.north"));
    }
}
