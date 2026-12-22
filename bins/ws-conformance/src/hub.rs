//! A hub for a node under test.
//!
//! A `ws-node` takes grant keys only from the hub its operator connected
//! it to. So the suite plays that hub: it serves its own root key and a
//! certificate for its grant key, and the node learns the key the way it
//! learns a real one.

use std::future::ready;

use axum::Router;
use axum::routing::get;
use base64::engine::{Engine, general_purpose::URL_SAFE_NO_PAD};
use tokio::net::TcpListener;
use ws_crypto::SigningKey;
use ws_protocol::directory::{HubKeyCertificate, HubKeyRole, HubKeyState};
use ws_protocol::{KeyId, UnixTime};

/// How long the certificate holds. A run takes minutes, and a node that is
/// left with this hub stops trusting the suite's key by itself.
const VALID_SECS: u64 = 86_400;

/// The answers of the suite's hub. It has no delist list.
pub struct Hub {
    root_key_id: KeyId,
    router: Router,
}

impl Hub {
    /// A hub whose `root_key`, ML-DSA-87, certifies `grant_key`, ML-DSA-65,
    /// from `now` on for a day.
    ///
    /// # Errors
    ///
    /// The error of the protocol crate for a key of another kind.
    pub fn new(
        root_key: &SigningKey,
        grant_key: &SigningKey,
        now: UnixTime,
    ) -> Result<Self, ws_protocol::Error> {
        let certificate = HubKeyCertificate::new(
            HubKeyRole::Grant,
            grant_key.verifying_key(),
            now,
            now.saturating_add(VALID_SECS),
            HubKeyState::Active,
        )?
        .sign(root_key)?;
        let root = root_key.verifying_key();
        let root_answer =
            serde_json::json!({ "root_key": URL_SAFE_NO_PAD.encode(root.as_bytes()) }).to_string();
        let certificate = URL_SAFE_NO_PAD.encode(certificate.as_bytes());
        let answer = serde_json::json!({ "certificates": [certificate] }).to_string();
        let router = Router::new()
            .route(
                "/directory/hub-root-key",
                get(move || ready(root_answer.clone())),
            )
            .route("/directory/hub-keys", get(move || ready(answer.clone())));
        Ok(Self {
            root_key_id: KeyId::of(root),
            router,
        })
    }

    /// The root key id to give to `ws-node --connect`, in hex.
    pub fn root_key_id(&self) -> String {
        let bytes = self.root_key_id.as_bytes();
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// Serves the hub on `listener` until the future is dropped.
    ///
    /// # Errors
    ///
    /// The I/O error that ended it.
    pub async fn serve(self, listener: TcpListener) -> std::io::Result<()> {
        axum::serve(listener, self.router).await
    }
}
