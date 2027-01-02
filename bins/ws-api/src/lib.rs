//! The Whitespace HTTP API server.
//!
//! [`app`] builds the complete router: health endpoints, the OpenAPI
//! document at `/openapi.json`, every module's routes under `/{module}`,
//! the routes at the paths a protocol fixes, and
//! the middleware that gives the API one behaviour for request ids, logging,
//! limits and errors. [`state`] builds the state the routes share, with the
//! verifier of signed requests. [`run`] is the process: configuration,
//! database, migrations, serving and graceful shutdown.
//!
//! # Signed requests
//!
//! A module route requires a request signed by a device key by taking a
//! [`ws_core::SignedRequest`]. The verifier behind it is the identity
//! module's [`IdentityVerifier`], which [`state`] puts into the app state
//! with the audience, the key id of the hub root key. In the same way
//! [`state`] adds the identity module's [`IdentityDirectory`] as the key
//! directory, the key records and the account standing, the social
//! module's [`SocialGraph`], the account export sections of every module,
//! the directory module's [`SignedDirectory`] and its directory key as the
//! signer of export headers, the hub media key, the media module's
//! [`MediaRecords`] and its delist list [`Delister`], and the posts
//! module's answer to the media module, [`ws_posts::PostsManifests`]. This
//! is the one place that connects the interfaces in ws-core with their
//! implementations, so no module depends on another.
//!
//! # Rate limits
//!
//! Every route belongs to a rate limit class that its module declares with
//! [`ws_core::limited`]. [`app`] reads the classes from the OpenAPI
//! document and refuses to build a router with an unclassified route.
//! [`rate_limit`] checks the client's budget before any other work and the
//! account's once a signature verified. The state is in memory, per
//! process, and no address or account used for limiting is logged.
//!
//! # Cross-origin requests
//!
//! Every answer of the API carries `Access-Control-Allow-Origin: *` and
//! the headers a page on another origin may read, and the API answers
//! CORS preflights with the methods of the matched path, see [`cors`]. The
//! hosted storage routes keep the CORS rules of their own binding.
//!
//! # Hub keys
//!
//! Before it serves, [`run`] starts the directory with [`start_hub`],
//! which calls `SignedDirectory::start` as [`load_hub_keys`] does: every
//! certificate verifies under the hub root key, and the media key, the
//! directory key and, if configured, the grant key each have a certificate
//! for their role that lets the hub sign at the hub clock. When activation
//! or a key refusal commits, the stored hub clock is at least as late as
//! the reading that decided it. If hub key validation fails, the server
//! does not start, and the error names the key or the file and the reason.
//! It logs a warning for each key whose certificates end within 60 days.
//!
//! Startup loads the certificates already committed to the database when
//! it reads them, then adds the configured files. Omitting a file from a
//! sequential restart preserves its stored certificate. A successful
//! activation records the fingerprint of the process's hub key
//! configuration. Each fenced operation checks the active fingerprint,
//! and a mismatch at that check returns 503 `hub_key_unusable`. An account
//! export is fenced too: its header is signed by the same directory key,
//! and it checks the fingerprint in its own transaction. Grant
//! issuance, manifest registration and lease renewal of hosted storage are
//! not fenced: they use the grant key the process checked at its start.
//!
//! The certificates are read once. When the certificates of the media key
//! or the directory key run out while the server runs, the hub stops
//! signing with that key: a new publication outside the media key's
//! signing window returns 503 `hub_key_unusable` and commits the hub clock
//! reading, and so does a directory lookup that needs a new answer, and
//! each refusal logs an error that names the key. The grant key is checked
//! at start only: hosted storage keeps signing grants and leases with it,
//! and its provider keeps accepting it, until the server stops, so renew
//! its certificate before it runs out. A new certificate takes effect when
//! the server starts again with it.
//!
//! # Hosted storage
//!
//! With the hosted storage settings (see [`config`]), [`run`] starts the
//! hub's own storage provider in this process with [`start_hub`]: it
//! claims the provider state before the hub keys activate, and recovers
//! and starts the sweep after them and before it serves. See [`hosted`]
//! for the order and why the sweep runs here. The provider verifies with
//! the grant key the directory certifies, and the directory's activation
//! refuses the start unless the certificates agree with the hosted
//! storage settings, see [`hosted::check_hub_keys`]. It mounts the
//! provider's router under `/hosted-storage` with [`mount_storage`],
//! outside the API's middleware and puts the media module's
//! [`HostedMedia`] into the state. Without the settings the hub runs with
//! hosted storage off.
//!
//! With hosted storage on, [`metering`] hands the bytes the provider
//! stores and serves to the costs module through the outbox: once at
//! start, before the API listens, then every
//! `WS_STORAGE_METER_INTERVAL_SECS` and once more at shutdown. A step at
//! start that fails every try is logged as an error and does not stop
//! the start.
//!
//! The background task runs every ten minutes in both configurations: it
//! renews the media module's leases when hosted storage is on, and it
//! periodically removes grants that have expired by the hub clock plus the
//! allowed skew, including while hosted storage is disabled. Two more tasks
//! look every two seconds for what the reversal of a removal gives back, and
//! renew those leases alone.
//!
//! Another task closes the cost months: once a minute, the first time at
//! once, it asks the costs module to store the number of accounts for the
//! month that ended, and how many had a storage node, which it does once per month (see
//! [`ws_costs::close_month`]). So while the hub runs, a month's number of
//! accounts is counted within a minute of the month's end. On a hub that
//! takes payments it also has the costs module store the payments of the
//! month and the commission rate, see [`ws_costs::settle_payments`].
//!
//! A lost claim stops new provider state steps, and the API shuts down so
//! a replacement can acquire the backend root. [`serve_until`] watches the
//! claim: once it is lost, the server stops accepting connections, drains
//! the ones it has, and [`run`] returns [`RunError::ClaimLost`], so the
//! process exits with a failure.
//!
//! Every connection is admitted by the provider's
//! [`ws_storage_http::ConnectionAdmission`], so the connection limit and
//! the bounded overload refusals of the standalone provider hold here too,
//! and served with [`ws_storage_http::serve_connection_from`], which puts
//! the peer address and the abort that section 8.3 of
//! `docs/protocol/storage-http.md` needs into each request and shuts the
//! connection down gracefully on a shutdown signal.
//!
//! # OpenAPI
//!
//! The API description is generated from the code. Each route is added with
//! the `#[utoipa::path]` description of its handler, so the document lists
//! exactly the documented routes. `api/openapi.json` in the repository is a
//! copy of [`openapi_json`] for the production registry, and a test fails
//! when the two differ. Regenerate it with:
//!
//! ```sh
//! cargo run -p ws-api -- --print-openapi > api/openapi.json
//! ```

