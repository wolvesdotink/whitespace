//! `/payments/onboarding` against the provider double.

#![allow(dead_code, reason = "these tests use part of the shared helpers")]

mod common;
#[path = "../../../ws-core/tests/support/site.rs"]
mod site;

use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use serde_json::{Value, json};
use site::{Reply, Site};
use sqlx::PgPool;
use ws_core::payment_double::{Fault, InMemoryProvider};
use ws_core::{
    AccountStatus, BasisPoints, ConnectedAccountId, FixedRate, PaymentProvider, WebhookEvent,
};
use ws_payments::{PaymentService, Payments};
use ws_protocol::AccountId;

/// The double's clock: after every time the database's clock can say, as an
/// account is created after its statement.
const NOW: i64 = 100_000_000_000;

struct Hub {
    site: Site,
    provider: Arc<InMemoryProvider>,
}

fn statement(country: &str) -> Value {
    json!({"adult": true, "legal_notice_read": true, "words": 1, "country": country})
}

impl Hub {
    async fn start(pool: PgPool) -> Self {
        let provider = Arc::new(InMemoryProvider::new(b"secret"));
        provider.set_time(NOW);
        let service = PaymentService {
            provider: provider.clone(),
            rates: Arc::new(FixedRate::new(BasisPoints::ZERO)),
            projects: Arc::new(common::Team::default()),
            onboarding_page: "https://app.example/money".to_owned(),
            support_page: String::new(),
            giver_cap: 0,
            recipient_cap: 0,
            platform_reserve: 0,
            payout_from: 2500,
        };
        let with = |state: ws_core::AppState| state.with_extension(service);
        let site = Site::with_state(pool, Payments::new(), with).await;
        Self { site, provider }
    }

    async fn set_up(&self, who: AccountId, country: &str) -> Reply {
        let body = statement(country);
        self.site.tell("POST", who, "/onboarding", body).await
    }

    async fn link(&self, who: AccountId) -> Reply {
        self.site.ask("POST", who, "/onboarding/link").await
    }

    /// What the person reads about themselves.
    async fn state(&self, who: AccountId) -> Value {
        let reply = self.site.ask("GET", who, "/onboarding").await;
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        let view = reply.assert_status(axum::http::StatusCode::OK);
        assert_eq!(view.as_object().unwrap().len(), 2, "{view}");
        assert!(view["countries"].as_array().unwrap().contains(&json!("DE")));
        view["state"].clone()
    }

    /// The provider's accounts.
    async fn accounts(&self) -> Vec<ConnectedAccountId> {
        let listed = self.provider.list_connected_accounts(0).await.unwrap();
        listed.into_iter().map(|account| account.id).collect()
    }

    /// The provider tells the hub that an account changed.
    async fn tell(&self, id: &ConnectedAccountId) -> u16 {
        let event = WebhookEvent::AccountChanged(id.clone());
        let (payload, signature) = self.provider.webhook_payload(&event);
        let request = Request::post("/payments/webhook")
            .header("stripe-signature", signature)
            .body(Body::from(payload));
        self.site.send(request.unwrap()).await.status.as_u16()
    }

    async fn becomes(&self, id: &ConnectedAccountId, status: AccountStatus) {
        self.provider.set_account_status(id, status).unwrap();
        assert_eq!(self.tell(id).await, 204);
    }

    /// The module's rows, without the numbers of the reads.
    async fn rows(&self) -> Vec<Value> {
        let rows = "SELECT to_jsonb(p) FROM payments.payees p ORDER BY payee";
        let rows = sqlx::query_scalar(rows).fetch_all(&self.site.pool);
        rows.await.unwrap()
    }

    /// Lets `minutes` pass since the hub last asked for an account.
    async fn pass(&self, minutes: i64) {
        let pass = "UPDATE payments.payees SET asked_at = asked_at - $1 * 60 WHERE asked_at > 0";
        let pass = sqlx::query(pass).bind(minutes);
        pass.execute(&self.site.pool).await.unwrap();
    }
}

#[track_caller]
fn is(reply: &Reply, status: u16, code: &str) {
    assert_eq!(reply.status.as_u16(), status, "{:#}", reply.body);
    assert_eq!(reply.body["code"], code, "{:#}", reply.body);
}

/// The link leads into this account.
#[track_caller]
fn leads_to(reply: &Reply, id: &ConnectedAccountId) {
    assert_eq!(reply.status.as_u16(), 200, "{:#}", reply.body);
    let url = reply.body["url"].as_str().unwrap();
    assert_eq!(url, format!("https://connect.example.com/{id}"));
}

#[sqlx::test(migrations = false)]
async fn each_person_gets_one_account_and_only_links_into_it(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let (ada, ben) = (hub.site.person(1).await, hub.site.person(2).await);
    is(&hub.link(ada).await, 409, "not_started");
    assert_eq!(hub.state(ada).await, Value::Null);

    let first = hub.set_up(ada, "DE").await;
    let row = hub.rows().await;
    let other = hub.set_up(ben, "AT").await;
    let accounts = hub.accounts().await;
    let [of_ada, of_ben] = &accounts[..] else {
        panic!("{accounts:?}");
    };
    leads_to(&first, of_ada);
    leads_to(&other, of_ben);

    // As if the statement were older than this minute.
    let age = "UPDATE payments.payees SET stated_at = stated_at - 60";
    hub.site.run(&[age]).await;
    leads_to(&hub.set_up(ada, "DE").await, of_ada);
    leads_to(&hub.link(ada).await, of_ada);
    leads_to(&hub.link(ben).await, of_ben);
    is(&hub.set_up(ada, "FR").await, 409, "country_fixed");
    assert_eq!(hub.accounts().await, accounts);
    let mut stated = row[0].clone();
    stated["stated_at"] = json!(row[0]["stated_at"].as_i64().unwrap() - 60);
    assert!(hub.rows().await.contains(&stated), "the first one stays");
}

