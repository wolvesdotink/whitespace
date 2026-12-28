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
use ws_api::HubMediaKey;
use ws_api::config::HostedConfig;
use ws_api::config::Limits;
use ws_api::hosted::Hosted;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::identity::{
    AccountDeletion, Audience, DeviceCertificate, HttpRequest, RequestSignature, SignOut,
};
use ws_protocol::{AccountId, UnixTime};

use ws_api::HubKeySettings;
use ws_core::{HubDirectory, KeyRecords, ModuleRegistry};
use ws_directory::SignedDirectory;
use ws_identity::{Clock, ManualClock};

use super::{Reply, send};

pub fn now() -> UnixTime {
    UnixTime::from_secs(
        // check-allow(test-clock): requests go to a hub that checks their time against the system clock.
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
    /// The hub root key whose key id is the audience. A real hub keeps it
    /// offline. Tests read its public key, which a client and a viewer
    /// start from.
    pub hub_root: Arc<SigningKey>,
    /// The hub media key of this app, of the test seed, with its signing
    /// window.
    pub media_key: HubMediaKey,
    /// The state the app serves from, for tests that read the hub's own
    /// records through its interfaces.
    pub state: ws_core::AppState,
    /// The system time of the hub, if a test sets it.
    pub clock: Option<Arc<ManualClock>>,
    /// What a new account agrees to, on a hub that serves terms.
    pub terms: Option<serde_json::Value>,
}

/// The modules of `ws_app::registry` these tests use, in its order, with
/// the identity module on `clock`.
pub fn manual_registry(clock: &Arc<ManualClock>) -> ModuleRegistry {
    manual_registry_with(clock, ws_organisations::Organisations::new())
}

/// [`manual_registry`] with a module `organisations` that reads its websites
/// from elsewhere.
pub fn manual_registry_with(
    clock: &Arc<ManualClock>,
    organisations: ws_organisations::Organisations,
) -> ModuleRegistry {
    let mut registry = ModuleRegistry::new();
    registry
        .register(ws_identity::Identity::with_clock(clock.clone()))
        .and_then(|r| r.register(ws_app::social()))
        .and_then(|r| r.register(ws_posts::Posts::new()))
        .and_then(|r| r.register(ws_media::Media::new()))
        .and_then(|r| r.register(ws_directory::Directory::new()))
        .and_then(|r| r.register(ws_costs::Costs::new()))
        .and_then(|r| r.register(ws_comments::Comments::new()))
        .and_then(|r| r.register(ws_staff::Staff::new()))
        .and_then(|r| r.register(ws_stories::Stories::new()))
        .and_then(|r| r.register(ws_app::moderation()))
        .and_then(|r| r.register(organisations))
        .and_then(|r| r.register(ws_projects::Projects::new()))
        .and_then(|r| r.register(ws_collaborations::Collaborations::new()))
        .and_then(|r| r.register(ws_profiles::Profiles::new()))
        .unwrap_or_else(|err| panic!("{err}"));
    registry
}

impl Setup {
    pub async fn start(pool: PgPool) -> Self {
        Self::start_with(pool, Limits::default()).await
    }

    pub async fn start_with(pool: PgPool, limits: Limits) -> Self {
        Self::build(pool, limits, None, None).await.0
    }

    /// An app whose rate limiter runs on `clock`.
    pub async fn start_limited(
        pool: PgPool,
        limits: Limits,
        clock: Arc<dyn ws_api::rate_limit::Clock>,
    ) -> Self {
        Self::build(pool, limits, None, Some(clock)).await.0
    }

    /// An app with hosted storage on, started as `run` starts it: the hub
    /// keys with a certificate for the grant key of `config`, then the
    /// check of hosted storage's grant keys, then hosted storage with its
    /// state on `provider_pool`, its media module's view in the state and
    /// the provider's router mounted.
    pub async fn start_hosted(
        pool: PgPool,
        limits: Limits,
        config: &HostedConfig,
        provider_pool: PgPool,
    ) -> (Self, Hosted) {
        let (setup, hosted) = Self::build(pool, limits, Some((config, provider_pool)), None).await;
        (
            setup,
            hosted.unwrap_or_else(|| panic!("hosted storage did not start")),
        )
    }

    /// As [`start_hosted`](Self::start_hosted), with the provider on
    /// `clock` and the costs module on `costs_clock`: the hub keys start
    /// without hosted storage, then hosted storage starts on the keys they
    /// checked, with its system time from `clock`. The grant key check of
    /// the directory's start is left out.
    pub async fn start_hosted_with_clock(
        pool: PgPool,
        limits: Limits,
        config: &HostedConfig,
        provider_pool: PgPool,
        clock: ws_storage::ManualClock,
        costs_clock: Arc<ws_costs::ManualClock>,
    ) -> (Self, Hosted) {
        let (setup, hosted) = Self::build_with(
            pool,
            limits,
            Some((config, provider_pool)),
            None,
            Some((clock, costs_clock)),
            None,
        )
        .await;
        (
            setup,
            hosted.unwrap_or_else(|| panic!("hosted storage did not start")),
        )
    }

    async fn build(
        pool: PgPool,
        limits: Limits,
        hosted: Option<(&HostedConfig, PgPool)>,
        limit_clock: Option<Arc<dyn ws_api::rate_limit::Clock>>,
    ) -> (Self, Option<Hosted>) {
        Self::build_with(pool, limits, hosted, limit_clock, None, None).await
    }

    /// As [`start_hosted`](Self::start_hosted), with default limits and
    /// `WS_STAFF_FIRST_OWNER_KEY` set to `owner`.
    pub async fn start_hosted_with_owner(
        pool: PgPool,
        config: &HostedConfig,
        provider_pool: PgPool,
        owner: &ws_crypto::VerifyingKey,
    ) -> (Self, Hosted) {
        let hosted = Some((config, provider_pool));
        let (setup, hosted) =
            Self::build_with(pool, Limits::default(), hosted, None, None, Some(owner)).await;
        (
            setup,
            hosted.unwrap_or_else(|| panic!("hosted storage did not start")),
        )
    }

    /// An app started with `WS_STAFF_FIRST_OWNER_KEY` set to `owner`.
    pub async fn start_with_owner(pool: PgPool, owner: &ws_crypto::VerifyingKey) -> Self {
        Self::build_with(pool, Limits::default(), None, None, None, Some(owner))
            .await
            .0
    }

    async fn build_with(
        pool: PgPool,
        limits: Limits,
        hosted: Option<(&HostedConfig, PgPool)>,
        limit_clock: Option<Arc<dyn ws_api::rate_limit::Clock>>,
        clocks: Option<(ws_storage::ManualClock, Arc<ws_costs::ManualClock>)>,
        first_owner: Option<&ws_crypto::VerifyingKey>,
    ) -> (Self, Option<Hosted>) {
        let (provider_clock, costs) = match clocks {
            Some((provider, costs)) => (Some(provider), ws_costs::Costs::with_clock(costs)),
            None => (None, ws_costs::Costs::new()),
        };
        let registry = ws_app::registry_with(costs, ws_organisations::Organisations::new())
            .unwrap_or_else(|err| panic!("{err}"));
        super::template::migrate(&registry, &pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        // The hub starts as `ws-api` does: its keys are checked against the
        // hub clock before it serves, then hosted storage starts with the
        // grant key the directory certified.
        let audience = Audience::of(super::hub::root().verifying_key());
        let at = now().as_secs();
        let settings = match &hosted {
            Some((config, _)) => {
                super::hub::settings_with_grant(at, config.grant_key.verifying_key())
            }
            None => super::hub::settings(super::hub::certificates(at)),
        };
        let clock = ws_identity::IdentityDirectory::new();
        let (hosted, manual) = match provider_clock {
            Some(provider_clock) => (None, hosted.map(|h| (h, provider_clock))),
            None => (hosted, None),
        };
        let ws_api::Started {
            media_key,
            directory,
            hosted,
        } = ws_api::start_hub(&pool, &clock, settings, first_owner, hosted)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let hosted = match manual {
            None => hosted,
            Some(((config, provider_pool), provider_clock)) => Some(
                // A short pause between the tries of the first metering
                // step, so a start whose step fails every try is quick.
                ws_api::hosted::claim(config, provider_pool)
                    .await
                    .unwrap_or_else(|err| panic!("{err}"))
                    .first_step_pause(std::time::Duration::from_millis(10))
                    .start_with_clock(config, directory.keys(), provider_clock)
                    .await
                    .unwrap_or_else(|err| panic!("{err}")),
            ),
        };
        if hosted.is_some() {
            metering_started(&pool).await;
        }
        let mut state = ws_api::state(
            &registry,
            pool,
            audience,
            media_key.clone(),
            super::hub::franking_keys(),
            directory,
        );
        if let Some(hosted) = &hosted {
            state = ws_api::with_hosted_media(state, hosted.media.clone());
        }
        let mut app = match limit_clock {
            Some(clock) => ws_api::app_with_clock(&registry, state.clone(), limits, clock),
            None => ws_api::app(&registry, state.clone(), limits),
        }
        .unwrap_or_else(|err| panic!("{err}"));
        if let Some(hosted) = &hosted {
            app = ws_api::mount_storage(app, hosted.router.clone());
        }
        let setup = Self {
            app,
            audience,
            hub_root: Arc::new(super::hub::root()),
            media_key,
            state,
            clock: None,
            terms: None,
        };
        (setup, hosted)
    }

    /// A hub whose system time is `clock`, as `ws-api` starts it, with
    /// `settings`. The start reads the hub clock through `clock` too.
    pub async fn start_manual(
        pool: PgPool,
        clock: Arc<ManualClock>,
        settings: HubKeySettings,
    ) -> Result<Self, ws_api::RunError> {
        let records = ws_identity::IdentityDirectory::with_clock(clock.clone());
        Self::start_manual_with(pool, clock, settings, |d| d, records).await
    }

    /// As [`start_manual`](Self::start_manual), and `wrap` turns the
    /// directory into the hub directory the posts module uses, and the
    /// directory module reads the identity module's records through
    /// `records`.
    pub async fn start_manual_with<D: HubDirectory, R: KeyRecords>(
        pool: PgPool,
        clock: Arc<ManualClock>,
        settings: HubKeySettings,
        wrap: impl FnOnce(SignedDirectory) -> D,
        records: R,
    ) -> Result<Self, ws_api::RunError> {
        let registry = manual_registry(&clock);
        super::template::migrate(&registry, &pool).await?;
        let audience = Audience::of(super::hub::root().verifying_key());
        let start_clock = ws_identity::IdentityDirectory::with_clock(clock.clone());
        let (media_key, directory) = ws_api::load_hub_keys(&pool, &start_clock, settings).await?;
        let export_signer = directory.export_signer();
        let state = ws_core::AppState::new(pool)
            .with_request_verifier(ws_identity::IdentityVerifier::with_clock(
                audience,
                clock.clone(),
            ))
            .with_key_directory(ws_identity::IdentityDirectory::with_clock(clock.clone()))
            .with_key_records(records)
            .with_account_standing(ws_identity::IdentityDirectory::with_clock(clock.clone()))
            .with_reading_access(ws_identity::IdentityDirectory::with_clock(clock.clone()))
            .with_account_suspension(ws_identity::IdentityDirectory::with_clock(clock.clone()))
            .with_follow_graph(ws_social::SocialGraph::new())
            .with_block_check(ws_social::SocialBlockCheck::new())
            .with_acts_for(ws_organisations::Roles)
            .with_organisation_accounts(ws_identity::IdentityDirectory::with_clock(clock.clone()))
            .with_pages(ws_organisations::OrganisationRecords(Box::new(
                ws_identity::IdentityDirectory::with_clock(clock.clone()),
            )))
            .with_open_invitations(ws_organisations::InvitationRecords)
            .with_project_places(ws_projects::PlaceRecords)
            .with_project_founding(ws_projects::PlaceRecords)
            .with_collaboration_requests(ws_collaborations::RequestRecords)
            .with_post_drafts(ws_posts::DraftChecks)
            .with_story_drafts(ws_stories::DraftChecks)
            .with_collaboration_drafts(ws_collaborations::DraftRecords)
            .with_pages(ws_projects::ProjectPages(Box::new(ws_organisations::Roles)))
            .with_published_projects(ws_projects::PlaceRecords)
            .with_account_exports(registry.account_exports())
            .with_hub_directory(wrap(directory))
            .with_export_signer(export_signer)
            .with_manifest_records(ws_media::MediaRecords)
            .with_connected_nodes(ws_media::MediaRecords)
            .with_page_pictures(ws_media::MediaRecords)
            .with_message_attachments(ws_media::MediaRecords)
            .with_manifest_users(ws_stories::ChainedManifestUsers::new(
                ws_collaborations::DraftManifests(ws_posts::PostsManifests, ws_moderation::Cases),
                ws_identity::IdentityDirectory::with_clock(clock.clone()),
            ))
            .with_published_posts(ws_app::published_posts())
            .with_published_comments(ws_comments::CommentRecords)
            .with_published_stories(ws_stories::StoryRecords::new(
                ws_identity::IdentityDirectory::with_clock(clock.clone()),
                ws_media::MediaRecords,
            ))
            .with_published_profiles(ws_profiles::ProfileRecords::new(ws_moderation::Cases))
            .with_published_organisations(ws_organisations::OrganisationRecords(Box::new(
                ws_identity::IdentityDirectory::with_clock(clock.clone()),
            )))
            .with_content_cases(ws_moderation::Cases)
            .with_staff_verifier(ws_staff::StaffVerifier::new(audience))
            .with_staff_log(ws_staff::Log)
            .with_media_delisting(ws_media::Delister(ws_stories::ChainedManifestUsers::new(
                ws_collaborations::DraftManifests(ws_posts::PostsManifests, ws_moderation::Cases),
                ws_identity::IdentityDirectory::with_clock(clock.clone()),
            )))
            .with_derivation_signer(media_key.clone())
            .with_figures_signer(media_key.clone())
            .with_record_signer(media_key.clone());
        // These tests move the hub clock and repeat requests of one account,
        // such as exports, more often than the rate limits allow.
        // tests/rate_limit.rs covers the limits.
        let limits = Limits {
            rate: ws_api::config::RateLimits::off(),
            ..Limits::default()
        };
        let app = ws_api::app(&registry, state.clone(), limits)?;
        Ok(Self {
            app,
            audience,
            hub_root: Arc::new(super::hub::root()),
            media_key,
            state,
            clock: Some(clock),
            terms: None,
        })
    }

    /// As [`start_manual`](Self::start_manual), with hosted storage on
    /// `provider_clock`, its media module in the state and its router
    /// mounted.
    pub async fn start_manual_hosted(
        pool: PgPool,
        clock: Arc<ManualClock>,
        settings: HubKeySettings,
        config: &HostedConfig,
        provider_clock: ws_storage::ManualClock,
    ) -> Result<(Self, Hosted), ws_api::RunError> {
        let mut keys = None;
        let keep_keys = |directory: SignedDirectory| {
            keys = Some(directory.keys().clone());
            directory
        };
        let records = ws_identity::IdentityDirectory::with_clock(clock.clone());
        let mut setup =
            Self::start_manual_with(pool.clone(), clock.clone(), settings, keep_keys, records)
                .await?;
        let keys = keys.unwrap_or_else(|| panic!("the start wrapped no directory"));
        let provider_pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .connect_with((*pool.connect_options()).clone())
            .await?;
        let hosted = ws_api::hosted::claim(config, provider_pool)
            .await?
            .first_step_pause(std::time::Duration::from_millis(10))
            .start_with_clock(config, &keys, provider_clock)
            .await?;
        metering_started(&pool).await;
        setup.state = ws_api::with_hosted_media(setup.state, hosted.media.clone());
        let limits = Limits {
            rate: ws_api::config::RateLimits::off(),
            ..Limits::default()
        };
        let app = ws_api::app(&manual_registry(&clock), setup.state.clone(), limits)?;
        setup.app = ws_api::mount_storage(app, hosted.router.clone());
        Ok((setup, hosted))
    }

    /// The hub's system time: the test clock, or the real time.
    pub fn now(&self) -> UnixTime {
        self.clock.as_ref().map_or_else(now, |clock| clock.now())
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
        let certificate = DeviceCertificate::new(account, key.verifying_key(), self.now())
            .and_then(|c| c.sign(&root))
            .unwrap_or_else(|err| panic!("{err}"));
        let body = json!({
            "account": text,
            "certificate": URL_SAFE_NO_PAD.encode(certificate.as_bytes()),
            "terms": self.terms,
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
        let (second, request) = self.enrolment(device);
        let reply = self.send(request).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        second
    }

    /// A new device key for `device`'s account, and the request that
    /// enrols it, signed by the new key.
    pub fn enrolment(&self, device: &Device) -> (Device, Request<Body>) {
        let key =
            SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
        let certificate = DeviceCertificate::new(device.account, key.verifying_key(), self.now())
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
        let request = self.signed(&second, "POST", &path, &body);
        (second, request)
    }

    /// The request that signs `device` out now.
    pub fn sign_out(&self, device: &Device) -> Request<Body> {
        let signed = SignOut::new(device.account, self.now())
            .sign(&device.key)
            .unwrap_or_else(|err| panic!("{err}"));
        let path = format!(
            "/identity/accounts/{}/sign-outs",
            hex(device.account.as_bytes())
        );
        let body = json!({"sign_out": URL_SAFE_NO_PAD.encode(signed.as_bytes())}).to_string();
        request("POST", &path, body, None)
    }

    /// The request of `device`, which created its account, that deletes it.
    pub fn deletion(&self, device: &Device) -> Request<Body> {
        let deletion = AccountDeletion::new(device.account, self.audience, self.now())
            .sign(&device.root)
            .unwrap_or_else(|err| panic!("{err}"));
        let path = format!(
            "/identity/accounts/{}/deletion",
            hex(device.account.as_bytes())
        );
        let body = json!({"deletion": URL_SAFE_NO_PAD.encode(deletion.as_bytes())}).to_string();
        self.signed(device, "POST", &path, &body)
    }

    /// Ends `device`'s key with its sign-out, and returns R.
    pub async fn revoke(&self, device: &Device) -> u64 {
        let reply = self.send(self.sign_out(device)).await;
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
        self.sign_at(device, account, method, target, body, self.now())
    }

    /// As [`sign`](Self::sign), with the signature's time `at`.
    pub fn sign_at(
        &self,
        device: &Device,
        account: AccountId,
        method: &str,
        target: &str,
        body: impl AsRef<[u8]>,
        at: UnixTime,
    ) -> String {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let request = HttpRequest::new(method, path, query, body.as_ref());
        RequestSignature::sign(&device.key, account, &self.audience, &request, at)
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
        self.export_for(device, None).await
    }

    /// As [`export`](Self::export), of the organisation with the account
    /// `organisation` in place of `device`'s own.
    pub async fn export_for(
        &self,
        device: &Device,
        organisation: Option<AccountId>,
    ) -> (Reply, Option<Vec<u8>>) {
        use ws_crypto::{DecapsulationKey, KemAlgorithm};
        use ws_protocol::directory::HubKeyring;
        use ws_protocol::identity::{ExpectedExport, open_sealed_export, request_id};
        let key = DecapsulationKey::generate(KemAlgorithm::MlKem1024)
            .unwrap_or_else(|err| panic!("{err}"));
        let mut path = format!(
            "/identity/accounts/{}/export",
            hex(device.account.as_bytes())
        );
        if let Some(organisation) = organisation {
            path = format!("{path}?organisation={}", hex(organisation.as_bytes()));
        }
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
                account: organisation.unwrap_or(device.account),
                request: request_hash,
                recipient: key.encapsulation_key(),
            },
            self.now(),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        ws_core::check_bundle(&opened).unwrap_or_else(|err| panic!("{err}"));
        (reply, Some(opened.to_vec()))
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

/// Checks that hosted storage ran its first metering step before its
/// start returned: the cursor row is there, so a test's own steps never
/// run beside the start's and nothing served before it is lost.
async fn metering_started(pool: &PgPool) {
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM storage.metering")
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(rows, 1, "the start returned before its metering step");
}