pub mod config;
pub mod cors;
mod franking_keys;
mod health;
pub mod hosted;
mod legal;
mod media_key;
pub mod metering;
pub mod middleware;
pub mod operator;
pub mod rate_limit;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::response::IntoResponse;
use axum::routing::get;
pub use franking_keys::FrankingKeys;
pub use media_key::HubMediaKey;
use sqlx::PgPool;
use tokio::net::TcpListener;
use tokio_util::task::TaskTracker;
use tower::ServiceBuilder;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::{Level, error, info, warn};
use utoipa::openapi::OpenApi as OpenApiDocument;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, CancellationToken, KeyDirectory, LimitClass, ModuleRegistry, Problem,
    READING_PASS_SECURITY_SCHEME, SIGNATURE_SECURITY_SCHEME, VIEW_WRITE_INTERVAL, limited,
};
use ws_crypto::VerifyingKey;
use ws_directory::{
    CertificateFile, DirectoryKey, KeyCheck, KeyError, ProviderSetting, SignedDirectory,
    StartError, StartSettings,
};
use ws_fetch::Egress;
use ws_identity::{IdentityDirectory, IdentityVerifier};
use ws_media::{Delister, HostedMedia, MediaRecords};
use ws_protocol::directory::HubKeyRole;
use ws_protocol::identity::Audience;
use ws_social::{SocialBlockCheck, SocialGraph};

use crate::config::{Config, HostedConfig, Limits, STORAGE_PATH};
use crate::rate_limit::{Clock, RateLimiter, SystemClock, UnclassifiedRoute};

/// How long the pool may take to close after the server stopped.
const POOL_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// How long the server may take to write the views that wait when it stops.
const VIEW_WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// How long the server waits after a failed accept.
const ACCEPT_ERROR_PAUSE: Duration = Duration::from_millis(100);

/// The parts of the API description that do not come from routes.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "Whitespace API",
        description = "The HTTP API of the Whitespace hub. Every error response is an RFC 9457 \
                       problem details object with the media type application/problem+json. \
                       Pages on any origin may call it: every answer carries \
                       `Access-Control-Allow-Origin: *` and exposes `Date`, `Location`, \
                       `Retry-After`, `WWW-Authenticate`, `Allow` and `X-Request-Id`, and none \
                       allows credentials. A CORS preflight, `OPTIONS` with \
                       `Access-Control-Request-Method`, for a method of a path gets 204 with the \
                       path's methods, `Access-Control-Allow-Headers: whitespace-signature, \
                       content-type, whitespace-reading-pass, x-request-id` and `Access-Control-Max-Age: 7200`; for another \
                       method it gets 405, and for an unknown path 404. A preflight for a route's \
                       path counts in the rate limit class `preflight`, one for an unknown path \
                       in `other`.",
        license(name = "AGPL-3.0-only", identifier = "AGPL-3.0-only"),
    ),
    components(schemas(Problem, ws_app::legal::LegalDocument)),
    modifiers(&SecuritySchemes),
    tags(
        (name = "health", description = "Liveness and readiness probes."),
        (
            name = "legal",
            description = "The operator's legal texts: legal notice, privacy statement, terms, \
                           community guidelines and contact points.",
        ),
        (
            name = "identity",
            description = "Accounts, device keys and revocations. See docs/protocol/identity.md.",
        ),
        (
            name = "profiles",
            description = "The public face of an account: handle, display name and bio.",
        ),
        (
            name = "social",
            description = "The follow graph. Every route answers about the caller's own follows \
                           only, and lists are newest follow first.",
        ),
        (
            name = "directory",
            description = "The key directory: hub key certificates, key standings, root key \
                           statements and provider entries, each signed, so a verifier needs \
                           only the hub root key. See docs/protocol/directory.md.",
        ),
        (
            name = "posts",
            description = "Posts with text and images: publishing, reading, deleting, a creator's posts, the \
                           following feed and the explore sample. See docs/protocol/posts.md. \
                           How this is sorted: a creator's posts and the feed are newest first by \
                           publication time, as `newest_first`; the explore sample is a random \
                           order the hub draws once per period, equally from every topic, as \
                           `explore_sample`. Each page \
                           names its rule in `rule`. A post with images is served with the \
                           manifest it names and the display hints of its originals.",
        ),
        (
            name = "stories",
            description = "Text, image and video stories: publishing, an account's live stories, \
                           followed accounts with a live story and deleting. \
                           See docs/protocol/stories.md. A story is served until 86400 seconds \
                           after the publication time in its record, and never after. How this \
                           is sorted: newest first by the hub's publication time, and among \
                           stories of the same second by story id, highest first. Nothing else \
                           counts. The answer names this rule in `rule` as `newest_first`.",
        ),
        (
            name = "costs",
            description = "Usage metering: what an account used of the hub per finished UTC \
                           day, bytes stored in byte-seconds, bytes served of the objects it \
                           uploaded and transcoding time. Only the account itself can read its \
                           usage. And the cost ledger: what the platform paid per finished \
                           month, for everyone. The plan's \"Cost transparency\" describes the \
                           module.",
        ),
        (
            name = "media",
            description = "Upload grants and media manifests for the hub's hosted storage \
                           provider, which serves uploads and downloads under /hosted-storage by \
                           docs/protocol/storage-http.md. See docs/protocol/storage.md. A hub \
                           without hosted storage answers grants and registrations with \
                           `hosted_storage_off`.",
        ),
    ),
)]
struct ApiDoc;

/// Adds the security schemes that routes taking a signed request or a
/// reading pass name.
struct SecuritySchemes;

impl Modify for SecuritySchemes {
    fn modify(&self, openapi: &mut OpenApiDocument) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            SIGNATURE_SECURITY_SCHEME,
            SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::with_description(
                "Whitespace-Signature",
                "A request signed by a device key, as section 10 of docs/protocol/identity.md \
                 defines: base64url without padding of the signature block. The signature \
                 covers the method, the path, the canonical query, the BLAKE3 hash of the body, \
                 the account, the key id, the time, a nonce and the hub's audience. A refused \
                 signature gets 401 with a problem whose code says why. While a revocation of \
                 the device key waits, it can sign only a root key change and the read of its \
                 account's keys, and any other request gets 403 `device_paused`. While a moderator's \
                 suspension of the account runs, a request that publishes, follows, \
                 uploads or otherwise reaches other people, and every change for an \
                 organisation with the query `organisation` apart from a complaint, gets 403 \
                 `account_suspended` with its end in `until`.",
            ))),
        );
        components.add_security_scheme(
            READING_PASS_SECURITY_SCHEME,
            SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::with_description(
                "Whitespace-Reading-Pass",
                "The pass that a signed `GET /identity/reading-pass` answers, on a public read. \
                 With it the read returns what accounts keep for people who are signed in. It is \
                 the same for everybody in the same hour and names no account.",
            ))),
        );
    }
}

/// The path of the OpenAPI document.
const OPENAPI_PATH: &str = "/openapi.json";

/// The path of what the hub asks of crawlers.
const ROBOTS_PATH: &str = "/robots.txt";

/// The app's file, so the hub and the app ask for the same.
const ROBOTS: &str = include_str!("../../../apps/mobile/public/robots.txt");

/// The first path segments of the built-in routes. Modules mount under
/// `/{name}`, so a module with one of these names would collide with a
/// built-in route. Keep this list in step with [`documented_routes`],
/// [`OPENAPI_PATH`] and [`ROBOTS_PATH`]. A unit test checks that it is.
const RESERVED_NAMES: [&str; 5] = ["healthz", "readyz", "legal", "openapi.json", "robots.txt"];

