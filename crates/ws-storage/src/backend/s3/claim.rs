//! The claim on a bucket: one process at a time writes to it and deletes
//! from it, also when the other has a copy of the database.
//!
//! The objects `claims/<number>` are the claims, and the highest number
//! holds. A process creates the next number only if no object has it. While
//! it holds, it rewrites its object and looks for a higher number, both in
//! one renewal. It may write to the bucket until
//! [`hold`](ClaimTimings::hold) after the start of its last renewal that
//! succeeded. Nobody creates the next number before the object of the
//! holder stayed the same for [`take_over`](ClaimTimings::take_over), which
//! is longer.
//!
//! A holder that comes back at the last moment and a process that takes over
//! at the same time cannot both go on. The holder writes its object and then
//! looks for the next number. The other creates that number and then reads
//! the object of the holder. Whichever acts second sees the first.
//!
//! All times are those of the monotonic clock of one process. The bucket
//! must answer a read with the last write, as the S3 API promises.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use tokio::sync::{RwLock, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, sleep_until, timeout};
use tracing::{error, info, warn};
use ws_s3::{Bucket, Error};

use super::unavailable;
use crate::{GenerationId, StorageError};

/// What the key of every claim starts with. The rest is its number, with
/// leading zeros.
const PREFIX: &str = "claims/";

/// What a claim holds after an orderly stop.
const RELEASED: &[u8] = b"released";

/// Longer than any claim this module writes.
const MAX_CLAIM_LEN: usize = 256;

/// The times of the claim on a bucket, see
/// [`S3Backend::open`](crate::S3Backend::open).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimTimings {
    /// How often the holder renews its claim. A renewal that failed is
    /// tried again after a tenth of it, and ends after eight tenths. 10
    /// seconds by default.
    pub renew: Duration,
    /// How long after the start of a renewal that succeeded the holder may
    /// write. 20 seconds by default: one renewal may fail.
    pub hold: Duration,
    /// How long a claim must stay the same before another process takes
    /// over. 30 seconds by default. What the bucket received from the holder
    /// before `hold` ended has the difference to take effect.
    pub take_over: Duration,
}

