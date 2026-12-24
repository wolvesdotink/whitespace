//! Rate limit classes: how a module says which limit each of its routes
//! falls under, and the refusal every limit answers with.
//!
//! The limiter itself lives in the API server, which modules cannot depend
//! on. A module declares the class of a route next to the route, by
//! wrapping its `routes!` with [`limited`]:
//!
//! ```
//! use utoipa_axum::router::OpenApiRouter;
//! use utoipa_axum::routes;
//! use ws_core::{AppState, LimitClass, limited};
//!
//! /// Look a thing up.
//! #[utoipa::path(get, path = "/things/{name}", responses((status = 200)))]
//! async fn thing() {}
//!
//! fn router() -> OpenApiRouter<AppState> {
//!     OpenApiRouter::default().routes(limited(LimitClass::PostRead, routes!(thing)))
//! }
//! ```
//!
//! [`limited`] writes the class into the OpenAPI operation of each route,
//! as the extension [`LIMIT_CLASS_EXTENSION`], and documents the 429
//! answer there. The API server reads the classes back from the document
//! it builds, refuses to start when a documented route has none, and
//! limits each request by the class of the route that matched.
//!
//! A route counts against two budgets of its class. One belongs to the
//! client, the address the request came from, and the server checks it
//! before any other work. The other belongs to the account of a signed
//! request, or to its device key, see [`LimitClass::counts_device_keys`],
//! and [`SignedRequest`](crate::SignedRequest) checks it only
//! after the signature verified, through the [`AccountLimit`] the server
//! puts into the request. A refusal from either is [`RateLimited`].

use std::fmt;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use axum::Extension;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use utoipa::openapi::path::{Operation, PathItem};
use utoipa::openapi::security::SecurityRequirement;
use utoipa::openapi::{ContentBuilder, Ref, RefOr, ResponseBuilder};
use utoipa_axum::router::UtoipaMethodRouter;
use ws_protocol::{AccountId, KeyId};

use crate::{PROBLEM_JSON, Problem};

/// The problem code of a request refused by a rate limit. The storage HTTP
/// binding and the media module use the same code for their own limits.
pub const RATE_LIMITED: &str = "rate_limited";

/// The OpenAPI extension that names the [`LimitClass`] of an operation.
pub const LIMIT_CLASS_EXTENSION: &str = "x-whitespace-limit-class";

