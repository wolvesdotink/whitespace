//! Uploads in parts, section 5.8 of the binding: an upload that outlives
//! its request, waits for the next one, and belongs to one request at a
//! time.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use tokio::sync::{Mutex as Lock, OwnedMutexGuard, watch};
use tokio::task::AbortHandle;
use tokio::time::Instant;
use ws_protocol::AccountId;
use ws_protocol::http::UPLOAD_OFFSET_HEADER;
use ws_storage::{KeySource, StateStore, StorageBackend, SystemClock, Upload};

use crate::problem::code_of;
use crate::router::{Stop, body_len, grant_envelope, receive, refusal, until_deadline};
use crate::{Limits, Shared};

/// The unfinished uploads in parts, by their grant envelope, byte for
/// byte.
///
/// An upload stands here from its first request until its last byte, its
/// `DELETE`, its deadline, or the end of its waiting.
pub(crate) struct Parts<U> {
    uploads: Mutex<Uploads<U>>,
    limits: Limits,
}

type Uploads<U> = HashMap<Arc<[u8]>, Entry<U>>;

struct Entry<U> {
    slot: Arc<Slot<U>>,
    /// Set while no request holds the upload.
    waiting: Option<Waiting>,
}

struct Slot<U> {
    /// Only who holds this lock writes to the upload.
    upload: Arc<Lock<Option<Kept<U>>>>,
    /// Goes up with each request that wants the upload. The request that
    /// holds it sees that and lets go after the write it is in.
    turn: watch::Sender<u64>,
}

/// An upload, and how long it stays without another byte.
struct Kept<U> {
    upload: U,
    account: AccountId,
    /// When its last byte arrived. The wait counts from here, so that a
    /// request that brings none does not make it longer.
    last: Instant,
    /// When the wait is over: the time to wait after the last byte, or the
    /// completion deadline of the grant if that comes first.
    end: Instant,
}

impl<U> Kept<U> {
    /// An upload whose last byte arrived now, and that stays for `wait`.
    fn new(upload: U, account: AccountId, wait: Duration) -> Self {
        let last = Instant::now();
        let end = last.checked_add(wait).unwrap_or(last);
        Self {
            upload,
            account,
            last,
            end,
        }
    }
}

struct Waiting {
    /// [`Kept::last`], which tells this wait from a later one.
    last: Instant,
    account: AccountId,
    /// Whether it waits for longer than the gap between two parts, so that
    /// the limits count it.
    counts: bool,
    timer: AbortHandle,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.timer.abort();
    }
}

/// The one request that an upload belongs to. Dropped, it lets the upload
/// wait, or forgets the place if the upload is gone.
struct Turn<U: Send + 'static> {
    parts: Arc<Parts<U>>,
    grant: Arc<[u8]>,
    upload: OwnedMutexGuard<Option<Kept<U>>>,
    turn: watch::Receiver<u64>,
}

impl<U: Send + 'static> Drop for Turn<U> {
    // The lock opens after this, so the next request finds the place as it
    // is left here.
    fn drop(&mut self) {
        match &*self.upload {
            Some(kept) => self.parts.park(&self.grant, kept),
            None => drop(self.parts.lock().remove(&self.grant)),
        }
    }
}