impl Default for ClaimTimings {
    fn default() -> Self {
        Self {
            renew: Duration::from_secs(10),
            hold: Duration::from_secs(20),
            take_over: Duration::from_secs(30),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    Until(Instant),
    /// Another process took over, or this one released the claim.
    Lost,
}

/// The claim of this process on the bucket. Dropping it ends the renewals,
/// and another process can take over after a while.
pub(super) struct BucketClaim {
    bucket: Arc<Bucket>,
    key: String,
    held: watch::Sender<Held>,
    /// Shared by everything that writes to the bucket, the renewals too. A
    /// release takes it alone, so that no request of this process is on its
    /// way when the next one starts.
    writes: Arc<RwLock<()>>,
    renewals: JoinHandle<()>,
}

impl Drop for BucketClaim {
    fn drop(&mut self) {
        self.renewals.abort();
    }
}

impl BucketClaim {
    /// Takes the claim, or fails with [`StorageError::BackendClaimed`] if
    /// another process holds it.
    pub(super) async fn take(
        bucket: Arc<Bucket>,
        timings: ClaimTimings,
    ) -> Result<Self, StorageError> {
        let earlier = numbers(&bucket).await.map_err(unavailable)?;
        let last = earlier.iter().max().copied();
        let seen = match last {
            Some(last) => Some((key(last), free(&bucket, &key(last), timings).await?)),
            None => None,
        };
        let number = last
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(StorageError::Corrupt("claim number"))?;
        let key = key(number);
        // A generation id is 128 random bits, which is all a token needs.
        let token = GenerationId::random()?;
        let started = Instant::now();
        let create = async || {
            let created = bucket.put_new(&key, beat(token, 0)).await;
            created.map_err(unavailable)
        };
        if !create().await? {
            return Err(StorageError::BackendClaimed);
        }
        // The object exists now, so only a bucket that ignores the condition
        // takes it again.
        if create().await? {
            bucket.delete(&key).await.map_err(unavailable)?;
            return Err(StorageError::Unfit(
                "the bucket ignores the condition If-None-Match, which keeps two processes \
                 apart. Use a service that knows conditional writes"
                    .to_owned(),
            ));
        }
        if let Some((last, seen)) = seen
            && read(&bucket, &last).await? != Some(seen)
        {
            // Its holder came back. Without this number it may never notice.
            bucket.delete(&key).await.map_err(unavailable)?;
            return Err(StorageError::BackendClaimed);
        }
        for number in earlier {
            if let Err(error) = bucket.delete(&self::key(number)).await {
                warn!(%error, "could not delete an old claim; the next start does");
            }
        }

        let held = watch::Sender::new(Held::Until(started + timings.hold));
        let writes = Arc::<RwLock<()>>::default();
        let renewals = Renewals {
            bucket: Arc::clone(&bucket),
            number,
            token,
            held: held.clone(),
            writes: Arc::clone(&writes),
            timings,
            started,
        };
        Ok(Self {
            bucket,
            key,
            held,
            writes,
            renewals: tokio::spawn(renewals.run()),
        })
    }

    /// Runs `work`, which writes to the bucket, while this process holds the
    /// claim. Once it does not, `work` is dropped, which closes its
    /// connection, or never starts.
    ///
    /// Fails with [`StorageError::Unavailable`] while the claim cannot be
    /// renewed, and with [`StorageError::BackendClaimed`] once it is lost.
    pub(super) async fn while_held<T>(
        &self,
        work: impl Future<Output = Result<T, StorageError>>,
    ) -> Result<T, StorageError> {
        let _writing = self.writes.read().await;
        let mut held = self.held.subscribe();
        let mut work = std::pin::pin!(work);
        loop {
            let until = match *held.borrow_and_update() {
                Held::Until(until) => until,
                Held::Lost => return Err(StorageError::BackendClaimed),
            };
            if Instant::now() >= until {
                let text = "the claim on the bucket could not be renewed";
                return Err(StorageError::Unavailable(text.to_owned()));
            }
            tokio::select! {
                biased;
                // A renewal moves the end, so the loop looks again.
                _ = held.changed() => {}
                () = sleep_until(until) => {}
                done = &mut work => return done,
            }
        }
    }

    /// Ends once another process took the claim, or this one released it.
    pub(super) async fn lost(&self) {
        let mut held = self.held.subscribe();
        // It fails only without a sender, and `self` is one.
        let _ = held.wait_for(|held| *held == Held::Lost).await;
    }

    /// Waits for the writes under way and gives the claim up, so that the
    /// next process need not wait. No write starts after the call.
    pub(super) async fn release(&self) -> Result<(), StorageError> {
        let _alone = self.writes.write().await;
        self.renewals.abort();
        match self.held.send_replace(Held::Lost) {
            Held::Until(until) if Instant::now() < until => {}
            // Another process has it, or a write was dropped at the end of
            // the hold and may be on its way: the next process waits.
            Held::Until(_) | Held::Lost => return Ok(()),
        }
        let released = Bytes::from_static(RELEASED);
        let released = self.bucket.put(&self.key, released).await;
        released.map_err(unavailable)
    }
}

/// What renews the claim `number`.
struct Renewals {
    bucket: Arc<Bucket>,
    number: u64,
    token: GenerationId,
    held: watch::Sender<Held>,
    writes: Arc<RwLock<()>>,
    timings: ClaimTimings,
    /// When this process began to create the claim.
    started: Instant,
}

impl Renewals {
    /// Renews the claim until another process has a higher one.
    async fn run(self) {
        let tenth = self.timings.renew / 10;
        let mut next = self.started + self.timings.renew;
        for count in 1u64.. {
            sleep_until(next).await;
            let writing = self.writes.read().await;
            let started = Instant::now();
            let renewed = timeout(tenth * 8, self.renew(count)).await;
            next = Instant::now() + tenth;
            match renewed {
                Ok(Ok(true)) => {
                    self.held
                        .send_replace(Held::Until(started + self.timings.hold));
                    next = started + self.timings.renew;
                }
                Ok(Ok(false)) => {
                    error!("another process took the claim on the bucket");
                    self.held.send_replace(Held::Lost);
                    return;
                }
                Ok(Err(error)) => warn!(%error, "could not renew the claim on the bucket"),
                Err(_) => warn!("the bucket did not answer in time to renew the claim on it"),
            }
            // Not before the outcome is noted: a release would be undone.
            drop(writing);
        }
    }

    /// Writes the claim again, and only then looks for a higher one, see the
    /// module docs. Returns whether this process still holds it.
    async fn renew(&self, count: u64) -> Result<bool, Error> {
        let beat = beat(self.token, count);
        self.bucket.put(&key(self.number), beat).await?;
        let claims = numbers(&self.bucket).await?;
        Ok(claims.into_iter().all(|other| other <= self.number))
    }
}

/// Waits until the claim `key` is free, and returns what it holds then.
/// Fails with [`StorageError::BackendClaimed`] if its holder lives.
async fn free(bucket: &Bucket, key: &str, timings: ClaimTimings) -> Result<Bytes, StorageError> {
    let seen = read(bucket, key).await?;
    // The holder wrote what this read before now, so the wait is not too
    // short.
    let since = Instant::now();
    let Some(seen) = seen else {
        return Err(StorageError::BackendClaimed);
    };
    if seen == RELEASED {
        return Ok(seen);
    }
    info!(
        seconds = timings.take_over.as_secs(),
        "the last process on this bucket did not release it; waiting to see that it has ended"
    );
    while since.elapsed() < timings.take_over {
        sleep(timings.renew / 2).await;
        if read(bucket, key).await?.as_ref() != Some(&seen) {
            return Err(StorageError::BackendClaimed);
        }
    }
    Ok(seen)
}

/// The numbers of the claims in the bucket.
async fn numbers(bucket: &Bucket) -> Result<Vec<u64>, Error> {
    let claims = bucket.list(PREFIX).await?;
    let number = |key: &str| key.strip_prefix(PREFIX)?.parse::<u64>().ok();
    Ok(claims
        .iter()
        .filter_map(|claim| number(&claim.key))
        .collect())
}

async fn read(bucket: &Bucket, key: &str) -> Result<Option<Bytes>, StorageError> {
    match bucket.get(key, MAX_CLAIM_LEN).await {
        Ok(claim) => Ok(Some(claim)),
        Err(Error::NoSuchKey) => Ok(None),
        Err(error) => Err(unavailable(error)),
    }
}

fn key(number: u64) -> String {
    format!("{PREFIX}{number:020}")
}

/// What the holder writes at its renewal `count`: never the same twice.
fn beat(token: GenerationId, count: u64) -> Bytes {
    Bytes::from(format!("held {token} {count}"))
}
