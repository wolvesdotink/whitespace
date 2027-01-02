//! A hub on which people report the page of an account or an organisation and
//! a moderator decides, with the real modules.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_api::config::{Limits, RateLimits};
use ws_api::hosted::Hosted;
use ws_core::{AppState, Dispatcher, DispatcherConfig};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::AccountId;

use super::Reply;
use super::devices::{Device, Setup, hex, now};
use super::staff::{enrolled_owner, staff_call};
use super::storage::{TempDir, start_hosted};

/// A hub with a moderator, the owner of what is reported and a reporter.
pub struct Site {
    pub setup: Setup,
    pub moderator: SigningKey,
    pub moderator_id: String,
    pub owner: Device,
    pub reporter: Device,
}

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        let limits = Limits {
            rate: RateLimits::off(),
            ..Limits::default()
        };
        let setup = Setup::start_with(pool, limits).await;
        let moderator =
            SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
        Self {
            moderator_id: enrolled_owner(&setup, &moderator).await,
            owner: setup.device().await,
            reporter: setup.device().await,
            setup,
            moderator,
        }
    }

    /// As [`start`](Self::start), with hosted storage, which runs until the
    /// other two are dropped.
    pub async fn start_hosted(pool: &PgPool) -> (Self, Hosted, TempDir) {
        let moderator =
            SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
        let (setup, hosted, dir) = start_hosted(pool, Some(moderator.verifying_key())).await;
        let site = Self {
            moderator_id: enrolled_owner(&setup, &moderator).await,
            owner: setup.device().await,
            reporter: setup.device().await,
            setup,
            moderator,
        };
        (site, hosted, dir)
    }

    pub async fn send(&self, device: &Device, method: &str, path: &str, body: &Value) -> Reply {
        let request = self.setup.signed(device, method, path, &body.to_string());
        self.setup.send(request).await
    }

    /// Reports what `named` names as `by`.
    pub async fn report_of(&self, by: &Device, named: Value) -> Reply {
        let mut body = json!({"category": "harassment", "ground": "guideline",
                              "explanation": "It mocks my brother."});
        for (key, value) in named.as_object().into_iter().flatten() {
            body[key] = value.clone();
        }
        self.send(by, "POST", "/moderation/reports", &body).await
    }

    /// Reports what `named` names as the reporter. Returns the id of the
    /// newest open case, which names its content as `content`.
    pub async fn case_of(&self, named: Value, content: Value) -> String {
        let reply = self.report_of(&self.reporter, named).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        let cases = self.staff("GET", "/moderation/cases", None).await["cases"].clone();
        let last = cases.as_array().and_then(|cases| cases.last());
        let case = last.unwrap_or_else(|| panic!("no open case"));
        assert_eq!(case["content"], content);
        text(&case["case_id"])
    }

    pub async fn try_staff(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let by = (&self.moderator, self.moderator_id.as_str());
        staff_call(&self.setup, by, method, path, body).await
    }

    pub async fn staff(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, answer) = self.try_staff(method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {answer}");
        answer
    }

    /// Enters an order against terrorist content that names `named` alone.
    pub async fn enter(&self, reference: &str, named: Value) -> Value {
        let order = json!({"kind": "terrorist", "authority": "Office of the Interior",
            "country": "DE", "cross_border": false, "reference": reference,
            "legal_basis": "Article 3", "received_at": now().as_secs(),
            "territory": "The Union", "redress": "The administrative court"});
        let body = json!({"order": order, "content": [named]});
        self.staff("POST", "/moderation/orders", Some(body)).await
    }

    pub async fn decide(&self, case_id: &str, decision: Value) -> Value {
        let path = format!("/moderation/cases/{case_id}/decision");
        self.staff("POST", &path, Some(decision)).await
    }

    /// Whether the case keeps what it removed as terrorist content.
    pub async fn keeps(&self, case_id: &str) -> bool {
        let case_id = ws_core::parse_hex(case_id.as_bytes()).unwrap_or_default();
        let kept = ws_moderation::preserved::read(self.setup.state.pool(), case_id).await;
        kept.unwrap_or_else(|err| panic!("{err}")).is_some()
    }

    /// Contests the decision `of` names as `device`. Returns the path that
    /// decides the complaint.
    pub async fn contest(&self, device: &Device, mut of: Value) -> String {
        of["explanation"] = json!("It is about my brother.");
        let lodged = self
            .send(device, "POST", "/moderation/complaints", &of)
            .await;
        assert_eq!(lodged.status, StatusCode::CREATED, "{:?}", lodged.body);
        let complaint = text(&lodged.json()["complaint_id"]);
        format!("/moderation/complaints/{complaint}/decision")
    }

    /// Contests the decision `of` names as `device`, and lets the moderator
    /// reverse it with `removal`.
    pub async fn reverse(&self, device: &Device, of: Value, removal: Option<Value>) -> Value {
        let path = self.contest(device, of).await;
        self.staff("POST", &path, Some(reversed(removal))).await
    }

    pub async fn own(&self, device: &Device, path: &str) -> Value {
        self.setup.call(device, "GET", path).await.json()
    }

    pub async fn export(&self, device: &Device) -> String {
        let (_, bundle) = self.setup.export(device).await;
        String::from_utf8_lossy(&bundle.unwrap_or_default()).into_owned()
    }

    /// The statements of reasons in `device`'s export, or in that of the
    /// organisation with the account `organisation`.
    pub async fn exported_statements(
        &self,
        device: &Device,
        organisation: Option<AccountId>,
    ) -> Vec<Value> {
        let (reply, bundle) = self.setup.export_for(device, organisation).await;
        let bundle = bundle.unwrap_or_else(|| panic!("{:?}", reply.body));
        let lines = bundle.split(|&byte| byte == b'\n');
        lines
            .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
            .filter(|line| line["kind"] == "statement")
            .map(|line| line["data"].clone())
            .collect()
    }

    pub async fn run_outbox(&self) {
        let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
        let state = ws_app::handler_state(self.setup.state.pool().clone());
        Dispatcher::new(state, &registry, DispatcherConfig::default())
            .unwrap_or_else(|err| panic!("{err}"))
            .run_until_idle()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    pub async fn delete_account(&self, device: &Device) {
        let reply = self.setup.send(self.setup.deletion(device)).await;
        assert!(reply.status.is_success(), "{:?}", reply.body);
    }
}

/// The moderation module's hourly round, with what the worker has and not with
/// all that the hub has.
pub async fn hourly_round(hub: &AppState) -> Result<u64, String> {
    let worker = ws_app::worker_state(hub.pool().clone(), None);
    ws_moderation::clear_contacts_now(&worker).await
}

pub fn id(device: &Device) -> String {
    hex(device.account.as_bytes())
}

pub fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

pub fn removal() -> Value {
    json!({"ground": "guideline", "rule": "harassment", "explanation": "It mocks a person."})
}

/// A removal as terrorist content.
pub fn terrorist() -> Value {
    json!({"outcome": "removed", "ground": "illegal", "law": "Section 129a of the Criminal Code",
           "explanation": "It calls for an attack.", "terrorist": true})
}

/// The answer to a complaint that reverses the decision, with `removal`.
pub fn reversed(removal: Option<Value>) -> Value {
    let mut answer = json!({"outcome": "reversed", "reasons": "The complaint is right."});
    if let Some(removal) = removal {
        answer["removal"] = removal;
    }
    answer
}

pub fn removed() -> Value {
    let mut decision = removal();
    decision["outcome"] = json!("removed");
    decision
}
