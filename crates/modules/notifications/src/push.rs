//! Waking a device: the routes that register where, the rows of
//! `notifications.push_targets`, and the task that sends.
//!
//! An event only marks the targets of an account, in one statement. The
//! task sends, so a push service that is slow or down holds up neither the
//! outbox nor the erasure of an account.

use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use sqlx::types::Uuid;
use sqlx::{PgConnection, PgPool};
use tokio::task::JoinSet;
use tracing::{error, warn};
use utoipa::ToSchema;
use ws_core::{
    AppState, CancellationToken, PROBLEM_JSON, Problem, PushKind, SignedRequest, TaskExit, Wake,
    begin_write, loggable_database_error,
};
use ws_protocol::{AccountId, KeyId};

use crate::error::{Code, Failure};

/// The longest address of a target, as the table checks it. Microsoft's
/// endpoints are the longest known, about a kilobyte.
const MAX_ADDRESS: usize = 2048;

/// How many targets one round wakes, at once.
const BATCH: i64 = 32;

/// The advisory lock class that gives an address one writer at a time. Two
/// addresses with the same hash only wait for each other.
const ADDRESS_LOCK_CLASS: i32 = 0x6e6f_7469;

/// How long the task waits after a round that left nothing due.
const POLL: Duration = Duration::from_secs(5);

/// The longest one send may take. Below the minute for which a claim at
/// least keeps the target from being claimed again.
const SEND_TIME: Duration = Duration::from_secs(30);

/// How often the hub tries to send one wake-up. The pauses double from a
/// minute up to six hours, so the last try comes in the sixth day, and the
/// owner still has a week of the 14 days in which to notice a new device.
const MAX_TRIES: i32 = 30;

/// Where the push service of the caller's device reaches it. `kind` names
/// the service.
#[derive(Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NewPushTarget {
    /// A browser.
    Web {
        /// The `endpoint` of the browser's push subscription, made with the
        /// `application_server_key` of this hub.
        endpoint: String,
    },
    /// The app on an iPhone.
    Apple {
        /// The device token that Apple gave the app, its bytes in lowercase
        /// hex.
        token: String,
    },
    /// The app on an Android phone.
    Google {
        /// The Firebase installation id that Firebase Cloud Messaging
        /// registered the app with. A registration token is refused.
        installation_id: String,
    },
}

/// What the hub can wake, and whether it wakes the caller's device.
#[derive(Debug, Serialize, ToSchema)]
pub struct PushSettings {
    /// The kinds of target the hub takes, `web`, `apple` and `google`, or none.
    pub kinds: Vec<String>,
    /// The key a browser needs for its subscription, in base64url without
    /// padding, or null when the hub does not take `web`.
    pub application_server_key: Option<String>,
    /// The kind of the target of the device that signed, or null without
    /// one.
    pub registered: Option<String>,
}

fn kinds(state: &AppState) -> impl Iterator<Item = &'static str> {
    PushKind::ALL
        .into_iter()
        .filter(|kind| state.push_provider(*kind).is_some())
        .map(PushKind::code)
}

const MALFORMED: Failure = Failure::Refused {
    code: Code::Malformed,
    detail: "The body is not a push target, or the request has a query.",
};

/// Refuses a request that has a query.
fn no_query(signed: &SignedRequest) -> Result<(), Failure> {
    match signed.query_pairs() {
        [] => Ok(()),
        _ => Err(MALFORMED),
    }
}

/// Whether the hub wakes the caller's device.
///
/// Says which kinds of push target the hub takes, the key a browser needs
/// to subscribe, and whether the device that signed has a target. A target
/// ends when its push service says so, so an app asks when it opens.
#[utoipa::path(
    get,
    path = "/push",
    tag = "notifications",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "What the hub takes and what this device has.", body = PushSettings),
        (status = 400, description = "`malformed`: the request has a query. Or the signature header does not parse.", body = Problem, content_type = PROBLEM_JSON),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
