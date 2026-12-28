//! The problems the service answers beside the staff check's: why there is
//! no list, why no action was taken and why no reboot is answered, and how
//! a failure of the provider becomes one of them.

use std::time::{SystemTime, UNIX_EPOCH};

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tokio::time::Instant;
use tracing::error;
use ws_core::{AppState, Problem};
use ws_hetzner::Error as ProviderError;

/// Why the service has no list, as the `code` of its 502 problem. An
/// action answers these too when the provider fails it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// The provider refused the token, or the token may not read the list.
    TokenRefused,
    /// The project's request budget at the provider is spent.
    ProviderRateLimited,
    /// The provider cannot be reached, did not answer in time, refused a
    /// trusted connection, or is down or in maintenance.
    ProviderUnavailable,
    /// The provider's answer is too large, has too many pages, has a
    /// status the service does not expect, or is malformed.
    ProviderAnswerUnusable,
    /// The list changed while it was read, twice in a row.
    ServersChanged,
}

impl Code {
    /// The code as the problem names it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Code::TokenRefused => "token_refused",
            Code::ProviderRateLimited => "provider_rate_limited",
            Code::ProviderUnavailable => "provider_unavailable",
            Code::ProviderAnswerUnusable => "provider_answer_unusable",
            Code::ServersChanged => "servers_changed",
        }
    }

    const fn detail(self) -> &'static str {
        match self {
            Code::TokenRefused => {
                "The provider refused the service's API token, or the token may not read \
                 the list. An owner must put a new token into the service's token file and \
                 restart the service."
            }
            Code::ProviderRateLimited => {
                "The project's request budget at the provider is spent. Try again after \
                 Retry-After."
            }
            Code::ProviderUnavailable => {
                "The provider cannot be reached, did not answer in time, or is in \
                 maintenance. Try again after Retry-After."
            }
            Code::ProviderAnswerUnusable => {
                "The provider's answer cannot be used: it is too large, has too many pages, \
                 or is not what its API documents."
            }
            Code::ServersChanged => {
                "The list changed while it was read, twice in a row. Try again \
                 after Retry-After."
            }
        }
    }

    const fn of(error: ProviderError) -> Self {
        match error {
            ProviderError::TokenRefused | ProviderError::Forbidden => Code::TokenRefused,
            ProviderError::RateLimited { .. } => Code::ProviderRateLimited,
            ProviderError::Unavailable | ProviderError::TimedOut | ProviderError::Tls => {
                Code::ProviderUnavailable
            }
            ProviderError::TooLarge
            | ProviderError::TooManyPages
            | ProviderError::Malformed
            | ProviderError::UnexpectedStatus(_)
            | ProviderError::NotFound
            | ProviderError::Busy => Code::ProviderAnswerUnusable,
            ProviderError::Changed => Code::ServersChanged,
        }
    }
}

/// Why the service took no action on a server, as the `code` of its
/// problem, where a read of a list has no such reason. A read of the load
/// answers `server_not_found` too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionCode {
    /// The service only shows the servers: `WS_OPS_ACTIONS` is off.
    ActionsOff,
    /// The list has no server with this id, or the provider has none.
    ServerNotFound,
    /// The server carries no label `service`: nobody declared it in
    /// `infra/`.
    ServerNotDeclared,
    /// The provider takes no action on the server now: one already runs,
    /// or the server is protected or unavailable.
    ServerBusy,
    /// The provider refused the action: the token may only read.
    TokenReadOnly,
}

impl ActionCode {
    /// The code as the problem names it.
    pub const fn as_str(self) -> &'static str {
        match self {
            ActionCode::ActionsOff => "actions_off",
            ActionCode::ServerNotFound => "server_not_found",
            ActionCode::ServerNotDeclared => "server_not_declared",
            ActionCode::ServerBusy => "server_busy",
            ActionCode::TokenReadOnly => "token_read_only",
        }
    }

    const fn detail(self) -> &'static str {
        match self {
            ActionCode::ActionsOff => {
                "The service only shows the servers and acts on none. An owner restarts a \
                 server over SSH or in the provider's console."
            }
            ActionCode::ServerNotFound => "The project has no server with this id.",
            ActionCode::ServerNotDeclared => {
                "The server carries no label service: nobody declared it in infra/, and the \
                 service acts only on declared servers."
            }
            ActionCode::ServerBusy => {
                "The provider takes no action on the server now: one already runs, or the \
                 server is protected or unavailable. The list's status shows what it is doing."
            }
            ActionCode::TokenReadOnly => {
                "The service's API token may only read. An owner must put a token that may \
                 read and write into the service's token file and restart the service."
            }
        }
    }

    const fn status(self) -> StatusCode {
        match self {
            ActionCode::ActionsOff => StatusCode::FORBIDDEN,
            ActionCode::ServerNotFound => StatusCode::NOT_FOUND,
            ActionCode::ServerNotDeclared | ActionCode::ServerBusy => StatusCode::CONFLICT,
            ActionCode::TokenReadOnly => StatusCode::BAD_GATEWAY,
        }
    }

    /// The problem with this code.
    pub(crate) fn problem(self) -> Response {
        problem(self.status(), self.as_str(), self.detail())
    }
}

