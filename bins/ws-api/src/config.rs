//! The API server's settings.
//!
//! Besides the shared settings in [`CommonConfig`]:
//!
//! | Variable | Default | Meaning |
//! |---|---|---|
//! | `WS_HUB_ROOT_KEY_FILE` | required | The file with the hub root public key, 2593 bytes as `ws-rootkey generate` writes it. See [`Config::root_key`] |
//! | `WS_HUB_KEY_CERTIFICATES` | required | One regular certificate file or a directory of regular certificate files. See [`Config::certificates`] |
//! | `WS_HUB_MEDIA_KEY_SEED` | required | The secret seed of the hub media key, 64 lowercase hex digits. See [`Config::media_key`] |
//! | `WS_HUB_DIRECTORY_KEY_SEED` | required | The secret seed of the hub directory key, 64 lowercase hex digits. See [`Config::directory_key`] |
//! | `WS_HUB_GRANT_KEY_SEED` | unset; required with hosted storage | The secret seed of the hub grant key, 64 lowercase hex digits. See [`Config::grant_key`] |
//! | `WS_HUB_FRANKING_KEY` | required | The secret key that tags encrypted messages, 64 lowercase hex digits. See [`Config::franking_keys`] |
//! | `WS_HUB_RETIRED_FRANKING_KEYS` | unset | The franking keys before it, separated by commas. Secret. See [`Config::franking_keys`] |
//! | `WS_DIRECTORY_PROVIDERS_FILE` | unset: no provider | The storage providers the directory answers for. See [`Config::providers`] |
//! | `WS_AVIF_SOCKET` | unset: smaller versions of photos are JPEG | The Unix socket of the process that encodes AVIF. Needs `WS_AVIF_DECODER_SOCKET`. See [`Config::avif`] |
//! | `WS_AVIF_DECODER_SOCKET` | unset: the hub takes no photo as AVIF | The Unix socket of the process that decodes AVIF. See [`Config::avif_decoder`] |
//! | `WS_FETCH_SOCKET` | unset: the hub fetches itself | The Unix socket of the fetch process. See [`Config::egress`] |
//! | `WS_API_LEGAL_TEXTS_DIR` | required | The folder with the operator's legal texts, or `none`. See [`Config::legal_texts`] |
//! | `WS_API_SIGN_UP` | `invited` | Who can create an account: `everybody`, `invited` or `nobody`. See [`Config::sign_up`] |
//! | `WS_API_VIDEO_STORIES` | `off` | Whether the hub takes a video as a story: `on` or `off`. See [`Config::video_stories`] |
//! | `WS_API_HOSTING_PROVIDER`, `WS_API_HOSTING_ENERGY_URL` | unset | Where the platform runs, for the public cost page. See [`Config::stated`] |
//! | `WS_API_STORED_GB_MONTH_PRICE`, `WS_API_SERVED_GB_PRICE` | unset | What storage and traffic cost, for the estimate of what an account costs. See [`Config::stated`] |
//! | `WS_API_SERVERS_WATTS`, `WS_API_STORED_TB_MONTH_WATT_HOURS` | unset | How much electricity the servers and a stored terabyte take, as ranges. See [`Config::stated`] |
//! | `WS_API_MEDIA_RELAY` | `off` | Whether the hub brings photos from people's own computers to viewers: `on` or `off`. See [`Config::media_relay`] |
//! | `WS_API_STORAGE_NODES` | `off` | Whether people connect computers of their own for their photos: `on` or `off`. See [`Config::storage_nodes`] |
//! | `WS_API_AUDIENCE` | the key id of the hub root key | If set, it must equal the key id of the hub root key, 64 lowercase hex digits |
//! | `WS_API_ADDR` | `127.0.0.1:8080` | Socket address to listen on |
//! | `WS_API_BODY_LIMIT_BYTES` | 2097152 (2 MiB) | Largest request body, 1 to 1073741824. See [`Limits::body_limit`] |
//! | `WS_API_REQUEST_TIMEOUT_SECS` | 30 | Time limit per request, 1 to 3600 |
//! | `WS_API_SHUTDOWN_TIMEOUT_SECS` | 20 | Time in-flight requests get to finish on shutdown, 1 to 3600 |
//! | `WS_API_TRUSTED_PROXY_HOPS` | 0 | How many proxies in front of the hub append to `X-Forwarded-For`, 0 to 16. See [`RateLimits::trusted_proxy_hops`] |
//! | `WS_API_RATE_LIMIT_MAX_KEYS` | 100000 | Most keys each rate limit table tracks, 1000 to 10000000. See [`RateLimits::max_keys`] |
//! | `WS_API_RATE_LIMIT_MESSAGING_KIB` | 32768/86400 | The KiB an account may put into the queues of encrypted groups, or `off`. See [`RateLimits::messaging`] |
//! | `WS_API_RATE_LIMIT_<CLASS>` | per class | The budgets of one rate limit class, such as `client=6000/60,account=10/600`, or `off`. See [`RateLimits`] |
//! | `WS_STAFF_FIRST_OWNER_KEY` | unset | The staff key of the first owner. See [`Config::first_owner`] |
//! | `WS_WEB_PUSH_KEY`, `WS_WEB_PUSH_CONTACT` | unset: no push to browsers and none through distributors | The key and the contact that the push services of browsers and the distributors of Android phones know the hub by. See [`Config::push`] |
//! | `WS_APPLE_PUSH_KEY`, `WS_APPLE_PUSH_KEY_ID`, `WS_APPLE_PUSH_TEAM_ID`, `WS_APPLE_PUSH_TOPIC`, `WS_APPLE_PUSH_ENVIRONMENT` | unset: no push to iPhones | The key Apple gives the operator, and what it is for. See [`Config::push`] |
//! | `WS_GOOGLE_PUSH_SERVICE_ACCOUNT` | unset: no push through Google | The key file of a Google service account. See [`Config::push`] |
//! | `WS_HUB_EMAIL_KEY` | unset: no email addresses | The key of the email addresses of accounts, 64 lowercase hex digits. Secret. See [`Config::email_key`] |
//! | `WS_STRIPE_KEY`, `WS_STRIPE_WEBHOOK_SECRETS`, `WS_STRIPE_LIVE`, `WS_PAYMENTS_APP_URL` | unset: no payments | The payment provider. See [`Config::payments`] |
//! | `WS_PAYMENTS_ALSO` | unset: none | What is open besides one gift to a person. See [`Config::payments`] |
//! | `WS_OPEN_VOICES`, `WS_OPEN_PROJECTS`, `WS_OPEN_PAID_WORK` | `off` | The closed parts of the product. See [`Config::open_parts`] |
//! | `WS_PAYMENTS_GIVER_CAP_CENTS`, `WS_PAYMENTS_RECIPIENT_CAP_CENTS`, `WS_PAYMENTS_RESERVE_CENTS`, `WS_PAYMENTS_PAYOUT_FROM_CENTS` | 25000, 100000, 50000, 2500 | The limits of payments. See [`Config::payments`] |
//! | `WS_SHIELD_USER`, `WS_SHIELD_PASSWORD` | unset: no list is asked | The access to a list of known pictures of child abuse. See [`Config::shield`] |

//!
//! Hosted storage, see [`HostedConfig`]. With none of the twelve settings
//! below set, hosted storage is off. With any of them set, the first three
//! and `WS_HUB_GRANT_KEY_SEED` are required, and the server refuses to
//! start, names the first missing one and lists all four. The hub grant
//! key signs the grants and leases of hosted storage, so it needs a
//! certificate for the grant role like the other working keys, see
//! [`crate::hosted::check_hub_keys`].
//!
//! | Variable | Default | Meaning |
//! |---|---|---|
//! | `WS_STORAGE_DIR` | none | The directory of the provider's filesystem backend |
//! | `WS_STORAGE_PROVIDER_ID` | none | The provider id, 64 lowercase hex digits |
//! | `WS_STORAGE_BASE_URL` | none | The provider's public base URL. Must be an HTTP or HTTPS base URL ending in `/hosted-storage`, without credentials, a query, a fragment or a trailing slash |
//! | `WS_HUB_RETIRED_GRANT_KEY` | none | The ML-DSA-65 verification key of the hub grant key before the last rotation, as `ws-api --print-grant-key` printed it: base64url without padding. Public. With `WS_HUB_GRANT_KEY_ROTATED_AT`, or neither. A certificate must retire it at that time |
//! | `WS_HUB_GRANT_KEY_ROTATED_AT` | none | When the retired grant key stopped signing, seconds since the Unix epoch, not in the future |
//! | `WS_STORAGE_MAX_ACCOUNT_BYTES` | 10737418240 (10 GiB) | The most bytes one account may store, 1 to 2^50 |
//! | `WS_STORAGE_MAX_UPLOADS` | 8 | The most uploads one account may run at once, 1 to 1024 |
//! | `WS_STORAGE_SWEEP_INTERVAL_SECS` | 300 | How often the provider sweeps, 1 to 600 |
//! | `WS_STORAGE_METER_INTERVAL_SECS` | 300 | How often the provider hands its usage to the costs module, 1 to 3600 |
//! | `WS_STORAGE_METER_LOCK_TIMEOUT_MS` | 3000 | How long a metering step may hold the standings of the accounts it charges, 100 to 4000: one second below the 5000 an account deletion waits for a lock |
//! | `WS_STORAGE_METER_READ_TIMEOUT_MS` | 30000 | How long a metering step may read the provider's holds, 100 to 600000 |
//! | `WS_MEDIA_LEASE_DAYS` | 7 | The lease term of a manifest without an expiry time, 2 to 365 days |

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::{FrankingKeys, HubMediaKey};
use ws_app::config::{CommonConfig, ConfigError, PushSenders, Vars, egress};
use ws_app::legal::{LEGAL_TEXTS_DIR, LegalTexts};
use ws_app::open_parts::OpenParts;
use ws_app::payments::Payments;
use ws_core::LimitClass;
use ws_costs::{Electricity, Hosting, Stated, UnitPrices};
use ws_crypto::{SIGNING_SEED_LEN, SignatureAlgorithm, SigningKey, SymmetricKey, VerifyingKey};
use ws_directory::{CertificateFile, DirectoryKey, ProviderSetting};
use ws_fetch::Egress;
use ws_identity::{EmailKey, SignUp};
use ws_media::{AvifDecoder, AvifEncoder, GrantKey, Transcoders};
use ws_protocol::identity::Audience;
use ws_protocol::{KeyId, ProviderId, UnixTime, check_base_url};
use ws_shield::Shield;
use ws_stories::VideoStories;
use zeroize::Zeroizing;

/// Limits applied to every request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The largest request body in bytes.
    ///
    /// A request whose `Content-Length` is larger gets 413 before the
    /// handler runs. Without `Content-Length`, the limit applies while the
    /// handler reads the body: reading past it fails with a body error.
    /// axum's buffering extractors, such as `Json` and `Bytes`, turn that
    /// error into 413. A handler that streams the body itself receives
    /// the error and chooses the response. A handler that never reads its
    /// body is not stopped. The limit bounds what the server buffers, and
    /// an unread body is never buffered.
    pub body_limit: usize,
    /// How long a request may take before it gets 503.
    pub request_timeout: Duration,
    /// The rate limits.
    pub rate: RateLimits,
}

impl Default for Limits {
    /// 2 MiB bodies, a 30-second timeout and the default rate limits.
    fn default() -> Self {
        Self {
            body_limit: 2 * 1024 * 1024,
            request_timeout: Duration::from_secs(30),
            rate: RateLimits::default(),
        }
    }
}

/// A budget: a burst of `requests` requests, refilled at `requests` per
/// `per_secs` seconds, so one more request every `per_secs / requests`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quota {
    requests: u32,
    per_secs: u32,
}

impl Quota {
    /// The most requests of one budget, and of a burst.
    pub const MAX_REQUESTS: u32 = 1_000_000;
    /// The longest refill period, one day.
    pub const MAX_PER_SECS: u32 = 86_400;

    /// `requests` per `per_secs` seconds.
    ///
    /// # Errors
    ///
    /// A reason when `requests` is not from 1 to [`Quota::MAX_REQUESTS`]
    /// or `per_secs` not from 1 to [`Quota::MAX_PER_SECS`].
    pub fn new(requests: u32, per_secs: u32) -> Result<Self, String> {
        if !(1..=Self::MAX_REQUESTS).contains(&requests) {
            return Err(format!(
                "has a request count that is not from 1 to {}",
                Self::MAX_REQUESTS
            ));
        }
        if !(1..=Self::MAX_PER_SECS).contains(&per_secs) {
            return Err(format!(
                "has a period that is not from 1 to {} seconds",
                Self::MAX_PER_SECS
            ));
        }
        Ok(Self { requests, per_secs })
    }

    /// The burst, and the requests per period.
    pub fn requests(&self) -> u32 {
        self.requests
    }

    /// The period in seconds.
    pub fn per_secs(&self) -> u32 {
        self.per_secs
    }

    /// The time one request adds to the bucket, in nanoseconds, rounded
    /// up, so the limiter never admits more than the quota says.
    pub fn interval_nanos(&self) -> u64 {
        (u64::from(self.per_secs) * 1_000_000_000).div_ceil(u64::from(self.requests))
    }

    /// How much time the bucket may hold: the whole burst.
    pub fn tolerance_nanos(&self) -> u64 {
        self.interval_nanos() * u64::from(self.requests)
    }

    /// This quota with `factor` times the requests in the same period: a
    /// burst `factor` times as large, refilled `factor` times as fast.
    #[must_use]
    pub fn times(self, factor: u32) -> Self {
        Self {
            requests: self.requests.saturating_mul(factor),
            per_secs: self.per_secs,
        }
    }

    /// This quota with one part in `parts` of its requests, at least one, in
    /// the same period.
    #[must_use]
    pub fn part(self, parts: u32) -> Self {
        Self {
            requests: self.requests.checked_div(parts).unwrap_or(0).max(1),
            per_secs: self.per_secs,
        }
    }

    const fn of(requests: u32, per_secs: u32) -> Self {
        Self { requests, per_secs }
    }
}

impl std::fmt::Display for Quota {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.requests, self.per_secs)
    }
}

/// The budgets of one class: per client and per account, each `None` when
/// off. The account budget applies only to routes that verify a signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassLimits {
    /// The budget of each client address, checked before any other work.
    pub client: Option<Quota>,
    /// The budget of each account, or of each device key in a class with
    /// [`LimitClass::counts_device_keys`], checked after the signature
    /// verified.
    pub account: Option<Quota>,
}

/// The rate limits of the hub. The section "Rate limits" of the root
/// README says why each class has its numbers.
///
/// `WS_API_RATE_LIMIT_<CLASS>` sets the budgets of one class, with the
/// class name in upper case, such as `WS_API_RATE_LIMIT_PROFILE_WRITE`.
/// The value lists `client=` and `account=` budgets separated by a comma,
/// each `<requests>/<seconds>` or `off`: `client=60/600,account=10/600`.
/// A budget the value leaves out keeps its default. A plain `off` turns
/// both budgets of the class off. An `account=` budget other than `off`
/// for a class whose routes never spend one, see
/// [`LimitClass::has_account_budget`], stops the start. A class with
/// [`LimitClass::counts_device_keys`] takes `device=` in place of `account=`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimits {
    /// `WS_API_TRUSTED_PROXY_HOPS`: how many proxies in front of the hub
    /// each append the address they got the connection from to
    /// `X-Forwarded-For`. 0, the default, ignores the header and limits
    /// by the peer address. See [`crate::rate_limit::client_key`].
    pub trusted_proxy_hops: u8,
    /// `WS_API_RATE_LIMIT_MAX_KEYS`: the most keys each of the three tables,
    /// clients, accounts and the bytes of accounts, tracks. A key is one class
    /// for one client or account, one group an account sends messages to, or
    /// one account. See [`crate::rate_limit::Table`] for what happens when a
    /// table is full.
    pub max_keys: usize,
    /// `WS_API_RATE_LIMIT_MESSAGING_KIB`: how much each account may send
    /// into encrypted groups, in KiB of the bodies of its messages, commits
    /// and new groups together, or `None` for `off`. It bounds what one
    /// account makes the hub keep.
    pub messaging: Option<Quota>,
    classes: [ClassLimits; LimitClass::COUNT],
}

