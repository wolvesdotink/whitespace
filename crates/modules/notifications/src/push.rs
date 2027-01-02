//! Waking a device: the routes that register where, the rows of
//! `notifications.push_targets`, and the task that sends.
//!
//! An event only marks the targets of an account, in one statement. The
//! task sends, so a push service that is slow or down holds up neither the
//! outbox nor the erasure of an account.

use std::collections::HashMap;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use sqlx::types::Uuid;
use sqlx::{PgConnection, PgPool};
use tokio::task::{Id, JoinSet};
use tracing::{error, warn};
use utoipa::ToSchema;
use ws_core::{
    AppState, CancellationToken, PROBLEM_JSON, Problem, PushKind, PushText, SignedRequest,
    TaskExit, Wake, begin_write, loggable_database_error,
};
use ws_protocol::{AccountId, KeyId};

use crate::error::{Code, Failure};
use crate::messages;
use crate::news::{self, News};
use crate::quiet::{self, QuietHours};

/// The longest address of a target, as the table checks it. Microsoft's
/// endpoints are the longest known, about a kilobyte.
const MAX_ADDRESS: usize = 2048;

/// How many targets one round wakes, at once, and for how many accounts it
/// looks for news.
pub(crate) const BATCH: i64 = 32;

/// How many pushes to distributors' servers one claim takes, and how many under
/// way to one host keep the next claim from taking more for it. So one host gets
/// fewer than twice as many, and half of [`BATCH`] stays for the others.
const HOST_BATCH: i64 = 8;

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
    /// The app on an Android phone, through a distributor that the person
    /// picked.
    UnifiedPush {
        /// The `https` address that the distributor gave the app, asked for
        /// with the `application_server_key` of this hub.
        endpoint: String,
    },
}

/// What the hub can wake, whether it wakes the caller's device, and when for
/// something new.
#[derive(Debug, Serialize, ToSchema)]
pub struct PushSettings {
    /// The kinds of target the hub takes, `web`, `apple`, `google` and
    /// `unified_push`, or none.
    pub kinds: Vec<String>,
    /// The key a browser or a distributor needs for its subscription, in
    /// base64url without padding, or null when the hub takes neither.
    pub application_server_key: Option<String>,
    /// The kind of the target of the device that signed, or null without
    /// one.
    pub registered: Option<String>,
    /// When the account's devices are woken for something new in its list.
    pub news: News,
    /// Whether they are woken when somebody writes to the account.
    pub messages: bool,
    /// The hours in which neither wakes them.
    pub quiet_hours: QuietHours,
}

fn kinds(state: &AppState) -> impl Iterator<Item = &'static str> {
    PushKind::ALL
        .into_iter()
        .filter(|kind| state.push_provider(*kind).is_some())
        .map(PushKind::code)
}

/// The kinds whose servers the hub's own code names.
const SERVICES: [PushKind; 3] = [PushKind::Web, PushKind::Apple, PushKind::Google];

const MALFORMED: Failure = Failure::Refused {
    code: Code::Malformed,
    detail: "The body is not a push target, or the request has a query.",
};

/// Refuses a request that has a query.
pub(crate) fn no_query(signed: &SignedRequest) -> Result<(), Failure> {
    match signed.query_pairs() {
        [] => Ok(()),
        _ => Err(MALFORMED),
    }
}

/// Keeps the device that signed from being revoked, and its account from
/// being deleted, until the end of `tx`: the handler of either then finds what
/// `tx` wrote. Refuses a device that was revoked meanwhile.
pub(crate) async fn lock_own_device(
    state: &AppState,
    tx: &mut PgConnection,
    signed: &SignedRequest,
) -> Result<(), Failure> {
    let keys = state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))?;
    let key = keys.lock_device_key(tx, &signed.caller().key_id()).await?;
    if key.is_none_or(|key| key.revoked_at.is_some()) {
        return Err(Failure::Refused {
            code: Code::Revoked,
            detail: "This device was signed out.",
        });
    }
    Ok(())
}