pub(crate) async fn read_push(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<PushSettings>, Failure> {
    no_query(&signed)?;
    let registered =
        sqlx::query_scalar("SELECT kind FROM notifications.push_targets WHERE device = $1")
            .bind(signed.caller().key_id().as_bytes().as_slice())
            .fetch_optional(state.pool())
            .await?;
    let web = state.push_provider(PushKind::Web);
    Ok(Json(PushSettings {
        kinds: kinds(&state).map(str::to_owned).collect(),
        application_server_key: web.and_then(|web| web.public_key()).map(str::to_owned),
        registered,
    }))
}

/// Register where the hub wakes the caller's device.
///
/// For the device that signed, and no other. It replaces the target the
/// device had, and takes the address from any other device that had it. It
/// ends when the device removes it, signs out or is revoked, when the
/// account is deleted, and when the push service says that it reaches
/// nobody.
#[utoipa::path(
    put,
    path = "/push",
    tag = "notifications",
    request_body = NewPushTarget,
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The hub wakes this device there."),
        (status = 400, description = "`malformed`: the body is not a push target, or the request has a query. Or the signature header does not parse.", body = Problem, content_type = PROBLEM_JSON),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM_JSON),
        (status = 409, description = "`revoked`: the device was signed out meanwhile.", body = Problem, content_type = PROBLEM_JSON),
        (status = 422, description = "`push_kind_unavailable`: the hub sends no push of this kind. `push_address_refused`: the address is not one of a push service the hub sends to.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
pub(crate) async fn register_push(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    no_query(&signed)?;
    let (kind, address) = match serde_json::from_slice(signed.body()).map_err(|_| MALFORMED)? {
        NewPushTarget::Web { endpoint } => (PushKind::Web, endpoint),
        NewPushTarget::Apple { token } => (PushKind::Apple, token),
        NewPushTarget::Google { installation_id } => (PushKind::Google, installation_id),
    };
    let provider = state.push_provider(kind).ok_or(Failure::Refused {
        code: Code::PushKindUnavailable,
        detail: "This hub sends no push of this kind.",
    })?;
    if address.len() > MAX_ADDRESS || !provider.accepts(&address) {
        return Err(Failure::Refused {
            code: Code::PushAddressRefused,
            detail: "The address is not one of a push service this hub sends to.",
        });
    }
    let caller = signed.caller();
    let keys = state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))?;
    let mut tx = begin_write(state.pool()).await?;
    // The lock makes a revocation wait for this row, so its handler finds
    // it. The deletion of the account waits for the same lock.
    let key = keys.lock_device_key(&mut tx, &caller.key_id()).await?;
    if key.is_none_or(|key| key.revoked_at.is_some()) {
        return Err(Failure::Refused {
            code: Code::Revoked,
            detail: "This device was signed out.",
        });
    }
    let device = caller.key_id();
    // One writer per address, so that no two insert it. Then the rows in one
    // order, so that two devices that swap addresses do not deadlock.
    sqlx::query("SELECT pg_advisory_xact_lock($1, hashtext($2))")
        .bind(ADDRESS_LOCK_CLASS)
        .bind(&address)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "SELECT FROM notifications.push_targets
         WHERE device = $1 OR (kind = $2 AND address = $3) ORDER BY device FOR UPDATE",
    )
    .bind(device.as_bytes().as_slice())
    .bind(kind.code())
    .bind(&address)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM notifications.push_targets WHERE kind = $1 AND address = $2 AND device <> $3",
    )
    .bind(kind.code())
    .bind(&address)
    .bind(device.as_bytes().as_slice())
    .execute(&mut *tx)
    .await?;
    // A target with tries behind it waits for the next one, and starts
    // anew. One without waits for the end of the hour after a push.
    sqlx::query(
        "INSERT INTO notifications.push_targets AS t (device, account, kind, address)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (device) DO UPDATE
         SET kind = excluded.kind, address = excluded.address, tries = 0,
             not_before = CASE WHEN t.tries > 0 THEN '-infinity' ELSE t.not_before END",
    )
    .bind(device.as_bytes().as_slice())
    .bind(caller.account().as_bytes().as_slice())
    .bind(kind.code())
    .bind(&address)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Remove the target of the caller's device, so that the hub wakes it no
/// more.
///
/// Answers 204 also when the device has none.
#[utoipa::path(
    delete,
    path = "/push",
    tag = "notifications",
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "This device has no target."),
        (status = 400, description = "`malformed`: the request has a query. Or the signature header does not parse.", body = Problem, content_type = PROBLEM_JSON),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
pub(crate) async fn remove_push(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    no_query(&signed)?;
    sqlx::query("DELETE FROM notifications.push_targets WHERE device = $1")
        .bind(signed.caller().key_id().as_bytes().as_slice())
        .execute(state.pool())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Marks every target of `account` to be woken, except that of the device
/// `except` and those of revoked devices. A redelivery can wake a device
/// once more, never once less. It locks the rows in the order of
/// [`register_push`].
pub(crate) async fn mark(
    pool: &PgPool,
    account: &AccountId,
    except: &KeyId,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE notifications.push_targets SET wake = gen_random_uuid()
         WHERE device IN (
             SELECT device FROM notifications.push_targets
             WHERE account = $1 AND device <> $2 AND NOT ending
             ORDER BY device FOR UPDATE)",
    )
    .bind(account.as_bytes().as_slice())
    .bind(except.as_bytes().as_slice())
    .execute(pool)
    .await
    .map(drop)
}

/// Ends the target of `device`, whose key never acts again: at once if it
/// signed out or the hub cannot send, and otherwise with a last push, which
/// waits for no pause. A redelivery changes nothing.
pub(crate) async fn end(
    state: &AppState,
    device: &KeyId,
    signed_out: bool,
) -> Result<(), sqlx::Error> {
    let kinds: Vec<&str> = kinds(state).collect();
    sqlx::query(
        "DELETE FROM notifications.push_targets
         WHERE device = $1 AND ($2 OR kind <> ALL($3))",
    )
    .bind(device.as_bytes().as_slice())
    .bind(signed_out)
    .bind(&kinds)
    .execute(state.pool())
    .await?;
    sqlx::query(
        "UPDATE notifications.push_targets
         SET ending = true, wake = gen_random_uuid(), tries = 0, not_before = '-infinity'
         WHERE device = $1 AND NOT ending",
    )
    .bind(device.as_bytes().as_slice())
    .execute(state.pool())
    .await
    .map(drop)
}

