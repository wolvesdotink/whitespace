//! The way back by mail with the real modules: what somebody who lost every
//! device finds again, and what is gone. `crates/modules/identity` has the
//! rules of the way itself.

use crate::activity::Pushes;
use crate::common;
use crate::organisation_accounts::{Till, join, of_org, told, with_modules};

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, hex, request};
use common::organisations::{b64, key_id, path};
use common::reports::{id, removed, text};
use common::{Reply, run_outbox};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::sync::mpsc;
use ws_core::{
    AppState, CancellationToken, CheckoutId, Mail, MailFuture, MailSender, ModuleRegistry, PushKind,
};
use ws_crypto::{DecapsulationKey, KemAlgorithm, SignatureAlgorithm, SigningKey};
use ws_identity::{AppUrl, EmailKey};
use ws_protocol::KeyId;
use ws_protocol::identity::{
    DeviceCertificate, DeviceState, RecoveryAddress, RecoveryConsent, RootKeyChangeFields,
    RootKeyRecovery, SignedRecoveryConsent, recovery_address_hash,
};

const MIRA: &str = "mira@example.com";
const EIGHT_DAYS: i64 = 8 * 24 * 60 * 60;

/// Passes on the text of each mail.
struct Mailbox(mpsc::UnboundedSender<String>);

impl MailSender for Mailbox {
    fn send<'a>(&'a self, mail: Mail<'a>) -> MailFuture<'a> {
        let _ = self.0.send(mail.text.to_owned());
        Box::pin(async { Ok(()) })
    }
}

/// A hub that takes payments and addresses, and the mailbox of `MIRA`.
struct Hub {
    till: Till,
    worker: AppState,
    mails: mpsc::UnboundedReceiver<String>,
    pushes: Pushes,
}

fn registry() -> ModuleRegistry {
    ws_app::registry_with_email(Some(EmailKey::from_random_bytes(&[7; 32]))).unwrap()
}

fn worked(reply: &Reply) -> Value {
    assert!(reply.status.is_success(), "{:?}", reply.body);
    if reply.body.is_empty() {
        Value::Null
    } else {
        reply.json()
    }
}

impl Hub {
    async fn open(pool: PgPool) -> Self {
        let (mut till, _) = Till::open(pool).await;
        let pushes = Pushes::default();
        let state = till.state.clone().with_push_provider(pushes.clone());
        till.site.setup.app = with_modules(&registry(), &state, &till.service);
        let (sender, mails) = mpsc::unbounded_channel();
        let worker = till.worker.clone().with_mail_sender(Mailbox(sender));
        let worker = worker.with_extension(AppUrl("https://app.example".to_owned()));
        let worker = worker.with_push_provider(pushes.clone());
        Self {
            till,
            worker,
            mails,
            pushes,
        }
    }

    /// The next mail that the worker hands over.
    async fn mail(&mut self) -> String {
        let registry = registry();
        let mut tasks = registry.tasks().map(|(_, task)| task.clone());
        let task = tasks.find(|task| task.name() == "send_mails").unwrap();
        let stop = CancellationToken::new();
        let sending = tokio::spawn(task.run(self.worker.clone(), stop.clone()));
        let mail = tokio::time::timeout(Duration::from_secs(20), self.mails.recv()).await;
        let mail = mail.expect("no mail came").unwrap();
        stop.cancel();
        sending.await.unwrap();
        mail
    }

    /// The code in the next mail.
    async fn code(&mut self) -> String {
        let mail = self.mail().await;
        let mut words = mail.split(|c: char| !c.is_ascii_digit());
        words.find(|word| word.len() == 8).unwrap().to_owned()
    }

    async fn send(&self, by: &Device, method: &str, path: &str, body: &Value) -> Value {
        worked(&self.till.site.send(by, method, path, body).await)
    }

    /// What the hub answers somebody who did not sign in.
    async fn unsigned(&self, path: &str, body: &Value) -> Value {
        let sent = request("POST", path, body.to_string(), None);
        worked(&self.till.site.setup.send(sent).await)
    }

    /// `by` gives 30.00 euros and pays them.
    async fn pays(&self, by: &Device, payment: &str, monthly: bool) {
        let page = worked(&self.till.give(by, payment, monthly).await);
        let url = text(&page["url"]);
        let session = CheckoutId::new(url.rsplit('/').next().unwrap().to_owned());
        self.till.pay(&session).await;
    }

    /// What somebody reads of their money.
    async fn money(&self, by: &Device) -> Vec<Value> {
        let mut read = Vec::new();
        for list in ["monthly", "support", "received", "onboarding"] {
            let path = format!("/payments/{list}");
            read.push(worked(&self.till.site.setup.call(by, "GET", &path).await));
        }
        read
    }

