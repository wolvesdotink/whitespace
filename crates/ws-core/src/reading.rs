//! Who may read what an account published.
//!
//! An account can keep what it publishes for people who are signed in. The
//! reads of public content stay unsigned, so that the hub is not told who
//! reads what: a reader who is signed in carries a reading pass in
//! [`READING_PASS_HEADER`], which a signed request fetched before. The pass
//! says only that its bearer could sign as an account or as staff in the
//! last two hours, and everybody holds the same one, so it links no two
//! reads.
//!
//! A route that returns what an account published takes a [`Reader`] and
//! asks it before it answers: [`Reader::closed_to`] for a list, whose rows
//! it leaves out, and [`Reader::may_read`] for a direct read, which answers
//! [`sign_in_required`]. The identity module owns the setting and the
//! passes, behind [`ReadingAccess`].

use std::any::Any;
use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use sqlx::PgConnection;
use tracing::error;
use utoipa::ToSchema;
use ws_protocol::AccountId;

use crate::{AppState, LookupError, LookupFuture, Problem, loggable_database_error};

/// The request header that carries a reading pass.
pub const READING_PASS_HEADER: &str = "whitespace-reading-pass";

/// The name of the OpenAPI security scheme for reading passes. A route that
/// takes a [`Reader`] lists it as optional in the `security` of its
/// `#[utoipa::path]`, and the API server defines it.
pub const READING_PASS_SECURITY_SCHEME: &str = "whitespace_reading_pass";

/// What a direct read documents for its 401.
pub const SIGN_IN_REQUIRED: &str = "`sign_in_required`: the account shows this only to people who \
     are signed in, and the request carries no reading pass. `reading_pass_refused`: the reading \
     pass ended or is not one of this hub.";

/// What a list that leaves closed accounts out documents for its 401.
pub const READING_PASS_REFUSED: &str =
    "`reading_pass_refused`: the reading pass ended or is not one of this hub.";

/// The authentication scheme in `WWW-Authenticate` of a 401 that a reading
/// pass, or a fresh one, resolves.
const AUTH_SCHEME: &str = "Whitespace-Reading-Pass";

/// A reading pass, as a signed request gets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ReadingPass {
    /// The value of the `Whitespace-Reading-Pass` header, the same for
    /// everybody who asks in the same hour.
    pub pass: String,
    /// In how many seconds to fetch the next one. This one still opens
    /// reads for some minutes after that.
    pub renew_in: u32,
}

/// The setting who can read an account's content, and the reading passes.
///
/// The identity module implements it.
pub trait ReadingAccess: Any + Send + Sync + 'static {
    /// The accounts of `accounts` whose content only signed-in people may
    /// read, in no particular order. Runs in the caller's transaction and
    /// locks nothing.
    fn signed_in_only<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>>;

    /// The pass of the current hour, for a caller whose signature a route
    /// verified. `conn` may write.
    fn reading_pass<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, ReadingPass>;

    /// Whether `pass` is one the hub handed out that has not ended.
    fn admits<'a>(&'a self, conn: &'a mut PgConnection, pass: &'a [u8]) -> LookupFuture<'a, bool>;
}

/// Who reads public content: somebody with a reading pass, or anybody.
///
/// As an extractor it refuses a pass that ended with 401 and the code
/// `reading_pass_refused`, and never reads on as for somebody without one,
/// who would get lists with items missing and not know it.
#[derive(Clone)]
pub struct Reader(Option<Arc<dyn ReadingAccess>>);

impl Reader {
    /// A reader the hub knows to be signed in, for a signed route that
    /// shares its read with an unsigned one.
    pub fn signed_in() -> Self {
        Self(None)
    }

    /// A reader without a pass, for a task of the worker that finds what
    /// everybody reads.
    pub fn signed_out(access: Arc<dyn ReadingAccess>) -> Self {
        Self(Some(access))
    }

    /// Whether this reader may get everything an account published.
    pub fn is_signed_in(&self) -> bool {
        self.0.is_none()
    }

    /// The accounts of `accounts` whose content this reader may not get.
    ///
    /// # Errors
    ///
    /// As [`ReadingAccess::signed_in_only`].
    pub async fn closed_to(
        &self,
        conn: &mut PgConnection,
        accounts: &[AccountId],
    ) -> Result<Vec<AccountId>, LookupError> {
        match &self.0 {
            Some(access) if !accounts.is_empty() => access.signed_in_only(conn, accounts).await,
            _ => Ok(Vec::new()),
        }
    }

    /// Whether this reader may get the content of `account`.
    ///
    /// # Errors
    ///
    /// As [`ReadingAccess::signed_in_only`].
    pub async fn may_read(
        &self,
        conn: &mut PgConnection,
        account: &AccountId,
    ) -> Result<bool, LookupError> {
        let closed = self.closed_to(conn, std::slice::from_ref(account)).await?;
        Ok(closed.is_empty())
    }
}

fn unauthorized(code: &'static str, detail: &'static str) -> Response {
    let mut response = Problem::new(StatusCode::UNAUTHORIZED)
        .with_code(code)
        .with_detail(detail)
        .into_response();
    response.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        HeaderValue::from_static(AUTH_SCHEME),
    );
    response
}

/// The answer to a direct read without a pass of what an account keeps for
/// people who are signed in: 401 with the code `sign_in_required`.
pub fn sign_in_required() -> Response {
    unauthorized(
        "sign_in_required",
        "Only people who are signed in may read this.",
    )
}

impl FromRequestParts<AppState> for Reader {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let Some(access) = state.reading_access() else {
            error!("a route returns public content, but the app has no reading access");
            return Err(Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response());
        };
        let mut passes = parts.headers.get_all(READING_PASS_HEADER).iter();
        let Some(pass) = passes.next() else {
            return Ok(Self(Some(access)));
        };
        let admitted = async {
            let mut conn = state.pool().acquire().await?;
            access.admits(&mut conn, pass.as_bytes()).await
        };
        match admitted.await {
            Ok(true) if passes.next().is_none() => Ok(Self::signed_in()),
            Ok(_) => Err(unauthorized(
                "reading_pass_refused",
                "The reading pass ended or is not one of this hub. Fetch a new one.",
            )),
            Err(failure) => {
                match &failure {
                    LookupError::Database(err) => {
                        error!(error = %loggable_database_error(err), "reading pass: database error");
                    }
                    other => error!(error = %other, "reading pass: the check failed"),
                }
                Err(Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_detail("The database did not answer.")
                    .into_response())
            }
        }
    }
}

/// A [`ReadingAccess`] for tests of modules whose tests set no account to
/// signed-in readers only: everybody may read everything, and any pass is good.
#[cfg(any(test, feature = "testing"))]
#[derive(Debug, Clone, Copy)]
pub struct ReadableByAll;

#[cfg(any(test, feature = "testing"))]
impl ReadingAccess for ReadableByAll {
    fn signed_in_only<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn reading_pass<'a>(&'a self, _conn: &'a mut PgConnection) -> LookupFuture<'a, ReadingPass> {
        Box::pin(async { Err(LookupError::Internal("the test hands out no pass")) })
    }

    fn admits<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _pass: &'a [u8],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(true) })
    }
}