impl RateLimits {
    /// Default for `WS_API_RATE_LIMIT_MAX_KEYS`.
    pub const DEFAULT_MAX_KEYS: usize = 100_000;

    /// Default for `WS_API_RATE_LIMIT_MESSAGING_KIB`: 32 MiB, and as much
    /// again over a day.
    pub const DEFAULT_MESSAGING: Quota = Quota::of(32 * 1024, 86_400);

    /// The budgets of `class`.
    pub fn class(&self, class: LimitClass) -> ClassLimits {
        self.classes[class.index()]
    }

    /// These limits with `limits` for `class`.
    #[must_use]
    pub fn with_class(mut self, class: LimitClass, limits: ClassLimits) -> Self {
        self.classes[class.index()] = limits;
        self
    }

    /// Limits that turn every budget off, for tests that send many
    /// requests from one place.
    pub fn off() -> Self {
        Self {
            classes: [ClassLimits {
                client: None,
                account: None,
            }; LimitClass::COUNT],
            messaging: None,
            ..Self::default()
        }
    }

    fn from_vars(vars: &Vars<'_>) -> Result<Self, ConfigError> {
        let limits = Self {
            trusted_proxy_hops: vars.integer(TRUSTED_PROXY_HOPS, 0, 0..=16)?,
            max_keys: vars.integer(
                RATE_LIMIT_MAX_KEYS,
                Self::DEFAULT_MAX_KEYS,
                1000..=10_000_000,
            )?,
            messaging: vars.parse(
                RATE_LIMIT_MESSAGING,
                Some(Self::DEFAULT_MESSAGING),
                |value| parse_budget(value, "is not off or a budget such as 32768/86400"),
            )?,
            ..Self::default()
        };
        limits.read_classes(vars)
    }

    /// These limits with the `WS_API_RATE_LIMIT_<CLASS>` settings of
    /// `vars` over them. A class without a setting keeps its budgets.
    ///
    /// # Errors
    ///
    /// A [`ConfigError`] that names the first setting that is not valid.
    pub fn read_classes(mut self, vars: &Vars<'_>) -> Result<Self, ConfigError> {
        for &class in LimitClass::ALL {
            let current = self.class(class);
            let read = vars.parse(class_var(class), current, |value| {
                parse_class_limits(value, current, class)
            })?;
            self = self.with_class(class, read);
        }
        Ok(self)
    }
}

const TRUSTED_PROXY_HOPS: &str = "WS_API_TRUSTED_PROXY_HOPS";
const RATE_LIMIT_MAX_KEYS: &str = "WS_API_RATE_LIMIT_MAX_KEYS";
const RATE_LIMIT_MESSAGING: &str = "WS_API_RATE_LIMIT_MESSAGING_KIB";

/// The setting of `class`.
pub fn class_var(class: LimitClass) -> &'static str {
    match class {
        LimitClass::Health => "WS_API_RATE_LIMIT_HEALTH",
        LimitClass::Other => "WS_API_RATE_LIMIT_OTHER",
        LimitClass::Preflight => "WS_API_RATE_LIMIT_PREFLIGHT",
        LimitClass::AccountCreation => "WS_API_RATE_LIMIT_ACCOUNT_CREATION",
        LimitClass::DeviceKeys => "WS_API_RATE_LIMIT_DEVICE_KEYS",
        LimitClass::OwnKeys => "WS_API_RATE_LIMIT_OWN_KEYS",
        LimitClass::AccountDeletion => "WS_API_RATE_LIMIT_ACCOUNT_DELETION",
        LimitClass::ApprovalBox => "WS_API_RATE_LIMIT_APPROVAL_BOX",
        LimitClass::ApprovalRead => "WS_API_RATE_LIMIT_APPROVAL_READ",
        LimitClass::AccountExport => "WS_API_RATE_LIMIT_ACCOUNT_EXPORT",
        LimitClass::HandleLookup => "WS_API_RATE_LIMIT_HANDLE_LOOKUP",
        LimitClass::ProfileWrite => "WS_API_RATE_LIMIT_PROFILE_WRITE",
        LimitClass::AccountRead => "WS_API_RATE_LIMIT_ACCOUNT_READ",
        LimitClass::PushTarget => "WS_API_RATE_LIMIT_PUSH_TARGET",
        LimitClass::Follow => "WS_API_RATE_LIMIT_FOLLOW",
        LimitClass::Block => "WS_API_RATE_LIMIT_BLOCK",
        LimitClass::Like => "WS_API_RATE_LIMIT_LIKE",
        LimitClass::View => "WS_API_RATE_LIMIT_VIEW",
        LimitClass::PostWrite => "WS_API_RATE_LIMIT_POST_WRITE",
        LimitClass::PostRead => "WS_API_RATE_LIMIT_POST_READ",
        LimitClass::PictureRead => "WS_API_RATE_LIMIT_PICTURE_READ",
        LimitClass::Feed => "WS_API_RATE_LIMIT_FEED",
        LimitClass::KeyDirectory => "WS_API_RATE_LIMIT_KEY_DIRECTORY",
        LimitClass::MediaGrant => "WS_API_RATE_LIMIT_MEDIA_GRANT",
        LimitClass::MediaManifest => "WS_API_RATE_LIMIT_MEDIA_MANIFEST",
        LimitClass::MediaRelay => "WS_API_RATE_LIMIT_MEDIA_RELAY",
        LimitClass::CostRead => "WS_API_RATE_LIMIT_COST_READ",
        LimitClass::LegalRead => "WS_API_RATE_LIMIT_LEGAL_READ",
        LimitClass::CommentWrite => "WS_API_RATE_LIMIT_COMMENT_WRITE",
        LimitClass::CommentHide => "WS_API_RATE_LIMIT_COMMENT_HIDE",
        LimitClass::Staff => "WS_API_RATE_LIMIT_STAFF",
        LimitClass::Report => "WS_API_RATE_LIMIT_REPORT",
        LimitClass::OpenReport => "WS_API_RATE_LIMIT_OPEN_REPORT",
        LimitClass::ProfileSearch => "WS_API_RATE_LIMIT_PROFILE_SEARCH",
        LimitClass::PostSearch => "WS_API_RATE_LIMIT_POST_SEARCH",
        LimitClass::OrganisationWrite => "WS_API_RATE_LIMIT_ORGANISATION_WRITE",
        LimitClass::WebsiteCheck => "WS_API_RATE_LIMIT_WEBSITE_CHECK",
        LimitClass::ProjectWrite => "WS_API_RATE_LIMIT_PROJECT_WRITE",
        LimitClass::InvitationWrite => "WS_API_RATE_LIMIT_INVITATION_WRITE",
        LimitClass::KeyPackagePublish => "WS_API_RATE_LIMIT_KEY_PACKAGE_PUBLISH",
        LimitClass::KeyPackageFetch => "WS_API_RATE_LIMIT_KEY_PACKAGE_FETCH",
        LimitClass::PaymentSetup => "WS_API_RATE_LIMIT_PAYMENT_SETUP",
        LimitClass::SupportWrite => "WS_API_RATE_LIMIT_SUPPORT_WRITE",
        LimitClass::GroupCreate => "WS_API_RATE_LIMIT_GROUP_CREATE",
        LimitClass::GroupCommit => "WS_API_RATE_LIMIT_GROUP_COMMIT",
        LimitClass::MessageSend => "WS_API_RATE_LIMIT_MESSAGE_SEND",
        LimitClass::MessageQueue => "WS_API_RATE_LIMIT_MESSAGE_QUEUE",
        LimitClass::PaymentWebhook => "WS_API_RATE_LIMIT_PAYMENT_WEBHOOK",
    }
}

/// The default budgets of `class`. The section "Rate limits" of the root
/// README gives the reason for each.
pub const fn default_class_limits(class: LimitClass) -> ClassLimits {
    // On signed routes the client budget only keeps signature checks
    // cheap, and the account budget limits each user.
    const SIGNED: Option<Quota> = Some(Quota::of(6000, 60));
    let (client, account) = match class {
        LimitClass::Health => (None, None),
        LimitClass::Other => (Some(Quota::of(600, 60)), None),
        LimitClass::Preflight => (Some(Quota::of(6000, 60)), None),
        LimitClass::AccountCreation => (Some(Quota::of(100, 600)), None),
        LimitClass::DeviceKeys => (SIGNED, Some(Quota::of(10, 3600))),
        LimitClass::OwnKeys => (SIGNED, Some(Quota::of(60, 60))),
        LimitClass::ApprovalBox => (Some(Quota::of(600, 600)), None),
        LimitClass::ApprovalRead => (Some(Quota::of(6000, 60)), None),
        LimitClass::AccountDeletion => (SIGNED, None),
        LimitClass::AccountExport => (SIGNED, Some(Quota::of(3, 3600))),
        LimitClass::HandleLookup => (Some(Quota::of(3000, 60)), None),
        LimitClass::ProfileWrite => (SIGNED, Some(Quota::of(10, 600))),
        LimitClass::AccountRead => (SIGNED, Some(Quota::of(120, 60))),
        LimitClass::PushTarget => (SIGNED, Some(Quota::of(20, 3600))),
        LimitClass::Follow => (SIGNED, Some(Quota::of(60, 600))),
        LimitClass::Block => (SIGNED, Some(Quota::of(60, 600))),
        LimitClass::Like => (SIGNED, Some(Quota::of(120, 600))),
        LimitClass::View => (SIGNED, Some(Quota::of(300, 600))),
        LimitClass::PostWrite => (SIGNED, Some(Quota::of(30, 600))),
        LimitClass::PostRead => (Some(Quota::of(6000, 60)), None),
        LimitClass::PictureRead => (Some(Quota::of(12_000, 60)), None),
        LimitClass::Feed => (SIGNED, Some(Quota::of(60, 60))),
        LimitClass::KeyDirectory => (Some(Quota::of(6000, 60)), None),
        LimitClass::MediaGrant => (SIGNED, Some(Quota::of(120, 600))),
        LimitClass::MediaManifest => (SIGNED, Some(Quota::of(30, 600))),
        LimitClass::MediaRelay => (Some(Quota::of(1200, 60)), Some(Quota::of(300, 60))),
        LimitClass::CostRead => (Some(Quota::of(600, 60)), None),
        LimitClass::LegalRead => (Some(Quota::of(600, 60)), None),
        LimitClass::CommentWrite => (SIGNED, Some(Quota::of(20, 600))),
        LimitClass::CommentHide => (SIGNED, Some(Quota::of(120, 600))),
        LimitClass::Staff => (Some(Quota::of(600, 60)), None),
        LimitClass::Report => (SIGNED, Some(Quota::of(10, 3600))),
        LimitClass::OpenReport => (Some(Quota::of(10, 3600)), None),
        LimitClass::ProfileSearch => (Some(Quota::of(600, 60)), None),
        LimitClass::PostSearch => (Some(Quota::of(300, 60)), None),
        LimitClass::OrganisationWrite => (SIGNED, Some(Quota::of(10, 600))),
        LimitClass::WebsiteCheck => (SIGNED, Some(Quota::of(10, 600))),
        LimitClass::ProjectWrite => (SIGNED, Some(Quota::of(10, 600))),
        LimitClass::InvitationWrite => (SIGNED, Some(Quota::of(60, 600))),
        LimitClass::KeyPackagePublish => (SIGNED, Some(Quota::of(100, 3600))),
        LimitClass::KeyPackageFetch => (SIGNED, Some(Quota::of(50, 3600))),
        LimitClass::PaymentSetup => (SIGNED, Some(Quota::of(10, 600))),
        LimitClass::SupportWrite => (SIGNED, Some(Quota::of(10, 600))),
        LimitClass::GroupCreate => (SIGNED, Some(Quota::of(10, 3600))),
        LimitClass::GroupCommit => (SIGNED, Some(Quota::of(10, 60))),
        LimitClass::MessageSend => (SIGNED, Some(Quota::of(300, 60))),
        LimitClass::MessageQueue => (SIGNED, Some(Quota::of(240, 60))),
        LimitClass::PaymentWebhook => (Some(Quota::of(6000, 60)), None),
    };
    ClassLimits { client, account }
}

impl Default for RateLimits {
    fn default() -> Self {
        let mut classes = [ClassLimits {
            client: None,
            account: None,
        }; LimitClass::COUNT];
        for &class in LimitClass::ALL {
            classes[class.index()] = default_class_limits(class);
        }
        Self {
            trusted_proxy_hops: 0,
            max_keys: Self::DEFAULT_MAX_KEYS,
            messaging: Some(Self::DEFAULT_MESSAGING),
            classes,
        }
    }
}

/// Parses one budget, `<count>/<seconds>` or `off`. `shape` is the error for
/// anything else.
fn parse_budget(value: &str, shape: &str) -> Result<Option<Quota>, String> {
    if value.trim() == "off" {
        return Ok(None);
    }
    let (count, per) = value.split_once('/').ok_or(shape)?;
    let count = count.trim().parse().map_err(|_| shape.to_owned())?;
    let per = per.trim().parse().map_err(|_| shape.to_owned())?;
    Quota::new(count, per).map(Some)
}

/// Parses the value of a `WS_API_RATE_LIMIT_<CLASS>` setting of `class`
/// over `default`. A plain `off` turns both budgets off.
fn parse_class_limits(
    value: &str,
    default: ClassLimits,
    class: LimitClass,
) -> Result<ClassLimits, String> {
    const SHAPE: &str = "is not off or a list such as client=60/600,account=10/600, where \
                         each budget is <requests>/<seconds> or off";
    if value.trim() == "off" {
        return Ok(ClassLimits {
            client: None,
            account: None,
        });
    }
    let signer = match class.counts_device_keys() {
        true => "device",
        false => "account",
    };
    let mut limits = default;
    let (mut client, mut account) = (false, false);
    for part in value.split(',') {
        let (scope, budget) = part.trim().split_once('=').ok_or(SHAPE)?;
        let budget = parse_budget(budget, SHAPE)?;
        let seen = match scope.trim() {
            "client" => {
                limits.client = budget;
                &mut client
            }
            name if name == signer => {
                limits.account = budget;
                &mut account
            }
            _ => return Err(SHAPE.to_owned()),
        };
        if std::mem::replace(seen, true) {
            return Err("names a budget twice".to_owned());
        }
    }
    if limits.account.is_some() && !class.has_account_budget() {
        return Err(format!(
            "sets an account budget, but no route of the class {class} spends one; use \
             client= only"
        ));
    }
    Ok(limits)
}