impl<U: Send + 'static> Parts<U> {
    pub(crate) fn new(limits: Limits) -> Self {
        Self {
            uploads: Mutex::default(),
            limits,
        }
    }

    // No code panics while it holds this lock.
    fn lock(&self) -> MutexGuard<'_, Uploads<U>> {
        self.uploads.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the upload under `grant` from the request that holds it, which
    /// ends the write it is in and writes nothing after that. `Ok(None)` if
    /// there is none and `begin` is false; with `begin`, an empty place for
    /// a new one.
    ///
    /// # Errors
    ///
    /// `grant_in_use` if a later request took the upload meanwhile, and
    /// `unavailable` if the write does not end within `patience`, or if
    /// there is no place for a new upload.
    async fn take(
        self: &Arc<Self>,
        grant: &Arc<[u8]>,
        begin: bool,
        patience: Duration,
    ) -> Result<Option<Turn<U>>, &'static str> {
        loop {
            let (slot, mut turn) = {
                let mut uploads = self.lock();
                let Some(entry) = uploads.get(grant) else {
                    return if begin {
                        self.place(&mut uploads, grant).map(Some)
                    } else {
                        Ok(None)
                    };
                };
                let slot = Arc::clone(&entry.slot);
                slot.turn.send_modify(|turn| *turn = turn.wrapping_add(1));
                let turn = slot.turn.subscribe();
                (slot, turn)
            };
            let upload = tokio::select! {
                biased;
                _ = turn.changed() => return Err("grant_in_use"),
                upload = tokio::time::timeout(patience, Arc::clone(&slot.upload).lock_owned()) => {
                    upload.map_err(|_| "unavailable")?
                }
            };
            // An upload that ended meanwhile left its place: look again.
            let ended = {
                let mut uploads = self.lock();
                match uploads.get_mut(grant) {
                    Some(entry) if Arc::ptr_eq(&entry.slot, &slot) => {
                        entry.waiting = None;
                        false
                    }
                    _ => true,
                }
            };
            if !ended {
                return Ok(Some(Turn {
                    parts: Arc::clone(self),
                    grant: Arc::clone(grant),
                    upload,
                    turn,
                }));
            }
        }
    }

    /// A place for a new upload, which belongs to the caller from the start.
    fn place(
        self: &Arc<Self>,
        uploads: &mut Uploads<U>,
        grant: &Arc<[u8]>,
    ) -> Result<Turn<U>, &'static str> {
        // As many as send and wait at once. Those in the gap between two
        // parts count for neither.
        let most = self.limits.max_concurrent_uploads;
        if uploads.len() >= most.saturating_add(self.limits.max_waiting_uploads) {
            return Err("unavailable");
        }
        let lock = Arc::<Lock<_>>::default();
        // Nobody else knows the lock yet, so it is free.
        let upload = Arc::clone(&lock)
            .try_lock_owned()
            .map_err(|_| "unavailable")?;
        let slot = Arc::new(Slot {
            upload: lock,
            turn: watch::Sender::new(0),
        });
        let turn = slot.turn.subscribe();
        let waiting = None;
        uploads.insert(Arc::clone(grant), Entry { slot, waiting });
        Ok(Turn {
            parts: Arc::clone(self),
            grant: Arc::clone(grant),
            upload,
            turn,
        })
    }

    /// Lets the upload under `grant` wait.
    fn park(self: &Arc<Self>, grant: &Arc<[u8]>, kept: &Kept<U>) {
        let mut uploads = self.lock();
        // Without a runtime the provider is going down.
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            let gone = uploads.remove(grant);
            drop(uploads);
            drop(gone);
            return;
        };
        let Some(entry) = uploads.get_mut(grant) else {
            return;
        };
        let (account, last, end) = (kept.account, kept.last, kept.end);
        let gap = last.checked_add(self.limits.upload_gap).unwrap_or(end);
        let timer = runtime.spawn({
            let (parts, grant) = (Arc::downgrade(self), Arc::clone(grant));
            async move {
                tokio::time::sleep_until(gap.min(end)).await;
                if let Some(parts) = parts.upgrade() {
                    parts.count(&grant, last, account);
                }
                tokio::time::sleep_until(end).await;
                if let Some(parts) = parts.upgrade() {
                    parts.end_wait(&grant, last);
                }
            }
        });
        entry.waiting = Some(Waiting {
            last,
            account,
            counts: false,
            timer: timer.abort_handle(),
        });
    }

    /// Counts the upload under `grant`, whose last byte arrived at `last`, as
    /// a waiting one, and lets go of the longest waiting one that is over a
    /// limit.
    fn count(&self, grant: &Arc<[u8]>, last: Instant, account: AccountId) {
        // Dropping an upload releases its reservation and its bytes, which
        // needs no lock of ours.
        let mut gone = Vec::new();
        let mut uploads = self.lock();
        let entry = uploads.get_mut(grant);
        match entry.and_then(|entry| entry.waiting.as_mut()) {
            Some(waiting) if waiting.last == last => waiting.counts = true,
            _ => return,
        }
        for (of, most) in [
            (Some(account), self.limits.max_waiting_uploads_per_account),
            (None, self.limits.max_waiting_uploads),
        ] {
            let waiting = uploads.iter().filter_map(|(grant, entry)| {
                let waiting = entry.waiting.as_ref()?;
                (waiting.counts && of.is_none_or(|account| account == waiting.account))
                    .then_some((waiting.last, grant))
            });
            if waiting.clone().count() > most
                && let Some((_, grant)) = waiting.min_by_key(|(last, _)| *last)
            {
                let grant = Arc::clone(grant);
                gone.extend(uploads.remove(&grant));
            }
        }
        drop(uploads);
    }

    /// Lets go of the upload under `grant` if it still waits since `last`.
    fn end_wait(&self, grant: &Arc<[u8]>, last: Instant) {
        let mut uploads = self.lock();
        let gone = match uploads.get(grant) {
            Some(Entry {
                waiting: Some(waiting),
                ..
            }) if waiting.last == last => uploads.remove(grant),
            _ => None,
        };
        drop(uploads);
        drop(gone);
    }
}