macro_rules! classes {
    ($($(#[$doc:meta])* $variant:ident = $name:literal,)*) => {
        /// The rate limit class of a route. Routes of one class share one
        /// budget per client and one per account. The API server holds the
        /// numbers of each class; the section "Rate limits" of the root
        /// README gives them and the reason for each.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum LimitClass {
            $($(#[$doc])* $variant,)*
        }

        impl LimitClass {
            /// Every class, in declaration order.
            pub const ALL: &'static [LimitClass] = &[$(LimitClass::$variant,)*];

            /// The stable name of the class, as the OpenAPI document and
            /// the settings name it.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(LimitClass::$variant => $name,)*
                }
            }
        }

        impl FromStr for LimitClass {
            type Err = UnknownLimitClass;

            fn from_str(name: &str) -> Result<Self, Self::Err> {
                match name {
                    $($name => Ok(LimitClass::$variant),)*
                    _ => Err(UnknownLimitClass(name.to_owned())),
                }
            }
        }
    };
}

classes! {
    /// The liveness and readiness probes.
    Health = "health",
    /// What no module declares: the OpenAPI document, paths no route
    /// matches and routes without a description. Only the API server
    /// assigns it.
    Other = "other",
    /// CORS preflights: `OPTIONS` with `Access-Control-Request-Method`,
    /// to the path of a route. Only the API server assigns it, so a
    /// preflight never spends the budget of the route it asks about.
    Preflight = "preflight",
    /// Reserving an account id and creating an account. No account exists
    /// yet, so only the client budget applies.
    AccountCreation = "account_creation",
    /// Adding and signing out device keys.
    DeviceKeys = "device_keys",
    /// What the holder of an account needs to win against somebody who has
    /// its recovery words: reading and revoking its device keys, changing its
    /// root key and deleting the account. Also the receiving key a device
    /// names for itself.
    OwnKeys = "own_keys",
    /// Asking how far the deletion of an account got.
    AccountDeletion = "account_deletion",
    /// The account export.
    AccountExport = "account_export",
    /// Public profile lookups by handle or account.
    HandleLookup = "handle_lookup",
    /// The pictures of pages.
    PictureRead = "picture_read",
    /// Writing and deleting the caller's profile, and the pictures of the
    /// pages they edit.
    ProfileWrite = "profile_write",
    /// Signed reads of the caller's own records.
    AccountRead = "account_read",
    /// Registering where the hub wakes the caller's device.
    PushTarget = "push_target",
    /// Following, unfollowing and removing followers.
    Follow = "follow",
    /// Blocking an account and taking the block back, and setting who may
    /// read what the account publishes and who may ask it to work together.
    Block = "block",
    /// Liking a post and taking a like back.
    Like = "like",
    /// Reporting which posts and stories a device showed.
    View = "view",
    /// Publishing and deleting posts.
    PostWrite = "post_write",
    /// Public post reads.
    PostRead = "post_read",
    /// The following feed.
    Feed = "feed",
    /// Key directory reads, the lookup of an account by its root key, and a
    /// storage provider's reads of its delist list.
    KeyDirectory = "key_directory",
    /// Upload grants of hosted storage.
    MediaGrant = "media_grant",
    /// Registering and deleting media manifests.
    MediaManifest = "media_manifest",
    /// Photos the hub brings from people's own computers to viewers.
    MediaRelay = "media_relay",
    /// The platform's public cost numbers.
    CostRead = "cost_read",
    /// The operator's legal texts, and who can create an account.
    LegalRead = "legal_read",
    /// Sending and deleting comments. Each comment sent costs a review.
    CommentWrite = "comment_write",
    /// A post's author hiding a comment under the post and showing it
    /// again.
    CommentHide = "comment_hide",
    /// Staff requests. Staff are not accounts, so only the client budget
    /// applies.
    Staff = "staff",
    /// Reporting content to moderation.
    Report = "report",
    /// Reporting content to moderation without an account, so only the
    /// client budget applies.
    OpenReport = "open_report",
    /// Profile search, more costly than a single lookup.
    ProfileSearch = "profile_search",
    /// The search for posts by their words, the most costly unsigned read.
    PostSearch = "post_search",
    /// Creating and writing organisations.
    OrganisationWrite = "organisation_write",
    /// Fetching the proof of an organisation's website from that website.
    WebsiteCheck = "website_check",
    /// Creating and later writing projects.
    ProjectWrite = "project_write",
    /// Inviting, accepting, declining and withdrawing invitations, and the
    /// same with requests to work together.
    InvitationWrite = "invitation_write",
    /// Publishing and deleting MLS key packages.
    KeyPackagePublish = "key_package_publish",
    /// Fetching another account's MLS key packages.
    KeyPackageFetch = "key_package_fetch",
    /// Setting up to receive money, which calls the payment provider.
    PaymentSetup = "payment_setup",
    /// Giving money to a person, which calls the payment provider.
    SupportWrite = "support_write",
    /// Creating MLS groups.
    GroupCreate = "group_create",
    /// Commits to an MLS group, and leaving one.
    GroupCommit = "group_commit",
    /// Sending messages to MLS groups. The API server also bounds how much of
    /// the account budget goes to one group.
    MessageSend = "message_send",
    /// Reading and acknowledging a device's queue, and the tree for a welcome
    /// in it.
    MessageQueue = "message_queue",
    /// The payment provider's webhooks. They name no account, so only the
    /// client budget applies.
    PaymentWebhook = "payment_webhook",
}

impl LimitClass {
    /// How many classes there are.
    pub const COUNT: usize = Self::ALL.len();

    /// The position of the class in [`LimitClass::ALL`], for tables
    /// indexed by class.
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Whether a route of the class spends an account budget: one that
    /// verifies a request signature with [`SignedRequest`](crate::SignedRequest)
    /// or [`UnspentSignedRequest`](crate::UnspentSignedRequest), or calls
    /// [`SignableRequest::admit_account`](crate::SignableRequest::admit_account)
    /// after its own check. For the other classes an account budget would
    /// never be spent, so the server refuses to start with one.
    pub const fn has_account_budget(self) -> bool {
        match self {
            LimitClass::DeviceKeys
            | LimitClass::OwnKeys
            | LimitClass::AccountExport
            | LimitClass::ProfileWrite
            | LimitClass::AccountRead
            | LimitClass::PushTarget
            | LimitClass::Follow
            | LimitClass::Block
            | LimitClass::Like
            | LimitClass::View
            | LimitClass::PostWrite
            | LimitClass::Feed
            | LimitClass::MediaGrant
            | LimitClass::MediaManifest
            | LimitClass::MediaRelay
            | LimitClass::CommentWrite
            | LimitClass::CommentHide
            | LimitClass::Report
            | LimitClass::OrganisationWrite
            | LimitClass::WebsiteCheck
            | LimitClass::ProjectWrite
            | LimitClass::InvitationWrite
            | LimitClass::KeyPackagePublish
            | LimitClass::KeyPackageFetch
            | LimitClass::PaymentSetup
            | LimitClass::SupportWrite
            | LimitClass::GroupCreate
            | LimitClass::GroupCommit
            | LimitClass::MessageSend
            | LimitClass::MessageQueue => true,
            LimitClass::Health
            | LimitClass::Other
            | LimitClass::Preflight
            | LimitClass::AccountCreation
            | LimitClass::AccountDeletion
            | LimitClass::HandleLookup
            | LimitClass::PictureRead
            | LimitClass::PostRead
            | LimitClass::KeyDirectory
            | LimitClass::CostRead
            | LimitClass::LegalRead
            | LimitClass::Staff
            | LimitClass::OpenReport
            | LimitClass::ProfileSearch
            | LimitClass::PostSearch
            | LimitClass::PaymentWebhook => false,
        }
    }

    /// Whether the account budget of the class belongs to each device key of
    /// the account alone. A thief who signed in with the recovery words
    /// could use up one that all of them share, and hold up the owner.
    pub const fn counts_device_keys(self) -> bool {
        matches!(self, LimitClass::OwnKeys)
    }

    /// Whether a suspended account may send a signed request with `method`
    /// to a route of the class. The identity module's
    /// [`RequestVerifier`](crate::RequestVerifier) refuses every other one,
    /// unless its route is wrapped in [`open_to_suspended`].
    ///
    /// Reads are open. A new class needs its answer here before it compiles.
    /// A route that is open here and lets some requests reach others refuses
    /// those itself, with
    /// [`Caller::refuse_suspended`](crate::Caller::refuse_suspended).
    pub fn open_to_suspended(self, method: &Method) -> bool {
        if matches!(*method, Method::GET | Method::HEAD) {
            return true;
        }
        match self {
            // What others see, what reaches them unasked, and what costs
            // the hub storage or work for either. In these classes `DELETE`
            // takes back what the account put there, or its membership.
            LimitClass::ProfileWrite
            | LimitClass::Follow
            | LimitClass::Like
            | LimitClass::PostWrite
            | LimitClass::MediaManifest
            | LimitClass::CommentWrite
            | LimitClass::InvitationWrite => *method == Method::DELETE,
            LimitClass::MediaGrant
            | LimitClass::OrganisationWrite
            | LimitClass::WebsiteCheck
            | LimitClass::ProjectWrite
            | LimitClass::PaymentSetup
            | LimitClass::SupportWrite
            | LimitClass::GroupCreate
            | LimitClass::Other => false,
            // The account's own keys and data, contesting and reporting,
            // protection from others, the conversations it is in, and from
            // `Health` on what no account signs.
            LimitClass::DeviceKeys
            | LimitClass::OwnKeys
            | LimitClass::PushTarget
            | LimitClass::AccountExport
            | LimitClass::AccountRead
            | LimitClass::Feed
            | LimitClass::View
            | LimitClass::Report
            | LimitClass::Block
            | LimitClass::CommentHide
            | LimitClass::KeyPackagePublish
            | LimitClass::KeyPackageFetch
            | LimitClass::GroupCommit
            | LimitClass::MessageSend
            | LimitClass::MessageQueue
            | LimitClass::Health
            | LimitClass::Preflight
            | LimitClass::AccountCreation
            | LimitClass::AccountDeletion
            | LimitClass::HandleLookup
            | LimitClass::PictureRead
            | LimitClass::MediaRelay
            | LimitClass::PostRead
            | LimitClass::OpenReport
            | LimitClass::KeyDirectory
            | LimitClass::CostRead
            | LimitClass::LegalRead
            | LimitClass::Staff
            | LimitClass::ProfileSearch
            | LimitClass::PostSearch
            | LimitClass::PaymentWebhook => true,
        }
    }
}

/// In the extensions of a request that a suspended account may send. The API
/// server puts it there by [`LimitClass::open_to_suspended`], and a route by
/// [`open_to_suspended`]. Without it the request is closed to one.
#[derive(Debug, Clone, Copy)]
pub struct OpenToSuspended;

/// Opens the routes of `routes` to a suspended account although their class
/// is closed to one: for what only takes back the account's own part.
pub fn open_to_suspended<S>(routes: UtoipaMethodRouter<S>) -> UtoipaMethodRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    let (schemas, paths, router) = routes;
    (schemas, paths, router.layer(Extension(OpenToSuspended)))
}

