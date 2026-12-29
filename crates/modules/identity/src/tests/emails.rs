//! The email address of an account and the mails of the hub, from the request
//! to the provider: section 7 of `docs/decisions/0016-sign-in.md`.

use std::collections::HashSet;
use std::io;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, ThreadId};
use std::time::SystemTime;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{AppState, CancellationToken, Mail, MailError, MailFuture, MailSender, TaskExit};
use ws_crypto::SigningKey;
use ws_protocol::limits::NEW_DEVICE_SECS;

use super::Gate;
use super::common::{Account, Hub, Reply, deletion, device_key, hex, root_key};
use crate::email_key::{Address, EmailKey, Language};
use crate::env::Env;
use crate::mail_queue::{MailsPerDay, delete_expired, run, send_next};
use crate::store::emails::{DAY, HOUR};

const MIRA: &str = "Mira.North@mail.example";
const OTHER: &str = "mira@other.example";
const MINUTE: u64 = 60;

/// A mail as the provider got it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Letter {
    to: String,
    subject: String,
    text: String,
    id: [u8; 16],
    written_at: SystemTime,
}

impl Letter {
    /// The code in it.
    fn code(&self) -> String {
        let mut words = self.text.split(|c: char| !c.is_ascii_digit());
        let code = words.find(|word| word.len() == 8);
        code.unwrap_or_else(|| panic!("{}", self.text)).to_owned()
    }
}

/// A provider that keeps what it gets, also what it refuses. The first mail
/// waits at the gate.
#[derive(Clone, Default)]
struct Provider(Arc<Mutex<(Vec<Letter>, bool)>>, Option<Arc<Gate>>);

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

/// A hub that keeps addresses, and the worker beside it.
struct Post {
    hub: Hub,
    provider: Provider,
    state: AppState,
    env: Env,
}

fn key() -> EmailKey {
    EmailKey::from_random_bytes(&[9; 32])
}

impl Post {
    async fn open(pool: PgPool) -> Self {
        let hub = Hub::start_with(pool.clone(), |identity, verifier| {
            (identity.with_email_key(Some(key())), verifier)
        })
        .await;
        let provider = Provider::default();
        Self {
            state: AppState::new(pool).with_mail_sender(provider.clone()),
            env: Env::new(hub.clock.clone()).with_email_key(Some(key())),
            provider,
            hub,
        }
    }

    /// What the worker sends now.
    async fn deliver(&self) -> Vec<Letter> {
        while send_next(&self.state, &self.env).await.unwrap() {}
        self.provider.take()
    }

    async fn signed(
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

    async fn confirm(&self, account: &Account, code: &str) -> Reply {
        let route = ("PUT", "/identity/email");
        self.signed(route, &json!({"code": code}), account, &account.device)
            .await
    }

    async fn read(&self, account: &Account, device: &SigningKey) -> Reply {
        let route = ("GET", "/identity/email");
        self.signed(route, &Value::Null, account, device).await
    }

    /// Somebody who did not sign in asks.
    async fn stranger(&self, address: &str) -> Reply {
        let body = json!({"address": address, "language": "en"});
        self.hub.post("/identity/email-requests", body).await
    }

    /// Gives `account` the address. Returns what went out, the code left out.
    async fn give(&self, account: &Account, address: &str) -> Vec<Letter> {
        self.ask(account, address)
            .await
            .assert_status(StatusCode::ACCEPTED);
        let letters = self.deliver().await;
        let [letter] = &letters[..] else {
            panic!("{letters:?}");
        };
        self.confirm(account, &letter.code())
            .await
            .assert_status(StatusCode::NO_CONTENT);
        self.deliver().await
    }

    async fn rows(&self, table: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) FROM identity.{table}"
        )))
        .fetch_one(&self.hub.pool)
        .await
        .unwrap()
    }
}

fn subjects(letters: &[Letter]) -> Vec<&str> {
    letters.iter().map(|letter| &*letter.subject).collect()
}

#[sqlx::test(migrations = false)]
async fn an_account_gets_the_address_whose_code_it_gives_back(pool: PgPool) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    let nothing = json!({"email": null});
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
    let refused = post.confirm(&account, wrong).await;
    refused.assert_refused(StatusCode::FORBIDDEN, "email_code_wrong");
    // The answer to the first one may be lost.
    for _ in 0..2 {
        let done = post.confirm(&account, &code).await;
        done.assert_status(StatusCode::NO_CONTENT);
    }

    let today = post.hub.now() / DAY;
    let held = json!({"address": MIRA, "language": "de", "confirmed_on": today});
    let read = post.read(&account, &account.device).await;
    assert_eq!(read.assert_status(StatusCode::OK), &json!({"email": held}));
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
    over(post.confirm(&account, "12345678").await);

    let mut codes = Vec::new();
    for _ in 0..2 {
        post.ask(&account, MIRA).await;
        codes.push(post.deliver().await[0].code());
        post.hub.clock.advance(MINUTE);
    }
    let reply = post.confirm(&account, &codes[0]).await;
    reply.assert_refused(StatusCode::FORBIDDEN, "email_code_wrong");
    post.hub.clock.advance(9 * MINUTE);
    over(post.confirm(&account, &codes[1]).await);

    post.hub.clock.advance(HOUR);
    post.ask(&account, MIRA).await;
    let code = post.deliver().await[0].code();
    for _ in 0..4 {
        let reply = post.confirm(&account, "1").await;
        reply.assert_refused(StatusCode::FORBIDDEN, "email_code_wrong");
    }
    over(post.confirm(&account, "1").await);
    over(post.confirm(&account, &code).await);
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
    let way_back = letters[0].code();
    let reply = post.confirm(&account, &way_back).await;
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
    for _ in 0..2 {
        // The repeat tells nobody again.
        let reply = post
            .hub
            .change_root_key(&account, &change, &account.device)
            .await;
        assert!(reply.status.is_success(), "{reply:?}");
    }
    let letters = post.deliver().await;
    assert_eq!(
        subjects(&letters),
        [
            "Ein neues Gerät hat sich angemeldet",
            "Deine Wörter zur Wiederherstellung wurden ersetzt"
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
    let letters = post.deliver().await;
    assert_eq!(subjects(&letters), ["Dein Konto wurde gelöscht"]);
    assert_eq!(letters[0].to, MIRA);
    assert_eq!(post.rows("mails").await, 0);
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
    let reply = post.confirm(&account, "12345678").await;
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
    post.confirm(&account, "00000000").await;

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
