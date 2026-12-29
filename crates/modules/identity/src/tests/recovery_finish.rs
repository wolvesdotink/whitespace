//! The last step of the way back by mail: section 23.4 of
//! `docs/protocol/identity.md`.

use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{KeyRecords, RecordedRevocation};
use ws_crypto::{ContentHash, SigningKey};
use ws_protocol::identity::{
    DeviceState, RootKeyChangeFields, RootKeyRecovery, SignedRecoveryConsent,
};
use ws_protocol::{KeyId, UnixTime};

use super::Gates;
use super::common::{
    Account, Reply, b64, certificate, device_key, hex, key_id, revocation, root_key, unb64,
};
use super::emails::{MIRA, Post, notices_only, subjects, way_back};
use super::recoveries::with_address;
use crate::IdentityDirectory;
use crate::hooks::Point;
use crate::store::emails::DAY;

const DONE: &str = "Ein neues Gerät hat dein Konto";
/// Of the refusal of a statement that is about something else.
const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;
const CONFLICT: StatusCode = StatusCode::CONFLICT;

/// The device and the new root key of somebody whose 14 days are over.
struct Back {
    device: SigningKey,
    root: SigningKey,
}

impl Back {
    async fn after_two_weeks(post: &Post, account: &Account) -> Self {
        let (device, _) = post.begun(account).await;
        post.hub.clock.advance(14 * DAY);
        let root = root_key();
        Self { device, root }
    }

    /// The account as it is for the new device.
    fn holds(self, account: &Account) -> Account {
        Account {
            root: self.root,
            device: self.device,
            ..*account
        }
    }

    /// The body of the last step, for what the hub says there is `to_sign`.
    fn body(&self, post: &Post, account: &Account, to_sign: &Value, code: &str) -> Value {
        let says = post.says_by(&self.root, account, way_back(MIRA));
        let now = post.hub.now();
        json!({
            "code": code,
            "recovery": self.recovery(post, account, to_sign, |_| {}),
            "certificate": b64(&certificate(&self.root, account.id, &self.device, now)),
            "email_consent": says["consent"],
            "email_salt": says["salt"],
        })
    }

    fn recovery(
        &self,
        post: &Post,
        account: &Account,
        to_sign: &Value,
        change: impl FnOnce(&mut RootKeyChangeFields),
    ) -> String {
        let bytes = |text: &Value| {
            let text = text.as_str().unwrap().as_bytes();
            let digits = text.as_chunks::<2>().0.iter();
            let byte = |pair: &[u8; 2]| {
                u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap()
            };
            digits.map(byte).collect::<Vec<u8>>()
        };
        let ended = to_sign["devices"].as_array().unwrap().iter();
        let ended = ended.map(|key| {
            (
                KeyId::from_bytes(bytes(key).try_into().unwrap()),
                DeviceState::Ended,
            )
        });
        let previous = to_sign.get("previous_change");
        let mut fields = RootKeyChangeFields {
            account: account.id,
            audience: post.hub.audience,
            previous_change: previous.map(|hash| ContentHash::from_bytes(&bytes(hash)).unwrap()),
            signed_at: UnixTime::from_secs(post.hub.now()),
            devices: ended.collect(),
            extensions: Vec::new(),
        };
        change(&mut fields);
        let consent = unb64(to_sign["consent"].as_str().unwrap());
        let consent = SignedRecoveryConsent::from_bytes(&consent).unwrap();
        let old = account.root.verifying_key();
        let recovery = RootKeyRecovery::sign(fields, old, consent, &self.root).unwrap();
        b64(recovery.as_bytes())
    }
}

impl Post {
    fn recovery_path(account: &Account, end: &str) -> String {
        format!("/identity/accounts/{}/recovery{end}", account.hex())
    }