/// [`open_to_paused`] puts it into the extensions of a request that a paused
/// device key may sign. Without it the request is closed to one.
#[derive(Debug, Clone, Copy)]
pub struct OpenToPaused;

/// Opens the routes of `routes` to a device key that a waiting revocation
/// pauses (section 9.7 of the identity protocol). Every other signed route
/// refuses it with 403 `device_paused`, whatever its class.
pub fn open_to_paused<S>(routes: UtoipaMethodRouter<S>) -> UtoipaMethodRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    let (schemas, paths, router) = routes;
    (schemas, paths, router.layer(Extension(OpenToPaused)))
}

/// [`open_to_closed`] puts it into the extensions of a request that a
/// closed account may send. Without it the request is closed to one.
#[derive(Debug, Clone, Copy)]
pub struct OpenToClosed;

/// Opens the routes of `routes` to an account that a moderator's decision
/// closed. Every other signed route refuses it with 403 `account_closed`,
/// whatever its class, so a new route is open to one only where its module
/// says so. It is for what the account needs to sign in, to read and contest
/// decisions, and to export its data.
pub fn open_to_closed<S>(routes: UtoipaMethodRouter<S>) -> UtoipaMethodRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    let (schemas, paths, router) = routes;
    (schemas, paths, router.layer(Extension(OpenToClosed)))
}