/// Why the service answers no reboot it was asked to read, as the `code` of
/// its problem, beside a read's codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadCode {
    /// The provider has no such action, or it is not a reboot of this
    /// server, or the server is not one the service reboots.
    ActionNotFound,
    /// The service read another action of this server within the last
    /// minute, and asks the provider again after `Retry-After`.
    ReadTooSoon,
}

impl ReadCode {
    /// The code as the problem names it.
    pub const fn as_str(self) -> &'static str {
        match self {
            ReadCode::ActionNotFound => "action_not_found",
            ReadCode::ReadTooSoon => "read_too_soon",
        }
    }

    const fn detail(self) -> &'static str {
        match self {
            ReadCode::ActionNotFound => {
                "The service knows no reboot with this id of a declared server with this id."
            }
            ReadCode::ReadTooSoon => {
                "The service asked the provider about another action of this server less than \
                 a minute ago. Try again after Retry-After."
            }
        }
    }

    const fn status(self) -> StatusCode {
        match self {
            ReadCode::ActionNotFound => StatusCode::NOT_FOUND,
            ReadCode::ReadTooSoon => StatusCode::TOO_MANY_REQUESTS,
        }
    }

    /// The problem with this code.
    pub(crate) fn problem(self) -> Response {
        problem(self.status(), self.as_str(), self.detail())
    }
}

fn problem(status: StatusCode, code: &'static str, detail: &'static str) -> Response {
    Problem::new(status)
        .with_code(code)
        .with_detail(detail)
        .into_response()
}

/// The problem for a failure of the provider: an action's own code where
/// it has one (`action` true), else a read's. `Retry-After` says when the
/// service asks the provider again, at `next_call`, or when the provider's
/// budget is full again if later.
pub(crate) fn failure(error: ProviderError, action: bool, next_call: Option<Instant>) -> Response {
    let own = match error {
        ProviderError::NotFound if action => Some(ActionCode::ServerNotFound),
        ProviderError::Busy if action => Some(ActionCode::ServerBusy),
        ProviderError::Forbidden if action => Some(ActionCode::TokenReadOnly),
        _ => None,
    };
    let response = match own {
        Some(code) => code.problem(),
        None => {
            let code = Code::of(error);
            problem(StatusCode::BAD_GATEWAY, code.as_str(), code.detail())
        }
    };
    let mut wait = seconds_until(next_call);
    if let ProviderError::RateLimited { reset: Some(reset) } = error {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let until = u64::try_from(reset.unix_timestamp()).map_or(0, |at| at.saturating_sub(now));
        wait = wait.max(until);
    }
    retry_after(response, wait)
}

/// The whole seconds until `next_call`, rounded up, or 0 for none.
pub(crate) fn seconds_until(next_call: Option<Instant>) -> u64 {
    next_call.map_or(0, |at| {
        at.saturating_duration_since(Instant::now())
            .as_secs()
            .saturating_add(1)
    })
}

pub(crate) fn retry_after(mut response: Response, seconds: u64) -> Response {
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
    response
}

/// The 500 of a failure inside the service, logged as `what`.
pub(crate) fn internal(what: &str) -> Response {
    error!(what, "ws-ops: internal error");
    Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
}

/// The extension `T` of the state, which [`state`](crate::state) sets.
pub(crate) fn extension<T: Send + Sync + 'static>(state: &AppState) -> Result<&T, Response> {
    state
        .extension::<T>()
        .ok_or_else(|| internal(std::any::type_name::<T>()))
}