/// Everything the API server reads from the environment, and the files
/// its settings name.
#[derive(Debug)]
pub struct Config {
    /// The settings shared with the worker.
    pub common: CommonConfig,
    /// The audience that signed requests must name: the key id of the hub
    /// root key (section 10.2 of `docs/protocol/identity.md`), computed
    /// from [`root_key`](Self::root_key). `WS_API_AUDIENCE` may name it
    /// too, and the server refuses to start if it names another.
    pub audience: Audience,
    /// `WS_HUB_ROOT_KEY_FILE`: the hub root public key, from a file of
    /// exactly the 2593 bytes of the encoded ML-DSA-87 verifying key, as
    /// `ws-rootkey generate` writes it. Required. The hub holds only the
    /// public key: the root key signs certificates offline (section 6.3 of
    /// `docs/protocol/directory.md`).
    pub root_key: VerifyingKey,
    /// `WS_HUB_KEY_CERTIFICATES`: the hub key certificates the root key
    /// signed, as envelope files. Use one regular certificate file or a directory of regular certificate files. The loader skips hidden entries and subdirectories and rejects other non-hidden entries.
    /// Symbolic links are followed. Each file is at most
    /// [`ws_protocol::limits::MAX_ENVELOPE_LEN`] bytes. Required. They are
    /// checked at start with the certificates the hub accepted at earlier
    /// starts, see [`crate::load_hub_keys`], and served at
    /// `/directory/hub-keys`.
    pub certificates: Vec<CertificateFile>,
    /// `WS_HUB_MEDIA_KEY_SEED`: the 32-byte seed of the hub media key, the
    /// ML-DSA-65 key that signs publication records (section 12.5 of
    /// `docs/protocol/posts.md`), as 64 lowercase hex digits. Required:
    /// the hub signs every published post with it. Whoever knows the seed
    /// can sign records in the hub's name, so keep it in a secret store and
    /// never in a file in the repository. `Debug` shows only the key id.
    ///
    /// To rotate the key, start the hub with a new seed and a certificate
    /// for it. The posts module keeps every key that signed a stored record
    /// in its own table.
    pub media_key: HubMediaKey,
    /// `WS_HUB_DIRECTORY_KEY_SEED`: the 32-byte seed of the hub directory
    /// key, the ML-DSA-65 key that signs the directory's answers (section
    /// 6.1 of `docs/protocol/directory.md`), as 64 lowercase hex digits.
    /// Required. A secret like the media key seed. `Debug` shows only the
    /// key id.
    pub directory_key: DirectoryKey,
    /// `WS_HUB_GRANT_KEY_SEED`: the verifying key of the hub grant key, the
    /// ML-DSA-65 key that signs upload grants, leases and delist pages
    /// (section 3 of `docs/protocol/storage.md`), from its 32-byte seed as
    /// 64 lowercase hex digits. Optional without hosted storage, required
    /// with it. When it is set, the server checks at start that a
    /// certificate lets it sign, as for the other working keys. Hosted
    /// storage signs with the same key, see [`HostedConfig::grant_key`].
    pub grant_key: Option<VerifyingKey>,
    /// `WS_HUB_FRANKING_KEY` and `WS_HUB_RETIRED_FRANKING_KEYS`: the 32-byte
    /// key that tags encrypted messages (section 12.2 of
    /// `docs/protocol/messaging.md`), and the keys before it, whose tags the
    /// hub still accepts. Each is 64 lowercase hex digits. The first is
    /// required: a message taken without a tag can never be reported.
    /// Whoever knows one can make a tag for any sender. `Debug` shows none.
    pub franking_keys: FrankingKeys,
    /// `WS_DIRECTORY_PROVIDERS_FILE`: the storage providers the directory
    /// answers for, from a JSON file, see [`ws_directory::parse_providers`].
    /// Unset: the directory answers for no provider.
    pub providers: Vec<ProviderSetting>,
    /// `WS_FETCH_SOCKET`: the socket of the process that fetches from the
    /// addresses strangers name, see [`ws_fetch`]. `ws-worker` reads it too,
    /// for the servers of distributors. Unset: this process does,
    /// and nothing but its own check keeps it off the private network.
    pub egress: Egress,
    /// `WS_AVIF_SOCKET`: the socket of the process that encodes the smaller
    /// versions of photos as AVIF, see [`AvifEncoder`]. Unset, or without
    /// `avif_decoder`, which shows what it wrote: this process makes them JPEG,
    /// which takes about half as many bytes again.
    pub avif: Option<AvifEncoder>,
    /// `WS_AVIF_DECODER_SOCKET`: the socket of the process that decodes the
    /// photos that come as AVIF, and the versions that the hub has encoded, see
    /// [`AvifDecoder`]. Unset: the hub refuses
    /// them with `media_type_not_supported`.
    pub avif_decoder: Option<AvifDecoder>,
    /// `WS_API_LEGAL_TEXTS_DIR`: the operator's legal texts, see
    /// [`ws_app::legal`]. `none`: this hub publishes none. An operator writes
    /// that word, so nobody opens a hub to people by forgetting the texts.
    pub legal_texts: Option<LegalTexts>,
    /// `WS_API_SIGN_UP`: who can create an account. Only people with an
    /// invitation, unless the operator says otherwise: a hub that forgot
    /// the setting takes no crowd, and can still let people in.
    pub sign_up: SignUp,
    /// `WS_API_VIDEO_STORIES`: whether the hub takes a video as a story. Not
    /// unless the operator says so: the apps that show one must be out first.
    pub video_stories: VideoStories,
    /// `WS_API_HOSTING_PROVIDER` with `WS_API_HOSTING_ENERGY_URL`,
    /// `WS_API_STORED_GB_MONTH_PRICE` with `WS_API_SERVED_GB_PRICE`, and
    /// `WS_API_SERVERS_WATTS` with `WS_API_STORED_TB_MONTH_WATT_HOURS`: what the
    /// public costs say of the hosting, see [`ws_costs::Stated`]. Each two
    /// belong together, and without them the page says nothing of it.
    pub stated: Stated,
    /// `WS_API_MEDIA_RELAY`: whether viewers get photos from people's own
    /// computers through the hub, which then pays for that traffic. Not unless
    /// the operator says so.
    pub media_relay: bool,
    /// `WS_API_STORAGE_NODES`: whether people connect storage nodes, and their
    /// new photos go there. Not unless the operator says so: hub first, then
    /// the app that shows the way (docs/deploy.md). What is at nodes already
    /// is renewed and served either way.
    pub storage_nodes: bool,
    /// `WS_API_ADDR`: the address to listen on. Port 0 picks a free port.
    pub addr: SocketAddr,
    /// `WS_API_BODY_LIMIT_BYTES`, `WS_API_REQUEST_TIMEOUT_SECS` and the
    /// rate limits, see [`RateLimits`].
    pub limits: Limits,
    /// `WS_API_SHUTDOWN_TIMEOUT_SECS`: after a shutdown signal, how long
    /// in-flight requests get before the server drops them.
    pub shutdown_timeout: Duration,
    /// Hosted storage, or `None` when it is off.
    pub hosted: Option<HostedConfig>,
    /// `WS_STAFF_FIRST_OWNER_KEY`: the staff key of the first owner, as
    /// [`ws_staff::parse_staff_key`] reads it. The hub enrols it at start
    /// while it has no staff member, see [`ws_staff::enrol_first_owner`].
    pub first_owner: Option<VerifyingKey>,
    /// The `WS_WEB_PUSH`, `WS_APPLE_PUSH` and `WS_GOOGLE_PUSH` settings: the
    /// senders of pushes, which here only check where a device registers.
    pub push: PushSenders,
    /// `WS_HUB_EMAIL_KEY`: the key of the email addresses of accounts. Without
    /// it the hub takes none.
    pub email_key: Option<EmailKey>,
    /// The `WS_STRIPE` and `WS_PAYMENTS` settings. Without them the hub takes
    /// no payments.
    pub payments: Payments,
    /// The `WS_OPEN` settings: which closed parts of the product the operator
    /// opened. The worker has to read the same.
    pub open_parts: OpenParts,
    /// `WS_TRANSCODER_URLS`: the servers that make smaller versions of videos.
    /// `None` leaves each video as it was uploaded.
    pub transcoders: Option<Transcoders>,
    /// `WS_SHIELD_USER` and `WS_SHIELD_PASSWORD`: the list of known pictures of
    /// child abuse that the hub asks about each picture in hosted storage. Both
    /// or none, and only with hosted storage. `None` asks nobody.
    pub shield: Option<Shield>,
}

/// The path the hub serves its hosted provider under. The base URL must
/// end in it.
pub const STORAGE_PATH: &str = "/hosted-storage";

/// The settings of hosted storage: the hub's own storage provider, which
/// the server runs in the same process and serves under
/// [`STORAGE_PATH`], and the media module's grants and leases for it.
#[derive(Debug, Clone)]
pub struct HostedConfig {
    /// `WS_STORAGE_DIR`: the directory of the filesystem backend. Only one
    /// process may use a directory at a time, so run one API process per
    /// directory.
    pub dir: PathBuf,
    /// `WS_STORAGE_PROVIDER_ID`: the provider id grants and leases name.
    pub provider_id: ProviderId,
    /// `WS_STORAGE_BASE_URL`: the provider's public base URL, which the
    /// hub hands to apps with each grant. It passes section 3 of
    /// `docs/protocol/storage-http.md` and ends in [`STORAGE_PATH`].
    pub base_url: String,
    /// `WS_HUB_GRANT_KEY_SEED`: the hub grant key, which signs grants and
    /// leases. It is the key of [`Config::grant_key`], read from the same
    /// setting, so the key the directory certifies under the grant role is
    /// the key that signs. Whoever knows the seed can make the provider
    /// store and keep bytes, so keep it in a secret store. It must differ
    /// from the hub media key's seed. `Debug` shows only the key id.
    pub grant_key: GrantKey,
    /// `WS_HUB_RETIRED_GRANT_KEY` and `WS_HUB_GRANT_KEY_ROTATED_AT`: the
    /// verification key of the hub grant key before the last rotation and
    /// when it stopped signing, or `None`. The provider keeps accepting
    /// what it signed through the cut-offs of section 12 of
    /// `docs/protocol/storage.md`, and no longer than its certificates
    /// hold plus the clock skew. The server starts only if a hub key
    /// certificate retires this key at this time, so the cut-offs are the
    /// ones a provider takes from the certificates.
    pub retired_grant_key: Option<RetiredGrantKey>,
    /// `WS_STORAGE_MAX_ACCOUNT_BYTES`, `WS_STORAGE_MAX_UPLOADS` and
    /// `WS_MEDIA_LEASE_DAYS`.
    pub limits: ws_media::Limits,
    /// `WS_STORAGE_SWEEP_INTERVAL_SECS`: how often the provider deletes
    /// the bytes of objects that ended. Section 10.4 asks for deletion
    /// within an hour, so at most ten minutes.
    pub sweep_interval: Duration,
    /// `WS_STORAGE_METER_INTERVAL_SECS`: how often the provider hands the
    /// bytes it stored and served to the costs module. A crash loses the
    /// served bytes counted since the last step that committed: one
    /// interval while steps succeed, more while they fail.
    pub meter_interval: Duration,
    /// `WS_STORAGE_METER_LOCK_TIMEOUT_MS`: how long a metering step may
    /// hold the standings of the accounts it charges, from the moment it
    /// begins to lock them to its commit. At most
    /// [`max_meter_lock_timeout`], so an account deletion never waits for
    /// a step until its own lock timeout passes. See
    /// [`crate::metering::OutboxSink`].
    pub meter_lock_timeout: Duration,
    /// `WS_STORAGE_METER_READ_TIMEOUT_MS`: how long the one statement of a
    /// metering step that reads the provider's holds may run.
    pub meter_read_timeout: Duration,
}

/// The default of `WS_STORAGE_METER_LOCK_TIMEOUT_MS`: 3000 milliseconds.
pub const DEFAULT_METER_LOCK_TIMEOUT: Duration = Duration::from_secs(3);

/// The margin between the longest a metering step may hold account
/// standings and the time an account deletion waits for a lock: one
/// second, for the deletion's own statements and the release of the
/// step's locks after the server ends it.
const DELETION_LOCK_MARGIN: Duration = Duration::from_secs(1);

/// The largest `WS_STORAGE_METER_LOCK_TIMEOUT_MS`: the time an account
/// deletion waits for a lock, five seconds, less one second.
pub fn max_meter_lock_timeout() -> Duration {
    ws_identity::DELETION_LOCK_TIMEOUT.saturating_sub(DELETION_LOCK_MARGIN)
}

/// A hub grant key after a rotation: its verification key and when it
/// stopped signing. The hub signs nothing with it, so it needs no secret.
#[derive(Debug, Clone)]
pub struct RetiredGrantKey {
    /// The ML-DSA-65 verification key the provider verifies with.
    pub key: VerifyingKey,
    /// The retirement time T of section 12: the provider refuses grants
    /// and leases it signed from T plus 3900 seconds, and delist pages
    /// from T plus 900 seconds.
    pub rotated_at: UnixTime,
}

impl Config {
    /// Default for `WS_API_ADDR`. Loopback, so a server started by hand is
    /// not reachable from the network by accident.
    pub const DEFAULT_ADDR: SocketAddr =
        SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 8080);
    /// Default for `WS_API_SHUTDOWN_TIMEOUT_SECS`. Below the 30 seconds most
    /// orchestrators wait before they kill a process.
    pub const DEFAULT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(20);

    /// Reads and checks every setting.
    pub fn from_vars(vars: &Vars<'_>) -> Result<Self, ConfigError> {
        let defaults = Limits::default();
        let seconds = |name, default: Duration| {
            vars.integer(name, default.as_secs(), 1..=3600)
                .map(Duration::from_secs)
        };
        let common = CommonConfig::from_vars(vars)?;
        let root_key = root_key(vars)?;
        let grant_key = grant_key(vars, &root_key)?;
        let audience = audience(vars, &root_key)?;
        let certificates = certificates(vars)?;
        let media_key = media_key(vars, &root_key)?;
        let legal_texts = legal_texts(vars)?;
        let payments = Payments::from_vars(vars, legal_texts.as_ref())?;
        let open_parts = OpenParts::from_vars(vars, &payments)?;
        let hosted = hosted(vars, grant_key.as_ref(), &media_key)?;
        let avif_decoder = vars
            .get("WS_AVIF_DECODER_SOCKET")
            .map(|path| AvifDecoder::new(path.into()));
        Ok(Self {
            common,
            audience,
            certificates,
            directory_key: directory_key(vars, &root_key)?,
            franking_keys: franking_keys(vars, &root_key)?,
            shield: shield(vars, hosted.is_some())?,
            hosted,
            media_key,
            grant_key: grant_key.map(|key| key.verifying_key().clone()),
            providers: providers(vars)?,
            egress: egress(vars),
            avif: vars
                .get("WS_AVIF_SOCKET")
                .zip(avif_decoder.clone())
                .map(|(path, decoder)| AvifEncoder::new(path.into(), decoder)),
            avif_decoder,
            legal_texts,
            sign_up: sign_up(vars)?,
            video_stories: video_stories(vars)?,
            stated: stated(vars)?,
            media_relay: on_or_off(vars, MEDIA_RELAY)?,
            storage_nodes: on_or_off(vars, STORAGE_NODES)?,
            root_key,
            addr: vars.parse("WS_API_ADDR", Self::DEFAULT_ADDR, |value| {
                value
                    .parse()
                    .map_err(|_| "is not a socket address such as 127.0.0.1:8080".to_owned())
            })?,
            limits: Limits {
                body_limit: vars.integer(
                    "WS_API_BODY_LIMIT_BYTES",
                    defaults.body_limit,
                    1..=1024 * 1024 * 1024,
                )?,
                request_timeout: seconds("WS_API_REQUEST_TIMEOUT_SECS", defaults.request_timeout)?,
                rate: RateLimits::from_vars(vars)?,
            },
            shutdown_timeout: seconds(
                "WS_API_SHUTDOWN_TIMEOUT_SECS",
                Self::DEFAULT_SHUTDOWN_TIMEOUT,
            )?,
            first_owner: first_owner(vars)?,
            push: PushSenders::from_vars(vars)?,
            email_key: ws_app::config::email_key(vars)?,
            payments,
            open_parts,
            transcoders: transcoders(vars)?,
        })
    }
}