impl fmt::Display for LimitClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A name that is not a [`LimitClass`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is not a rate limit class")]
pub struct UnknownLimitClass(pub String);

/// Puts the routes of `routes` into `class`.
///
/// Every operation in the description gets the extension
/// [`LIMIT_CLASS_EXTENSION`] with the class name and a 429 response. An
/// operation that documents its own 429 keeps it, and the description of
/// the rate limit is added to it.
pub fn limited<S>(class: LimitClass, routes: UtoipaMethodRouter<S>) -> UtoipaMethodRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    let (schemas, mut paths, router) = routes;
    for item in paths.paths.values_mut() {
        for operation in operations_mut(item) {
            classify(operation, class);
        }
    }
    (schemas, paths, router)
}

/// The class an operation declares, if it declares one that exists.
///
/// # Errors
///
/// [`UnknownLimitClass`] if the extension names no class. `Ok(None)` if
/// the operation has no extension.
pub fn operation_class(operation: &Operation) -> Result<Option<LimitClass>, UnknownLimitClass> {
    let Some(value) = operation
        .extensions
        .as_ref()
        .and_then(|extensions| extensions.get(LIMIT_CLASS_EXTENSION))
    else {
        return Ok(None);
    };
    match value.as_str() {
        Some(name) => name.parse().map(Some),
        None => Err(UnknownLimitClass(value.to_string())),
    }
}