#[sqlx::test(migrations = false)]
async fn a_lost_answer_leads_to_the_same_account(pool: PgPool) {
    let hub = Hub::start(pool).await;
    // How the call fails, how many minutes pass, and whether a link follows.
    let cases = [
        (Fault::AnswerLost, 0, true),
        (Fault::ErrorAfterEffect, 0, true),
        // After the provider forgot the key.
        (Fault::AnswerLost, 25 * 60, true),
        (Fault::NotBegun, 0, true),
        // Another request began the attempt after this one looked.
        (Fault::NotBegun, -1, false),
        (Fault::Refused, 0, false),
        (Fault::Refused, 90, true),
        (Fault::ErrorWithoutEffect, 0, false),
        (Fault::ErrorWithoutEffect, 60, false),
        (Fault::ErrorWithoutEffect, 90, true),
    ];
    for (seed, (fault, minutes, answers)) in (1..).zip(cases) {
        let what = format!("{fault:?} and {minutes} minutes");
        let person = hub.site.person(seed).await;
        let before = hub.accounts().await.len();
        hub.provider.set_time(NOW);
        hub.provider.fail_next(fault);
        is(&hub.set_up(person, "DE").await, 503, "provider_unavailable");
        assert_eq!(hub.state(person).await, "pending", "{what}");
        hub.pass(minutes).await;
        hub.provider.set_time(NOW + minutes * 60);
        // The hub does not know the account yet, so nobody tells it of this.
        let made = hub.accounts().await.get(before).cloned();
        if let Some(made) = &made {
            let set = hub
                .provider
                .set_account_status(made, AccountStatus::InReview);
            set.unwrap();
        }
        let reply = hub.link(person).await;
        let state = if made.is_some() {
            "in_review"
        } else {
            "pending"
        };
        assert_eq!(hub.state(person).await, state, "{what}");
        let accounts = hub.accounts().await;
        if answers {
            assert_eq!(accounts.len(), before + 1, "{what}");
            leads_to(&reply, accounts.last().unwrap());
        } else {
            is(&reply, 503, "provider_unavailable");
            assert_eq!(accounts.len(), before, "{what}");
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_statement_the_person_did_not_make_is_not_stored(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let person = hub.site.person(1).await;
    let cases = [
        ("adult", json!(false), 400, "malformed"),
        ("legal_notice_read", json!(false), 400, "malformed"),
        ("words", json!(2), 409, "words_outdated"),
        ("country", json!("AU"), 422, "country_not_supported"),
        ("adult", Value::Null, 400, "malformed"),
    ];
    for (member, value, status, code) in cases {
        let mut body = statement("DE");
        body[member] = value;
        let reply = hub.site.tell("POST", person, "/onboarding", body).await;
        is(&reply, status, code);
    }
    assert_eq!(hub.rows().await, [Value::Null; 0]);
    assert_eq!(hub.accounts().await, []);
}

#[sqlx::test(migrations = false)]
async fn the_state_follows_what_the_provider_says_now(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let person = hub.site.person(1).await;
    hub.set_up(person, "DE").await;
    let id = &hub.accounts().await[0];
    for (status, state) in [
        (AccountStatus::InReview, "in_review"),
        (AccountStatus::Enabled, "enabled"),
        (AccountStatus::Pending, "pending"),
        (AccountStatus::Enabled, "enabled"),
        (AccountStatus::Disabled, "disabled"),
    ] {
        hub.becomes(id, status).await;
        assert_eq!(hub.state(person).await, state);
    }

    let rows = hub.rows().await;
    let stranger = hub.provider.create_connected_account("DE", "", "x").await;
    hub.becomes(&stranger.unwrap(), AccountStatus::Enabled)
        .await;
    assert_eq!(hub.rows().await, rows, "an account the hub does not know");

    // An older read whose answer comes last: its number is the one before.
    hub.becomes(id, AccountStatus::Enabled).await;
    hub.site
        .run(&["UPDATE payments.payees SET reads = reads - 1, state = 'disabled'"])
        .await;
    assert_eq!(hub.tell(id).await, 204);
    assert_eq!(hub.state(person).await, "disabled");

    hub.site
        .run(&["UPDATE payments.payees SET connected_account = 'gone', state = 'enabled'"])
        .await;
    assert_eq!(hub.tell(&ConnectedAccountId::new("gone".into())).await, 204);
    assert_eq!(hub.state(person).await, "disabled", "the provider lost it");
}

#[sqlx::test(migrations = false)]
async fn a_deletion_takes_the_name_and_leaves_the_account_at_the_provider(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let person = hub.site.person(1).await;
    assert_eq!(hub.site.export(person).await, [Value::Null; 0]);
    hub.set_up(person, "DE").await;
    let id = &hub.accounts().await[0];
    let before = hub.rows().await.remove(0);
    let export = hub.site.export(person).await;
    assert_eq!(export.len(), 1);
    assert_eq!(export[0]["kind"], "recipient");
    let data = json!({
        "stated_at": before["stated_at"], "words": 1, "country": "DE",
        "connected_account": id.as_str(), "state": "pending",
    });
    assert_eq!(export[0]["data"], data);

    hub.site.erase(1).await;
    is(&hub.set_up(person, "DE").await, 410, "account_deleted");
    is(&hub.link(person).await, 410, "account_deleted");
    hub.becomes(id, AccountStatus::Enabled).await;
    let after = hub.rows().await.remove(0);
    assert_eq!(after["account"], Value::Null);
    assert_eq!(after["connected_account"], id.as_str());
    assert_eq!(after["state"], "enabled");
}