const TRANSCODER_URLS: &str = "WS_TRANSCODER_URLS";

fn transcoders(vars: &Vars<'_>) -> Result<Option<Transcoders>, ConfigError> {
    vars.get(TRANSCODER_URLS)
        .map(|list| {
            Transcoders::new(list.split(',').map(str::trim)).map_err(|err| ConfigError {
                var: TRANSCODER_URLS,
                reason: format!("one of the addresses, parted by commas, {err}"),
            })
        })
        .transpose()
}

const SHIELD_USER: &str = "WS_SHIELD_USER";
const SHIELD_PASSWORD: &str = "WS_SHIELD_PASSWORD";

/// The list to ask. An operator who sets a part of it, or sets it on a hub
/// that looks at no picture, would believe that it is asked.
fn shield(vars: &Vars<'_>, hosted: bool) -> Result<Option<Shield>, ConfigError> {
    let refused = |var, reason: &str| ConfigError {
        var,
        reason: reason.to_owned(),
    };
    let password = vars.get(SHIELD_PASSWORD).map(Zeroizing::new);
    let (user, password) = match (vars.get(SHIELD_USER), password) {
        (None, None) => return Ok(None),
        (Some(user), Some(password)) => (user, password),
        (Some(_), None) => {
            return Err(refused(
                SHIELD_PASSWORD,
                "is not set, and WS_SHIELD_USER is",
            ));
        }
        (None, Some(_)) => {
            return Err(refused(
                SHIELD_USER,
                "is not set, and WS_SHIELD_PASSWORD is",
            ));
        }
    };
    if !hosted {
        return Err(refused(
            SHIELD_USER,
            "is set, but the hub asks about the pictures in hosted storage, which is off",
        ));
    }
    Shield::new(&user, &password)
        .map(Some)
        .map_err(|err| refused(SHIELD_USER, &err.to_string()))
}

const FIRST_OWNER_KEY: &str = "WS_STAFF_FIRST_OWNER_KEY";

fn first_owner(vars: &Vars<'_>) -> Result<Option<VerifyingKey>, ConfigError> {
    vars.get(FIRST_OWNER_KEY)
        .map(|text| {
            ws_staff::parse_staff_key(&text).ok_or_else(|| ConfigError {
                var: FIRST_OWNER_KEY,
                reason: "is not an ML-DSA-65 verifying key in base64url without padding".to_owned(),
            })
        })
        .transpose()
}

const STORAGE_DIR: &str = "WS_STORAGE_DIR";
const PROVIDER_ID: &str = "WS_STORAGE_PROVIDER_ID";
const BASE_URL: &str = "WS_STORAGE_BASE_URL";
const RETIRED_GRANT_KEY: &str = "WS_HUB_RETIRED_GRANT_KEY";
/// The setting that `WS_HUB_RETIRED_GRANT_KEY` replaced. A hub that finds
/// it refuses to start, so a rotation never runs without the retired key
/// by mistake.
const RETIRED_GRANT_KEY_SEED: &str = "WS_HUB_RETIRED_GRANT_KEY_SEED";
const GRANT_KEY_ROTATED_AT: &str = "WS_HUB_GRANT_KEY_ROTATED_AT";
const MAX_ACCOUNT_BYTES: &str = "WS_STORAGE_MAX_ACCOUNT_BYTES";
const MAX_UPLOADS: &str = "WS_STORAGE_MAX_UPLOADS";
const SWEEP_INTERVAL: &str = "WS_STORAGE_SWEEP_INTERVAL_SECS";
const METER_INTERVAL: &str = "WS_STORAGE_METER_INTERVAL_SECS";
/// The setting that bounds the part of a metering step that holds account
/// standings.
pub const METER_LOCK_TIMEOUT: &str = "WS_STORAGE_METER_LOCK_TIMEOUT_MS";
/// The setting that bounds the read of the holds of a metering step.
pub const METER_READ_TIMEOUT: &str = "WS_STORAGE_METER_READ_TIMEOUT_MS";
const LEASE_DAYS: &str = "WS_MEDIA_LEASE_DAYS";

/// The settings that hosted storage needs.
const REQUIRED: [&str; 4] = [STORAGE_DIR, PROVIDER_ID, BASE_URL, GRANT_KEY_SEED];

/// The settings of hosted storage alone. Any of them turns it on.
/// `WS_HUB_GRANT_KEY_SEED` is not one of them: the directory certifies the
/// grant key also when hosted storage is off.
const HOSTED: [&str; 12] = [
    STORAGE_DIR,
    PROVIDER_ID,
    BASE_URL,
    RETIRED_GRANT_KEY,
    GRANT_KEY_ROTATED_AT,
    MAX_ACCOUNT_BYTES,
    MAX_UPLOADS,
    SWEEP_INTERVAL,
    METER_INTERVAL,
    METER_LOCK_TIMEOUT,
    METER_READ_TIMEOUT,
    LEASE_DAYS,
];

/// The reason given for a base URL that breaks the rules. It never echoes
/// the value, which could hold credentials.
const BASE_URL_RULE: &str = "Must be an HTTP or HTTPS base URL ending in `/hosted-storage`, \
                             without credentials, a query, a fragment or a trailing slash.";

/// Reads the hosted storage settings with `grant_key`, the key of
/// `WS_HUB_GRANT_KEY_SEED`, and `media_key`, the key of
/// `WS_HUB_MEDIA_KEY_SEED`: `None` when none of [`HOSTED`] is set, an
/// error that names the first missing one and lists the four hosted
/// storage needs, when some are set and one of those is missing. A
/// half-configured hub would otherwise start without the storage its
/// operator meant to run, and apps would learn only from
/// `hosted_storage_off` answers.
///
/// It reads no seed: whether `WS_HUB_GRANT_KEY_SEED` is set is whether
/// `grant_key` is there, and the grant key and the media key are compared
/// by key id. A leftover `WS_HUB_RETIRED_GRANT_KEY_SEED` is read into
/// memory that is cleared, only to refuse it.
fn hosted(
    vars: &Vars<'_>,
    grant_key: Option<&GrantKey>,
    media_key: &HubMediaKey,
) -> Result<Option<HostedConfig>, ConfigError> {
    if secret(vars, RETIRED_GRANT_KEY_SEED).is_some() {
        return Err(ConfigError {
            var: RETIRED_GRANT_KEY_SEED,
            reason: format!(
                "is no longer read. Set {RETIRED_GRANT_KEY} to the retired key's verification \
                 key, which `ws-api --print-grant-key` prints from its seed, and remove the seed"
            ),
        });
    }
    let set: Vec<&str> = HOSTED
        .into_iter()
        .filter(|name| vars.get(name).is_some())
        .collect();
    if set.is_empty() {
        return Ok(None);
    }
    let missing: Vec<&str> = REQUIRED
        .into_iter()
        .filter(|name| match *name {
            GRANT_KEY_SEED => grant_key.is_none(),
            name => vars.get(name).is_none(),
        })
        .collect();
    if let Some(first) = missing.first() {
        return Err(ConfigError {
            var: first,
            reason: format!(
                "is not set, but {} {} set. Hosted storage needs all of {}, or none of {}",
                set.join(", "),
                if set.len() == 1 { "is" } else { "are" },
                REQUIRED.join(", "),
                HOSTED.join(", "),
            ),
        });
    }
    let required = |name: &'static str| vars.get(name).unwrap_or_default();
    let provider_id = ws_identity::parse_key_id(&required(PROVIDER_ID))
        .map(|id| ProviderId::from_bytes(*id.as_bytes()))
        .ok_or_else(|| ConfigError {
            var: PROVIDER_ID,
            reason: "is not 64 lowercase hex digits".to_owned(),
        })?;
    let base_url = required(BASE_URL);
    if check_base_url(base_url.as_bytes()).is_err() || !base_url.ends_with(STORAGE_PATH) {
        return Err(ConfigError {
            var: BASE_URL,
            reason: BASE_URL_RULE.to_owned(),
        });
    }
    // `REQUIRED` holds the seed, so the key was read.
    let Some(grant_key) = grant_key.cloned() else {
        return Err(ConfigError {
            var: GRANT_KEY_SEED,
            reason: "is not set".to_owned(),
        });
    };
    // One seed gives one key, so equal key ids mean equal seeds.
    if grant_key.key_id() == media_key.key_id() {
        return Err(ConfigError {
            var: GRANT_KEY_SEED,
            reason: format!("is the same seed as {MEDIA_KEY_SEED}. Use a key of its own"),
        });
    }
    let retired_grant_key = retired_grant_key(vars, &grant_key)?;
    let defaults = ws_media::Limits::default();
    let limits = ws_media::Limits {
        max_stored_bytes: vars.integer(
            MAX_ACCOUNT_BYTES,
            defaults.max_stored_bytes,
            1..=1 << 50,
        )?,
        max_uploads: vars.integer(
            MAX_UPLOADS,
            defaults.max_uploads,
            1..=ws_media::MAX_MAX_UPLOADS,
        )?,
        lease_term_secs: vars
            .integer(
                LEASE_DAYS,
                defaults.lease_term_secs / 86_400,
                ws_media::MIN_LEASE_TERM_SECS / 86_400..=ws_media::MAX_LEASE_TERM_SECS / 86_400,
            )?
            .saturating_mul(86_400),
    };
    Ok(Some(HostedConfig {
        dir: PathBuf::from(required(STORAGE_DIR)),
        provider_id,
        base_url,
        grant_key,
        retired_grant_key,
        limits,
        sweep_interval: Duration::from_secs(vars.integer(SWEEP_INTERVAL, 300, 1..=600)?),
        meter_interval: Duration::from_secs(vars.integer(METER_INTERVAL, 300, 1..=3600)?),
        meter_lock_timeout: meter_lock_timeout(vars)?,
        meter_read_timeout: Duration::from_millis(vars.integer(
            METER_READ_TIMEOUT,
            30_000,
            100..=600_000,
        )?),
    }))
}

/// Reads `WS_STORAGE_METER_LOCK_TIMEOUT_MS`, from 100 milliseconds to
/// [`max_meter_lock_timeout`]. A longer value is refused with the reason:
/// a deletion that waited for such a step could time out.
fn meter_lock_timeout(vars: &Vars<'_>) -> Result<Duration, ConfigError> {
    let max = u64::try_from(max_meter_lock_timeout().as_millis()).unwrap_or(u64::MAX);
    let deletion = ws_identity::DELETION_LOCK_TIMEOUT.as_millis();
    let default = u64::try_from(DEFAULT_METER_LOCK_TIMEOUT.as_millis()).unwrap_or(max);
    vars.parse(METER_LOCK_TIMEOUT, default, |value| {
        let millis: u64 = value
            .parse()
            .ok()
            .filter(|n| *n >= 100)
            .ok_or_else(|| format!("is not a whole number from 100 to {max}"))?;
        if millis > max {
            return Err(format!(
                "is above {max}. A metering step holds the standings of the accounts it \
                 charges for up to this long, and an account deletion waits at most \
                 {deletion} milliseconds for a lock, so a deletion could fail behind a \
                 step. Use at most {max}"
            ));
        }
        Ok(millis)
    })
    .map(Duration::from_millis)
}