/// The operations of a path item with their methods, uppercase.
pub fn operations(item: &PathItem) -> impl Iterator<Item = (&'static str, &Operation)> {
    [
        ("GET", &item.get),
        ("PUT", &item.put),
        ("POST", &item.post),
        ("DELETE", &item.delete),
        ("OPTIONS", &item.options),
        ("HEAD", &item.head),
        ("PATCH", &item.patch),
        ("TRACE", &item.trace),
    ]
    .into_iter()
    .filter_map(|(method, operation)| operation.as_ref().map(|operation| (method, operation)))
}

fn operations_mut(item: &mut PathItem) -> impl Iterator<Item = &mut Operation> {
    [
        &mut item.get,
        &mut item.put,
        &mut item.post,
        &mut item.delete,
        &mut item.options,
        &mut item.head,
        &mut item.patch,
        &mut item.trace,
    ]
    .into_iter()
    .filter_map(Option::as_mut)
}

/// The description of the 429 answer of a rate limit. The account clause
/// is there only for an operation that may spend an account budget.
fn description(class: LimitClass, account: bool) -> String {
    if account {
        let signer = match class.counts_device_keys() {
            true => "device key",
            false => "account",
        };
        format!(
            "`rate_limited`: the client sent too many requests of the rate limit class \
             `{class}`, or, for a signed request whose signature verified, its {signer} did. \
             The response includes `Retry-After` in seconds."
        )
    } else {
        format!(
            "`rate_limited`: the client sent too many requests of the rate limit class \
             `{class}`. The response includes `Retry-After` in seconds."
        )
    }
}

/// Whether `operation` may spend the account budget of `class`: the class
/// has one and the operation requires a request signature. Taking a reading
/// pass is none.
fn spends_account(operation: &Operation, class: LimitClass) -> bool {
    class.has_account_budget()
        && operation.security.as_ref().is_some_and(|security| {
            !security.is_empty() && !security.contains(&SecurityRequirement::default())
        })
}

/// Writes `class` into `operation` and documents its 429.
pub fn classify(operation: &mut Operation, class: LimitClass) {
    let description = description(class, spends_account(operation, class));
    operation
        .extensions
        .get_or_insert_with(Default::default)
        .insert(LIMIT_CLASS_EXTENSION.to_owned(), class.as_str().into());
    let responses = &mut operation.responses.responses;
    match responses.get_mut("429") {
        Some(RefOr::T(existing)) => {
            existing.description = format!("{} Or {description}", existing.description);
        }
        Some(RefOr::Ref(_)) => {}
        None => {
            let response = ResponseBuilder::new()
                .description(description)
                .content(
                    PROBLEM_JSON,
                    ContentBuilder::new()
                        .schema(Some(Ref::from_schema_name("Problem")))
                        .build(),
                )
                .build();
            responses.insert("429".to_owned(), RefOr::T(response));
        }
    }
}

/// A request refused by a rate limit: 429 with `Retry-After` and a problem
/// with the code [`RATE_LIMITED`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimited {
    retry_after: Duration,
}

impl RateLimited {
    /// A refusal that tells the client to wait `retry_after`. The header
    /// carries whole seconds, rounded up, and at least 1.
    pub fn new(retry_after: Duration) -> Self {
        Self { retry_after }
    }