    /// The root key of `by` says that the address `MIRA` opens the way back.
    fn consent(&self, by: &Device, number: u32) -> Value {
        let setup = &self.till.site.setup;
        let salt = [7; 32];
        let address = RecoveryAddress::WayBack(recovery_address_hash(&salt, MIRA).unwrap());
        let says = RecoveryConsent::new(setup.audience, by.account, number, address, setup.now());
        let says = says.unwrap().sign(&by.root).unwrap();
        json!({"consent": b64(says.as_bytes()), "salt": b64(&salt)})
    }

    /// `MIRA` is the address of `by`.
    async fn takes_the_address(&mut self, by: &Device) {
        let wanted = json!({"address": MIRA, "language": "en"});
        self.send(by, "POST", "/identity/email/codes", &wanted)
            .await;
        let mut address = self.consent(by, 1);
        address["code"] = self.code().await.into();
        self.send(by, "PUT", "/identity/email", &address).await;
    }

    /// The device `new`, which holds another root key than `old`, takes the
    /// last step. Returns the recovery it signed.
    async fn finish(&mut self, old: &Device, new: &Device) -> String {
        let path = format!("/identity/accounts/{}/recovery", id(new));
        let codes = format!("{path}/codes");
        let setup = &self.till.site.setup;
        let run = worked(&setup.call(new, "GET", &path).await);
        let to_sign = &run["to_sign"];
        worked(&setup.call(new, "POST", &codes).await);
        let code = self.code().await;
        let setup = &self.till.site.setup;
        let ended = to_sign["devices"].as_array().unwrap().iter().map(|key| {
            let key = ws_core::parse_hex(key.as_str().unwrap().as_bytes()).unwrap();
            (KeyId::from_bytes(key), DeviceState::Ended)
        });
        let fields = RootKeyChangeFields {
            account: new.account,
            audience: setup.audience,
            previous_change: None,
            signed_at: setup.now(),
            devices: ended.collect(),
            extensions: Vec::new(),
        };
        let before = URL_SAFE_NO_PAD.decode(text(&to_sign["consent"])).unwrap();
        let before = SignedRecoveryConsent::from_bytes(&before).unwrap();
        let recovery =
            RootKeyRecovery::sign(fields, old.root.verifying_key(), before, &new.root).unwrap();
        let certificate =
            DeviceCertificate::new(new.account, new.key.verifying_key(), setup.now()).unwrap();
        let says = self.consent(new, 1);
        let body = json!({
            "code": code,
            "recovery": b64(recovery.as_bytes()),
            "certificate": b64(certificate.sign(&new.root).unwrap().as_bytes()),
            "email_consent": says["consent"],
            "email_salt": says["salt"],
        });
        self.send(new, "POST", &format!("{path}/finish"), &body)
            .await;
        text(&body["recovery"]).to_owned()
    }
}

