//! Accounts with real device keys in the complete application: the
//! production registry, the identity module's verifier, the middleware
//! and the limits. The module tests that need real signatures share these.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::json;
use sqlx::PgPool;
use ws_api::config::Limits;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_posts::HubMediaKey;
use ws_protocol::identity::{
    Audience, DeviceCertificate, DeviceRevocation, HttpRequest, RequestSignature,
};
use ws_protocol::{AccountId, KeyId, UnixTime};

use super::{Reply, send};

pub fn now() -> UnixTime {
    UnixTime::from_secs(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// An account created through the identity routes, with its device key.
pub struct Device {
    pub account: AccountId,
    pub key: SigningKey,
    /// The root key of the account, which certifies and revokes devices.
    pub root: Arc<SigningKey>,
}

pub struct Setup {
    pub app: axum::Router,
    pub audience: Audience,
    /// The hub media key of this app, generated for the test.
    pub media_key: HubMediaKey,
    /// The state the app serves from, for tests that read the hub's own
    /// records through its interfaces.
    pub state: ws_core::AppState,
    /// The hub root key, whose key id is the audience.
    pub hub_root: Arc<SigningKey>,
}

impl Setup {
    pub async fn start(pool: PgPool) -> Self {
        Self::start_with(pool, Limits::default()).await
    }

    pub async fn start_with(pool: PgPool, limits: Limits) -> Self {
        let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
        registry
            .migrate(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let hub =
            SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap_or_else(|e| panic!("{e}"));
        let audience = Audience::of(hub.verifying_key());
        let media_key = HubMediaKey::generate().unwrap_or_else(|err| panic!("{err}"));
        let signer = export_signer(&hub, now());
        let state = ws_api::state(&registry, pool, audience, media_key.clone(), Some(signer));
        let app =
            ws_api::app(&registry, state.clone(), limits).unwrap_or_else(|err| panic!("{err}"));
        Self {
            app,
            audience,
            media_key,
            state,
            hub_root: Arc::new(hub),
        }
    }

    /// Creates an account with one device through the identity routes.
    pub async fn device(&self) -> Device {
        let root =
            SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap_or_else(|e| panic!("{e}"));
        let key =
            SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
        let reply = self
            .send(request(
                "POST",
                "/identity/reservations",
                json!({"root_key": URL_SAFE_NO_PAD.encode(root.verifying_key().as_bytes())})
                    .to_string(),
                None,
            ))
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        let text = reply.json()["account"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let bytes: Vec<u8> = (0..16)
            .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap_or_default())
            .collect();
        let account = AccountId::from_bytes(bytes.try_into().unwrap_or_else(|_| panic!("{text}")));
        let certificate = DeviceCertificate::new(account, key.verifying_key(), now())
            .and_then(|c| c.sign(&root))
            .unwrap_or_else(|err| panic!("{err}"));
        let body = json!({
            "account": text,
            "certificate": URL_SAFE_NO_PAD.encode(certificate.as_bytes()),
        })
        .to_string();
        let device = Device {
            account,
            key,
            root: Arc::new(root),
        };
        let signature = self.sign(&device, account, "POST", "/identity/accounts", &body);
        let reply = self
            .send(request(
                "POST",
                "/identity/accounts",
                body,
                Some(&signature),
            ))
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        device
    }

    /// Certifies a second device of `device`'s account through the
    /// identity routes. The new device signs the request, as the identity
    /// protocol asks.
    pub async fn second_device(&self, device: &Device) -> Device {
        let key =
            SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
        let certificate = DeviceCertificate::new(device.account, key.verifying_key(), now())
            .and_then(|c| c.sign(&device.root))
            .unwrap_or_else(|err| panic!("{err}"));
        let path = format!(
            "/identity/accounts/{}/certificates",
            hex(device.account.as_bytes())
        );
        let body =
            json!({"certificate": URL_SAFE_NO_PAD.encode(certificate.as_bytes())}).to_string();
        let second = Device {
            account: device.account,
            key,
            root: Arc::clone(&device.root),
        };
        let reply = self.send(self.signed(&second, "POST", &path, &body)).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        second
    }

    /// Revokes `device`'s key through the identity routes, and returns R.
    pub async fn revoke(&self, device: &Device) -> u64 {
        let revocation =
            DeviceRevocation::new(device.account, KeyId::of(device.key.verifying_key()), now())
                .sign(&device.root)
                .unwrap_or_else(|err| panic!("{err}"));
        let path = format!(
            "/identity/accounts/{}/revocations",
            hex(device.account.as_bytes())
        );
        let body = json!({"revocation": URL_SAFE_NO_PAD.encode(revocation.as_bytes())}).to_string();
        let reply = self.send(request("POST", &path, body, None)).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        reply.json()["recorded_at"].as_u64().unwrap_or_default()
    }

    /// The signature header of `device`'s key, naming `account`, over
    /// `target`, a path with an optional query.
    pub fn sign(
        &self,
        device: &Device,
        account: AccountId,
        method: &str,
        target: &str,
        body: &str,
    ) -> String {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let request = HttpRequest::new(method, path, query, body.as_bytes());
        RequestSignature::sign(&device.key, account, &self.audience, &request, now())
            .unwrap_or_else(|err| panic!("{err}"))
            .to_header_value()
    }

    /// A request signed by `device` for its own account.
    pub fn signed(&self, device: &Device, method: &str, target: &str, body: &str) -> Request<Body> {
        let signature = self.sign(device, device.account, method, target, body);
        request(method, target, body.to_owned(), Some(&signature))
    }

    /// Sends a request without a body, signed by `device`.
    pub async fn call(&self, device: &Device, method: &str, target: &str) -> Reply {
        self.send(self.signed(device, method, target, "")).await
    }

    pub async fn send(&self, request: Request<Body>) -> Reply {
        send(&self.app, request).await
    }

    /// Asks for `device`'s export with a fresh recipient key. Returns the
    /// reply and, for a 200, the opened bundle, verified with a keyring
    /// that holds only the hub root key.
    pub async fn export(&self, device: &Device) -> (Reply, Option<Vec<u8>>) {
        use ws_crypto::{DecapsulationKey, KemAlgorithm};
        use ws_protocol::directory::HubKeyring;
        use ws_protocol::identity::{ExpectedExport, open_sealed_export, request_id};
        let key = DecapsulationKey::generate(KemAlgorithm::MlKem1024)
            .unwrap_or_else(|err| panic!("{err}"));
        let path = format!(
            "/identity/accounts/{}/export",
            hex(device.account.as_bytes())
        );
        let body =
            json!({"recipient_key": URL_SAFE_NO_PAD.encode(key.encapsulation_key().as_bytes())})
                .to_string();
        let signature = self.sign(device, device.account, "POST", &path, &body);
        let request_hash = request_id(
            &RequestSignature::from_header(&signature).unwrap_or_else(|err| panic!("{err}")),
        );
        let reply = self
            .send(request("POST", &path, body, Some(&signature)))
            .await;
        if reply.status != StatusCode::OK {
            return (reply, None);
        }
        let keyring =
            HubKeyring::new(self.hub_root.verifying_key()).unwrap_or_else(|err| panic!("{err}"));
        let opened = open_sealed_export(
            &reply.body,
            &key,
            keyring,
            ExpectedExport {
                account: device.account,
                request: request_hash,
                recipient: key.encapsulation_key(),
            },
            now(),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        ws_core::check_bundle(&opened).unwrap_or_else(|err| panic!("{err}"));
        (reply, Some(opened))
    }
}

pub fn request(method: &str, path: &str, body: String, signature: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(signature) = signature {
        builder = builder.header("whitespace-signature", signature);
    }
    builder
        .body(Body::from(body))
        .unwrap_or_else(|err| panic!("{err}"))
}

/// A hub directory key certified by `hub_root` for a day from `now`, as
/// the server's settings give it.
pub fn export_signer(
    hub_root: &SigningKey,
    now: UnixTime,
) -> ws_api::export_signer::HubExportSigner {
    use ws_protocol::directory::{HubKeyCertificate, HubKeyRole, HubKeyState};
    let seed = ws_crypto::random_bytes::<32>().unwrap_or_else(|err| panic!("{err}"));
    let key = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &seed);
    let certificate = HubKeyCertificate::new(
        HubKeyRole::Directory,
        key.verifying_key(),
        now,
        UnixTime::from_secs(now.as_secs() + 86_400),
        HubKeyState::Active,
    )
    .and_then(|c| c.sign(hub_root))
    .unwrap_or_else(|err| panic!("{err}"));
    ws_api::export_signer::HubExportSigner::new(
        &Audience::of(hub_root.verifying_key()),
        hub_root.verifying_key().as_bytes(),
        &seed,
        certificate.as_bytes().to_vec(),
        now,
    )
    .unwrap_or_else(|err| panic!("{err}"))
}