    /// The value of `Retry-After`: whole seconds, rounded up, at least 1.
    pub fn retry_after_secs(&self) -> u64 {
        let secs = self.retry_after.as_secs();
        let secs = if self.retry_after.subsec_nanos() > 0 {
            secs.saturating_add(1)
        } else {
            secs
        };
        secs.max(1)
    }

    /// The problem of the refusal, without the header.
    pub fn problem(&self) -> Problem {
        Problem::new(StatusCode::TOO_MANY_REQUESTS)
            .with_code(RATE_LIMITED)
            .with_detail("Too many requests. Retry after the seconds in Retry-After.")
    }
}

impl IntoResponse for RateLimited {
    fn into_response(self) -> Response {
        let mut response = self.problem().into_response();
        response.headers_mut().insert(
            header::RETRY_AFTER,
            HeaderValue::from(self.retry_after_secs()),
        );
        response
    }
}

type Admit = dyn Fn(AccountId, KeyId, usize) -> Result<(), RateLimited> + Send + Sync;
type Check = dyn Fn(AccountId, KeyId) -> Result<(), RateLimited> + Send + Sync;

/// The account budget of the class of one request.
///
/// The API server puts one into the extensions of a request whose class
/// limits accounts. [`SignedRequest`](crate::SignedRequest) spends from it
/// once the signature verified, so only a request that proves it acts for
/// an account can spend that account's budget. A route that takes
/// [`UnspentSignedRequest`](crate::UnspentSignedRequest) checks it with
/// [`UnspentSignedRequest::check_account`](crate::UnspentSignedRequest::check_account)
/// before costly work and spends it with
/// [`UnspentSignedRequest::admit_account`](crate::UnspentSignedRequest::admit_account)
/// when it knows it serves the request. A route that verifies a signature
/// in its own way calls
/// [`SignableRequest::admit_account`](crate::SignableRequest::admit_account)
/// after its check.
#[derive(Clone)]
pub struct AccountLimit {
    admit: Arc<Admit>,
    check: Arc<Check>,
}

impl AccountLimit {
    /// The budget that `admit` spends and `check` reads without spending.
    pub fn new(
        admit: impl Fn(AccountId, KeyId, usize) -> Result<(), RateLimited> + Send + Sync + 'static,
        check: impl Fn(AccountId, KeyId) -> Result<(), RateLimited> + Send + Sync + 'static,
    ) -> Self {
        Self {
            admit: Arc::new(admit),
            check: Arc::new(check),
        }
    }

    /// Spends one request of the budget of `account`, or of its key `device`
    /// if the class counts device keys, or refuses. `body` is the length of
    /// its body in bytes, which counts in the classes that limit bytes too.
    ///
    /// # Errors
    ///
    /// [`RateLimited`] when the budget is used up.
    pub fn admit(&self, account: AccountId, device: KeyId, body: usize) -> Result<(), RateLimited> {
        (self.admit)(account, device, body)
    }

    /// Whether [`AccountLimit::admit`] has a request left, without spending
    /// it. Another request of the account can spend it in between, so a route
    /// that checks still spends with [`AccountLimit::admit`] before it serves.
    ///
    /// # Errors
    ///
    /// [`RateLimited`] when the budget is used up, with the same wait
    /// [`AccountLimit::admit`] would give.
    pub fn check(&self, account: AccountId, device: KeyId) -> Result<(), RateLimited> {
        (self.check)(account, device)
    }
}

impl fmt::Debug for AccountLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccountLimit")
    }
}

#[cfg(test)]
mod tests {
    use utoipa_axum::routes;

    use super::*;