/// A module whose name is the first path segment of a built-in route.
#[derive(Debug, thiserror::Error)]
#[error("module name {0:?} is reserved for a built-in route")]
pub struct ReservedModuleName(pub &'static str);

/// Why the router could not be built.
#[derive(Debug, thiserror::Error)]
pub enum RouteError {
    /// A module name collides with a built-in route.
    #[error("{0}")]
    Reserved(#[from] ReservedModuleName),
    /// A documented route has no rate limit class.
    #[error("{0}")]
    Unclassified(#[from] UnclassifiedRoute),
}

/// All documented routes: the health endpoints, the legal texts and every
/// module's routes.
///
/// Fails if a module name collides with a built-in route. axum would panic
/// on such a router.
fn documented_routes(
    registry: &ModuleRegistry,
) -> Result<OpenApiRouter<AppState>, ReservedModuleName> {
    if let Some(name) = registry
        .module_names()
        .find(|name| RESERVED_NAMES.contains(name))
    {
        return Err(ReservedModuleName(name));
    }
    Ok(OpenApiRouter::with_openapi(ApiDoc::openapi())
        .routes(limited(LimitClass::Health, routes!(health::healthz)))
        .routes(limited(LimitClass::Health, routes!(health::readyz)))
        .routes(limited(LimitClass::LegalRead, routes!(legal::legal_text)))
        .merge(registry.router()))
}

/// The OpenAPI document for the API with the modules in `registry`.
///
/// Fails if a module name collides with a built-in route.
pub fn openapi(registry: &ModuleRegistry) -> Result<OpenApiDocument, ReservedModuleName> {
    Ok(documented_routes(registry)?.into_openapi())
}

/// The OpenAPI document as pretty-printed JSON with a final newline, the
/// exact content of `api/openapi.json`.
pub fn openapi_json(
    registry: &ModuleRegistry,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let mut json = openapi(registry)?.to_pretty_json()?;
    json.push('\n');
    Ok(json)
}

/// The state the routes share: the pool, the identity module's verifier
/// of signed requests for `audience` and the staff module's verifier of
/// staff requests for the same audience, the identity module's key directory
/// and key records and its account standing, the social module's follow
/// graph, the sections of the account export of the modules in
/// `registry`, the directory module's signing directory and its directory
/// key as the signer of export headers, the media module's manifest
/// records, the hub media key that signs publication records, and the
/// franking keys that tag encrypted messages and check reported ones. Add the
/// [`HostedMedia`] of hosted storage with [`with_hosted_media`].
pub fn state(
    registry: &ModuleRegistry,
    pool: PgPool,
    audience: Audience,
    media_key: HubMediaKey,
    franking_keys: FrankingKeys,
    directory: SignedDirectory,
) -> AppState {
    // The directory key that the directory checked at start signs export
    // headers too, under the same configuration fence.
    let export_signer = directory.export_signer();
    AppState::new(pool)
        .with_request_verifier(IdentityVerifier::new(audience))
        .with_staff_verifier(ws_staff::StaffVerifier::new(audience))
        .with_staff_log(ws_staff::Log)
        .with_key_directory(IdentityDirectory::new())
        .with_key_records(IdentityDirectory::new())
        .with_account_standing(IdentityDirectory::new())
        .with_reading_access(IdentityDirectory::new())
        .with_account_suspension(IdentityDirectory::new())
        .with_follow_graph(SocialGraph::new())
        .with_block_check(SocialBlockCheck::new())
        .with_acts_for(ws_organisations::Roles)
        .with_organisation_accounts(IdentityDirectory::new())
        .with_pages(ws_organisations::OrganisationRecords(Box::new(
            IdentityDirectory::new(),
        )))
        .with_open_invitations(ws_organisations::InvitationRecords)
        .with_project_places(ws_projects::PlaceRecords)
        .with_project_founding(ws_projects::PlaceRecords)
        .with_collaboration_requests(ws_collaborations::RequestRecords)
        .with_post_drafts(ws_posts::DraftChecks)
        .with_story_drafts(ws_stories::DraftChecks)
        .with_collaboration_drafts(ws_collaborations::DraftRecords)
        .with_shared_drafts(ws_organisations::SharedDraftRecords)
        .with_extension(ws_app::agreements())
        .with_extension(ws_app::parts_money())
        .with_extension(ws_app::months_money())
        .with_pages(ws_projects::ProjectPages(Box::new(ws_organisations::Roles)))
        .with_published_projects(ws_projects::PlaceRecords)
        .with_account_exports(registry.account_exports())
        .with_hub_directory(directory)
        .with_export_signer(export_signer)
        .with_manifest_records(MediaRecords)
        .with_connected_nodes(MediaRecords)
        .with_page_pictures(MediaRecords)
        .with_manifest_users(ws_app::manifest_users(IdentityDirectory::new()))
        .with_published_posts(ws_app::published_posts())
        .with_published_comments(ws_comments::CommentRecords)
        .with_published_stories(ws_app::published_stories())
        .with_published_profiles(ws_profiles::ProfileRecords::new(ws_moderation::Cases))
        .with_published_organisations(ws_organisations::OrganisationRecords(Box::new(
            IdentityDirectory::new(),
        )))
        .with_content_cases(ws_moderation::Cases)
        .with_media_delisting(Delister(ws_app::manifest_users(IdentityDirectory::new())))
        .with_derivation_signer(media_key.clone())
        .with_figures_signer(media_key.clone())
        .with_record_signer(media_key)
        .with_message_checker(franking_keys.clone())
        .with_message_tagger(franking_keys)
        .with_conversations(ws_messaging::ConversationRecords)
        .with_message_pushes(ws_notifications::MessageTargets(
            Box::new(ws_social::SocialBlockCheck::new()),
            Box::new(IdentityDirectory::new()),
        ))
        .with_message_attachments(MediaRecords)
}

/// The hub's keys as the settings give them, before they are checked.
#[derive(Debug)]
pub struct HubKeySettings {
    /// The hub root public key.
    pub root_key: VerifyingKey,
    /// The certificates the root key signed.
    pub certificates: Vec<CertificateFile>,
    /// The media key.
    pub media_key: HubMediaKey,
    /// The directory key.
    pub directory_key: DirectoryKey,
    /// The grant key, if configured.
    pub grant_key: Option<VerifyingKey>,
    /// The providers the directory answers for.
    pub providers: Vec<ProviderSetting>,
}

/// Checks the hub's keys and attempts to activate the process's
/// configuration in one transaction, as described in
/// [`SignedDirectory::start`]. When activation or a key refusal commits,
/// the stored hub clock is at least as late as the reading that decided
/// it. Returns the media key with its signing window and the signing
/// directory.
///
/// Logs a warning for each working key whose window ends within
/// [`ws_directory::RENEWAL_MARGIN_SECS`].
///
/// # Errors
///
/// [`RunError::Database`] if the database fails, [`RunError::Clock`] if
/// the clock cannot be read, and [`RunError::Keys`] with the first problem
/// of the keys.
pub async fn load_hub_keys(
    pool: &PgPool,
    clock: &dyn KeyDirectory,
    settings: HubKeySettings,
) -> Result<(HubMediaKey, SignedDirectory), RunError> {
    load_checked_hub_keys(pool, clock, settings, None).await
}

/// [`load_hub_keys`] with `check`, which the directory runs inside its
/// activation transaction, see [`StartSettings::check`].
async fn load_checked_hub_keys(
    pool: &PgPool,
    clock: &dyn KeyDirectory,
    settings: HubKeySettings,
    check: Option<KeyCheck>,
) -> Result<(HubMediaKey, SignedDirectory), RunError> {
    let HubKeySettings {
        root_key,
        certificates,
        media_key,
        directory_key,
        grant_key,
        providers,
    } = settings;
    let mut working = vec![
        (HubKeyRole::Media, media_key.verifying_key().clone()),
        (HubKeyRole::Directory, directory_key.verifying_key().clone()),
    ];
    if let Some(grant) = grant_key {
        working.push((HubKeyRole::Grant, grant));
    }
    let start = StartSettings {
        root_key,
        certificates,
        working,
        directory_key,
        providers,
        check,
    };
    let (directory, now) =
        SignedDirectory::start(pool, clock, start)
            .await
            .map_err(|err| match err {
                StartError::Database(err) => RunError::Database(err),
                StartError::Clock(err) => RunError::Clock(err.to_string()),
                StartError::Keys(err) => RunError::Keys(err),
            })?;
    for warning in directory.keys().renewal_warnings(now) {
        warn!("{warning}");
    }
    let window = directory
        .keys()
        .window(&media_key.key_id())
        .ok_or(RunError::Keys(KeyError::Unusable {
            role: HubKeyRole::Media,
            key_id: media_key.key_id(),
            why: ws_directory::Unusable::NotConfigured,
        }))?;
    let media_key = media_key.with_signing_window(window.from, window.until);
    info!(media_key_until = window.until.as_secs(), "hub keys checked");
    Ok((media_key, directory))
}

/// What [`start_hub`] started.
#[derive(Debug)]
pub struct Started {
    /// The media key with its signing window.
    pub media_key: HubMediaKey,
    /// The signing directory.
    pub directory: SignedDirectory,
    /// Hosted storage, if it is configured.
    pub hosted: Option<hosted::Hosted>,
}

/// Starts the hub's keys and, with `hosted`, hosted storage, in the order
/// [`run`] needs before it serves:
///
/// 1. With `first_owner`, the key of `WS_STAFF_FIRST_OWNER_KEY`, it enrols
///    the first owner while the hub has no staff member, and changes
///    nothing after that.
/// 2. With `hosted`, it claims the provider state with [`hosted::claim`],
///    on the provider pool `hosted` gives. If another process holds the
///    claim, the start fails here, before it changes anything of the key
///    directory, so the process that holds the claim keeps serving.
/// 3. It checks the hub's keys and activates the configuration as
///    [`load_hub_keys`] does. With `hosted`, the activation transaction
///    also runs [`hosted::grant_key_check`] before it activates, so a
///    refused grant key leaves the last working keys and the superseded
///    keys as they were, and the active configuration too unless the
///    start stored a new certificate, which marks it unusable as every
///    working-key refusal that stores one does. On a refusal it releases
///    the claim.
/// 4. With `hosted`, it starts the provider with [`hosted::Claimed::start`]:
///    a metering step, restart recovery, then the sweep. A metering step
///    that fails every try is logged and does not stop the start.
///
/// # Errors
///
/// What [`load_hub_keys`] fails with, [`RunError::Database`] if the first
/// owner cannot be enrolled, and [`RunError::Hosted`] if hosted storage
/// fails to claim or to start.
pub async fn start_hub(
    pool: &PgPool,
    clock: &dyn KeyDirectory,
    settings: HubKeySettings,
    first_owner: Option<&VerifyingKey>,
    hosted: Option<(&HostedConfig, PgPool)>,
) -> Result<Started, RunError> {
    if let Some(key) = first_owner {
        enrol_first_owner(pool, key).await?;
    }
    let claimed = match hosted {
        None => None,
        Some((config, provider_pool)) => {
            Some((config, hosted::claim(config, provider_pool).await?))
        }
    };
    let check = claimed
        .as_ref()
        .map(|(config, _)| hosted::grant_key_check(config));
    let (media_key, directory) = match load_checked_hub_keys(pool, clock, settings, check).await {
        Ok(checked) => checked,
        Err(err) => {
            if let Some((_, claimed)) = claimed {
                claimed.release(POOL_CLOSE_TIMEOUT).await;
            }
            return Err(err);
        }
    };
    let hosted = match claimed {
        None => None,
        Some((config, claimed)) => Some(claimed.start(config, directory.keys()).await?),
    };
    Ok(Started {
        media_key,
        directory,
        hosted,
    })
}

/// `state` with hosted storage on.
pub fn with_hosted_media(state: AppState, media: HostedMedia) -> AppState {
    state.with_extension(media)
}

/// `state` with `egress`, over which the modules fetch from addresses that
/// strangers name, and the way to people's storage nodes over it, for new
/// uploads with `uploads` and for viewers with `relay`. A system that cannot set
/// up HTTPS keeps the hub running: it logs the error, and nobody can connect a
/// node.
fn with_nodes(
    state: AppState,
    hub_root: &VerifyingKey,
    egress: Egress,
    uploads: bool,
    relay: bool,
) -> AppState {
    if egress == Egress::Own {
        warn!(
            "this process itself fetches from the addresses strangers name: set WS_FETCH_SOCKET \
             to have one without its network and secrets do it"
        );
    }
    let nodes = ws_media::Nodes::new(hub_root, &egress);
    let nodes = nodes.map(|nodes| if uploads { nodes.with_uploads() } else { nodes });
    let relay = relay.then(|| ws_media::Relay::new(&egress)).transpose();
    let state = state.with_extension(egress);
    match nodes.and_then(|nodes| Ok((nodes, relay?))) {
        Ok((nodes, relay)) => {
            let (open, relayed) = (nodes.is_open(), relay.is_some());
            info!(open, relayed, "photos on people's own computers");
            let state = state.with_extension(nodes);
            match relay {
                Some(relay) => state.with_extension(relay),
                None => state,
            }
        }
        Err(error) => {
            error!(%error, "the hub cannot reach storage nodes");
            state
        }
    }
}

/// Mounts the hosted provider's router under `/hosted-storage` of `app`.
///
/// The router comes after the API's middleware, so none of it applies:
/// not the body limit of the API, which an upload passes, not the request
/// timeout, which a long download passes, and not the problem layer. The
/// provider's router has its own limits and answers by
/// `docs/protocol/storage-http.md`. Module names are identifiers without
/// a hyphen, so no module route can collide with the path, and neither does
/// the media module's delist list of section 7.1 of the binding, under
/// `/storage`.
pub fn mount_storage(app: Router, storage: Router) -> Router {
    app.nest_service(STORAGE_PATH, storage)
}

/// Serves `app` on `listener` until `shutdown` is cancelled, each
/// connection served with [`ws_storage_http::serve_connection_from`],
/// which puts the peer address and the abort that section 8.3 of
/// `docs/protocol/storage-http.md` needs into each request and shuts the
/// connection down gracefully on a shutdown signal.
///
/// Every accepted connection passes `admission` first: at most its
/// connection limit run at once, and one more gets `503 unavailable` with
/// `Retry-After` and is closed before its request is read, with the
/// refusals bounded as in the standalone provider. A connection holds its
/// place until it ends. Each connection gets `header_read_timeout` to send
/// a request's headers.
///
/// On shutdown it stops accepting, lets every connection finish the
/// request in progress, and returns once every connection ended.
pub async fn serve(
    listener: TcpListener,
    app: Router,
    admission: ws_storage_http::ConnectionAdmission,
    header_read_timeout: Duration,
    shutdown: CancellationToken,
) {
    let connections = TaskTracker::new();
    loop {
        let (stream, peer) = tokio::select! {
            () = shutdown.cancelled() => break,
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(error) => {
                    // Running out of file descriptors is the usual cause.
                    // Wait a moment instead of spinning.
                    warn!(%error, "accept failed");
                    tokio::time::sleep(ACCEPT_ERROR_PAUSE).await;
                    continue;
                }
            },
        };
        let Some((stream, permit)) = admission.admit(stream) else {
            continue;
        };
        let app = app.clone();
        let stop = shutdown.clone().cancelled_owned();
        connections.spawn(async move {
            ws_storage_http::serve_connection_from(stream, peer, app, header_read_timeout, stop)
                .await;
            drop(permit);
        });
    }
    connections.close();
    connections.wait().await;
}

/// Builds the complete HTTP application.
///
/// Every response carries an `x-request-id` header, and every error
/// response is problem details. A response that sets no `Cache-Control`
/// gets `Cache-Control: no-store`, so only a route that chooses caching,
/// such as a public profile read, can be cached. A request whose `Content-Length` is over
/// `limits.body_limit` gets 413 at once. A body without `Content-Length`
/// fails when a handler reads past the limit, see [`Limits::body_limit`].
/// A request whose handler takes longer than `limits.request_timeout` to
/// produce a response gets 503. That timeout is not a deadline for the
/// connection.
///
/// Every route is rate limited by the class its module declared with
/// [`ws_core::limited`], see [`rate_limit`]. The client budget is checked
/// before the body limit, the timeout and the handler, the account budget
/// once a signature verified. A refusal is 429 with `Retry-After` and the
/// problem code `rate_limited`. The OpenAPI document, `robots.txt`, unmatched paths and
/// routes without a description count as [`LimitClass::Other`], and CORS
/// preflights as [`LimitClass::Preflight`].
///
/// Every response carries `Access-Control-Allow-Origin: *` and the
/// exposed headers of [`cors`], and a CORS preflight for a route gets the
/// methods of its path, see [`cors`].
///
/// Fails if a module name collides with a built-in route, such as a module
/// named `healthz`, or if a documented route has no rate limit class.
pub fn app(
    registry: &ModuleRegistry,
    state: AppState,
    limits: Limits,
) -> Result<Router, RouteError> {
    app_with_clock(registry, state, limits, Arc::new(SystemClock::new()))
}

/// [`app`] with the rate limiter and the age of the readiness result on
/// `clock`, so that tests can move time.
pub fn app_with_clock(
    registry: &ModuleRegistry,
    state: AppState,
    limits: Limits,
    clock: Arc<dyn Clock>,
) -> Result<Router, RouteError> {
    let (router, openapi) = documented_routes(registry)?.split_for_parts();
    let classes = rate_limit::route_classes(&openapi)?;
    let readiness = Arc::new(health::Readiness::new(Arc::clone(&clock)));
    let limiter = Arc::new(RateLimiter::new(limits.rate, classes, clock));
    let paths = Arc::new(cors::PathMethods::new(
        &openapi,
        &[OPENAPI_PATH, ROBOTS_PATH],
    ));
    let openapi = Arc::new(openapi);

    // Outermost first. The CORS headers and the cache default come first,
    // so they see every response, the ones the other layers build
    // included. The request id comes before tracing so the span can
    // record it. The problem layer sits outside the limits so their error
    // responses get the problem shape too. These layers apply to each
    // route after routing, so the rate limit and the preflight answer see
    // the route that matched.
    let middleware = ServiceBuilder::new()
        .layer(axum::middleware::from_fn(cors::headers))
        .layer(axum::middleware::from_fn(middleware::default_cache_control))
        .layer(axum::middleware::from_fn(middleware::reserve_mining))
        .layer(axum::middleware::from_fn(middleware::request_id))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(middleware::request_span)
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .layer(axum::middleware::from_fn(middleware::problem_details))
        // Before the timeout, the body limit and the handler, so that a
        // refused request costs a table lookup and nothing more.
        .layer(axum::middleware::from_fn_with_state(
            limiter,
            rate_limit::limit,
        ))
        // Inside the rate limit, which counts a preflight in its own class,
        // and before the timeout, the body limit and the handler, which a
        // preflight never reaches.
        .layer(axum::middleware::from_fn_with_state(paths, cors::preflight))
        .layer(axum::middleware::from_fn_with_state(
            limits.request_timeout,
            middleware::timeout,
        ))
        // axum's own limit would only apply to some extractors, with a
        // different default. One limit for every body is easier to reason
        // about.
        //
        // A request with a larger Content-Length gets 413 before the
        // handler runs. Without Content-Length, the limit applies while the
        // handler reads the body: reading past it fails with a body error.
        // axum's buffering extractors turn that error into 413, and a
        // handler that streams the body itself chooses the response. A
        // handler that never reads its body is not stopped. That is fine,
        // because the limit bounds what the server buffers, and an unread
        // body is never buffered.
        .layer(DefaultBodyLimit::disable())
        .layer(RequestBodyLimitLayer::new(limits.body_limit));

    Ok(router
        .route(
            OPENAPI_PATH,
            get(move || {
                let openapi = Arc::clone(&openapi);
                async move { axum::Json(&*openapi).into_response() }
            }),
        )
        .route(ROBOTS_PATH, get(async || ROBOTS))
        .layer(axum::Extension(readiness))
        .with_state(state)
        .layer(middleware))
}

/// An error that stops the server.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    /// Installing the signal handlers or binding the socket failed.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// Connecting to the database failed.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// Building the registry or migrating failed.
    #[error("{0}")]
    Core(#[from] ws_core::Error),
    /// A module name collides with a built-in route, or a route has no
    /// rate limit class.
    #[error("{0}")]
    Routes(#[from] RouteError),
    /// The hub's keys do not hold up.
    #[error("hub keys: {0}")]
    Keys(#[from] KeyError),
    /// The hub clock could not be read.
    #[error("hub clock: {0}")]
    Clock(String),
    /// Hosted storage did not start.
    #[error("{0}")]
    Hosted(#[from] hosted::HostedError),
    /// The process lost its claim on the hosted provider state while it
    /// served, and shut down so a replacement can take the state.
    #[error("lost the claim on the hosted storage state")]
    ClaimLost,
}

/// How [`serve_until`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServeEnd {
    /// The shutdown token was cancelled, such as by a signal.
    Shutdown,
    /// The claim on the hosted provider state was lost.
    ClaimLost,
}

/// A future that completes once the claim on the hosted provider state is
/// lost, see [`hosted::Hosted::claim_lost`].
pub type ClaimLost = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Serves `app` on `listener`, as [`serve`] does, until `shutdown` is
/// cancelled or `claim_lost` completes, then waits at most
/// `shutdown_timeout` for the connections in progress.
///
/// A lost claim cancels `shutdown`: the server stops accepting at once and
/// drains, and the provider's state store already refuses every new step.
pub async fn serve_until(
    listener: TcpListener,
    app: Router,
    limits: &ws_storage_http::Limits,
    shutdown: CancellationToken,
    shutdown_timeout: Duration,
    claim_lost: Option<ClaimLost>,
) -> ServeEnd {
    let lost = Arc::new(AtomicBool::new(false));
    let watcher = claim_lost.map(|claim_lost| {
        let (shutdown, lost) = (shutdown.clone(), Arc::clone(&lost));
        tokio::spawn(async move {
            tokio::select! {
                () = claim_lost => {
                    error!("lost the claim on the hosted storage state; shutting down");
                    lost.store(true, Ordering::SeqCst);
                    shutdown.cancel();
                }
                () = shutdown.cancelled() => {}
            }
        })
    });
    let server = serve(
        listener,
        app,
        ws_storage_http::ConnectionAdmission::new(limits),
        limits.header_read_timeout,
        shutdown.clone(),
    );
    let deadline = async {
        shutdown.cancelled().await;
        tokio::time::sleep(shutdown_timeout).await;
    };
    tokio::select! {
        () = server => {}
        () = deadline => warn!(
            timeout_secs = shutdown_timeout.as_secs(),
            "The graceful shutdown deadline elapsed with requests still in flight.",
        ),
    }
    if let Some(watcher) = watcher {
        watcher.abort();
    }
    if lost.load(Ordering::SeqCst) {
        ServeEnd::ClaimLost
    } else {
        ServeEnd::Shutdown
    }
}

/// Applies `WS_STAFF_FIRST_OWNER_KEY`: enrols its key as the first owner
/// while the hub has no staff member, and changes nothing after that. It
/// logs the staff id of the key's member, which the owner signs with, on
/// every start while the key is a staff key, also once it is revoked.
async fn enrol_first_owner(pool: &PgPool, key: &VerifyingKey) -> Result<(), RunError> {
    let hex = |staff: ws_core::StaffId| -> String {
        staff
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    match ws_staff::enrol_first_owner(pool, key).await? {
        ws_staff::FirstOwner::Enrolled(staff) => {
            info!(staff = hex(staff), "the first owner is enrolled");
        }
        ws_staff::FirstOwner::Recorded(staff) => {
            info!(
                staff = hex(staff),
                "WS_STAFF_FIRST_OWNER_KEY is a staff key"
            );
        }
        ws_staff::FirstOwner::StaffExist => {
            warn!(
                "WS_STAFF_FIRST_OWNER_KEY names a key that is not a staff key, and staff exist: it enrols nobody"
            );
        }
    }
    Ok(())
}

/// Runs the API server until SIGTERM or Ctrl-C.
///
/// Connects to the database, migrates it for the production registry,
/// checks the hub's keys and starts hosted storage when it is configured,
/// both with [`start_hub`], then serves. Logs `listening` with the bound address
/// once it accepts connections.
///
/// A shutdown signal during startup stops the startup work at once, even
/// while migrating waits for another process's migration lock. The server
/// then closes the pool and returns `Ok`, as it does after serving.
///
/// A lost claim on the hosted provider state while serving shuts the
/// server down the same way, and `run` returns [`RunError::ClaimLost`].
///
/// On a shutdown signal while serving, the server stops accepting
/// connections and waits up to `config.shutdown_timeout` for in-flight
/// requests. Then it writes the views that wait and closes the pool, which
/// take at most 5 seconds each. So
/// `run` returns at most `config.shutdown_timeout` plus 10 seconds after
/// the signal, plus 15 seconds more with hosted storage on: 5 for its
/// metering step in flight and its last one, 5 for the release of its
/// claim on the provider state and 5 for its pool. The tasks of requests
/// still running at the deadline keep running while the pool closes, so
/// some of them may still finish and answer in that window. When `run`
/// returns, the process exits and the runtime drops the rest, which closes
/// their connections without a response.
pub async fn run(mut config: Config) -> Result<(), RunError> {
    let shutdown = ws_app::listen_for_shutdown()?;
    let registry = ws_app::registry_with_email(config.email_key.take())?;
    let connected = tokio::select! {
        () = shutdown.cancelled() => None,
        pool = ws_app::connect(&config.common, "ws-api") => Some(pool?),
    };
    let Some(pool) = connected else {
        info!("stopped");
        return Ok(());
    };
    // Dropping the migration future closes its connection, which releases
    // the migration lock if it held it.
    let migrated = tokio::select! {
        () = shutdown.cancelled() => false,
        result = registry.migrate(&pool) => {
            result?;
            true
        }
    };
    if !migrated {
        close_pool(&pool).await;
        info!("stopped");
        return Ok(());
    }

    let settings = HubKeySettings {
        root_key: config.root_key.clone(),
        certificates: config.certificates,
        media_key: config.media_key,
        directory_key: config.directory_key,
        grant_key: config.grant_key,
        providers: config.providers,
    };
    // Hosted storage claims its state before the hub keys activate, and
    // recovers before the socket is bound, so the provider serves nothing
    // before its restart recovery. It starts only with grant keys that the
    // certificates the directory loaded agree with.
    let starting = async {
        let hosted = match &config.hosted {
            None => None,
            Some(hosted_config) => {
                let provider_pool = ws_app::connect(&config.common, "ws-api-storage")
                    .await
                    .map_err(hosted::HostedError::from)?;
                Some((hosted_config, provider_pool))
            }
        };
        let first_owner = config.first_owner.as_ref();
        start_hub(
            &pool,
            &IdentityDirectory::new(),
            settings,
            first_owner,
            hosted,
        )
        .await
    };
    let started = tokio::select! {
        () = shutdown.cancelled() => None,
        started = starting => Some(started),
    };
    let Started {
        media_key,
        directory,
        hosted,
    } = match started {
        Some(Ok(started)) => started,
        Some(Err(err)) => {
            close_pool(&pool).await;
            return Err(err);
        }
        None => {
            close_pool(&pool).await;
            info!("stopped");
            return Ok(());
        }
    };
    if hosted.is_none() {
        info!("hosted storage is off");
    }

    let listener = TcpListener::bind(config.addr).await?;
    info!(addr = %listener.local_addr()?, "listening");

    let mut state = state(
        &registry,
        pool.clone(),
        config.audience,
        media_key,
        config.franking_keys,
        directory,
    );
    if let Some(hosted) = &hosted {
        let mut media = hosted.media.clone();
        if let Some(shield) = config.shield {
            info!("Shield is asked about each new picture, by its fingerprints");
            media = media.with_known_images(Arc::new(shield));
        } else {
            info!("no list of known pictures of child abuse is asked: WS_SHIELD_USER is not set");
        }
        match config.avif_decoder {
            Some(decoder) => media = media.with_avif_decoder(decoder),
            None => info!("no photo is taken as AVIF: WS_AVIF_DECODER_SOCKET is not set"),
        }
        state = with_hosted_media(state, media);
    }
    state = with_nodes(
        state,
        &config.root_key,
        config.egress,
        config.storage_nodes,
        config.media_relay,
    );
    state = config
        .push
        .install(state)
        .with_extension(config.sign_up)
        .with_extension(config.video_stories)
        .with_extension(config.stated);
    state = config.open_parts.install(config.payments.install(state));
    match config.legal_texts {
        Some(texts) => state = texts.publish(state),
        None => warn!(
            "this hub publishes no legal texts and records no acceptance: set {} before it opens \
             to people",
            ws_app::legal::LEGAL_TEXTS_DIR
        ),
    }
    match config.avif {
        Some(encoder) => state = state.with_extension(encoder),
        None => info!(
            "smaller versions of photos are JPEG: WS_AVIF_SOCKET and WS_AVIF_DECODER_SOCKET are not \
             both set"
        ),
    }
    let mut converting = 0;
    match config.transcoders {
        Some(servers) => {
            converting = servers.servers() * ws_media::CONVERSIONS_PER_SERVER;
            state = state.with_extension(servers);
        }
        None => info!("no service converts videos: each plays as it was uploaded"),
    }
    let mut router = app(&registry, state.clone(), config.limits)?;
    let connection_limits = match &hosted {
        Some(hosted) => {
            router = mount_storage(router, hosted.router.clone());
            hosted.connection_limits
        }
        None => ws_storage_http::Limits::default(),
    };
    let scans: Vec<_> = (0..ws_media::VIDEO_SCAN_SLOTS)
        .filter(|_| hosted.is_some())
        .map(|_| tokio::spawn(scan_videos(state.clone())))
        .collect();
    let conversions: Vec<_> = (0..converting)
        .filter(|_| hosted.is_some())
        .map(|_| tokio::spawn(convert_videos(state.clone())))
        .collect();
    let photos = hosted
        .is_some()
        .then(|| tokio::spawn(version_photos(state.clone())));
    // In both configurations: with hosted storage off it still removes
    // expired grants.
    let renewal = tokio::spawn(renew_leases(state.clone()));
    let node_renewal = tokio::spawn(renew_node_leases(state.clone()));
    let reversals = tokio::spawn(renew_reversed(state.clone()));
    let node_reversals = tokio::spawn(renew_reversed_at_nodes(state.clone()));
    let checks = tokio::spawn(check_nodes(state.clone()));
    let questions = tokio::spawn(ask_about_waiting_pictures(state.clone()));
    let looks = tokio::spawn(look_at_websites(state.clone()));
    let closing = tokio::spawn(close_cost_months(state.clone()));
    let this_program = ws_app::this_program("ws-api", config.open_parts.names());
    let reporting = tokio::spawn(this_program.keep_reporting(pool.clone()));
    let served = CancellationToken::new();
    let writing = tokio::spawn(write_views_until(state, served.clone()));

    let claim_lost = hosted
        .as_ref()
        .map(|hosted| Box::pin(hosted.claim_lost()) as ClaimLost);
    let end = serve_until(
        listener,
        router,
        &connection_limits,
        shutdown.clone(),
        config.shutdown_timeout,
        claim_lost,
    )
    .await;

    // Only now, so that the last requests count too.
    served.cancel();
    if tokio::time::timeout(VIEW_WRITE_TIMEOUT, writing)
        .await
        .is_err()
    {
        warn!("the last views and relayed traffic were not written in time");
    }
    renewal.abort();
    node_renewal.abort();
    reversals.abort();
    node_reversals.abort();
    checks.abort();
    questions.abort();
    looks.abort();
    closing.abort();
    reporting.abort();
    let tasks = scans.iter().chain(&conversions).chain(&photos);
    tasks.for_each(tokio::task::JoinHandle::abort);
    if let Some(hosted) = hosted {
        hosted.shut_down(POOL_CLOSE_TIMEOUT).await;
    }
    close_pool(&pool).await;
    info!("stopped");
    match end {
        ServeEnd::Shutdown => Ok(()),
        ServeEnd::ClaimLost => Err(RunError::ClaimLost),
    }
}

/// Writes the views of posts and stories that wait in the memory of `state`,
/// those of all readers together. `run` does it every
/// [`VIEW_WRITE_INTERVAL`] and once when it stops.
pub async fn write_views(state: &AppState) {
    let posts = ws_posts::write_views(state).await;
    let stories = ws_stories::write_views(state).await;
    for (of, written) in [("posts", posts), ("stories", stories)] {
        if let Err(why) = written {
            warn!(of, why, "views were not written and are lost");
        }
    }
}

/// Calls [`write_views`] and [`ws_media::write_relayed`] every
/// [`VIEW_WRITE_INTERVAL`] until `stop` is cancelled, and then once more.
async fn write_views_until(state: AppState, stop: CancellationToken) {
    loop {
        let last = tokio::select! {
            () = stop.cancelled() => true,
            () = tokio::time::sleep(VIEW_WRITE_INTERVAL) => false,
        };
        write_views(&state).await;
        if let Err(why) = ws_media::write_relayed(&state).await {
            warn!(
                why,
                "the traffic of relayed photos was not written and is lost"
            );
        }
        if last {
            return;
        }
    }
}

/// Renews the media module's leases every
/// [`ws_media::RENEW_INTERVAL_SECS`], the first time at once, and removes
/// expired grants, also while hosted storage is off. Runs until aborted. A renewal that the abort cuts off rolls back; at worst the
/// provider accepted its lease, which keeps the objects no longer than
/// the lease the hub would have recorded.
async fn renew_leases(state: AppState) {
    let mut interval = tokio::time::interval(Duration::from_secs(ws_media::RENEW_INTERVAL_SECS));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        match ws_media::renew_leases(&state).await {
            Ok(report) if report == ws_media::RenewReport::default() => {}
            Ok(report) => info!(?report, "media leases renewed"),
            Err(error) => warn!(%error, "renewing media leases failed"),
        }
    }
}

/// Renews the leases at storage nodes every
/// [`ws_media::RENEW_INTERVAL_SECS`], the first time at once, apart from those
/// at the hosted provider, which slow nodes would hold up. Runs until aborted.
/// A node that got a lease the abort cut off keeps the objects no longer than
/// the next one says.
async fn renew_node_leases(state: AppState) {
    let mut interval = tokio::time::interval(Duration::from_secs(ws_media::RENEW_INTERVAL_SECS));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        if let Err(error) = ws_media::renew_node_leases(&state).await {
            warn!(%error, "renewing the leases at storage nodes failed");
        }
    }
}

/// Renews the leases at the hosted provider that a reversal gives back, every
/// [`ws_media::REVERSAL_POLL_SECS`]. Runs until aborted, which cuts a renewal
/// off as in [`renew_leases`].
async fn renew_reversed(state: AppState) {
    loop {
        match ws_media::renew_reversed(&state).await {
            Ok(report) if report == ws_media::RenewReport::default() => {}
            Ok(report) => info!(?report, "media leases renewed after a reversal"),
            Err(error) => warn!(%error, "renewing media leases after a reversal failed"),
        }
        tokio::time::sleep(Duration::from_secs(ws_media::REVERSAL_POLL_SECS)).await;
    }
}

/// The same as [`renew_reversed`] for the leases at storage nodes.
async fn renew_reversed_at_nodes(state: AppState) {
    loop {
        if let Err(error) = ws_media::renew_reversed_at_nodes(&state).await {
            warn!(%error, "renewing the leases at storage nodes after a reversal failed");
        }
        tokio::time::sleep(Duration::from_secs(ws_media::REVERSAL_POLL_SECS)).await;
    }
}

/// Checks the connected storage nodes that are due every
/// [`ws_media::RENEW_INTERVAL_SECS`], the first time at once. Runs until
/// aborted; a check that the abort cuts off comes again.
async fn check_nodes(state: AppState) {
    let mut interval = tokio::time::interval(Duration::from_secs(ws_media::RENEW_INTERVAL_SECS));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        if let Err(error) = ws_media::check_nodes(&state).await {
            warn!(%error, "checking storage nodes failed");
        }
    }
}

/// Asks the list of known pictures again about the pictures that wait for its
/// answer, every [`ws_media::ASK_AGAIN_SECS`], the first time at once. Runs
/// until aborted; a question that the abort cuts off comes again.
async fn ask_about_waiting_pictures(state: AppState) {
    let mut interval = tokio::time::interval(Duration::from_secs(ws_media::ASK_AGAIN_SECS));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        if let Err(error) = ws_media::ask_about_waiting_pictures(&state).await {
            warn!(%error, "asking about waiting pictures failed");
        }
    }
}

/// How often the hub asks which verified websites are due for a look.
const LOOK_INTERVAL: Duration = Duration::from_secs(600);

/// Looks again at the verified websites of organisations that are due, every
/// [`LOOK_INTERVAL`], the first time at once. Runs until aborted; a look that
/// the abort cuts off comes again the next day.
async fn look_at_websites(state: AppState) {
    let egress = state.extension::<Egress>().cloned().unwrap_or_default();
    let reader = ws_organisations::HubReader::default();
    let mut interval = tokio::time::interval(LOOK_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        if let Err(error) = ws_organisations::look_again(state.pool(), &reader, &egress).await {
            warn!(%error, "looking at verified websites failed");
        }
    }
}

/// Scans the videos the app reported, one after the other. Runs until aborted,
/// which stops a scan at its next read; another task takes it a minute later.
pub async fn scan_videos(state: AppState) {
    loop {
        match ws_media::scan_next_video(&state).await {
            Ok(Some(_)) => continue,
            Ok(None) => {}
            Err(error) => warn!(%error, "scanning a video failed"),
        }
        tokio::time::sleep(Duration::from_secs(ws_media::VIDEO_SCAN_POLL_SECS)).await;
    }
}

/// Has videos converted, one after the other. Runs until aborted, which ends the
/// job on its server; the video is free again a minute later.
async fn convert_videos(state: AppState) {
    loop {
        match ws_media::convert_next_video(&state).await {
            Ok(true) => continue,
            Ok(false) => {}
            Err(error) => warn!(%error, "having a video converted failed"),
        }
        tokio::time::sleep(Duration::from_secs(ws_media::CONVERSION_POLL_SECS)).await;
    }
}

/// Makes the smaller versions of photos, one photo after the other. Runs until
/// aborted; the photo under way waits for a later process then.
async fn version_photos(state: AppState) {
    loop {
        match ws_media::make_next_photo_versions(&state).await {
            Ok(true) => continue,
            Ok(false) => {}
            Err(error) => warn!(%error, "making the smaller versions of a photo failed"),
        }
        tokio::time::sleep(Duration::from_secs(ws_media::PHOTO_POLL_SECS)).await;
    }
}

/// How often the hub tries to close the cost month that ended. Each try
/// is one indexed read once the month is closed, and a minute is the most
/// a month's number of accounts can be counted late while the hub runs.
const CLOSE_MONTH_INTERVAL: Duration = Duration::from_secs(60);

/// Closes the cost month that ended, every [`CLOSE_MONTH_INTERVAL`], the
/// first time at once. Runs until aborted; an abort rolls back a close
/// that was not committed, and the next try makes it. On a hub with a
/// payment provider it then settles the payments, as far as they are due.
async fn close_cost_months(state: AppState) {
    let pool = state.pool();
    let takes_payments = state.extension::<ws_payments::PaymentService>().is_some();
    let counter = IdentityDirectory::new();
    let mut interval = tokio::time::interval(CLOSE_MONTH_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        let now = ws_costs::Clock::now(&ws_costs::SystemClock);
        match ws_costs::close_month(pool, &counter, &MediaRecords, now).await {
            Ok(ws_costs::Closing::Closed { month, accounts }) => {
                info!(%month, accounts, "cost month closed");
            }
            Ok(ws_costs::Closing::Already) => {}
            Err(err) => warn!(
                error = %ws_core::loggable_database_error(&err),
                "closing the cost month failed"
            ),
        }
        if takes_payments {
            settle_payments(pool).await;
        }
    }
}

/// Settles what is due of the payments. What fails waits for the next try.
async fn settle_payments(pool: &PgPool) {
    loop {
        match ws_costs::settle_payments(pool, &ws_payments::LedgerTotals).await {
            Ok(Some(settled)) => info!(?settled, "payments settled"),
            Ok(None) => return,
            Err(err) => {
                let error = ws_core::loggable_database_error(&err);
                warn!(%error, "settling the payments failed");
                return;
            }
        }
    }
}

/// Closes the pool, waiting at most [`POOL_CLOSE_TIMEOUT`].
async fn close_pool(pool: &sqlx::PgPool) {
    if tokio::time::timeout(POOL_CLOSE_TIMEOUT, pool.close())
        .await
        .is_err()
    {
        warn!("database pool did not close in time");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every built-in top-level path segment is in [`RESERVED_NAMES`], so
    /// the list cannot fall behind the routes.
    #[test]
    fn reserved_names_cover_every_built_in_route() {
        let doc = openapi(&ModuleRegistry::new()).unwrap_or_else(|err| panic!("{err}"));
        let mut segments: Vec<String> = doc
            .paths
            .paths
            .keys()
            .filter_map(|path| path.split('/').nth(1).map(str::to_owned))
            .chain([OPENAPI_PATH, ROBOTS_PATH].map(|path| path.trim_start_matches('/').to_owned()))
            .collect();
        segments.sort_unstable();
        let mut reserved = RESERVED_NAMES.map(str::to_owned).to_vec();
        reserved.sort_unstable();
        assert_eq!(segments, reserved);
    }

    /// The files under `dir` that make slots for fetches, tests left out, each
    /// as often as it does.
    fn slot_makers(dir: &std::path::Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap_or_else(|err| panic!("{err}")) {
            let path = entry.unwrap_or_else(|err| panic!("{err}")).path();
            if path.is_dir() && !path.ends_with("tests") {
                slot_makers(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{err}"));
                let file = path.to_string_lossy();
                found.extend(
                    text.matches("Slots::new(")
                        .map(|_| file.clone().into_owned()),
                );
            }
        }
    }

    /// systemd takes a connection for each fetch that the slots of the hub's
    /// modules let through. Each call that makes slots stands here once, and the
    /// number is the sum of a file: a new call fails until it is in both.
    #[test]
    fn the_fetch_socket_takes_every_fetch_of_the_hub() {
        const SOCKET: &str = include_str!("../../../deploy/files/ws-fetch.socket");
        let calls = [
            "media/src/nodes.rs",
            "media/src/nodes.rs",
            "media/src/relay.rs",
            "media/src/relay.rs",
            "organisations/src/verification.rs",
        ];
        let sums = [
            ws_media::NODE_FETCHES,
            ws_media::RELAY_FETCHES,
            ws_organisations::WEBSITE_FETCHES,
            // Made by ws-worker, which shares the socket.
            ws_web_push::DISTRIBUTOR_FETCHES,
        ];
        let modules = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/modules");
        let mut found = Vec::new();
        slot_makers(&modules, &mut found);
        found.sort_unstable();
        let root = modules.to_string_lossy();
        let expected = calls.map(|file| format!("{root}/{file}"));
        assert_eq!(found, expected);
        let taken = SOCKET
            .lines()
            .find_map(|line| line.strip_prefix("MaxConnections="))
            .and_then(|most| most.parse().ok());
        let slots: u32 = sums.iter().sum();
        assert!(taken > Some(slots), "{taken:?} connections, {slots} slots");
    }
}