/// How a request for an upload in parts ended.
enum Outcome {
    /// The upload stands at this offset.
    Reached(u64),
    /// The object is stored.
    Stored,
    /// A refusal, with the offset at which the upload stands, if the
    /// request knows it.
    Refused(&'static str, Option<u64>),
}

/// `POST` with an offset: a part.
pub(crate) async fn part<B, S, K, C>(shared: &Arc<Shared<B, S, K, C>>, request: Request) -> Response
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    let refuse = |code: &str| refusal(shared, &Method::POST, code);
    if !shared.provider.recovered() {
        return refuse("unavailable");
    }
    let headers = request.headers();
    let parsed = grant_envelope(headers).and_then(|grant| {
        let offset = offset_of(headers).ok_or("malformed")?;
        Ok((grant, offset, body_len(headers, &shared.limits)?))
    });
    let (grant, offset, declared) = match parsed {
        Ok(parsed) => parsed,
        Err(code) => return refuse(code),
    };
    if declared == 0 {
        return refuse("size_mismatch");
    }
    let Ok(permit) = shared.uploads.clone().try_acquire_owned() else {
        return refuse("unavailable");
    };
    // A task of its own, so that a client that goes away in the middle of
    // a write ends the request after the write and not in it: the upload
    // could not go on from half a write.
    let handled = tokio::spawn({
        let shared = Arc::clone(shared);
        async move {
            let _permit = permit;
            take_part(&shared, &grant.into(), offset, declared, request).await
        }
    });
    let outcome = handled
        .await
        .unwrap_or(Outcome::Refused("provider_failure", None));
    match outcome {
        Outcome::Reached(offset) => at_offset(StatusCode::ACCEPTED.into_response(), Some(offset)),
        Outcome::Stored => StatusCode::NO_CONTENT.into_response(),
        Outcome::Refused(code, offset) => at_offset(refuse(code), offset),
    }
}