    /// Answers.
    #[utoipa::path(
        get,
        path = "/a",
        responses(
            (status = 200),
            (status = 429, description = "`export_busy`: busy.", body = Problem),
        ),
    )]
    async fn busy() {}

    /// Answers too.
    #[utoipa::path(put, path = "/a", responses((status = 200)))]
    async fn write() {}

    #[test]
    fn names_round_trip_and_are_unique() {
        let mut names: Vec<&str> = LimitClass::ALL.iter().map(|class| class.as_str()).collect();
        for (index, class) in LimitClass::ALL.iter().enumerate() {
            assert_eq!(class.index(), index);
            assert_eq!(class.as_str().parse::<LimitClass>(), Ok(*class));
        }
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), LimitClass::COUNT);
        assert!("nope".parse::<LimitClass>().is_err());
    }

    #[test]
    fn limited_marks_every_operation_and_documents_429() {
        let (_, paths, _) = limited::<()>(LimitClass::Feed, routes!(busy, write));
        let item = &paths.paths["/a"];
        let mut seen = 0;
        for (method, operation) in operations(item) {
            seen += 1;
            assert_eq!(
                operation_class(operation),
                Ok(Some(LimitClass::Feed)),
                "{method}"
            );
            let Some(RefOr::T(response)) = operation.responses.responses.get("429") else {
                panic!("{method} has no 429");
            };
            assert!(response.description.contains("`rate_limited`"), "{method}");
            assert!(response.description.contains("`feed`"), "{method}");
        }
        assert_eq!(seen, 2);
        let Some(Some(RefOr::T(kept))) = item
            .get
            .as_ref()
            .map(|operation| operation.responses.responses.get("429"))
        else {
            panic!("no 429 on GET");
        };
        assert!(kept.description.starts_with("`export_busy`: busy."));
    }

    /// Answers a signed request.
    #[utoipa::path(
        get,
        path = "/b",
        security(("whitespace_signature" = [])),
        responses((status = 200)),
    )]
    async fn signed() {}

    fn rate_limit_description(class: LimitClass, routes: UtoipaMethodRouter<()>) -> String {
        let (_, paths, _) = limited(class, routes);
        let operation = paths.paths.values().find_map(|item| {
            operations(item)
                .next()
                .map(|(_, operation)| operation.clone())
        });
        match operation.and_then(|operation| operation.responses.responses.get("429").cloned()) {
            Some(RefOr::T(response)) => response.description,
            _ => panic!("no 429"),
        }
    }

    #[test]
    fn only_signed_operations_of_classes_with_an_account_budget_name_the_account() {
        let account = "its account did";
        let text = rate_limit_description(LimitClass::Feed, routes!(signed));
        assert!(text.contains(account), "{text}");
        // Not signed, or signed in a class without an account budget.
        let text = rate_limit_description(LimitClass::Feed, routes!(write));
        assert!(!text.contains(account), "{text}");
        let text = rate_limit_description(LimitClass::AccountCreation, routes!(signed));
        assert!(!text.contains(account), "{text}");
        assert!(text.contains("`account_creation`"), "{text}");
    }

    #[test]
    fn an_operation_without_a_class_has_none() {
        let (_, paths, _): UtoipaMethodRouter<()> = routes!(write);
        let operation = paths.paths["/a"].put.as_ref();
        assert_eq!(operation.map(operation_class), Some(Ok(None)));
    }

    #[test]
    fn retry_after_rounds_up_to_whole_seconds() {
        for (wait, secs) in [
            (Duration::ZERO, 1),
            (Duration::from_millis(1), 1),
            (Duration::from_secs(1), 1),
            (Duration::from_millis(1001), 2),
            (Duration::from_secs(60), 60),
        ] {
            assert_eq!(RateLimited::new(wait).retry_after_secs(), secs, "{wait:?}");
        }
    }

    #[tokio::test]
    async fn the_refusal_is_a_problem_with_retry_after() -> Result<(), Box<dyn std::error::Error>> {
        let response = RateLimited::new(Duration::from_millis(2500)).into_response();
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(response.headers()[header::RETRY_AFTER], "3");
        assert_eq!(response.headers()[header::CONTENT_TYPE], PROBLEM_JSON);
        let body = axum::body::to_bytes(response.into_body(), 4096).await?;
        let problem: serde_json::Value = serde_json::from_slice(&body)?;
        assert_eq!(problem["code"], RATE_LIMITED);
        assert_eq!(problem["status"], 429);
        Ok(())
    }
}