/// The key ids of the devices of `account` that have a target, with its
/// kind, for the export. A revoked device is not one of them.
pub(crate) async fn registered(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Vec<(Vec<u8>, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT device, kind FROM notifications.push_targets
         WHERE account = $1 AND NOT ending ORDER BY device",
    )
    .bind(account.as_bytes().as_slice())
    .fetch_all(conn)
    .await
}

/// A target with a wake-up that this round sends: the device, the kind, the
/// address, the wake-up and how often it was tried, this time included.
type Claim = (Vec<u8>, String, String, Uuid, i32);

/// Takes due targets, and keeps each from being taken again before the
/// pause that follows this try. So a worker that stops in the middle of a
/// send leaves nothing to clean up.
const CLAIM: &str = "
WITH due AS (
    SELECT device FROM notifications.push_targets
    WHERE wake IS NOT NULL AND not_before <= now() AND kind = ANY($1)
    ORDER BY not_before LIMIT $2
    FOR UPDATE SKIP LOCKED
)
UPDATE notifications.push_targets t
SET tries = t.tries + 1,
    not_before = now() + make_interval(mins => least(power(2, least(t.tries, 9)), 360)::integer)
FROM due WHERE t.device = due.device
RETURNING t.device, t.kind, t.address, t.wake, t.tries
";

/// Removes a target whose address is gone (`$4`), or whose last push, the
/// wake-up `$3`, is settled. A push that was under way when the device was
/// revoked is not the last one.
const DROP: &str = "
DELETE FROM notifications.push_targets
WHERE device = $1 AND address = $2 AND ($4 OR (ending AND wake = $3))
";

/// Ends the wake-up `$3`, unless an event replaced it meanwhile. After a
/// push that was taken (`$4`) it holds the next one back for an hour, so
/// however often somebody signs in, the other devices get at most one push
/// an hour, and one after the last.
const SETTLE: &str = "
UPDATE notifications.push_targets
SET wake = nullif(wake, $3), tries = 0,
    not_before = CASE WHEN $4 THEN now() + interval '1 hour' ELSE '-infinity' END
WHERE device = $1 AND address = $2 AND NOT ending
";

/// One round of the task: sends the wake-ups that are due, at most 32, and
/// returns how many it took on. The log names no device and no account.
///
/// # Errors
///
/// A description of the database error that kept it from starting.
pub async fn wake_due(state: &AppState) -> Result<usize, String> {
    let kinds: Vec<&str> = kinds(state).collect();
    let claims: Vec<Claim> = sqlx::query_as(CLAIM)
        .bind(&kinds)
        .bind(BATCH)
        .fetch_all(state.pool())
        .await
        .map_err(|err| loggable_database_error(&err).to_string())?;
    let claimed = claims.len();
    let mut sends = JoinSet::new();
    for claim in claims {
        sends.spawn(send(state.clone(), claim));
    }
    while let Some(sent) = sends.join_next().await {
        match sent {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                let error = loggable_database_error(&err);
                warn!(%error, "notifications: the result of a push was not recorded");
            }
            Err(err) => error!(panicked = err.is_panic(), "notifications: a push broke off"),
        }
    }
    Ok(claimed)
}

async fn send(
    state: AppState,
    (device, kind, address, wake, tries): Claim,
) -> Result<(), sqlx::Error> {
    // The claim took only kinds that have a provider.
    let Some(provider) = PushKind::from_code(&kind).and_then(|k| state.push_provider(k)) else {
        return Ok(());
    };
    let sent = tokio::time::timeout(SEND_TIME, provider.wake(&address)).await;
    let sent = match sent {
        Ok(Ok(wake)) => Ok(wake),
        Ok(Err(err)) => Err(err.to_string()),
        Err(_) => Err("the push took too long".to_owned()),
    };
    match &sent {
        Ok(_) => {}
        Err(why) if tries < MAX_TRIES => {
            warn!(kind, tries, why, "notifications: a push failed, will retry");
            return Ok(());
        }
        Err(why) => error!(kind, tries, why, "notifications: a push is given up"),
    }
    for (settle, how) in [(DROP, Wake::Gone), (SETTLE, Wake::Taken)] {
        sqlx::query(settle)
            .bind(&device)
            .bind(&address)
            .bind(wake)
            .bind(sent == Ok(how))
            .execute(state.pool())
            .await?;
    }
    Ok(())
}

/// The task: rounds of [`wake_due`] until shutdown.
pub(crate) async fn wake_devices(state: AppState, shutdown: CancellationToken) -> TaskExit {
    if kinds(&state).next().is_none() {
        return TaskExit::NothingToRun;
    }
    loop {
        let round = async {
            match wake_due(&state).await {
                Ok(claimed) if i64::try_from(claimed) == Ok(BATCH) => return,
                Ok(_) => {}
                Err(why) => warn!(why, "notifications: no push can be sent"),
            }
            tokio::time::sleep(POLL).await;
        };
        tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            () = round => {}
        }
    }
}