async fn take_part<B, S, K, C>(
    shared: &Shared<B, S, K, C>,
    grant: &Arc<[u8]>,
    offset: u64,
    declared: u64,
    request: Request,
) -> Outcome
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    let patience = shared.limits.upload_idle_timeout;
    let mut turn = match shared.parts.take(grant, offset == 0, patience).await {
        Ok(Some(turn)) => turn,
        Ok(None) => return Outcome::Refused("offset_mismatch", Some(0)),
        Err(code) => return Outcome::Refused(code, None),
    };
    let left = |grant: &_| until_deadline(shared, grant);
    let wait = |grant: &_| {
        left(grant)
            .unwrap_or_default()
            .min(shared.limits.upload_wait)
    };
    let Turn {
        upload: place,
        turn: later,
        ..
    } = &mut turn;
    let mut kept = match place.take() {
        Some(kept) => kept,
        None => match shared.provider.start_upload(grant, None).await {
            Ok(upload) => {
                let (account, wait) = (upload.grant().account, wait(upload.grant()));
                Kept::new(upload, account, wait)
            }
            Err(error) => return Outcome::Refused(code_of(&error), None),
        },
    };
    let upload = &mut kept.upload;
    let size = upload.grant().size;
    let begun = upload.received();
    let received = if left(upload.grant()).is_none() {
        Err(Stop::losing("expired"))
    } else if offset != begun {
        Err(Stop::keeping("offset_mismatch"))
    } else if declared > size.saturating_sub(begun) {
        Err(Stop::keeping("size_mismatch"))
    } else {
        let superseded = async {
            let _ = later.changed().await;
        };
        receive(shared, upload, declared, request.into_body(), superseded).await
    };
    let reached = upload.received();
    let lost = received.as_ref().is_err_and(|stop| stop.lost);
    if reached == size && !lost {
        // Whole, also if the request ended early right behind the last
        // byte: no later part could end this upload.
        return match kept.upload.finish().await {
            Ok(_) => Outcome::Stored,
            Err(error) => Outcome::Refused(code_of(&error), None),
        };
    }
    if lost || reached == 0 {
        // Nothing to go on from: the grant is free again at once.
        kept.upload.abort().await;
    } else {
        if reached > begun {
            let wait = wait(kept.upload.grant());
            kept = Kept::new(kept.upload, kept.account, wait);
        }
        **place = Some(kept);
    }
    // The offset says that the upload is still there, for this request.
    let there = place.is_some().then_some(reached);
    match received {
        Ok(()) => Outcome::Reached(reached),
        Err(stop) if stop.code == "grant_in_use" => Outcome::Refused(stop.code, None),
        Err(stop) => Outcome::Refused(stop.code, there),
    }
}

/// `HEAD`: how far the upload is. The request that sent its bytes ends, so
/// the offset holds until the next one.
pub(crate) async fn reached<B, S, K, C>(
    shared: &Shared<B, S, K, C>,
    headers: &HeaderMap,
) -> Response
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    match held(shared, headers).await {
        Ok(turn) => {
            let kept = turn.as_ref().and_then(|turn| turn.upload.as_ref());
            let offset = kept.map_or(0, |kept| kept.upload.received());
            at_offset(StatusCode::NO_CONTENT.into_response(), Some(offset))
        }
        Err(code) => refusal(shared, &Method::HEAD, code),
    }
}

/// `DELETE`: gives the upload up, bytes and reservation. The same answer
/// if there is none.
pub(crate) async fn give_up<B, S, K, C>(
    shared: &Shared<B, S, K, C>,
    headers: &HeaderMap,
) -> Response
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    match held(shared, headers).await {
        Ok(turn) => {
            if let Some(mut turn) = turn
                && let Some(kept) = turn.upload.take()
            {
                kept.upload.abort().await;
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Err(code) => refusal(shared, &Method::DELETE, code),
    }
}

/// The upload under the grant of a request without a body. One past its
/// deadline ends here, and is none any more.
async fn held<B, S, K, C>(
    shared: &Shared<B, S, K, C>,
    headers: &HeaderMap,
) -> Result<Option<Turn<Upload<B, S, K, C>>>, &'static str>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    if !shared.provider.recovered() {
        return Err("unavailable");
    }
    let grant = grant_envelope(headers)?.into();
    let patience = shared.limits.upload_idle_timeout;
    let mut turn = shared.parts.take(&grant, false, patience).await?;
    if let Some(turn) = &mut turn
        && let Some(kept) = turn
            .upload
            .take_if(|kept| until_deadline(shared, kept.upload.grant()).is_none())
    {
        kept.upload.abort().await;
    }
    Ok(turn)
}

/// The offset a request names: one header, decimal digits only.
fn offset_of(headers: &HeaderMap) -> Option<u64> {
    let mut values = headers.get_all(UPLOAD_OFFSET_HEADER).iter();
    let value = values.next()?.to_str().ok()?;
    if values.next().is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn at_offset(mut response: Response, offset: Option<u64>) -> Response {
    if let Some(offset) = offset {
        response
            .headers_mut()
            .insert(UPLOAD_OFFSET_HEADER, HeaderValue::from(offset));
    }
    response
}
