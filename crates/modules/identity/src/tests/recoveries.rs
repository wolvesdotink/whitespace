//! The way back by mail while it runs: section 4 of
//! `docs/decisions/0016-sign-in.md`.

use std::num::NonZeroU32;
use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::Caller;
use ws_crypto::SigningKey;

use super::Gates;
use super::common::{Account, Reply, b64, device_key, key_id, root_key};
use super::emails::{Letter, MIRA, OTHER, Post, key, notices_only, subjects, way_back};
use crate::email_key::{Address, Language, Purpose};
use crate::error::{Code, Failure};
use crate::hooks::Point;
use crate::mail_queue::MailsPerDay;
use crate::store::emails::DAY;
use crate::store::recoveries::{remind, stop, stop_by_link};

const RUNS: &str = "Jemand will dein Konto übernehmen";
const STOPPED: &str = "Niemand übernimmt dein Konto";
const READY: &str = "Der letzte Schritt in dein Konto ist offen";
const LAPSED: &str = "Der Weg zurück in dein Konto ist abgelaufen";

fn path(account: &Account) -> String {
    format!("/identity/accounts/{}/recovery", account.hex())
}

/// What stands behind the `#` of the link in `letter`.
fn token(letter: &Letter) -> Value {
    let (_, rest) = letter
        .text
        .split_once("https://app.example/stop#")
        .unwrap_or_else(|| panic!("{}", letter.text));
    json!({"token": rest.split_whitespace().next().unwrap()})
}

impl Post {
    /// A code that somebody who did not sign in got for `MIRA`.
    pub(super) async fn way_back_code(&self) -> String {
        self.stranger(MIRA)
            .await
            .assert_status(StatusCode::ACCEPTED);
        let letters = self.deliver().await;
        letters.last().expect("a mail with a code").code()
    }

    /// The code of the last row for `address` that nobody signed for, whether or
    /// not it went out.
    async fn last_code(&self, address: &str) -> String {
        let address = Address::read(address, Language::English).unwrap();
        let last = "SELECT id FROM identity.email_codes WHERE account IS NULL AND search = $1
                    ORDER BY asked_at DESC LIMIT 1";
        let id: Vec<u8> = sqlx::query_scalar(last)
            .bind(&key().search(&address)[..])
            .fetch_one(&self.hub.pool)
            .await
            .unwrap();
        key().code(Purpose::WayBack, &id.try_into().unwrap())
    }

    async fn begin(&self, account: &Account, device: &SigningKey, code: &str) -> Reply {
        let key = b64(device.verifying_key().as_bytes());
        let body = json!({"address": MIRA, "code": code, "device_key": key});
        self.signed(("PUT", &path(account)), &body, account, device)
            .await
    }

    async fn look(&self, account: &Account, device: &SigningKey) -> Reply {
        self.signed(("GET", &path(account)), &Value::Null, account, device)
            .await
    }

    pub(super) async fn stop(&self, account: &Account, device: &SigningKey) -> Reply {
        self.signed(("DELETE", &path(account)), &Value::Null, account, device)
            .await
    }

    /// Begins with a new code. Returns the device and the mail about it.
    pub(super) async fn begun(&self, account: &Account) -> (SigningKey, Letter) {
        let device = device_key();
        let code = self.way_back_code().await;
        self.begin(account, &device, &code)
            .await
            .assert_status(StatusCode::CREATED);
        let mut letters = self.deliver().await;
        assert_eq!(subjects(&letters), [RUNS]);
        (device, letters.remove(0))
    }

    pub(super) async fn wakes(&self) -> i64 {
        let topic =
            "SELECT count(*) FROM ws_core.events WHERE topic = 'identity.account_keys_changed'";
        sqlx::query_scalar(topic)
            .fetch_one(&self.hub.pool)
            .await
            .unwrap()
    }
}

pub(super) async fn with_address(pool: PgPool) -> (Post, Account) {
    let post = Post::open(pool).await;
    let account = post.hub.create_account().await;
    post.give(&account, MIRA).await;
    (post, account)
}