    async fn to_sign(&self, account: &Account, device: &SigningKey) -> Value {
        let path = Self::recovery_path(account, "");
        let read = self
            .signed(("GET", &path), &Value::Null, account, device)
            .await;
        read.assert_status(StatusCode::OK)["to_sign"].clone()
    }

    async fn ask_last_code(&self, account: &Account, device: &SigningKey) -> Reply {
        let path = Self::recovery_path(account, "/codes");
        self.signed(("POST", &path), &Value::Null, account, device)
            .await
    }

    async fn last_step_code(&self, account: &Account, device: &SigningKey) -> String {
        let asked = self.ask_last_code(account, device).await;
        asked.assert_status(StatusCode::ACCEPTED);
        self.deliver()
            .await
            .last()
            .expect("a mail with a code")
            .code()
    }

    async fn finish(&self, account: &Account, device: &SigningKey, body: &Value) -> Reply {
        let path = Self::recovery_path(account, "/finish");
        self.signed(("POST", &path), body, account, device).await
    }
}

async fn topics(post: &Post, topic: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM ws_core.events WHERE topic = $1")
        .bind(topic)
        .fetch_one(&post.hub.pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn after_fourteen_days_one_request_ends_every_device_and_brings_the_new_one(pool: PgPool) {
    let (post, account) = with_address(pool).await;
    let hub = &post.hub;
    let (laptop, revoked) = (device_key(), device_key());
    for device in [&laptop, &revoked] {
        hub.add_device(&account, device).await;
    }
    let ends = revocation(&account.root, account.id, key_id(&revoked), hub.now());
    let ended = hub.revoke(&account, &ends).await;
    ended.assert_status(StatusCode::CREATED);
    hub.put_first_opener(&account).await;
    let statement = hub.backup_key(&account, &account.root, 1);
    let put = hub.put_backup_key(&account, &statement).await;
    put.assert_status(StatusCode::NO_CONTENT);
    // A thief used up every change that a device can ask for.
    sqlx::query(
        "INSERT INTO identity.root_key_changes
             (account, number, envelope, hash, recorded_at, replaced_root_key)
         SELECT $1, number, '', id, 0, id
         FROM generate_series(1, 24) AS number, decode(lpad(to_hex(number), 64, '0'), 'hex') AS id",
    )
    .bind(&account.id.as_bytes()[..])
    .execute(&hub.pool)
    .await
    .unwrap();
    // The person replaced the root key once, and no device sealed the old
    // backups anew.
    sqlx::query("INSERT INTO identity.earlier_backups VALUES ($1, $2, '')")
        .bind(&account.id.as_bytes()[..])
        .bind(&account.root.verifying_key().as_bytes()[..32])
        .execute(&hub.pool)
        .await
        .unwrap();
    post.deliver().await;

    let (device, _) = post.begun(&account).await;
    hub.clock.advance(14 * DAY - 1);
    assert!(post.to_sign(&account, &device).await.is_null());
    let early = post.ask_last_code(&account, &device).await;
    early.assert_refused(CONFLICT, "recovery_not_ready");
    hub.clock.advance(1);
    let back = Back {
        device,
        root: root_key(),
    };
    let to_sign = post.to_sign(&account, &back.device).await;
    let mut devices = [&account.device, &laptop, &revoked].map(|key| hex(key_id(key).as_bytes()));
    devices.sort();
    assert_eq!(to_sign["devices"], json!(devices));
    assert_eq!(to_sign["address"], MIRA);
    // Nobody else reads it, or asks for the code.
    assert!(post.to_sign(&account, &account.device).await.is_null());
    let other = post.ask_last_code(&account, &account.device).await;
    other.assert_refused(StatusCode::NOT_FOUND, "recovery_over");

    // A closed account comes back too: its person contests the decision there.
    let closed = "INSERT INTO identity.suspensions (account, case_id) VALUES ($1, $2)";
    sqlx::query(closed)
        .bind(&account.id.as_bytes()[..])
        .bind(&[1_u8; 16][..])
        .execute(&hub.pool)
        .await
        .unwrap();
    let code = post.last_step_code(&account, &back.device).await;
    let mut body = back.body(&post, &account, &to_sign, &code);
    let first_backup_key = hub.backup_key(&account, &back.root, 1);
    body["backup_key"] = b64(&first_backup_key).into();
    // The person has a new key file at hand, and still the old one.
    body["openers"] = hub.openers_for(account.id, [&back.root; 2], &[7, 8], 1);
    let recorded = json!({"recorded_at": hub.now()});
    let done = post.finish(&account, &back.device, &body).await;
    assert_eq!(done.assert_status(StatusCode::CREATED), &recorded);
    // The first answer may be lost.
    let again = post.finish(&account, &back.device, &body).await;
    assert_eq!(again.assert_status(StatusCode::OK), &recorded);
    let open = sqlx::query("DELETE FROM identity.suspensions");
    open.execute(&hub.pool).await.unwrap();
    assert_eq!(subjects(&post.deliver().await), [DONE]);

    for old in [&account.device, &laptop] {
        let refused = hub.read_keys(&account, old).await;
        refused.assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
    }
    let account = back.holds(&account);
    // It is new for 14 days, like any other.
    let keys = hub.read_keys(&account, &account.device).await;
    let keys = keys.assert_status(StatusCode::OK)["devices"].clone();
    assert_eq!(keys.as_array().unwrap().len(), 1);
    assert_eq!(keys[0]["new_until"], hub.now() + 14 * DAY);
    let other = post.says(&account, None);
    let refused = post.put(&account, &other).await;
    refused.assert_refused(FORBIDDEN, "device_too_new");
    assert_eq!(hub.read_backup_key(&account).await, b64(&first_backup_key));
    for (table, rows) in [
        ("recoveries", 0),
        ("openers", 2),
        ("opener_lists", 1),
        ("earlier_backups", 0),
    ] {
        assert_eq!(post.rows(table).await, rows, "{table}");
    }
    let read = hub.signed_request(
        "GET",
        "/identity/openers",
        String::new(),
        &account.device,
        account.id,
    );
    let read = hub.send(read).await;
    let list = &read.assert_status(StatusCode::OK)["openers"];
    assert_eq!(*list, body["openers"]["openers"]);
    assert_eq!(topics(&post, "identity.account_recovered").await, 1);
    // What the old devices signed before stays valid: the change lists them.
    let left_out: i64 =
        sqlx::query_scalar("SELECT count(*) FROM identity.device_keys WHERE left_out")
            .fetch_one(&hub.pool)
            .await
            .unwrap();
    assert_eq!(left_out, 0);
    // The new root key allows the way back again, and somebody can begin.
    let read = post.read(&account, &account.device).await;
    let read = read.assert_status(StatusCode::OK);
    assert_eq!(read["consent"], body["email_consent"]);
    hub.clock.advance(DAY);
    post.begun(&account).await;
}

#[sqlx::test(migrations = false)]
async fn a_last_step_that_does_not_fit_changes_nothing(pool: PgPool) {
    let (post, account) = with_address(pool).await;
    let back = Back::after_two_weeks(&post, &account).await;
    let first = post.to_sign(&account, &back.device).await;
    // The person's devices say the same again, and one more signs in.
    let again = post.says(&account, way_back(MIRA));
    let done = post.put(&account, &again).await;
    done.assert_status(StatusCode::NO_CONTENT);
    let withdrawn = first.clone();
    let mut few = post.to_sign(&account, &back.device).await;
    few["devices"] = first["devices"].clone();
    let laptop = device_key();
    post.hub.add_device(&account, &laptop).await;
    let to_sign = post.to_sign(&account, &back.device).await;
    // Without a new backup key and new openers in the last step, the old ones
    // go too.
    let own = post.hub.openers(&account, &[9], 1);
    let path = "/identity/openers";
    let put = post.hub.put_request(&account, &account.device, path, &own);
    let put = post.hub.send(put).await;
    put.assert_status(StatusCode::NO_CONTENT);
    let statement = post.hub.backup_key(&account, &account.root, 1);
    let put = post.hub.put_backup_key(&account, &statement).await;
    put.assert_status(StatusCode::NO_CONTENT);
    let code = post.last_step_code(&account, &back.device).await;
    let good = back.body(&post, &account, &to_sign, &code);
    let with = |member: &str, value: Value| {
        let mut body = good.clone();
        body[member] = value;
        body
    };
    let recovery = |to_sign: &Value| back.recovery(&post, &account, to_sign, |_| {});
    let mut old = withdrawn;
    old["devices"] = to_sign["devices"].clone();
    let after = ContentHash::of(b"another change");
    // A recovery that is right in itself, from a root key of somebody else.
    let stranger = Account {
        root: root_key(),
        device: device_key(),
        ..account
    };
    let says = post.says_by(&stranger.root, &account, way_back(MIRA));
    let mut theirs = to_sign.clone();
    theirs["consent"] = says["consent"].clone();
    let theirs = back.recovery(&post, &stranger, &theirs, |_| {});
    let follows = back.recovery(&post, &account, &to_sign, |fields| {
        fields.previous_change = Some(after);
    });
    let now = post.hub.now();
    let other_device = certificate(&back.root, account.id, &device_key(), now);
    let by_old = certificate(&account.root, account.id, &back.device, now);
    let quiet = post.says_by(&back.root, &account, notices_only(MIRA));
    let mut notices = with("email_consent", quiet["consent"].clone());
    notices["email_salt"] = quiet["salt"].clone();
    // The key file of another account, and one that opens the root key before.
    let other = post.hub.create_account().await;
    post.hub.put_first_opener(&other).await;
    let taken = post.hub.openers_for(account.id, [&back.root; 2], &[7], 1);
    let stale = post
        .hub
        .openers_for(account.id, [&account.root, &back.root], &[8], 1);
    let kept = [&account.device];
    let planned = post
        .hub
        .root_key_change(&account, &back.root, None, &kept, &[&laptop]);
    let unsigned_code = post.way_back_code().await;
    for (status, refusal, body) in [
        (FORBIDDEN, "email_code_wrong", with("code", "1".into())),
        (
            FORBIDDEN,
            "email_code_wrong",
            with("code", unsigned_code.into()),
        ),
        (
            CONFLICT,
            "email_consent_wrong",
            with("recovery", recovery(&old).into()),
        ),
        (FORBIDDEN, "wrong_signer", with("recovery", theirs.into())),
        (
            CONFLICT,
            "devices_changed",
            with("recovery", recovery(&few).into()),
        ),
        (CONFLICT, "broken_chain", with("recovery", follows.into())),
        (
            StatusCode::BAD_REQUEST,
            "wrong_structure_type",
            with("recovery", b64(&planned).into()),
        ),
        (
            FORBIDDEN,
            "wrong_signer",
            with("certificate", b64(&other_device).into()),
        ),
        (
            FORBIDDEN,
            "wrong_signer",
            with("certificate", b64(&by_old).into()),
        ),
        (CONFLICT, "email_consent_wrong", notices),
        (CONFLICT, "opener_in_use", with("openers", taken)),
        (FORBIDDEN, "opener_mismatch", with("openers", stale)),
    ] {
        let reply = post.finish(&account, &back.device, &body).await;
        reply.assert_refused(status, refusal);
    }
    // Everything is as it was, and the code still holds.
    let keys = post.hub.read_keys(&account, &account.device).await;
    keys.assert_status(StatusCode::OK);
    let kept = async || (post.rows("backup_keys").await, post.rows("openers").await);
    // One opener is that of the other account.
    assert_eq!(kept().await, (1, 2));
    let done = post.finish(&account, &back.device, &good).await;
    done.assert_status(StatusCode::CREATED);
    assert_eq!(kept().await, (0, 1));
}

/// Whoever holds a device that another device blocked may be a thief, and the
/// key directory goes on saying so after the way back ended every device.
#[sqlx::test(migrations = false)]
async fn a_block_that_waits_ends_its_device_and_not_the_last_step_that_comes_first(pool: PgPool) {
    let (post, account) = with_address(pool.clone()).await;
    let hub = &post.hub;
    let back = Back::after_two_weeks(&post, &account).await;
    let laptop = device_key();
    hub.add_device(&account, &laptop).await;
    let to_sign = post.to_sign(&account, &back.device).await;
    let phone = key_id(&account.device);
    let block = revocation(&account.root, account.id, phone, hub.now());
    let asked = hub.send(hub.revocation_request(&account, &block, &laptop));
    asked.await.assert_status(StatusCode::ACCEPTED);
    let paused = hub.read_keys(&account, &laptop).await;
    let paused = paused.assert_status(StatusCode::OK).clone();

    // The device that finishes signs the same as without the block.
    assert_eq!(post.to_sign(&account, &back.device).await, to_sign);
    let code = post.last_step_code(&account, &back.device).await;
    let good = back.body(&post, &account, &to_sign, &code);
    let mut few = to_sign.clone();
    few["devices"].as_array_mut().unwrap().pop();
    for (member, value, refusal) in [
        ("code", "1".to_owned(), "email_code_wrong"),
        (
            "recovery",
            back.recovery(&post, &account, &few, |_| {}),
            "devices_changed",
        ),
    ] {
        let mut wrong = good.clone();
        wrong[member] = value.into();
        let refused = post.finish(&account, &back.device, &wrong).await;
        assert_eq!(refused.body["code"], refusal);
        let read = hub.read_keys(&account, &laptop).await;
        assert_eq!(read.assert_status(StatusCode::OK), &paused);
    }

    hub.clock.advance(10);
    let at = hub.now();
    for status in [StatusCode::CREATED, StatusCode::OK] {
        let done = post.finish(&account, &back.device, &good).await;
        assert_eq!(done.assert_status(status), &json!({"recorded_at": at}));
        hub.clock.advance(10);
    }
    let directory = IdentityDirectory::with_clock(hub.clock.clone());
    let mut tx = pool.begin().await.unwrap();
    let recovery = unb64(good["recovery"].as_str().unwrap());
    for (device, envelope) in [(&account.device, block), (&laptop, recovery)] {
        let key = key_id(device);
        let recorded = directory.lock_recorded_devices(&mut tx, &[key]).await;
        let recorded = recorded.unwrap().into_iter().next().unwrap().1;
        let revoked_at = UnixTime::from_secs(at);
        let expected = RecordedRevocation {
            envelope,
            revoked_at,
        };
        assert_eq!(recorded.revocation, Some(expected));
    }
}

/// Somebody else enrolled the same device key meanwhile, and gives their account
/// the same root key at the same time.
#[sqlx::test(migrations = false)]
async fn it_waits_for_a_device_key_before_it_holds_the_new_root_key(pool: PgPool) {
    let (post, account) = with_address(pool.clone()).await;
    let back = Back::after_two_weeks(&post, &account).await;
    let to_sign = post.to_sign(&account, &back.device).await;
    let code = post.last_step_code(&account, &back.device).await;
    let body = back.body(&post, &account, &to_sign, &code);
    let other = post.hub.create_account().await;
    post.hub.add_device(&other, &back.device).await;
    // What a change of the other root key holds, and what it asks for then.
    let mut change = pool.begin().await.unwrap();
    crate::store::lock_keys(&mut change, &other.id)
        .await
        .unwrap();
    let (finished, ()) = tokio::join!(post.finish(&account, &back.device, &body), async {
        post.hub.wait_for_lock_waiters(1).await;
        let root = back.root.verifying_key().as_bytes();
        let locked = crate::store::lock_root_key(&mut change, root).await;
        locked.expect("nobody holds it who waits for this change");
        change.commit().await.unwrap();
    });
    finished.assert_refused(CONFLICT, "key_in_use");
}

#[sqlx::test(migrations = false)]
async fn the_codes_of_the_last_step_have_a_count_of_their_own(pool: PgPool) {
    let (post, account) = with_address(pool).await;
    let back = Back::after_two_weeks(&post, &account).await;
    // A stranger who knows the address uses up its codes of the day.
    for _ in 0..4 {
        for _ in 0..3 {
            let asked = post.stranger(MIRA).await;
            asked.assert_status(StatusCode::ACCEPTED);
        }
        post.hub.clock.advance(3600);
    }
    post.deliver().await;
    let to_sign = post.to_sign(&account, &back.device).await;
    let first = post.last_step_code(&account, &back.device).await;
    post.last_step_code(&account, &back.device).await;
    let last = post.last_step_code(&account, &back.device).await;
    let more = post.ask_last_code(&account, &back.device).await;
    more.assert_refused(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
    let body = |code: &str| back.body(&post, &account, &to_sign, code);
    let old = post.finish(&account, &back.device, &body(&first)).await;
    old.assert_refused(FORBIDDEN, "email_code_wrong");

    // Five wrong ones end it, and the next one works.
    for _ in 0..3 {
        let wrong = post.finish(&account, &back.device, &body("1")).await;
        wrong.assert_refused(FORBIDDEN, "email_code_wrong");
    }
    for code in ["1", &last] {
        let over = post.finish(&account, &back.device, &body(code)).await;
        over.assert_refused(CONFLICT, "email_code_over");
    }
    post.hub.clock.advance(3600);
    let next = post.last_step_code(&account, &back.device).await;
    let done = post.finish(&account, &back.device, &body(&next)).await;
    done.assert_status(StatusCode::CREATED);
}

#[sqlx::test(migrations = false)]
async fn it_cannot_finish_after_day_forty_four(pool: PgPool) {
    let (post, account) = with_address(pool).await;
    let back = Back::after_two_weeks(&post, &account).await;
    post.hub.clock.advance(30 * DAY - 1);
    let to_sign = post.to_sign(&account, &back.device).await;
    let code = post.last_step_code(&account, &back.device).await;
    post.hub.clock.advance(1);
    let body = back.body(&post, &account, &to_sign, &code);
    let late = post.finish(&account, &back.device, &body).await;
    late.assert_refused(StatusCode::NOT_FOUND, "recovery_over");
}

#[sqlx::test(migrations = false)]
async fn a_stop_that_was_answered_comes_before_the_last_step(pool: PgPool) {
    let gates = Arc::new(Gates::default());
    let post = Post::open_with(pool, Some(gates.clone())).await;
    let account = post.hub.create_account().await;
    post.give(&account, MIRA).await;
    let back = Back::after_two_weeks(&post, &account).await;
    let to_sign = post.to_sign(&account, &back.device).await;
    let code = post.last_step_code(&account, &back.device).await;
    let body = back.body(&post, &account, &to_sign, &code);
    let verified = gates.arm(Point::ChangeVerified);
    let (finished, ()) = tokio::join!(post.finish(&account, &back.device, &body), async {
        verified.reached().await;
        let stopped = post.stop(&account, &account.device).await;
        stopped.assert_status(StatusCode::NO_CONTENT);
        // Another device begins, and the attempt of that one is not its own.
        post.deliver().await;
        post.begun(&account).await;
        verified.release();
    });
    finished.assert_refused(StatusCode::NOT_FOUND, "recovery_over");
    let keys = post.hub.read_keys(&account, &account.device).await;
    keys.assert_status(StatusCode::OK);
}