/// Reads the retired hub grant key: both settings or neither. The retired
/// key must be an ML-DSA-65 verification key other than the current one,
/// and its rotation time may not lie in the future, which would stretch
/// the cut-offs of section 12.
fn retired_grant_key(
    vars: &Vars<'_>,
    current: &GrantKey,
) -> Result<Option<RetiredGrantKey>, ConfigError> {
    let key = vars.get(RETIRED_GRANT_KEY);
    let rotated_at = vars.get(GRANT_KEY_ROTATED_AT);
    let (key, rotated_at) = match (key, rotated_at) {
        (None, None) => return Ok(None),
        (Some(key), Some(rotated_at)) => (key, rotated_at),
        (Some(_), None) => {
            return Err(ConfigError {
                var: GRANT_KEY_ROTATED_AT,
                reason: format!("is not set, but {RETIRED_GRANT_KEY} is. Set both or neither"),
            });
        }
        (None, Some(_)) => {
            return Err(ConfigError {
                var: RETIRED_GRANT_KEY,
                reason: format!("is not set, but {GRANT_KEY_ROTATED_AT} is. Set both or neither"),
            });
        }
    };
    let key = ws_media::parse_grant_verifying_key(&key).ok_or_else(|| ConfigError {
        var: RETIRED_GRANT_KEY,
        reason: "is not an ML-DSA-65 verification key in base64url without padding, as \
                 `ws-api --print-grant-key` prints it"
            .to_owned(),
    })?;
    if key.as_bytes() == current.verifying_key().as_bytes() {
        return Err(ConfigError {
            var: RETIRED_GRANT_KEY,
            reason: format!(
                "is the verification key of {GRANT_KEY_SEED}. Give the key before the rotation"
            ),
        });
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let rotated_at = rotated_at
        .parse::<u64>()
        .ok()
        .filter(|at| *at <= now)
        .ok_or_else(|| ConfigError {
            var: GRANT_KEY_ROTATED_AT,
            reason: "is not a time in seconds since the Unix epoch that has passed".to_owned(),
        })?;
    Ok(Some(RetiredGrantKey {
        key,
        rotated_at: UnixTime::from_secs(rotated_at),
    }))
}

/// The verification key of the hub grant key that `WS_HUB_GRANT_KEY_SEED`
/// in `vars` generates, in the form `WS_HUB_RETIRED_GRANT_KEY` takes. It
/// reads no other setting. `ws-api --print-grant-key` prints it, so an
/// operator can record it before a rotation.
///
/// # Errors
///
/// A [`ConfigError`] if the seed is missing or is not 64 lowercase hex
/// digits. The error never shows the seed.
pub fn grant_verifying_key(vars: &Vars<'_>) -> Result<String, ConfigError> {
    let seed = secret(vars, GRANT_KEY_SEED).ok_or_else(|| ConfigError {
        var: GRANT_KEY_SEED,
        reason: "is not set".to_owned(),
    })?;
    GrantKey::from_seed_hex(&seed)
        .map(|key| key.verifying_key_text())
        .ok_or_else(|| ConfigError {
            var: GRANT_KEY_SEED,
            reason: "is not 64 lowercase hex digits".to_owned(),
        })
}

const AUDIENCE: &str = "WS_API_AUDIENCE";

/// The hub's audience, which an account export names. It reads
/// `WS_HUB_ROOT_KEY_FILE` and `WS_API_AUDIENCE` and no other setting.
///
/// # Errors
///
/// As [`Config::from_vars`] for the two.
pub fn hub_audience(vars: &Vars<'_>) -> Result<Audience, ConfigError> {
    audience(vars, &root_key(vars)?)
}

/// Reads `WS_API_AUDIENCE`, which may only confirm the key id of
/// `root_key`: a hub that named another audience would refuse every signed
/// request, or accept requests meant for another service.
fn audience(vars: &Vars<'_>, root_key: &VerifyingKey) -> Result<Audience, ConfigError> {
    let computed = Audience::from_bytes(*KeyId::of(root_key).as_bytes());
    // Read as a secret: a seed set here by mistake must not stay in
    // memory either.
    let Some(value) = secret(vars, AUDIENCE) else {
        return Ok(computed);
    };
    // The errors do not echo the value: a seed set here by mistake, which
    // is 64 lowercase hex digits too, must not reach the logs.
    let named = ws_identity::parse_key_id(&value)
        .map(|key_id| Audience::from_bytes(*key_id.as_bytes()))
        .ok_or_else(|| ConfigError {
            var: AUDIENCE,
            reason: "is not a key id: use 64 lowercase hex digits".to_owned(),
        })?;
    if named != computed {
        return Err(ConfigError {
            var: AUDIENCE,
            reason: format!(
                "is not the key id of the hub root key in {ROOT_KEY_FILE}. Leave it unset, or \
                 set it to that key id"
            ),
        });
    }
    Ok(named)
}

const ROOT_KEY_FILE: &str = "WS_HUB_ROOT_KEY_FILE";

fn legal_texts(vars: &Vars<'_>) -> Result<Option<LegalTexts>, ConfigError> {
    let what = "the folder with the operator's legal texts (docs/legal-texts.md), or `none` for a \
                hub that is not open to people";
    required(vars, LEGAL_TEXTS_DIR, what)?;
    LegalTexts::from_vars(vars)
}

const SIGN_UP: &str = "WS_API_SIGN_UP";

fn sign_up(vars: &Vars<'_>) -> Result<SignUp, ConfigError> {
    vars.parse(SIGN_UP, SignUp::Invited, |value| match value {
        "everybody" => Ok(SignUp::Everybody),
        "invited" => Ok(SignUp::Invited),
        "nobody" => Ok(SignUp::Nobody),
        _ => Err("is not everybody, invited or nobody".to_owned()),
    })
}

const VIDEO_STORIES: &str = "WS_API_VIDEO_STORIES";

fn video_stories(vars: &Vars<'_>) -> Result<VideoStories, ConfigError> {
    vars.parse(VIDEO_STORIES, VideoStories::Off, |value| match value {
        "on" => Ok(VideoStories::On),
        "off" => Ok(VideoStories::Off),
        _ => Err("is not on or off".to_owned()),
    })
}

const HOSTING: [&str; 2] = ["WS_API_HOSTING_PROVIDER", "WS_API_HOSTING_ENERGY_URL"];
const PRICES: [&str; 2] = ["WS_API_STORED_GB_MONTH_PRICE", "WS_API_SERVED_GB_PRICE"];
const ELECTRICITY: [&str; 2] = ["WS_API_SERVERS_WATTS", "WS_API_STORED_TB_MONTH_WATT_HOURS"];

fn stated(vars: &Vars<'_>) -> Result<Stated, ConfigError> {
    Ok(Stated {
        hosting: pair(vars, HOSTING, Hosting::new)?,
        prices: pair(vars, PRICES, UnitPrices::new)?,
        electricity: pair(vars, ELECTRICITY, Electricity::new)?,
    })
}

/// What `read` makes of two settings that belong together, or `None` when
/// neither is set.
fn pair<T>(
    vars: &Vars<'_>,
    [first, second]: [&'static str; 2],
    read: impl Fn(&str, &str) -> Result<T, &'static str>,
) -> Result<Option<T>, ConfigError> {
    let lacks = |var, other| ConfigError {
        var,
        reason: format!("is not set, but {other} is. Set both or neither"),
    };
    match (vars.get(first), vars.get(second)) {
        (None, None) => Ok(None),
        (Some(_), None) => Err(lacks(second, first)),
        (None, Some(_)) => Err(lacks(first, second)),
        (Some(one), Some(two)) => read(&one, &two).map(Some).map_err(|reason| ConfigError {
            var: first,
            reason: format!("or {second} cannot be used: {reason}"),
        }),
    }
}

const MEDIA_RELAY: &str = "WS_API_MEDIA_RELAY";
const STORAGE_NODES: &str = "WS_API_STORAGE_NODES";

/// The switch `var`, off unless it is set.
fn on_or_off(vars: &Vars<'_>, var: &'static str) -> Result<bool, ConfigError> {
    vars.parse(var, false, |value| match value {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err("is not on or off".to_owned()),
    })
}

fn required(vars: &Vars<'_>, var: &'static str, what: &str) -> Result<String, ConfigError> {
    vars.get(var).ok_or_else(|| ConfigError {
        var,
        reason: format!("is not set. Set it to {what}"),
    })
}

fn root_key(vars: &Vars<'_>) -> Result<VerifyingKey, ConfigError> {
    let path = required(
        vars,
        ROOT_KEY_FILE,
        "the path of the hub root public key, as `ws-rootkey generate` writes it",
    )?;
    ws_directory::read_root_key(Path::new(&path)).map_err(|err| ConfigError {
        var: ROOT_KEY_FILE,
        reason: err.to_string(),
    })
}

const CERTIFICATES: &str = "WS_HUB_KEY_CERTIFICATES";

fn certificates(vars: &Vars<'_>) -> Result<Vec<CertificateFile>, ConfigError> {
    let path = required(
        vars,
        CERTIFICATES,
        "a hub key certificate file, or a directory of them, as `ws-rootkey certify` writes them",
    )?;
    ws_directory::read_certificates(Path::new(&path)).map_err(|err| ConfigError {
        var: CERTIFICATES,
        reason: err.to_string(),
    })
}

const DIRECTORY_KEY_SEED: &str = "WS_HUB_DIRECTORY_KEY_SEED";

/// The message for a seed setting that is not set.
const SEED_HINT: &str =
    "a secret seed of 64 lowercase hex digits, such as the output of `openssl rand -hex 32`";

fn directory_key(vars: &Vars<'_>, root_key: &VerifyingKey) -> Result<DirectoryKey, ConfigError> {
    let seed = working_seed(
        DIRECTORY_KEY_SEED,
        required_secret(vars, DIRECTORY_KEY_SEED)?,
        root_key,
    )?;
    Ok(DirectoryKey::from_seed(&seed))
}

const GRANT_KEY_SEED: &str = "WS_HUB_GRANT_KEY_SEED";

/// Reads `WS_HUB_GRANT_KEY_SEED` once, for the directory and hosted
/// storage, into memory that is cleared when it is dropped, and makes the
/// key from it. Nothing else in this module reads the setting, except
/// [`grant_verifying_key`] for `ws-api --print-grant-key`, which reads it
/// the same way. No error shows the value.
fn grant_key(vars: &Vars<'_>, root_key: &VerifyingKey) -> Result<Option<GrantKey>, ConfigError> {
    let Some(value) = secret(vars, GRANT_KEY_SEED) else {
        return Ok(None);
    };
    let seed = working_seed(GRANT_KEY_SEED, value, root_key)?;
    Ok(Some(GrantKey::from_seed(&seed)))
}

/// The value of the secret setting `var`, in memory that is cleared when
/// it is dropped, or `None` if it is not set. The process environment
/// keeps its own copy, which this module cannot clear.
fn secret(vars: &Vars<'_>, var: &str) -> Option<Zeroizing<String>> {
    vars.get(var).map(Zeroizing::new)
}

/// As [`secret`], for a seed that is required.
fn required_secret(vars: &Vars<'_>, var: &'static str) -> Result<Zeroizing<String>, ConfigError> {
    secret(vars, var).ok_or_else(|| ConfigError {
        var,
        reason: format!("is not set. Set it to {SEED_HINT}"),
    })
}

/// The seed of a working key from `value`, the value of the setting
/// `var`, as [`secret`] read it.
///
/// The value is decoded in place into cleared memory, also when it is
/// malformed, and dropped with its memory cleared. No error shows it.
///
/// The seed must not be the seed of the hub root key: the root key stays
/// offline (section 6.3 of `docs/protocol/directory.md`), and a working
/// key made from the root seed would put that seed on the hub. The root
/// key is ML-DSA-87 and the working keys ML-DSA-65, so the key ids of the
/// two never match: the check derives the ML-DSA-87 key of the seed and
/// compares it with `root_key`.
fn working_seed(
    var: &'static str,
    value: Zeroizing<String>,
    root_key: &VerifyingKey,
) -> Result<Zeroizing<[u8; SIGNING_SEED_LEN]>, ConfigError> {
    let mut seed = Zeroizing::new([0u8; SIGNING_SEED_LEN]);
    if !decode_seed(value.as_bytes(), &mut seed) {
        return Err(ConfigError {
            var,
            reason: "is not 64 lowercase hex digits".to_owned(),
        });
    }
    let as_root = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &seed);
    if as_root.verifying_key() == root_key {
        return Err(ConfigError {
            var,
            reason: format!(
                "is the seed of the hub root key in {ROOT_KEY_FILE}. Keep the root seed offline, \
                 and give each working key a seed of its own"
            ),
        });
    }
    Ok(seed)
}

/// Decodes 64 lowercase hex digits into `seed`, in place. Returns whether
/// `text` was that.
fn decode_seed(text: &[u8], seed: &mut [u8; SIGNING_SEED_LEN]) -> bool {
    if text.len() != 2 * SIGNING_SEED_LEN {
        return false;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    for (byte, pair) in seed.iter_mut().zip(text.as_chunks::<2>().0) {
        match (digit(pair[0]), digit(pair[1])) {
            (Some(high), Some(low)) => *byte = (high << 4) | low,
            _ => return false,
        }
    }
    true
}

const PROVIDERS_FILE: &str = "WS_DIRECTORY_PROVIDERS_FILE";

fn providers(vars: &Vars<'_>) -> Result<Vec<ProviderSetting>, ConfigError> {
    let Some(path) = vars.get(PROVIDERS_FILE) else {
        return Ok(Vec::new());
    };
    ws_directory::read_providers(Path::new(&path)).map_err(|err| ConfigError {
        var: PROVIDERS_FILE,
        reason: err.to_string(),
    })
}

const MEDIA_KEY_SEED: &str = "WS_HUB_MEDIA_KEY_SEED";

/// Reads `WS_HUB_MEDIA_KEY_SEED`, which has no default: a hub must not
/// sign records with a key nobody chose. The error never shows the value.
fn media_key(vars: &Vars<'_>, root_key: &VerifyingKey) -> Result<HubMediaKey, ConfigError> {
    let seed = working_seed(
        MEDIA_KEY_SEED,
        required_secret(vars, MEDIA_KEY_SEED)?,
        root_key,
    )?;
    Ok(HubMediaKey::from_seed(&seed))
}

const FRANKING_KEY: &str = "WS_HUB_FRANKING_KEY";
const RETIRED_FRANKING_KEYS: &str = "WS_HUB_RETIRED_FRANKING_KEYS";

/// Reads the franking keys as the seeds are read. No error shows a value.
fn franking_keys(vars: &Vars<'_>, root_key: &VerifyingKey) -> Result<FrankingKeys, ConfigError> {
    let current = working_seed(FRANKING_KEY, required_secret(vars, FRANKING_KEY)?, root_key)?;
    let mut retired = Vec::new();
    for value in secret(vars, RETIRED_FRANKING_KEYS)
        .iter()
        .flat_map(|list| list.split(','))
    {
        let value = Zeroizing::new(value.to_owned());
        let key = working_seed(RETIRED_FRANKING_KEYS, value, root_key)?;
        // The current key there means that nobody put in a new one. A key
        // listed twice would stay accepted after one of them is taken out.
        if key == current || retired.contains(&key) {
            return Err(ConfigError {
                var: RETIRED_FRANKING_KEYS,
                reason: format!("has a key twice, or the one of {FRANKING_KEY}"),
            });
        }
        retired.push(key);
    }
    let key = |seed: &Zeroizing<[u8; SIGNING_SEED_LEN]>| SymmetricKey::from_random_bytes(seed);
    Ok(FrankingKeys::new(
        key(&current),
        retired.iter().map(key).collect(),
    ))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use ws_core::MessageChecker as _;

    use super::*;

    // Written in pieces so the secret scanner in CI does not take this made-up
    // URL for a credential.
    const URL: &str = concat!("postgres://app:", "hunter2", "@db.internal/whitespace");
    /// A key id that is not the test root key's.
    const KEY_ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    /// Made-up seeds for these tests only.
    const SEED: &str = "5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed";
    const DIRECTORY_SEED: &str = "d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1";
    const FRANKING: &str = "f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4";
    const GRANT_SEED: &str = "6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a";

    fn root() -> SigningKey {
        SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &[0x01; 32])
    }

    fn root_id() -> String {
        KeyId::of(root().verifying_key())
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// The files the settings name: the root key and a certificate file.
    /// The file's bytes are read here and checked only at start.
    struct Files(PathBuf);

    impl Files {
        fn new() -> Self {
            let name: [u8; 16] = ws_crypto::random_bytes().unwrap_or_else(|e| panic!("{e}"));
            let hex: String = name.iter().map(|b| format!("{b:02x}")).collect();
            let dir = std::env::temp_dir().join(format!("ws-api-config-{hex}"));
            std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
            std::fs::write(dir.join("root.public"), root().verifying_key().as_bytes())
                .unwrap_or_else(|e| panic!("{e}"));
            std::fs::write(dir.join("hub.cert"), b"certificate bytes")
                .unwrap_or_else(|e| panic!("{e}"));
            Self(dir)
        }

        fn path(&self, name: &str) -> String {
            self.0.join(name).display().to_string()
        }
    }

    impl Drop for Files {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Parses `pairs` plus the root key, the certificates, the seeds of the
    /// media and directory keys and the franking key, unless `pairs` sets
    /// them.
    fn parse(pairs: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let files = Files::new();
        let root = files.path("root.public");
        let certificates = files.path("hub.cert");
        let mut map: HashMap<&str, &str> = HashMap::from([
            (ROOT_KEY_FILE, root.as_str()),
            (CERTIFICATES, certificates.as_str()),
            (MEDIA_KEY_SEED, SEED),
            (DIRECTORY_KEY_SEED, DIRECTORY_SEED),
            (FRANKING_KEY, FRANKING),
            (LEGAL_TEXTS_DIR, "none"),
        ]);
        map.extend(pairs.iter().copied());
        Config::from_vars(&Vars::new(|name| map.get(name).map(|v| (*v).to_owned())))
    }

    #[test]
    fn defaults() -> Result<(), ConfigError> {
        let config = parse(&[("DATABASE_URL", URL)])?;
        assert_eq!(config.addr.to_string(), "127.0.0.1:8080");
        assert_eq!(config.limits.body_limit, 2_097_152);
        assert!(ws_messaging::GROUP_BODY_LIMIT <= config.limits.body_limit);
        assert!(ws_media::BACKUP_BODY_LIMIT <= config.limits.body_limit);
        assert_eq!(config.limits.request_timeout, Duration::from_secs(30));
        assert_eq!(config.shutdown_timeout, Duration::from_secs(20));
        assert_eq!(config.common.pool_size, 10);
        assert!(config.grant_key.is_none());
        assert!(config.providers.is_empty());
        // Nobody opens a hub to a crowd by forgetting the setting.
        assert_eq!(config.sign_up, SignUp::Invited);
        let read = |value| parse(&[("DATABASE_URL", URL), (SIGN_UP, value)]);
        assert_eq!(read("everybody")?.sign_up, SignUp::Everybody);
        assert_eq!(read("nobody")?.sign_up, SignUp::Nobody);
        assert!(read("closed").is_err());
        assert_eq!(config.video_stories, VideoStories::Off);
        let on = parse(&[("DATABASE_URL", URL), (VIDEO_STORIES, "on")])?;
        assert_eq!(on.video_stories, VideoStories::On);
        assert!(!config.media_relay);
        let on = parse(&[("DATABASE_URL", URL), (MEDIA_RELAY, "on")])?;
        assert!(on.media_relay && !on.storage_nodes);
        let on = parse(&[("DATABASE_URL", URL), (STORAGE_NODES, "on")])?;
        assert!(on.storage_nodes && !on.media_relay);
        assert_eq!(config.stated, Stated::default());
        Ok(())
    }

    #[test]
    fn what_the_operator_states_of_the_hosting_comes_in_pairs() -> Result<(), ConfigError> {
        let [provider, energy] = HOSTING;
        let [stored, served] = PRICES;
        let [servers, kept] = ELECTRICITY;
        let all = [
            ("DATABASE_URL", URL),
            (provider, "Example Hosting"),
            (energy, "https://hosting.example/energy"),
            (stored, "0.044"),
            (served, "0.001"),
            (servers, "5-40"),
            (kept, "1000-10000"),
        ];
        let stated = parse(&all)?.stated;
        assert!(stated.hosting.is_some() && stated.prices.is_some());
        assert!(stated.electricity.is_some());
        for left_out in 1..all.len() {
            let mut some = all.to_vec();
            let (named, _) = some.remove(left_out);
            assert_eq!(parse(&some).err().map(|err| err.var), Some(named));
        }
        let wrong = [("DATABASE_URL", URL), (stored, "0,044"), (served, "0.001")];
        assert_eq!(parse(&wrong).err().map(|err| err.var), Some(stored));
        Ok(())
    }

    #[test]
    fn the_audience_is_the_root_key_id_and_may_only_confirm_it() {
        let config = parse(&[("DATABASE_URL", URL)]).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            config.audience.as_bytes(),
            KeyId::of(root().verifying_key()).as_bytes()
        );
        assert_eq!(&config.root_key, root().verifying_key());
        let id = root_id();
        let confirmed = parse(&[("DATABASE_URL", URL), (AUDIENCE, id.as_str())])
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(confirmed.audience, config.audience);

        let message = |value: &str| {
            parse(&[("DATABASE_URL", URL), (AUDIENCE, value)])
                .err()
                .map(|err| err.to_string())
        };
        assert_eq!(
            message(KEY_ID).as_deref(),
            Some(
                "WS_API_AUDIENCE: is not the key id of the hub root key in \
                 WS_HUB_ROOT_KEY_FILE. Leave it unset, or set it to that key id"
            )
        );
        let upper = id.to_uppercase();
        let short = &id[..62];
        for bad in [upper.as_str(), short, "hub", &format!("{id}00")] {
            assert_eq!(
                message(bad).as_deref(),
                Some("WS_API_AUDIENCE: is not a key id: use 64 lowercase hex digits"),
            );
        }
        // A seed set here by mistake does not reach the error.
        let shown = message(SEED).unwrap_or_default();
        assert!(!shown.contains(SEED), "{shown}");
    }

    #[test]
    fn requires_the_root_key_certificates_and_a_word_on_the_legal_texts() {
        let files = Files::new();
        let message = |pairs: &[(&str, &str)]| {
            let mut all = vec![("DATABASE_URL", URL)];
            all.extend_from_slice(pairs);
            parse(&all).err().map(|err| err.to_string())
        };
        assert_eq!(
            message(&[(ROOT_KEY_FILE, "")]).as_deref(),
            Some(
                "WS_HUB_ROOT_KEY_FILE: is not set. Set it to the path of the hub root public \
                 key, as `ws-rootkey generate` writes it"
            )
        );
        let unset = message(&[(LEGAL_TEXTS_DIR, "")]).unwrap_or_default();
        assert!(
            unset.starts_with("WS_API_LEGAL_TEXTS_DIR: is not set. Set it to")
                && unset.contains("or `none`"),
            "{unset}"
        );
        // A working key, or anything else, is not a root key.
        let working = files.0.join("working.public");
        std::fs::write(
            &working,
            SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[0x02; 32])
                .verifying_key()
                .as_bytes(),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let working = working.display().to_string();
        let refused = message(&[(ROOT_KEY_FILE, working.as_str())]).unwrap_or_default();
        assert!(
            refused.starts_with("WS_HUB_ROOT_KEY_FILE: ")
                && refused.contains("does not hold a hub root key"),
            "{refused}"
        );
        let missing = files.path("missing");
        let refused = message(&[(ROOT_KEY_FILE, missing.as_str())]).unwrap_or_default();
        assert!(
            refused.starts_with("WS_HUB_ROOT_KEY_FILE: cannot read"),
            "{refused}"
        );

        assert_eq!(
            message(&[(CERTIFICATES, "")]).as_deref(),
            Some(
                "WS_HUB_KEY_CERTIFICATES: is not set. Set it to a hub key certificate file, or a \
                 directory of them, as `ws-rootkey certify` writes them"
            )
        );
        // A directory with only a hidden file holds no certificate.
        let empty = files.0.join("empty");
        std::fs::create_dir_all(&empty).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(empty.join(".keep"), b"").unwrap_or_else(|e| panic!("{e}"));
        let empty = empty.display().to_string();
        assert_eq!(
            message(&[(CERTIFICATES, empty.as_str())]),
            Some(format!(
                "WS_HUB_KEY_CERTIFICATES: {empty} holds no hub key certificate"
            ))
        );
        // A directory reads every visible file, in name order.
        std::fs::write(files.0.join("empty").join("b.cert"), b"b")
            .unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(files.0.join("empty").join("a.cert"), b"a")
            .unwrap_or_else(|e| panic!("{e}"));
        let config = parse(&[("DATABASE_URL", URL), (CERTIFICATES, empty.as_str())])
            .unwrap_or_else(|err| panic!("{err}"));
        let bytes: Vec<&[u8]> = config.certificates.iter().map(|c| &c.bytes[..]).collect();
        assert_eq!(bytes, [&b"a"[..], &b"b"[..]]);
    }

    #[test]
    fn requires_a_directory_key_seed_and_reads_a_grant_key_seed() {
        let message = |pairs: &[(&str, &str)]| {
            let mut all = vec![("DATABASE_URL", URL)];
            all.extend_from_slice(pairs);
            parse(&all).err().map(|err| err.to_string())
        };
        assert_eq!(
            message(&[(DIRECTORY_KEY_SEED, "")]).as_deref(),
            Some(
                "WS_HUB_DIRECTORY_KEY_SEED: is not set. Set it to a secret seed of 64 lowercase \
                 hex digits, such as the output of `openssl rand -hex 32`"
            )
        );
        for bad in [&DIRECTORY_SEED[..62], "D1"] {
            assert_eq!(
                message(&[(DIRECTORY_KEY_SEED, bad)]).as_deref(),
                Some("WS_HUB_DIRECTORY_KEY_SEED: is not 64 lowercase hex digits")
            );
            assert_eq!(
                message(&[(GRANT_KEY_SEED, bad)]).as_deref(),
                Some("WS_HUB_GRANT_KEY_SEED: is not 64 lowercase hex digits")
            );
        }
        let config = parse(&[("DATABASE_URL", URL)]).unwrap_or_else(|err| panic!("{err}"));
        assert!(config.grant_key.is_none());
        assert!(config.providers.is_empty());
        let expected =
            DirectoryKey::from_seed_hex(DIRECTORY_SEED).unwrap_or_else(|| panic!("seed"));
        assert_eq!(config.directory_key.key_id(), expected.key_id());
        let config = parse(&[("DATABASE_URL", URL), (GRANT_KEY_SEED, GRANT_SEED)])
            .unwrap_or_else(|err| panic!("{err}"));
        let grant = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[0x6a; 32]);
        assert_eq!(config.grant_key.as_ref(), Some(grant.verifying_key()));
        let debug = format!("{config:?}");
        for seed in [SEED, DIRECTORY_SEED, GRANT_SEED] {
            assert!(!debug.contains(seed), "{debug}");
            assert!(!debug.contains(&seed[..8]), "{debug}");
        }
    }

    #[test]
    fn the_root_seed_is_refused_in_every_working_key_setting() {
        // The test root key is the ML-DSA-87 key of 32 bytes of 0x01. As an
        // ML-DSA-65 seed it gives a key id unlike every other key's, so only
        // the derived root key shows the reuse.
        let root_seed = "01".repeat(32);
        for var in [
            MEDIA_KEY_SEED,
            DIRECTORY_KEY_SEED,
            GRANT_KEY_SEED,
            FRANKING_KEY,
        ] {
            let err = parse(&[("DATABASE_URL", URL), (var, root_seed.as_str())])
                .err()
                .map(|err| err.to_string())
                .unwrap_or_default();
            assert_eq!(
                err,
                format!(
                    "{var}: is the seed of the hub root key in WS_HUB_ROOT_KEY_FILE. Keep the \
                     root seed offline, and give each working key a seed of its own"
                )
            );
            assert!(!err.contains(&root_seed[..8]), "{err}");
        }
    }

    #[test]
    fn reads_the_providers_file() {
        let files = Files::new();
        let key = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[0x05; 32]);
        let encoded: String = {
            use base64::Engine;
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes())
        };
        let one = format!(
            r#"{{"providers":[{{"identity_key":"{encoded}","addresses":["https://media.example"]}}]}}"#
        );
        let path = files.0.join("providers.json");
        std::fs::write(&path, &one).unwrap_or_else(|e| panic!("{e}"));
        let path = path.display().to_string();
        let config = parse(&[("DATABASE_URL", URL), (PROVIDERS_FILE, path.as_str())])
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(config.providers.len(), 1);
        assert_eq!(config.providers[0].identity_key(), key.verifying_key());

        // A provider listed twice is refused.
        let twice = format!(
            r#"{{"providers":[{{"identity_key":"{encoded}","addresses":["https://a.example"]}},{{"identity_key":"{encoded}","addresses":["https://b.example"]}}]}}"#
        );
        std::fs::write(files.0.join("providers.json"), twice).unwrap_or_else(|e| panic!("{e}"));
        let err = parse(&[("DATABASE_URL", URL), (PROVIDERS_FILE, path.as_str())])
            .err()
            .map(|err| err.to_string())
            .unwrap_or_default();
        assert!(
            err.starts_with("WS_DIRECTORY_PROVIDERS_FILE: ") && err.contains("listed twice"),
            "{err}"
        );
    }

    #[test]
    fn requires_a_valid_media_key_seed_and_never_shows_it() {
        let message = |value: &str| {
            parse(&[("DATABASE_URL", URL), (MEDIA_KEY_SEED, value)])
                .err()
                .map(|err| err.to_string())
        };
        assert_eq!(
            message("").as_deref(),
            Some(
                "WS_HUB_MEDIA_KEY_SEED: is not set. Set it to a secret seed of 64 lowercase hex \
                 digits, such as the output of `openssl rand -hex 32`"
            )
        );
        let upper = SEED.to_uppercase();
        for bad in [upper.as_str(), &SEED[..62], &format!("{SEED}00"), "seed"] {
            let message = message(bad).unwrap_or_default();
            assert_eq!(
                message,
                "WS_HUB_MEDIA_KEY_SEED: is not 64 lowercase hex digits"
            );
        }
        let config = parse(&[("DATABASE_URL", URL)]).unwrap_or_else(|err| panic!("{err}"));
        let expected = HubMediaKey::from_seed_hex(SEED).unwrap_or_else(|| panic!("seed"));
        assert_eq!(config.media_key.key_id(), expected.key_id());
        let debug = format!("{config:?}");
        assert!(!debug.contains(SEED), "{debug}");
        assert!(!debug.contains("5eed5eed"), "{debug}");
    }

    #[test]
    fn a_tag_stays_checkable_while_its_franking_key_is_listed() {
        use ws_core::MessageTagger;

        let read = |current: &str, retired: &str| {
            let keys = [(FRANKING_KEY, current), (RETIRED_FRANKING_KEYS, retired)];
            parse(&[("DATABASE_URL", URL), keys[0], keys[1]])
                .map(|config| config.franking_keys)
                .map_err(|err| err.to_string())
        };
        let hub = |current: &str, retired: &str| {
            read(current, retired).unwrap_or_else(|err| panic!("{err}"))
        };
        let (second, third) = ("e5".repeat(32), "c7".repeat(32));
        let first_hub = hub(FRANKING, "");
        let rotated = hub(&third, &format!("{second},{FRANKING}"));
        let fields = ws_protocol::TaggedFields {
            sender: ws_protocol::AccountId::from_bytes([1; 16]),
            sender_device: KeyId::from_bytes([2; 32]),
            group_id: [3; 32],
            epoch: 4,
            received_at: UnixTime::from_secs(5),
        };
        let opening_key = SymmetricKey::from_random_bytes(&[6; 32]);
        let commitment = ws_crypto::keyed_hash(&opening_key, b"a threat");
        let proven = |tagged_by: &FrankingKeys, checked_by: &FrankingKeys| {
            let tag = tagged_by.tag(&fields, &commitment);
            checked_by.check(&fields, &tag, b"a threat", &opening_key)
        };
        assert!(proven(&first_hub, &first_hub));
        assert!(proven(&first_hub, &rotated));
        assert!(!proven(&first_hub, &hub(&third, &second)));
        assert!(proven(&rotated, &hub(&third, "")));

        let shown = format!("{rotated:?}");
        for key in [FRANKING, &second, &third] {
            assert!(!shown.contains(&key[..8]), "{shown}");
        }
        let unset = format!("{FRANKING_KEY}: is not set. Set it to {SEED_HINT}");
        assert_eq!(read("", "").err(), Some(unset));
        let spaced = read(FRANKING, &format!("{second}, {third}")).err();
        let refused = format!("{RETIRED_FRANKING_KEYS}: is not 64 lowercase hex digits");
        assert_eq!(spaced, Some(refused));
        let twice =
            format!("{RETIRED_FRANKING_KEYS}: has a key twice, or the one of {FRANKING_KEY}");
        for retired in [FRANKING.to_owned(), format!("{second},{second}")] {
            assert_eq!(read(FRANKING, &retired).err().as_ref(), Some(&twice));
        }
    }

    #[test]
    fn reads_every_setting() -> Result<(), ConfigError> {
        let config = parse(&[
            ("DATABASE_URL", URL),
            ("WS_API_ADDR", "[::]:0"),
            ("WS_API_BODY_LIMIT_BYTES", "1"),
            ("WS_API_REQUEST_TIMEOUT_SECS", "3600"),
            ("WS_API_SHUTDOWN_TIMEOUT_SECS", "1"),
            (
                TRANSCODER_URLS,
                "http://10.0.0.5:8090, http://10.0.0.6:8090",
            ),
        ])?;
        assert_eq!(config.transcoders.map(|all| all.servers()), Some(2));
        assert_eq!(config.addr.to_string(), "[::]:0");
        assert_eq!(config.limits.body_limit, 1);
        assert_eq!(config.limits.request_timeout, Duration::from_secs(3600));
        assert_eq!(config.shutdown_timeout, Duration::from_secs(1));
        Ok(())
    }

    #[test]
    fn rejects_invalid_values_with_a_useful_message() {
        let cases = [
            (
                "WS_API_ADDR",
                "localhost:8080",
                "WS_API_ADDR: \"localhost:8080\" is not a socket address such as 127.0.0.1:8080",
            ),
            (
                "WS_API_ADDR",
                "127.0.0.1",
                "WS_API_ADDR: \"127.0.0.1\" is not a socket address such as 127.0.0.1:8080",
            ),
            (
                "WS_API_BODY_LIMIT_BYTES",
                "0",
                "WS_API_BODY_LIMIT_BYTES: \"0\" is not a whole number from 1 to 1073741824",
            ),
            (
                "WS_API_BODY_LIMIT_BYTES",
                "1073741825",
                "WS_API_BODY_LIMIT_BYTES: \"1073741825\" is not a whole number from 1 to 1073741824",
            ),
            (
                "WS_API_BODY_LIMIT_BYTES",
                "-1",
                "WS_API_BODY_LIMIT_BYTES: \"-1\" is not a whole number from 1 to 1073741824",
            ),
            (
                "WS_API_REQUEST_TIMEOUT_SECS",
                "0",
                "WS_API_REQUEST_TIMEOUT_SECS: \"0\" is not a whole number from 1 to 3600",
            ),
            (
                "WS_API_REQUEST_TIMEOUT_SECS",
                "1.5",
                "WS_API_REQUEST_TIMEOUT_SECS: \"1.5\" is not a whole number from 1 to 3600",
            ),
            (
                "WS_API_SHUTDOWN_TIMEOUT_SECS",
                "3601",
                "WS_API_SHUTDOWN_TIMEOUT_SECS: \"3601\" is not a whole number from 1 to 3600",
            ),
            (
                TRANSCODER_URLS,
                "http://10.0.0.5:8090,",
                "WS_TRANSCODER_URLS: one of the addresses, parted by commas, is not \
                 http://host:port and nothing more; jobs cross the private network without TLS",
            ),
        ];
        for (var, value, message) in cases {
            match parse(&[("DATABASE_URL", URL), (var, value)]) {
                Ok(config) => panic!("{var}={value} was accepted: {config:?}"),
                Err(err) => assert_eq!(err.to_string(), message),
            }
        }
    }

    #[test]
    fn rate_limits_have_defaults() -> Result<(), ConfigError> {
        let config = parse(&[("DATABASE_URL", URL)])?;
        let rate = config.limits.rate;
        assert_eq!(rate, RateLimits::default());
        assert_eq!(rate.trusted_proxy_hops, 0);
        assert_eq!(rate.max_keys, 100_000);
        for &class in LimitClass::ALL {
            let limits = rate.class(class);
            assert_eq!(limits, default_class_limits(class), "{class}");
            // Only the probes go without a client budget.
            assert_eq!(
                limits.client.is_some(),
                class != LimitClass::Health,
                "{class}"
            );
            // Every class whose routes can spend an account budget has
            // one, and no other class.
            assert_eq!(
                limits.account.is_some(),
                class.has_account_budget(),
                "{class}"
            );
        }
        let write = rate.class(LimitClass::ProfileWrite);
        assert_eq!(
            write.client.map(|q| q.to_string()).as_deref(),
            Some("6000/60")
        );
        assert_eq!(
            write.account.map(|q| q.to_string()).as_deref(),
            Some("10/600")
        );
        Ok(())
    }

    #[test]
    fn reads_every_rate_limit_setting() -> Result<(), ConfigError> {
        let config = parse(&[
            ("DATABASE_URL", URL),
            ("WS_API_TRUSTED_PROXY_HOPS", "16"),
            ("WS_API_RATE_LIMIT_MAX_KEYS", "1000"),
            (
                "WS_API_RATE_LIMIT_PROFILE_WRITE",
                " client = off , account=1/86400",
            ),
            ("WS_API_RATE_LIMIT_HANDLE_LOOKUP", "client=1000000/1"),
            ("WS_API_RATE_LIMIT_FEED", "account=off"),
            ("WS_API_RATE_LIMIT_OWN_KEYS", "device=2/60"),
            ("WS_API_RATE_LIMIT_MEDIA_GRANT", " off "),
            ("WS_API_RATE_LIMIT_HEALTH", "client=5/1"),
        ])?;
        let rate = config.limits.rate;
        assert_eq!(rate.trusted_proxy_hops, 16);
        assert_eq!(rate.max_keys, 1000);
        let write = rate.class(LimitClass::ProfileWrite);
        assert_eq!(write.client, None);
        assert_eq!(write.account, Quota::new(1, 86_400).ok());
        let lookup = rate.class(LimitClass::HandleLookup);
        assert_eq!(lookup.client, Quota::new(1_000_000, 1).ok());
        assert_eq!(lookup.account, None);
        // A budget the value leaves out keeps its default.
        let feed = rate.class(LimitClass::Feed);
        assert_eq!(feed.client, default_class_limits(LimitClass::Feed).client);
        assert_eq!(feed.account, None);
        let own_keys = rate.class(LimitClass::OwnKeys);
        assert_eq!(own_keys.account, Quota::new(2, 60).ok());
        // A plain off turns both budgets off.
        let grant = rate.class(LimitClass::MediaGrant);
        assert_eq!((grant.client, grant.account), (None, None));
        let health = rate.class(LimitClass::Health);
        assert_eq!(health.client, Quota::new(5, 1).ok());
        // Every class has a setting of its own.
        let mut names: Vec<&str> = LimitClass::ALL.iter().map(|c| class_var(*c)).collect();
        for (class, name) in LimitClass::ALL.iter().zip(&names) {
            assert_eq!(
                *name,
                format!("WS_API_RATE_LIMIT_{}", class.as_str().to_uppercase())
            );
        }
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), LimitClass::COUNT);
        Ok(())
    }

    #[test]
    fn rejects_invalid_rate_limits_with_a_useful_message() {
        let shape = "is not off or a list such as client=60/600,account=10/600, where each \
                     budget is <requests>/<seconds> or off";
        let cases = [
            (
                "WS_API_TRUSTED_PROXY_HOPS",
                "17",
                "WS_API_TRUSTED_PROXY_HOPS: \"17\" is not a whole number from 0 to 16".to_owned(),
            ),
            (
                "WS_API_RATE_LIMIT_MAX_KEYS",
                "999",
                "WS_API_RATE_LIMIT_MAX_KEYS: \"999\" is not a whole number from 1000 to 10000000"
                    .to_owned(),
            ),
            (
                "WS_API_RATE_LIMIT_FEED",
                "client=0/60",
                "WS_API_RATE_LIMIT_FEED: \"client=0/60\" has a request count that is not from 1 \
                 to 1000000"
                    .to_owned(),
            ),
            (
                "WS_API_RATE_LIMIT_FEED",
                "client=10/86401",
                "WS_API_RATE_LIMIT_FEED: \"client=10/86401\" has a period that is not from 1 to \
                 86400 seconds"
                    .to_owned(),
            ),
            (
                "WS_API_RATE_LIMIT_FEED",
                "client=10/60,client=off",
                "WS_API_RATE_LIMIT_FEED: \"client=10/60,client=off\" names a budget twice"
                    .to_owned(),
            ),
            (
                "WS_API_RATE_LIMIT_POST_READ",
                "account=10/60",
                "WS_API_RATE_LIMIT_POST_READ: \"account=10/60\" sets an account budget, but no \
                 route of the class post_read spends one; use client= only"
                    .to_owned(),
            ),
            (
                "WS_API_RATE_LIMIT_ACCOUNT_DELETION",
                "client=off,account=1/60",
                "WS_API_RATE_LIMIT_ACCOUNT_DELETION: \"client=off,account=1/60\" sets an \
                 account budget, but no route of the class account_deletion spends one; use \
                 client= only"
                    .to_owned(),
            ),
        ];
        for (var, value, message) in cases {
            match parse(&[("DATABASE_URL", URL), (var, value)]) {
                Ok(config) => panic!("{var}={value} was accepted: {config:?}"),
                Err(err) => assert_eq!(err.to_string(), message),
            }
        }
        for value in [
            "10/60",
            "client=10",
            "client=a/60",
            "device=10/60",
            "client=-1/60",
            "offf",
            "off,client=1/60",
            "",
        ] {
            let var = "WS_API_RATE_LIMIT_HEALTH";
            match parse(&[("DATABASE_URL", URL), (var, value)]) {
                Ok(config) if value.is_empty() => {
                    assert_eq!(config.limits.rate, RateLimits::default());
                }
                Ok(config) => panic!("{var}={value} was accepted: {config:?}"),
                Err(err) => assert_eq!(err.to_string(), format!("{var}: {value:?} {shape}")),
            }
        }
    }

    const DIR: &str = "/var/lib/whitespace/storage";
    const PROVIDER: &str = "7070707070707070707070707070707070707070707070707070707070707070";
    const HUB_URL: &str = "https://hub.example/hosted-storage";

    fn with_storage(extra: &[(&'static str, &str)]) -> Result<Config, ConfigError> {
        let mut pairs = vec![
            ("DATABASE_URL", URL),
            (STORAGE_DIR, DIR),
            (PROVIDER_ID, PROVIDER),
            (BASE_URL, HUB_URL),
            (GRANT_KEY_SEED, GRANT_SEED),
        ];
        pairs.extend_from_slice(extra);
        parse(&pairs)
    }

    /// One setting gives one grant key: hosted storage signs with the key
    /// whose certificate the directory checks. The seed alone leaves hosted
    /// storage off, and hosted storage without it names it.
    #[test]
    fn hosted_storage_signs_with_the_grant_key_the_directory_checks() {
        let config = with_storage(&[]).unwrap_or_else(|err| panic!("{err}"));
        let hosted = config
            .hosted
            .as_ref()
            .unwrap_or_else(|| panic!("hosted storage is off"));
        assert_eq!(
            config.grant_key.as_ref(),
            Some(hosted.grant_key.verifying_key())
        );

        let alone = parse(&[("DATABASE_URL", URL), (GRANT_KEY_SEED, GRANT_SEED)])
            .unwrap_or_else(|err| panic!("{err}"));
        assert!(alone.hosted.is_none());
        assert_eq!(alone.grant_key, config.grant_key);

        let message = parse(&[
            ("DATABASE_URL", URL),
            (STORAGE_DIR, DIR),
            (PROVIDER_ID, PROVIDER),
            (BASE_URL, HUB_URL),
        ])
        .err()
        .map(|err| err.to_string())
        .unwrap_or_default();
        assert!(
            message.starts_with(
                "WS_HUB_GRANT_KEY_SEED: is not set, but WS_STORAGE_DIR, WS_STORAGE_PROVIDER_ID, \
                 WS_STORAGE_BASE_URL are set."
            ),
            "{message}"
        );
    }

    #[test]
    fn hosted_storage_has_defaults_and_hides_its_seed() -> Result<(), ConfigError> {
        let hosted = with_storage(&[])?
            .hosted
            .unwrap_or_else(|| panic!("hosted storage is off"));
        assert_eq!(hosted.dir, PathBuf::from(DIR));
        assert_eq!(hosted.provider_id, ProviderId::from_bytes([0x70; 32]));
        assert_eq!(hosted.base_url, HUB_URL);
        assert_eq!(hosted.limits.max_stored_bytes, 10 * 1024 * 1024 * 1024);
        assert_eq!(hosted.limits.max_uploads, 8);
        assert_eq!(hosted.limits.lease_term_secs, 7 * 86_400);
        assert_eq!(hosted.sweep_interval, Duration::from_secs(300));
        assert_eq!(hosted.meter_interval, Duration::from_secs(300));
        assert_eq!(hosted.meter_lock_timeout, Duration::from_millis(3_000));
        assert_eq!(hosted.meter_read_timeout, Duration::from_millis(30_000));
        let expected = GrantKey::from_seed_hex(GRANT_SEED).unwrap_or_else(|| panic!("seed"));
        assert_eq!(hosted.grant_key.key_id(), expected.key_id());
        let debug = format!("{hosted:?}");
        assert!(!debug.contains(&GRANT_SEED[..8]), "{debug}");
        Ok(())
    }

    #[test]
    fn hosted_storage_reads_every_setting_at_its_bounds() -> Result<(), ConfigError> {
        let low = with_storage(&[
            (MAX_ACCOUNT_BYTES, "1"),
            (MAX_UPLOADS, "1"),
            (SWEEP_INTERVAL, "1"),
            (METER_INTERVAL, "1"),
            (METER_LOCK_TIMEOUT, "100"),
            (METER_READ_TIMEOUT, "100"),
            (LEASE_DAYS, "2"),
        ])?
        .hosted
        .unwrap_or_else(|| panic!("hosted storage is off"));
        assert_eq!(low.limits.max_stored_bytes, 1);
        assert_eq!(low.limits.max_uploads, 1);
        assert_eq!(low.sweep_interval, Duration::from_secs(1));
        assert_eq!(low.meter_interval, Duration::from_secs(1));
        assert_eq!(low.meter_lock_timeout, Duration::from_millis(100));
        assert_eq!(low.meter_read_timeout, Duration::from_millis(100));
        assert_eq!(low.limits.lease_term_secs, 2 * 86_400);
        let high = with_storage(&[
            (MAX_ACCOUNT_BYTES, "1125899906842624"),
            (MAX_UPLOADS, "1024"),
            (SWEEP_INTERVAL, "600"),
            (METER_INTERVAL, "3600"),
            (METER_LOCK_TIMEOUT, "4000"),
            (METER_READ_TIMEOUT, "600000"),
            (LEASE_DAYS, "365"),
        ])?
        .hosted
        .unwrap_or_else(|| panic!("hosted storage is off"));
        assert_eq!(high.limits.max_stored_bytes, 1 << 50);
        assert_eq!(high.limits.max_uploads, 1024);
        assert_eq!(high.sweep_interval, Duration::from_secs(600));
        assert_eq!(high.meter_interval, Duration::from_secs(3600));
        assert_eq!(high.meter_lock_timeout, Duration::from_millis(4_000));
        assert_eq!(high.meter_read_timeout, Duration::from_millis(600_000));
        assert_eq!(high.limits.lease_term_secs, 365 * 86_400);
        Ok(())
    }

    #[test]
    fn hosted_storage_refuses_values_past_its_bounds() {
        let cases = [
            (
                MAX_ACCOUNT_BYTES,
                "0",
                "is not a whole number from 1 to 1125899906842624",
            ),
            (
                MAX_ACCOUNT_BYTES,
                "1125899906842625",
                "is not a whole number from 1 to 1125899906842624",
            ),
            (MAX_UPLOADS, "0", "is not a whole number from 1 to 1024"),
            (MAX_UPLOADS, "1025", "is not a whole number from 1 to 1024"),
            (SWEEP_INTERVAL, "0", "is not a whole number from 1 to 600"),
            (SWEEP_INTERVAL, "601", "is not a whole number from 1 to 600"),
            (METER_INTERVAL, "0", "is not a whole number from 1 to 3600"),
            (
                METER_INTERVAL,
                "3601",
                "is not a whole number from 1 to 3600",
            ),
            (
                METER_LOCK_TIMEOUT,
                "99",
                "is not a whole number from 100 to 4000",
            ),
            (
                METER_LOCK_TIMEOUT,
                "4001",
                "is above 4000. A metering step holds the standings of the accounts it \
                 charges for up to this long, and an account deletion waits at most 5000 \
                 milliseconds for a lock, so a deletion could fail behind a step. Use at \
                 most 4000",
            ),
            (
                METER_READ_TIMEOUT,
                "99",
                "is not a whole number from 100 to 600000",
            ),
            (
                METER_READ_TIMEOUT,
                "600001",
                "is not a whole number from 100 to 600000",
            ),
            (LEASE_DAYS, "1", "is not a whole number from 2 to 365"),
            (LEASE_DAYS, "366", "is not a whole number from 2 to 365"),
        ];
        for (var, value, reason) in cases {
            let message = with_storage(&[(var, value)])
                .err()
                .map(|err| err.to_string());
            assert_eq!(message, Some(format!("{var}: {value:?} {reason}")));
        }
    }

    #[test]
    fn half_configured_hosted_storage_refuses_to_start() {
        let message = parse(&[
            ("DATABASE_URL", URL),
            (STORAGE_DIR, DIR),
            (MAX_UPLOADS, "4"),
        ])
        .err()
        .map(|err| err.to_string());
        assert_eq!(
            message.as_deref(),
            Some(
                "WS_STORAGE_PROVIDER_ID: is not set, but WS_STORAGE_DIR, WS_STORAGE_MAX_UPLOADS \
                 are set. Hosted storage needs all of WS_STORAGE_DIR, WS_STORAGE_PROVIDER_ID, \
                 WS_STORAGE_BASE_URL, WS_HUB_GRANT_KEY_SEED, or none of WS_STORAGE_DIR, \
                 WS_STORAGE_PROVIDER_ID, WS_STORAGE_BASE_URL, \
                 WS_HUB_RETIRED_GRANT_KEY, WS_HUB_GRANT_KEY_ROTATED_AT, \
                 WS_STORAGE_MAX_ACCOUNT_BYTES, WS_STORAGE_MAX_UPLOADS, \
                 WS_STORAGE_SWEEP_INTERVAL_SECS, WS_STORAGE_METER_INTERVAL_SECS, \
                 WS_STORAGE_METER_LOCK_TIMEOUT_MS, WS_STORAGE_METER_READ_TIMEOUT_MS, \
                 WS_MEDIA_LEASE_DAYS"
            )
        );
        let message = parse(&[("DATABASE_URL", URL), (LEASE_DAYS, "7")])
            .err()
            .map(|err| err.var);
        assert_eq!(message, Some(STORAGE_DIR));
    }

    #[test]
    fn hosted_storage_refuses_settings_that_break_the_protocol() {
        let message = |var: &'static str, value: &'static str| {
            with_storage(&[(var, value)])
                .err()
                .map(|err| err.to_string())
        };
        for url in [
            "https://hub.example/hosted-storage/",
            "https://hub.example/storage",
            "ftp://hub.example/hosted-storage",
            "hub.example/hosted-storage",
            "https://hub.example/hosted-storage?x=1",
            "https://hub.example/hosted-storage#x",
        ] {
            assert_eq!(
                message(BASE_URL, url).as_deref(),
                Some(
                    "WS_STORAGE_BASE_URL: Must be an HTTP or HTTPS base URL ending in \
                     `/hosted-storage`, without credentials, a query, a fragment or a \
                     trailing slash."
                ),
                "{url}"
            );
        }
        // Plain HTTP passes; TLS carries no security property here.
        assert!(message(BASE_URL, "http://hub.example/hosted-storage").is_none());
        assert_eq!(
            message(PROVIDER_ID, "70").as_deref(),
            Some("WS_STORAGE_PROVIDER_ID: is not 64 lowercase hex digits")
        );
        assert_eq!(
            message(GRANT_KEY_SEED, "seed").as_deref(),
            Some("WS_HUB_GRANT_KEY_SEED: is not 64 lowercase hex digits")
        );
        assert_eq!(
            message(GRANT_KEY_SEED, SEED).as_deref(),
            Some(
                "WS_HUB_GRANT_KEY_SEED: is the same seed as WS_HUB_MEDIA_KEY_SEED. Use a key of \
                 its own"
            )
        );
    }

    /// A base URL with credentials is refused, and neither the error nor
    /// any debug output shows the password. The URL is built at run time,
    /// so no file holds a literal URL with credentials.
    #[test]
    fn a_base_url_with_credentials_never_shows_them() {
        let password = ["s3ntinel", "Pa55"].concat();
        let user = ["https", "://", "op"].concat();
        let url = format!("{user}:{password}@hub.example/hosted-storage");
        let result = with_storage(&[(BASE_URL, url.as_str())]);
        let Err(err) = result else {
            panic!("a base URL with credentials was accepted");
        };
        let shown = format!("{err} {err:?}");
        assert!(!shown.contains(&password), "{shown}");
        assert!(shown.contains("without credentials"), "{shown}");
    }

    const RETIRED_SEED: &str = "4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b";

    /// The verification key of the retired test key, as
    /// `ws-api --print-grant-key` prints it.
    fn retired_key() -> String {
        GrantKey::from_seed_hex(RETIRED_SEED)
            .unwrap_or_else(|| panic!("seed"))
            .verifying_key_text()
    }

    #[test]
    fn a_retired_grant_key_is_read_and_checked() {
        let retired_text = retired_key();
        let config = with_storage(&[
            (RETIRED_GRANT_KEY, retired_text.as_str()),
            (GRANT_KEY_ROTATED_AT, "1700000000"),
        ])
        .unwrap_or_else(|err| panic!("{err}"));
        let hosted = config
            .hosted
            .unwrap_or_else(|| panic!("hosted storage is off"));
        let retired = hosted
            .retired_grant_key
            .clone()
            .unwrap_or_else(|| panic!("no retired key"));
        let expected = GrantKey::from_seed_hex(RETIRED_SEED).unwrap_or_else(|| panic!("seed"));
        assert_eq!(retired.key.as_bytes(), expected.verifying_key().as_bytes());
        assert_eq!(retired.rotated_at, UnixTime::from_secs(1_700_000_000));
        assert!(
            with_storage(&[])
                .unwrap_or_else(|err| panic!("{err}"))
                .hosted
                .is_some_and(|hosted| hosted.retired_grant_key.is_none())
        );

        let message =
            |pairs: &[(&'static str, &str)]| with_storage(pairs).err().map(|err| err.to_string());
        assert_eq!(
            message(&[(RETIRED_GRANT_KEY, retired_text.as_str())]).as_deref(),
            Some(
                "WS_HUB_GRANT_KEY_ROTATED_AT: is not set, but WS_HUB_RETIRED_GRANT_KEY is. Set \
                 both or neither"
            )
        );
        assert_eq!(
            message(&[(GRANT_KEY_ROTATED_AT, "1700000000")]).as_deref(),
            Some(
                "WS_HUB_RETIRED_GRANT_KEY: is not set, but WS_HUB_GRANT_KEY_ROTATED_AT is. Set \
                 both or neither"
            )
        );
        let current = GrantKey::from_seed_hex(GRANT_SEED)
            .unwrap_or_else(|| panic!("seed"))
            .verifying_key_text();
        assert_eq!(
            message(&[
                (RETIRED_GRANT_KEY, current.as_str()),
                (GRANT_KEY_ROTATED_AT, "1700000000")
            ])
            .as_deref(),
            Some(
                "WS_HUB_RETIRED_GRANT_KEY: is the verification key of WS_HUB_GRANT_KEY_SEED. \
                 Give the key before the rotation"
            )
        );
        for bad_time in ["soon", "-1", "18446744073709551615"] {
            assert_eq!(
                message(&[
                    (RETIRED_GRANT_KEY, retired_text.as_str()),
                    (GRANT_KEY_ROTATED_AT, bad_time)
                ])
                .as_deref(),
                Some(
                    "WS_HUB_GRANT_KEY_ROTATED_AT: is not a time in seconds since the Unix epoch \
                     that has passed"
                ),
                "{bad_time}"
            );
        }
        // A seed where the verification key belongs is refused, and the
        // error does not show it.
        let shown = message(&[
            (RETIRED_GRANT_KEY, RETIRED_SEED),
            (GRANT_KEY_ROTATED_AT, "1700000000"),
        ])
        .unwrap_or_default();
        assert_eq!(
            shown,
            "WS_HUB_RETIRED_GRANT_KEY: is not an ML-DSA-65 verification key in base64url \
             without padding, as `ws-api --print-grant-key` prints it"
        );
        // The setting it replaced stops the start, without showing the seed.
        let shown = message(&[(RETIRED_GRANT_KEY_SEED, RETIRED_SEED)]).unwrap_or_default();
        assert!(
            shown.starts_with("WS_HUB_RETIRED_GRANT_KEY_SEED: is no longer read"),
            "{shown}"
        );
        assert!(!shown.contains(RETIRED_SEED), "{shown}");
    }

    #[test]
    fn a_malformed_grant_seed_is_refused_without_showing_it() {
        let vars = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            }
        };
        let lookup = vars(&[(GRANT_KEY_SEED, "4b4b")]);
        assert_eq!(
            grant_verifying_key(&Vars::new(lookup))
                .err()
                .map(|err| err.to_string())
                .as_deref(),
            Some("WS_HUB_GRANT_KEY_SEED: is not 64 lowercase hex digits")
        );
    }

    // The root README restates the settings and the rate limit budgets in
    // tables. These tests read the tables and compare them with the code,
    // so a change to one fails until the other follows.

    const README: &str = include_str!("../../../README.md");

    /// The cells of the rows of every Markdown table in `text` whose header
    /// starts with the cell `first`.
    fn table_rows<'a>(text: &'a str, first: &str) -> Vec<Vec<&'a str>> {
        let cells = |line: &'a str| -> Option<Vec<&'a str>> {
            let inner = line.trim().strip_prefix('|')?.strip_suffix('|')?;
            Some(inner.split('|').map(str::trim).collect())
        };
        let mut rows = Vec::new();
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            if cells(line).is_some_and(|header| header.first() == Some(&first)) {
                lines.next(); // the separator
                rows.extend(lines.by_ref().map_while(cells));
            }
        }
        rows
    }

    /// The text between the first two backticks of `cell`.
    fn code(cell: &str) -> Option<&str> {
        cell.split('`').nth(1).filter(|_| cell.starts_with('`'))
    }

    /// The variables of the settings tables, each with its default when
    /// the table gives it as a value in backticks, apart from the worker's
    /// own, which `ws_app::config` tests.
    fn documented_settings() -> Vec<(String, Option<String>)> {
        table_rows(README, "Variable")
            .into_iter()
            .filter(|row| row.get(2) != Some(&"ws-worker"))
            .filter_map(|row| {
                let name = code(row.first()?)?.to_owned();
                Some((
                    name,
                    row.get(1).and_then(|cell| code(cell)).map(str::to_owned),
                ))
            })
            .collect()
    }

    /// Parses with the files of `files`, the settings of [`parse`] and
    /// `pairs`, and records every variable the parse asked for.
    fn parse_recording(
        files: &Files,
        pairs: &[(&str, &str)],
    ) -> (
        Result<Config, ConfigError>,
        std::collections::BTreeSet<String>,
    ) {
        let root = files.path("root.public");
        let certificates = files.path("hub.cert");
        let mut map: HashMap<&str, &str> = HashMap::from([
            (ROOT_KEY_FILE, root.as_str()),
            (CERTIFICATES, certificates.as_str()),
            (MEDIA_KEY_SEED, SEED),
            (DIRECTORY_KEY_SEED, DIRECTORY_SEED),
            (FRANKING_KEY, FRANKING),
            (LEGAL_TEXTS_DIR, "none"),
        ]);
        map.extend(pairs.iter().copied());
        let asked = std::cell::RefCell::new(std::collections::BTreeSet::new());
        let config = Config::from_vars(&Vars::new(|name| {
            asked.borrow_mut().insert(name.to_owned());
            map.get(name).map(|v| (*v).to_owned())
        }));
        (config, asked.into_inner())
    }

    fn with_storage_pairs() -> Vec<(&'static str, &'static str)> {
        vec![
            ("DATABASE_URL", URL),
            (STORAGE_DIR, DIR),
            (PROVIDER_ID, PROVIDER),
            (BASE_URL, HUB_URL),
            (GRANT_KEY_SEED, GRANT_SEED),
        ]
    }

    /// Half a setting, or one without hosted storage, would leave the operator
    /// in the belief that a list is asked.
    #[test]
    fn a_list_of_known_pictures_is_asked_with_its_whole_access_alone() {
        let storage = with_storage_pairs();
        let bare = vec![("DATABASE_URL", URL)];
        let (user, password) = ((SHIELD_USER, "hub"), (SHIELD_PASSWORD, "pass word"));
        let read = |base: &[(&'static str, &'static str)], set: &[(&'static str, &'static str)]| {
            parse(&[base, set].concat())
        };
        assert!(read(&storage, &[]).unwrap().shield.is_none());
        let config = read(&storage, &[user, password]).unwrap();
        assert!(config.shield.is_some());
        assert!(!format!("{config:?}").contains("pass word"));
        for (base, set, named) in [
            (&storage, &[user][..], SHIELD_PASSWORD),
            (&storage, &[password][..], SHIELD_USER),
            (&storage, &[(SHIELD_USER, "a:b"), password][..], SHIELD_USER),
            (&bare, &[user, password][..], SHIELD_USER),
        ] {
            assert_eq!(read(base, set).unwrap_err().var, named);
        }
    }

    #[test]
    fn the_readme_lists_every_setting_the_api_reads_and_no_other() {
        let files = Files::new();
        let (config, asked) = parse_recording(&files, &with_storage_pairs());
        config.unwrap_or_else(|err| panic!("{err}"));
        let mut documented: std::collections::BTreeSet<String> = documented_settings()
            .into_iter()
            .map(|(name, _)| name)
            .filter(|name| name != "WS_API_RATE_LIMIT_<CLASS>")
            .collect();
        documented.extend(
            LimitClass::ALL
                .iter()
                .map(|&class| class_var(class).to_owned()),
        );
        // Read only to refuse a start that still sets it; the README says
        // so in the row of the setting that replaced it.
        documented.insert(RETIRED_GRANT_KEY_SEED.to_owned());
        let unlisted: Vec<_> = asked.difference(&documented).collect();
        let unread: Vec<_> = documented.difference(&asked).collect();
        assert!(
            unlisted.is_empty() && unread.is_empty(),
            "the API reads {unlisted:?}, which the settings tables of README.md do not list, \
             and README.md lists {unread:?}, which the API does not read"
        );
    }

    #[test]
    fn the_defaults_in_the_readme_are_the_defaults() {
        let files = Files::new();
        let mut checked = 0;
        for (var, default) in documented_settings() {
            let Some(default) = default else { continue };
            let mut pairs = if HOSTED.contains(&var.as_str()) {
                with_storage_pairs()
            } else {
                vec![("DATABASE_URL", URL)]
            };
            let without = format!("{:?}", parse_recording(&files, &pairs).0);
            pairs.push((var.as_str(), default.as_str()));
            let with = format!("{:?}", parse_recording(&files, &pairs).0);
            assert_eq!(
                with, without,
                "{var}: the README gives the default {default}"
            );
            checked += 1;
        }
        // Every variable whose README default is a value: 23 shared and
        // server settings and 7 of hosted storage.
        assert_eq!(checked, 30);
    }

    #[test]
    fn the_readme_rate_limit_table_holds_the_default_budgets() {
        let budget = |quota: Option<Quota>, none: &str| {
            quota.map_or(none.to_owned(), |q| {
                format!("{}/{}", q.requests(), q.per_secs())
            })
        };
        let rows: Vec<(String, String, String)> = table_rows(README, "Class")
            .into_iter()
            .filter_map(|row| {
                Some((
                    code(row.first()?)?.to_owned(),
                    (*row.get(2)?).to_owned(),
                    (*row.get(3)?).to_owned(),
                ))
            })
            .collect();
        let expected: Vec<(String, String, String)> = LimitClass::ALL
            .iter()
            .map(|&class| {
                let limits = default_class_limits(class);
                (
                    class.as_str().to_owned(),
                    budget(limits.client, "off"),
                    budget(limits.account, ""),
                )
            })
            .collect();
        let stale: Vec<_> = rows.iter().filter(|row| !expected.contains(row)).collect();
        let missing: Vec<_> = expected.iter().filter(|row| !rows.contains(row)).collect();
        assert!(
            stale.is_empty() && missing.is_empty() && rows.len() == expected.len(),
            "the rate limit table of README.md has {stale:?}, but default_class_limits gives \
             {missing:?} (class, per client, per account)"
        );
    }
}