/// Whether the hub wakes the caller's device.
///
/// Says which kinds of push target the hub takes, the key a browser needs
/// to subscribe, whether the device that signed has a target, and what the
/// account chose about pushes. A target ends when its push service
/// says so, so an app asks when it opens.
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
    let account = signed.caller().account();
    let (registered, from, to): (Option<String>, Option<i16>, Option<i16>) = sqlx::query_as(
        "SELECT t.kind, q.from_hour, q.to_hour
         FROM (VALUES ($1, $2)) AS caller (device, account)
         LEFT JOIN notifications.push_targets t ON t.device = caller.device
         LEFT JOIN notifications.quiet_hours q ON q.account = caller.account",
    )
    .bind(signed.caller().key_id().as_bytes().as_slice())
    .bind(account.as_bytes().as_slice())
    .fetch_one(state.pool())
    .await?;
    let mut conn = state.pool().acquire().await?;
    let messages = messages::chosen(&mut conn, &account).await?;
    drop(conn);
    let web = state.push_provider(PushKind::Web);
    Ok(Json(PushSettings {
        kinds: kinds(&state).map(str::to_owned).collect(),
        application_server_key: web.and_then(|web| web.public_key()).map(str::to_owned),
        registered,
        news: news::chosen(state.pool(), &account).await?,
        messages,
        quiet_hours: quiet::from_row(from.zip(to))?,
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
        NewPushTarget::UnifiedPush { endpoint } => (PushKind::UnifiedPush, endpoint),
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
    let mut tx = begin_write(state.pool()).await?;
    lock_own_device(&state, &mut tx, &signed).await?;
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
/// `except`, if given, and those of revoked devices. A redelivery can wake a device
/// once more, never once less. It takes the place of a wake-up for news or a
/// message, and does not wait for the next try of one. It locks the rows in the order of
/// [`register_push`].
pub(crate) async fn mark(
    pool: &PgPool,
    account: &AccountId,
    except: Option<&KeyId>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE notifications.push_targets
         SET wake = gen_random_uuid(), news_until = NULL, for_message = false,
             tries = CASE WHEN news_until IS NULL THEN tries ELSE 0 END,
             not_before = CASE WHEN news_until IS NULL OR tries = 0 THEN not_before
                               ELSE '-infinity' END
         WHERE device IN (
             SELECT device FROM notifications.push_targets
             WHERE account = $1 AND device IS DISTINCT FROM $2 AND NOT ending
             ORDER BY device FOR UPDATE)",
    )
    .bind(account.as_bytes().as_slice())
    .bind(except.map(|key| key.as_bytes().as_slice()))
    .execute(pool)
    .await
    .map(drop)
}

/// Marks every target of `account` to be woken for news, except those that
/// a wake-up waits for already and those of revoked devices. It takes the
/// place of one for a message, which would go when the device reads its queue. A target in the
/// hour after a sign-in waits for its end. What is not sent within an hour of
/// the first try is not sent any more.
pub(crate) async fn mark_news(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE notifications.push_targets
         SET wake = gen_random_uuid(), for_message = false,
             news_until = greatest(now(), not_before) + interval '1 hour'
         WHERE device IN (
             SELECT device FROM notifications.push_targets
             WHERE account = $1 AND (wake IS NULL OR for_message) AND NOT ending
             ORDER BY device FOR UPDATE)",
    )
    .bind(account.as_bytes().as_slice())
    .execute(conn)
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
         SET ending = true, wake = gen_random_uuid(), news_until = NULL, for_message = false, tries = 0,
             not_before = '-infinity'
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
/// address, the wake-up, how often it was tried, this time included, whether
/// the time of a wake-up for news or a message is over, null for a sign-in,
/// whether the account gets pushes for either, and whether this one is not
/// sent now because of its quiet hours.
type Claim = (Vec<u8>, String, String, Uuid, i32, Option<bool>, bool, bool);

/// Takes due targets, and keeps each from being taken again before the
/// pause that follows this try. So a worker that stops in the middle of a
/// send leaves nothing to clean up. A wake-up for news or a message in the
/// quiet hours of its account comes again when they end, and has its hour from
/// then on, unless its hour is over already. It counts as tried once, so that a sign-in does not wait for it.
const CLAIM: &str = "
WITH due AS (
    SELECT device, CASE WHEN news_until > now() THEN (
            SELECT notifications.quiet_end(q.from_hour, q.to_hour, now())
            FROM notifications.quiet_hours q WHERE q.account = p.account
        ) END AS quiet_end
    FROM notifications.push_targets p
    WHERE wake IS NOT NULL AND not_before <= now() AND kind = ANY($1)
        AND split_part(address, '/', 3) <> ALL($3)
    ORDER BY not_before LIMIT $2
    FOR UPDATE OF p SKIP LOCKED
)
UPDATE notifications.push_targets t
SET tries = CASE WHEN due.quiet_end IS NULL THEN t.tries + 1 ELSE 1 END,
    not_before = coalesce(due.quiet_end,
        now() + make_interval(mins => least(power(2, least(t.tries, 9)), 360)::integer)),
    news_until = coalesce(due.quiet_end + interval '1 hour', t.news_until)
FROM due WHERE t.device = due.device
RETURNING t.device, t.kind, t.address, t.wake, t.tries, t.news_until <= now() AS expired,
    EXISTS (SELECT FROM notifications.push_choices c WHERE c.account = t.account)
        OR EXISTS (SELECT FROM notifications.message_choices c WHERE c.account = t.account)
        AS has_news,
    due.quiet_end IS NOT NULL AS is_quiet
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

/// Ends the wake-up `$3` for news or a message, unless another took its place.
/// It holds nothing back: how often either may wake is counted elsewhere. For
/// messages the hour counts from a push that was taken (`$4`), which quiet
/// hours can keep back for long.
const SETTLE_NEWS: &str = "
UPDATE notifications.push_targets
SET wake = NULL, news_until = NULL, tries = 0, not_before = '-infinity',
    message_next = CASE WHEN for_message AND $4
                        THEN now() + interval '1 hour' ELSE message_next END
WHERE device = $1 AND address = $2 AND wake = $3 AND NOT ending
";

/// The sends that are under way, and the host each one goes to.
#[derive(Default)]
struct Sends {
    tasks: JoinSet<Result<(), sqlx::Error>>,
    hosts: HashMap<Id, String>,
}

impl Sends {
    fn under_way(&self) -> i64 {
        i64::try_from(self.hosts.len()).unwrap_or(BATCH)
    }

    /// The hosts that [`HOST_BATCH`] or more of them go to.
    fn busy(&self) -> Vec<&str> {
        let mut counts: HashMap<&str, i64> = HashMap::new();
        for host in self.hosts.values() {
            let count = counts.entry(host).or_default();
            *count = count.saturating_add(1);
        }
        counts.retain(|_, count| *count >= HOST_BATCH);
        counts.into_keys().collect()
    }

    /// Waits for one to end and logs it if it ended otherwise than it should.
    /// `None` when none is under way.
    async fn next(&mut self) -> Option<()> {
        let (id, sent) = match self.tasks.join_next_with_id().await? {
            Ok((id, sent)) => (id, sent),
            Err(err) => {
                error!(panicked = err.is_panic(), "notifications: a push broke off");
                (err.id(), Ok(()))
            }
        };
        self.hosts.remove(&id);
        if let Err(err) = sent {
            let error = loggable_database_error(&err);
            warn!(%error, "notifications: the result of a push was not recorded");
        }
        Some(())
    }

    /// Waits until a claim can find more than the last one did: until one ends
    /// where 32 are under way, or until fewer than [`HOST_BATCH`] go to a host
    /// that was busy. The rest of what waits for that host is then claimed in
    /// eights, and not searched once for each push.
    async fn make_room(&mut self) {
        let (full, busy) = (self.under_way() >= BATCH, self.busy().len());
        while self.next().await.is_some() {
            if full || self.busy().len() < busy {
                return;
            }
        }
        std::future::pending().await
    }
}

/// Starts to send at most `most` of the wake-ups of `wanted` that are due, until
/// 32 are under way in `sends`. Returns how many it took on.
async fn send_due(
    state: &AppState,
    wanted: &[PushKind],
    most: i64,
    sends: &mut Sends,
) -> Result<i64, String> {
    let kinds: Vec<&str> = kinds(state)
        .filter(|kind| wanted.iter().any(|wanted| wanted.code() == *kind))
        .collect();
    let claims: Vec<Claim> = sqlx::query_as(CLAIM)
        .bind(&kinds)
        .bind(most.min(BATCH.saturating_sub(sends.under_way())))
        .bind(sends.busy())
        .fetch_all(state.pool())
        .await
        .map_err(|err| loggable_database_error(&err).to_string())?;
    let claimed = i64::try_from(claims.len()).unwrap_or(BATCH);
    for claim in claims.into_iter().filter(|claim| !claim.7) {
        let host = claim.2.split('/').nth(2).unwrap_or_default().to_owned();
        let task = sends.tasks.spawn(send(state.clone(), claim));
        sends.hosts.insert(task.id(), host);
    }
    Ok(claimed)
}

/// One round: marks the devices of accounts whose news is due, and sends the
/// wake-ups of `kinds` that are due, at most 32 of each. Returns the larger
/// number that it took on. The log names no device and no account.
///
/// # Errors
///
/// A description of the database error that kept it from starting.
pub async fn wake_due(state: &AppState, kinds: &[PushKind]) -> Result<usize, String> {
    let settled = news::mark_due(state)
        .await
        .map_err(|err| loggable_database_error(&err).to_string())?;
    let mut sends = Sends::default();
    let claimed = send_due(state, kinds, BATCH, &mut sends).await?;
    while sends.next().await.is_some() {}
    Ok(usize::try_from(claimed).unwrap_or(0).max(settled))
}

async fn send(
    state: AppState,
    (device, kind, address, wake, tries, expired, has_news, _): Claim,
) -> Result<(), sqlx::Error> {
    let settle = |statement: &'static str| {
        sqlx::query(statement)
            .bind(&device)
            .bind(&address)
            .bind(wake)
    };
    if expired == Some(true) {
        let ended = settle(SETTLE_NEWS).bind(false);
        return ended.execute(state.pool()).await.map(drop);
    }
    // The claim took only kinds that have a provider.
    let Some(provider) = PushKind::from_code(&kind).and_then(|k| state.push_provider(k)) else {
        return Ok(());
    };
    // The same text for each cause, so the push service does not learn which.
    let text = if has_news {
        PushText::News
    } else {
        PushText::SignIn
    };
    let sent = tokio::time::timeout(SEND_TIME, provider.wake(&address, text)).await;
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
    settle(DROP)
        .bind(sent == Ok(Wake::Gone))
        .execute(state.pool())
        .await?;
    let ended = if expired.is_some() {
        SETTLE_NEWS
    } else {
        SETTLE
    };
    let ended = settle(ended).bind(sent == Ok(Wake::Taken));
    ended.execute(state.pool()).await.map(drop)
}

/// The task: rounds of [`wake_due`] until shutdown, for the services that the
/// hub's own code names.
pub(crate) async fn wake_devices(state: AppState, shutdown: CancellationToken) -> TaskExit {
    if kinds(&state).next().is_none() {
        return TaskExit::NothingToRun;
    }
    loop {
        let round = async {
            match wake_due(&state, &SERVICES).await {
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

/// The task for distributors, whose servers anybody may run. It waits for no
/// round to end: each push that ends makes room for the next, and a slow server
/// fills no more than half of the places. [`wake_devices`] marks their targets
/// for news.
pub(crate) async fn wake_distributors(state: AppState, shutdown: CancellationToken) -> TaskExit {
    if state.push_provider(PushKind::UnifiedPush).is_none() {
        return TaskExit::NothingToRun;
    }
    let mut sends = Sends::default();
    loop {
        match send_due(&state, &[PushKind::UnifiedPush], HOST_BATCH, &mut sends).await {
            Ok(HOST_BATCH) if !shutdown.is_cancelled() => continue,
            Ok(_) => {}
            Err(why) => warn!(why, "notifications: no push to a distributor can be sent"),
        }
        tokio::select! {
            biased;
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            () = sends.make_room() => {}
            () = tokio::time::sleep(POLL) => {}
        }
    }
}