#[sqlx::test(migrations = false)]
async fn whoever_reads_the_mailbox_begins_and_every_device_can_stop_it(pool: PgPool) {
    let (post, account) = with_address(pool).await;
    let code = post.way_back_code().await;
    let proof = json!({"address": MIRA, "code": code});
    let listed = json!({"accounts": [
        {"account": account.hex(), "handle": null, "way_back": true, "running": false}
    ]});
    let found = post
        .hub
        .post("/identity/recovery-accounts", proof.clone())
        .await;
    assert_eq!(found.assert_status(StatusCode::OK), &listed);

    // Somebody made so much noise that the day has no notice left.
    sqlx::query("UPDATE identity.emails SET notices = 20, noticed_on = $1")
        .bind(i64::try_from(post.hub.now() / DAY).unwrap())
        .execute(&post.hub.pool)
        .await
        .unwrap();
    let (wakes, began) = (post.wakes().await, post.hub.now());
    let device = device_key();
    let runs = json!({
        "started_at": began, "opens_at": began + 14 * DAY, "ends_at": began + 44 * DAY
    });
    // The first answer may be lost.
    for status in [StatusCode::CREATED, StatusCode::OK] {
        let reply = post.begin(&account, &device, &code).await;
        assert_eq!(reply.assert_status(status), &runs);
    }
    assert_eq!(post.wakes().await, wakes + 1);
    let letters = post.deliver().await;
    assert_eq!(subjects(&letters), [RUNS]);
    assert_eq!(letters[0].to, MIRA);
    // The code is used.
    let used = post.hub.post("/identity/recovery-accounts", proof).await;
    used.assert_refused(StatusCode::FORBIDDEN, "email_code_wrong");

    let new = device_key();
    post.hub.add_device(&account, &new).await;
    post.deliver().await;
    for reader in [&device, &account.device, &new] {
        let read = post.look(&account, reader).await;
        assert_eq!(read.assert_status(StatusCode::OK), &runs);
    }
    let lines = post.hub.export_lines(&account).await;
    let exported = lines.iter().find(|line| line["kind"] == "way_back");
    assert_eq!(exported.unwrap()["data"], runs);

    // The device that began it is none of the account.
    let refused = post.stop(&account, &device).await;
    refused.assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
    for _ in 0..2 {
        let stopped = post.stop(&account, &new).await;
        stopped.assert_status(StatusCode::NO_CONTENT);
    }
    assert_eq!(subjects(&post.deliver().await), [STOPPED]);
    let over = post.look(&account, &account.device).await;
    over.assert_refused(StatusCode::NOT_FOUND, "recovery_over");
    let gone = post.look(&account, &device).await;
    gone.assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
}