#[sqlx::test(migrations = false)]
async fn whoever_comes_back_by_mail_has_their_name_and_money_and_no_old_backup(pool: PgPool) {
    let mut hub = Hub::open(pool.clone()).await;
    let old = hub.till.site.setup.device().await;
    let profile = json!({"handle": "mira.moss", "display_name": "Mira"});
    hub.send(&old, "PUT", "/profiles/me", &profile).await;
    // Whoever is signed out cannot look the name up.
    let closed = json!({"readers": "signed_in"});
    hub.send(&old, "PUT", "/identity/readers", &closed).await;
    hub.takes_the_address(&old).await;

    // They give each month, and are owed what somebody gave them.
    hub.pays(&old, "0a", true).await;
    hub.till.renew(0).await;
    let set_up = hub.till.set_up(&old, "/payments/onboarding", false).await;
    worked(&set_up);
    hub.till.enable().await;
    hub.till.to = ("recipient", id(&old));
    hub.pays(&hub.till.site.reporter, "0b", false).await;
    let money = hub.money(&old).await;
    assert_eq!(money[0]["supports"].as_array().unwrap().len(), 1);
    assert_eq!(money[2]["payments"][0]["state"], "arriving");

    let key = DecapsulationKey::from_random_seed(KemAlgorithm::MlKem1024, &[7; 64]);
    let (ciphertext, _) = key.encapsulation_key().encapsulate().unwrap();
    let index = [&b"wsbi\x01"[..], &[7; 32], ciphertext.as_bytes(), &[7; 50]];
    let backup = json!({"index": b64(&index.concat()), "parts": []});
    hub.send(&old, "PUT", "/media/backups", &backup).await;

    // Every device is gone. The mailbox is not.
    let wanted = json!({"address": MIRA, "language": "en"});
    hub.unsigned("/identity/email-requests", &wanted).await;
    let code = hub.code().await;
    let proof = json!({"address": MIRA, "code": code});
    let found = hub.unsigned("/identity/recovery-accounts", &proof).await;
    let account = json!({"account": id(&old), "handle": "mira.moss",
                         "way_back": true, "running": false});
    assert_eq!(found, json!({"accounts": [account]}));
    let new = Device {
        account: old.account,
        key: SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap(),
        root: Arc::new(SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap()),
    };
    let path = format!("/identity/accounts/{}/recovery", id(&new));
    let begins = json!({"address": MIRA, "code": code,
                        "device_key": b64(new.key.verifying_key().as_bytes())});
    hub.send(&new, "PUT", &path, &begins).await;

    let mail = hub.mail().await;
    let (_, token) = mail.split_once("https://app.example/stop#").unwrap();
    let link = json!({"token": token.split_whitespace().next()});
    let named = hub.unsigned("/identity/recovery-links", &link).await;
    assert_eq!(named["handle"], "mira.moss");
    // A name that a moderator removed is shown to nobody here either.
    let content = json!({"kind": "profile", "author": id(&old)});
    let site = &hub.till.site;
    let case = site.case_of(json!({"account": id(&old)}), content).await;
    let mut decision = removed();
    decision["fields"] = json!(["handle"]);
    site.decide(&case, decision).await;
    let named = hub.unsigned("/identity/recovery-links", &link).await;
    assert_eq!(named["handle"], Value::Null);

    let two_weeks_ago = "UPDATE identity.recoveries SET started_at = started_at - 1209600";
    sqlx::query(two_weeks_ago).execute(&pool).await.unwrap();
    let recovery = hub.finish(&old, &new).await;
    // Everybody can read how the account came to its new root key.
    let path = format!("/directory/accounts/{}/root-key", id(&new));
    let read = request("GET", &path, String::new(), None);
    let served = worked(&hub.till.site.setup.send(read).await);
    assert_eq!(served["changes"], json!([recovery]));
    let statement = URL_SAFE_NO_PAD.decode(text(&served["statement"]));
    let (statement, root) = (statement.unwrap(), new.root.verifying_key().as_bytes());
    assert!(statement.windows(root.len()).any(|part| part == root));

    assert_eq!(hub.money(&new).await, money);
    hub.till.work(EIGHT_DAYS).await;
    let money = hub.money(&new).await;
    assert_eq!(money[2]["payments"][0]["state"], "transferred");
    let monthly = format!("/payments/monthly/{}", text(&money[0]["supports"][0]["id"]));
    worked(&hub.till.site.setup.call(&new, "DELETE", &monthly).await);

    hub.send(&new, "PUT", "/media/backups", &backup).await;
    run_outbox(&pool).await;
    for (device, status) in [(&old, StatusCode::NOT_FOUND), (&new, StatusCode::OK)] {
        let path = format!("/media/backups/{}", hex(key_id(device).as_bytes()));
        let read = hub.till.site.setup.call(&new, "GET", &path).await;
        assert_eq!(read.status, status);
    }
}

/// Whoever has the login at the payment provider can have changed the bank.
#[sqlx::test(migrations = false)]
async fn every_owner_hears_of_another_bank_on_each_device_and_by_mail(pool: PgPool) {
    let mut hub = Hub::open(pool.clone()).await;
    let mira = hub.till.site.setup.device().await;
    let noor = hub.till.site.setup.device().await;
    for by in [&mira, &noor] {
        hub.takes_the_address(by).await;
    }
    let (site, org) = (&hub.till.site, &hub.till.org);
    for by in [&mira, &noor] {
        join(&site.setup, &site.owner, by, &path(org), "owner").await;
    }
    run_outbox(&pool).await;
    for (n, device) in [&mira, &site.owner, &site.reporter].into_iter().enumerate() {
        let target = json!({"kind": "web", "endpoint": format!("https://push.example/{n}")});
        hub.send(device, "PUT", "/notifications/push", &target)
            .await;
    }
    hub.till.work(0).await;
    run_outbox(&pool).await;
    ws_notifications::wake_due(&hub.worker, &[PushKind::Web])
        .await
        .unwrap();
    assert_eq!(hub.pushes.0.load(Ordering::Relaxed), 2);
    let list = "/notifications/mine";
    let of_org_bank = json!({"kind": "organisation_payout_bank_changed", "organisation": id(org)});
    for owner in [&mira, &site.owner] {
        let told = told(site, owner, list).await;
        assert!(told.contains(&of_org_bank.to_string()), "{told:?}");
    }
    let payouts = site.own(&mira, &of_org("/payments/payouts", org)).await;
    let bank = &payouts["bank"];
    let days = bank["opens_at"].as_i64().unwrap() - bank["since"].as_i64().unwrap();
    assert_eq!(days, 14 * 24 * 60 * 60);
    for _ in [&mira, &noor] {
        let mail = hub.mail().await;
        assert!(mail.contains("an organisation that you own"), "{mail}");
    }

    // Their own money is their own business.
    let set_up = hub.till.set_up(&mira, "/payments/onboarding", false).await;
    worked(&set_up);
    hub.till.enable().await;
    hub.till.work(0).await;
    run_outbox(&pool).await;
    let own = json!({"kind": "payout_bank_changed"}).to_string();
    let site = &hub.till.site;
    assert!(told(site, &mira, list).await.contains(&own));
    assert!(!told(site, &site.owner, list).await.contains(&own));
    let mail = hub.mail().await;
    assert!(
        mail.contains("The money for a Whitespace account"),
        "{mail}"
    );
}