#[sqlx::test(migrations = false)]
async fn the_link_in_the_mail_stops_its_own_attempt_and_no_other(pool: PgPool) {
    let (post, account) = with_address(pool).await;
    let (_, letter) = post.begun(&account).await;
    let link = token(&letter);
    let read = async |link: &Value| {
        post.hub
            .post("/identity/recovery-links", link.clone())
            .await
    };
    let stop = async |link: &Value| {
        let path = "/identity/recovery-links/stop";
        post.hub.post(path, link.clone()).await
    };

    // Reading stops nothing: programs open the links in mails.
    for _ in 0..2 {
        let reply = read(&link).await;
        let shown = reply.assert_status(StatusCode::OK);
        assert_eq!(shown["account"], account.hex());
    }
    let mut forged = link["token"].as_str().unwrap().to_owned();
    let last = if forged.ends_with('A') { "E" } else { "A" };
    forged.replace_range(forged.len() - 1.., last);
    let refused = stop(&json!({"token": forged})).await;
    refused.assert_refused(StatusCode::NOT_FOUND, "recovery_over");

    let stopped = stop(&link).await;
    stopped.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(subjects(&post.deliver().await), [STOPPED]);
    post.begun(&account).await;
    for reply in [read(&link).await, stop(&link).await] {
        reply.assert_refused(StatusCode::NOT_FOUND, "recovery_over");
    }
    assert_eq!(post.rows("recoveries").await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_second_device_does_not_take_the_place_of_the_first(pool: PgPool) {
    let (post, account) = with_address(pool).await;
    let (first, _) = post.begun(&account).await;
    let code = post.way_back_code().await;
    let second = post.begin(&account, &device_key(), &code).await;
    second.assert_refused(StatusCode::CONFLICT, "recovery_running");
    // Whoever reads the mailbox hears of the first one again.
    assert_eq!(subjects(&post.deliver().await), [RUNS]);
    let read = post.look(&account, &first).await;
    read.assert_status(StatusCode::OK);

    // From day 14 on the mail promises no more days.
    post.hub.clock.advance(14 * DAY);
    let code = post.way_back_code().await;
    let third = post.begin(&account, &device_key(), &code).await;
    third.assert_refused(StatusCode::CONFLICT, "recovery_running");
    assert_eq!(subjects(&post.deliver().await), [READY]);
}

#[sqlx::test(migrations = false)]
async fn whoever_was_second_gets_the_link_again_and_begins_nothing(pool: PgPool) {
    let (post, account) = with_address(pool).await;
    let send = async |code: &str| {
        let body = json!({"address": MIRA, "code": code, "send_links": true});
        post.hub.post("/identity/recovery-accounts", body).await
    };
    let code = post.way_back_code().await;
    let found = send(&code).await;
    let found = found.assert_status(StatusCode::OK);
    assert_eq!(found["accounts"][0]["running"], false);
    assert_eq!(post.rows("recoveries").await, 0);
    assert!(post.deliver().await.is_empty());
    // Nothing went out, so the code still begins one.
    let begun = post.begin(&account, &device_key(), &code).await;
    begun.assert_status(StatusCode::CREATED);
    assert_eq!(subjects(&post.deliver().await), [RUNS]);

    // Who only looks sends no mail and leaves the code.
    let code = post.way_back_code().await;
    let body = json!({"address": MIRA, "code": code});
    let looked = post.hub.post("/identity/recovery-accounts", body).await;
    looked.assert_status(StatusCode::OK);
    assert!(post.deliver().await.is_empty());
    send(&code).await.assert_status(StatusCode::OK);
    let again = send(&code).await;
    again.assert_refused(StatusCode::FORBIDDEN, "email_code_wrong");
    assert_eq!(subjects(&post.deliver().await), [RUNS]);
}

#[sqlx::test(migrations = false)]
async fn a_code_gives_five_tries_wherever_somebody_gives_it(pool: PgPool) {
    let (post, account) = with_address(pool).await;
    let code = post.way_back_code().await;
    let guess = json!({"address": MIRA, "code": "1"});
    let ask = async |body: &Value| {
        let path = "/identity/recovery-accounts";
        post.hub.post(path, body.clone()).await
    };
    for _ in 0..2 {
        let wrong = ask(&guess).await;
        wrong.assert_refused(StatusCode::FORBIDDEN, "email_code_wrong");
        let wrong = post.begin(&account, &device_key(), "1").await;
        wrong.assert_refused(StatusCode::FORBIDDEN, "email_code_wrong");
    }
    ask(&guess)
        .await
        .assert_refused(StatusCode::CONFLICT, "email_code_over");
    let late = post.begin(&account, &device_key(), &code).await;
    late.assert_refused(StatusCode::CONFLICT, "email_code_over");
}

/// What a code that is wrong gets, try by try, for one that somebody asked for.
const REFUSALS: [&str; 6] = [
    "email_code_wrong",
    "email_code_wrong",
    "email_code_wrong",
    "email_code_wrong",
    "email_code_over",
    "email_code_over",
];

#[sqlx::test(migrations = false)]
async fn a_wrong_code_tells_nobody_whether_an_account_has_the_address(pool: PgPool) {
    const NOBODY: &str = "nobody@other.example";
    let (mut post, account) = with_address(pool).await;
    let off = post.hub.create_account().await;
    post.give(&off, OTHER).await;
    let body = post.says(&off, notices_only(OTHER));
    let done = post.put(&off, &body).await;
    done.assert_status(StatusCode::NO_CONTENT);
    let per_day = MailsPerDay(NonZeroU32::new(20).unwrap());
    post.state = post.state.clone().with_extension(per_day);
    post.deliver().await;

    // How long after the last round, which mails are at their ceiling, and how
    // many of the three get one.
    for (later, full, mails) in [
        (2 * DAY, None, 3),
        // The two without a way back heard so in the last day.
        (700, None, 1),
        (2 * DAY, Some("no_way"), 1),
        (2 * DAY, Some("code"), 2),
    ] {
        post.hub.clock.advance(later);
        let fill = "INSERT INTO identity.mail_days (day, kind, begun) SELECT $1, $2, 20
                    WHERE $2 IS NOT NULL";
        sqlx::query(fill)
            .bind(i64::try_from(post.hub.now() / DAY).unwrap())
            .bind(full)
            .execute(&post.hub.pool)
            .await
            .unwrap();
        for address in [MIRA, OTHER, NOBODY] {
            post.stranger(address).await;
        }
        assert_eq!(post.deliver().await.len(), mails, "{full:?}");
        for address in [MIRA, OTHER, NOBODY] {
            // The one that the hub would have sent, where it sent none.
            let guess = if address == MIRA && full != Some("code") {
                "1".to_owned()
            } else {
                post.last_code(address).await
            };
            for refusal in REFUSALS {
                let body = json!({"address": address, "code": guess});
                let reply = post.hub.post("/identity/recovery-accounts", body).await;
                assert_eq!(reply.body["code"], refusal, "{address}, {full:?}");
            }
        }
    }

    // The owner used the code, and somebody else guesses.
    post.hub.clock.advance(2 * DAY);
    post.begun(&account).await;
    for refusal in REFUSALS {
        let reply = post.begin(&account, &device_key(), "1").await;
        assert_eq!(reply.body["code"], refusal);
    }
}

#[sqlx::test(migrations = false)]
async fn a_start_that_cannot_end_well_is_refused(pool: PgPool) {
    let (post, account) = with_address(pool).await;
    let other = post.hub.create_account().await;
    post.give(&other, OTHER).await;
    let code = post.way_back_code().await;
    let elsewhere = post.begin(&other, &device_key(), &code).await;
    elsewhere.assert_refused(StatusCode::FORBIDDEN, "wrong_account");
    let known = post.begin(&account, &account.device, &code).await;
    known.assert_refused(StatusCode::CONFLICT, "key_in_use");

    // It could only fail on day 14: the account can have no more root keys.
    sqlx::query(
        "INSERT INTO identity.root_key_changes
             (account, number, envelope, hash, recorded_at, replaced_root_key)
         SELECT $1, number, '', id, 0, id
         FROM generate_series(1, 32) AS number, decode(lpad(to_hex(number), 64, '0'), 'hex') AS id",
    )
    .bind(&account.id.as_bytes()[..])
    .execute(&post.hub.pool)
    .await
    .unwrap();
    let full = post.begin(&account, &device_key(), &code).await;
    full.assert_refused(StatusCode::CONFLICT, "root_key_changes_over");
    assert_eq!(post.rows("recoveries").await, 0);
}

#[sqlx::test(migrations = false)]
async fn the_hub_reminds_on_three_days_and_ends_it_after_forty_four(pool: PgPool) {
    let (post, account) = with_address(pool).await;
    let (device, _) = post.begun(&account).await;
    let wakes = post.wakes().await;
    let mut heard = Vec::new();
    for day in 1..=45 {
        post.hub.clock.advance(DAY);
        // A second round on one day says nothing twice.
        for _ in 0..2 {
            remind(&post.hub.pool, &post.env).await.unwrap();
        }
        for letter in post.deliver().await {
            if letter.subject != LAPSED {
                let path = "/identity/recovery-links";
                let read = post.hub.post(path, token(&letter)).await;
                read.assert_status(StatusCode::OK);
            }
            heard.push((day, letter.subject));
        }
        let read = post.look(&account, &device).await;
        if day < 44 {
            read.assert_status(StatusCode::OK);
        }
    }
    let expected = [(7, RUNS), (13, RUNS), (14, READY), (44, LAPSED)];
    assert_eq!(heard, expected.map(|(day, what)| (day, what.to_owned())));
    assert_eq!(post.wakes().await, wakes + 3);
    assert_eq!(post.rows("recoveries").await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_paused_device_stops_nothing(pool: PgPool) {
    let (post, account) = with_address(pool).await;
    let (paused, _) = post.hub.add_paused_device(&account).await;
    post.deliver().await;
    post.begun(&account).await;
    let refused = post.stop(&account, &paused).await;
    refused.assert_refused(StatusCode::FORBIDDEN, "device_paused");
    // The same if the pause comes after the hub accepted the request.
    let caller = Caller::new(account.id, key_id(&paused));
    let late = stop(&post.hub.pool, &caller, &post.env).await;
    assert!(
        matches!(&late, Err(Failure::Refused(refusal)) if refusal.code() == Code::DevicePaused),
        "{late:?}"
    );
    assert_eq!(post.rows("recoveries").await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_link_does_not_stop_the_attempt_that_takes_the_place_of_its_own(pool: PgPool) {
    let (post, account) = with_address(pool.clone()).await;
    let (_, letter) = post.begun(&account).await;
    let link = token(&letter);
    let id = key().stops(link["token"].as_str().unwrap()).unwrap();
    let gates = Arc::new(Gates::default());
    let env = post.env.clone().with_hooks(gates.clone());
    let found = gates.arm(Point::LinkFound);
    let late = tokio::spawn(async move { stop_by_link(&pool, &id, &env).await });
    found.reached().await;
    let stopped = post.stop(&account, &account.device).await;
    stopped.assert_status(StatusCode::NO_CONTENT);
    post.begun(&account).await;
    found.release();
    assert!(!late.await.unwrap().unwrap());
    assert_eq!(post.rows("recoveries").await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_link_of_an_account_that_ends_meanwhile_is_over(pool: PgPool) {
    let (post, account) = with_address(pool.clone()).await;
    let (_, letter) = post.begun(&account).await;
    let link = token(&letter);
    let id = key().stops(link["token"].as_str().unwrap()).unwrap();
    let gates = Arc::new(Gates::default());
    let env = post.env.clone().with_hooks(gates.clone());
    let found = gates.arm(Point::LinkFound);
    let late = tokio::spawn(async move { stop_by_link(&pool, &id, &env).await });
    found.reached().await;
    post.hub.delete_account(&account).await;
    found.release();
    assert!(!late.await.unwrap().unwrap());
}

/// Its person needs the account to contest the decision.
#[sqlx::test(migrations = false)]
async fn it_begins_and_stops_in_a_closed_account_too(pool: PgPool) {
    let (post, account) = with_address(pool).await;
    let closed = "INSERT INTO identity.suspensions (account, case_id) VALUES ($1, $1)";
    let closed = sqlx::query(closed).bind(&account.id.as_bytes()[..]);
    closed.execute(&post.hub.pool).await.unwrap();
    post.begun(&account).await;
    let stopped = post.stop(&account, &account.device).await;
    stopped.assert_status(StatusCode::NO_CONTENT);
}

#[sqlx::test(migrations = false)]
async fn a_new_root_key_and_the_end_of_the_account_end_it(pool: PgPool) {
    let (post, account) = with_address(pool).await;
    let (device, _) = post.begun(&account).await;
    let root = root_key();
    let change = post
        .hub
        .root_key_change(&account, &root, None, &[&account.device], &[]);
    let says = post.says_by(&root, &account, way_back(MIRA));
    let changed = post.change(&account, &change, &says).await;
    changed.assert_status(StatusCode::CREATED);
    let gone = post.look(&account, &device).await;
    gone.assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");

    // The mail about the new root key says enough.
    let expected = ["Dein Konto hat einen neuen Schlüssel"];
    assert_eq!(subjects(&post.deliver().await), expected);

    let other = post.hub.create_account().await;
    post.give(&other, MIRA).await;
    post.begun(&other).await;
    let deleted = post.hub.delete_account(&other).await;
    deleted.assert_status(StatusCode::ACCEPTED);
    assert_eq!(post.rows("recoveries").await, 0);
}

#[sqlx::test(migrations = false)]
async fn it_goes_on_only_while_the_same_address_opens_it(pool: PgPool) {
    let (post, account) = with_address(pool).await;
    let (device, _) = post.begun(&account).await;
    // The same said again ends nothing.
    let again = post.says(&account, way_back(MIRA));
    let done = post.put(&account, &again).await;
    done.assert_status(StatusCode::NO_CONTENT);
    let read = post.look(&account, &device).await;
    read.assert_status(StatusCode::OK);

    let off = post.says(&account, notices_only(MIRA));
    let done = post.put(&account, &off).await;
    done.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(post.rows("recoveries").await, 0);

    // Nobody begins while it is off, also with a code from before.
    post.hub.clock.advance(DAY);
    let on = post.says(&account, way_back(MIRA));
    post.put(&account, &on).await;
    let code = post.way_back_code().await;
    let off = post.says(&account, notices_only(MIRA));
    post.put(&account, &off).await;
    let refused = post.begin(&account, &device_key(), &code).await;
    refused.assert_refused(StatusCode::CONFLICT, "way_back_off");
    let proof = json!({"address": MIRA, "code": code});
    let found = post.hub.post("/identity/recovery-accounts", proof).await;
    let found = found.assert_status(StatusCode::OK);
    assert_eq!(found["accounts"][0]["way_back"], false);

    // Another address, and none.
    for ends in [Some(OTHER), None] {
        post.hub.clock.advance(DAY);
        let on = post.says(&account, way_back(MIRA));
        post.put(&account, &on).await;
        post.deliver().await;
        if ends.is_none() {
            post.give(&account, MIRA).await;
        }
        post.begun(&account).await;
        match ends {
            Some(address) => drop(post.give(&account, address).await),
            None => {
                let none = post.says(&account, None);
                let done = post.put(&account, &none).await;
                done.assert_status(StatusCode::NO_CONTENT);
            }
        }
        assert_eq!(post.rows("recoveries").await, 0);
    }
}
