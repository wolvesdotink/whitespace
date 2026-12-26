//! A model test of the per-account byte accounting of the Postgres state
//! store.
//!
//! Each sequence starts from an empty state and runs generated steps from
//! a fixed seed: leases of several accounts over shared and distinct
//! objects, present and absent, with and without end, short and long;
//! reservations, completions, attachments and abandoned uploads; files
//! that are lost or truncated and the reconciliation that notices; the
//! hold sweep and the retention sweep; and a system clock that moves
//! forward and back, also between two reads inside one step. After every
//! step it checks these invariants at the provider clock, the larger of
//! the stored clock value and the system time:
//!
//! - I1: for every account, the sizes of its live holds with a size plus
//!   its pending uploads that no such hold covers, each content id and size
//!   counted once, are at most the limit;
//! - I2: every attached generation of a live object has a live hold with a
//!   size;
//! - I3: an object is charged at most once per account: each hold of a
//!   content id charges the object's size, and the usage the store
//!   reports equals the usage computed here from the rows;
//! - I4: after a hold sweep at reading C, no hold with a size has passed at
//!   C, so no hold that passed before the last sweep can count;
//! - I5: an expired hold is no hold, and a hold is sized only on a file
//!   that exists: a hold gains a size, or a hold with a size that had
//!   passed at the step's reading is extended, only in a step that finds
//!   its object attached with its file present at the recorded length,
//!   before or after the step, so that the step admits the size;
//! - I6: step 2 discards an upload as a copy of an attached object only if
//!   the attached generation's file is present at its recorded length;
//! - I7: no hold outlasts its object: every hold's retain until is at most
//!   the retain until of its object;
//! - I8: once an account was ended (rule 6 of the state store), no hold,
//!   grant record or object names it, its usage is zero, and no lease or
//!   reservation of it succeeds, neither while the list of ended accounts
//!   holds it nor after the sweep removed it;
//! - I9: ending an account leaves every object that a live hold with a
//!   size of another account kept attached and live;
//! - I10: an ended account stays on the list of ended accounts until a
//!   sweep whose reading is at least 4200 seconds after the first reading
//!   a sweep noted for it.
//!
//! An account ends in a step of its own, with the grants of its uploads
//! and two grants it never used. After that, the hub signs nothing for it,
//! but what it signed before can still arrive: the sequence delivers late
//! leases for it, issued at the stored provider clock of the ending or up
//! to the clock skew after it, as a hub clock ahead by the skew would sign
//! them,
//! and every reservation for it uses one of the unused grants or a grant
//! issued at the ending that the hub did not name.
//!
//! The presence of files is a map in the test, which the missing check
//! reads, as the provider's check reads the backend: a lost file is gone,
//! a truncated one has another length than the recorded size. A file is
//! lost or truncated in a step of its own, or right before a lease or an
//! attachment in the same step, so that the loss lands after every check
//! the provider makes before that step and before the step's admission.
//!
//! A failure prints the seed and every step up to the failing one. A
//! failing seed can be turned into a named regression test with
//! [`run_sequence`].

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use ws_protocol::{AccountId, ContentId, GrantId, MediaType, UnixTime};
use ws_storage::rules::is_live;
use ws_storage::{
    AccountLimits, CompleteOutcome, Fencer, GenerationId, HeldFence, LeaseOutcome, LeaseRequest,
    MissingCheck, PgStateStore, RemovalOutcome, Reservation, ReserveOutcome, ServableOutcome,
    StagedObject, StateStore, SystemClock, TryFencer, UploadId, end_account,
};

/// The system time every sequence starts at.
const T0: u64 = 1_800_000_000;
/// The byte limit of every account: a few kilobytes, so it binds often.
const LIMIT: u64 = 4096;
/// How many accounts lease and upload.
const ACCOUNTS: u8 = 3;
/// The objects, by size. Two or three of them fill an account.
const SIZES: [u64; 5] = [700, 1300, 2100, 2800, 1700];
/// Steps per sequence.
const STEPS: usize = 90;
/// Sequences per test function. Six functions run in parallel.
const SEQUENCES: u64 = 17;
/// How long a grant is valid.
const GRANT_LIFETIME: u64 = 900;

fn limits() -> AccountLimits {
    AccountLimits {
        max_uploads: Some(4),
        max_bytes: Some(LIMIT),
    }
}

fn account(index: u8) -> AccountId {
    AccountId::from_bytes([index + 1; 16])
}

fn content_id(object: usize) -> ContentId {
    ContentId::of(&[u8::try_from(object).unwrap_or(0), 0x6d])
}

/// SplitMix64: small, seeded and deterministic.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n).unwrap_or(1)).unwrap_or(0)
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())]
    }
}

/// A system clock that reads its base time, except that the next reads
/// return queued values first: a clock that jumps forward and back
/// between two reads of one step.
#[derive(Clone, Default)]
struct ScriptClock {
    base: Arc<AtomicU64>,
    spikes: Arc<Mutex<VecDeque<u64>>>,
}

impl ScriptClock {
    fn base(&self) -> u64 {
        self.base.load(Ordering::SeqCst)
    }

    fn set(&self, secs: u64) {
        self.base.store(secs, Ordering::SeqCst);
    }

    fn spike(&self, secs: u64, reads: usize) {
        let mut spikes = self.spikes.lock().unwrap_or_else(PoisonError::into_inner);
        spikes.clear();
        spikes.extend(std::iter::repeat_n(secs, reads));
    }

    fn clear_spikes(&self) {
        self.spikes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

impl SystemClock for ScriptClock {
    fn now(&self) -> UnixTime {
        let spike = self
            .spikes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front();
        UnixTime::from_secs(spike.unwrap_or_else(|| self.base()))
    }
}

/// A system clock fixed at one value, for reading the usage at the
/// provider clock the invariants use.
struct Fixed(UnixTime);

impl SystemClock for Fixed {
    fn now(&self) -> UnixTime {
        self.0
    }
}

#[derive(Debug, Clone, Copy)]
enum Term {
    Short,
    Hold,
    Long,
    Never,
}

impl Term {
    fn until(self, now: u64) -> UnixTime {
        match self {
            Self::Short => UnixTime::from_secs(now + 600),
            Self::Hold => UnixTime::from_secs(now + 6 * 3600),
            Self::Long => UnixTime::from_secs(now + 30_000),
            Self::Never => UnixTime::NEVER,
        }
    }
}

/// One generated step.
#[derive(Debug, Clone)]
enum Op {
    Lease {
        account: u8,
        objects: Vec<usize>,
        term: Term,
        conditional: bool,
    },
    Reserve {
        account: u8,
        object: usize,
        wrong_size: bool,
        /// For an ended account: a grant the hub did not name to the
        /// ending, issued at the ending.
        fresh: bool,
    },
    /// A lease of an ended account that the hub signed before the
    /// ending, issued `after` seconds after the provider clock of the
    /// ending, and delivered now.
    LateLease {
        account: u8,
        objects: Vec<usize>,
        after: u64,
        conditional: bool,
    },
    Complete(usize),
    Attach(usize),
    Abandon(usize),
    /// A file is lost, and with `detect` a download notices at once.
    Lose {
        object: usize,
        detect: bool,
    },
    Truncate(usize),
    /// A file is lost or truncated, and `then` runs right away: an
    /// ordinary lease that lists the object, or step 2 of an upload of it.
    LoseThen {
        object: usize,
        truncate: bool,
        then: Box<Op>,
    },
    Detect(usize),
    HoldSweep,
    RetentionSweep,
    Advance(u64),
    Back(u64),
    /// The next `reads` reads of the system time return a later value,
    /// then it is back at its base. With `then`, that step runs right
    /// away, so the jump lands between two reads inside it.
    Spike {
        secs: u64,
        reads: usize,
        then: Option<Box<Op>>,
    },
    /// The hub deleted the account and ends it at the provider.
    EndAccount(u8),
}

/// A row of `storage.account_holds`: content id, account, retain until
/// and size.
type HoldRow = (Vec<u8>, Vec<u8>, i64, Option<i64>);

/// A hold's content id and account.
type HoldKey = (Vec<u8>, Vec<u8>);

/// A grant record that counts as pending: grant id, account, content id
/// and size.
type RecordRow = (Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>, Option<i64>);

/// An upload the sequence started.
#[derive(Debug, Clone, Copy)]
struct UploadRec {
    staged: StagedObject,
    upload_id: UploadId,
    wrong_size: bool,
}

/// The state of one sequence.
struct Run {
    store: PgStateStore,
    clock: ScriptClock,
    /// The length of each generation's file, if it has one.
    files: Arc<Mutex<HashMap<GenerationId, u64>>>,
    uploads: Vec<UploadRec>,
    /// The reading of the last hold sweep.
    swept_at: Option<UnixTime>,
    /// The accounts that ended, each with the grants it never used, which
    /// its later reservations use.
    ended: BTreeMap<u8, Vec<(GrantId, UnixTime)>>,
    /// The stored provider clock right after the first ending of each
    /// ended account. The hub signed every late lease of the account at
    /// most the clock skew after it.
    ended_at: BTreeMap<u8, UnixTime>,
    /// The first reading a sweep noted for each account on the list of
    /// ended accounts, until a sweep is seen to remove it.
    first_seen: BTreeMap<u8, UnixTime>,
    /// Grant ids made for grants that were never used, counted.
    unused_grants: u64,
    log: Vec<String>,
    seed: u64,
}

fn no_fence() -> Box<Fencer> {
    Box::new(|_| Box::pin(async { Ok(Box::new(()) as HeldFence) }))
}

fn free_fence() -> Box<TryFencer> {
    Box::new(|_| Ok(Some(Box::new(()) as HeldFence)))
}

fn encode_time(secs: u64) -> i64 {
    i64::from_ne_bytes((secs ^ (1 << 63)).to_ne_bytes())
}

fn decode_time(value: i64) -> UnixTime {
    UnixTime::from_secs(u64::from_ne_bytes(value.to_ne_bytes()) ^ (1 << 63))
}

impl Run {
    fn missing(&self) -> Box<MissingCheck> {
        let files = Arc::clone(&self.files);
        Box::new(move |generations| {
            let files = files.lock().unwrap_or_else(PoisonError::into_inner);
            let lacks = |(generation, size)| files.get(&generation) != Some(&size);
            let missing = generations.into_iter().map(lacks).collect();
            Box::pin(async move { Ok(missing) })
        })
    }

    /// I6: an upload discarded as a copy of an attached object leaves a
    /// generation whose file is present at its recorded length.
    async fn check_kept(&self, staged: &StagedObject, outcome: ServableOutcome) {
        if outcome != ServableOutcome::AlreadyAttached {
            return;
        }
        let attached = self
            .store
            .attached_generation(staged.content_id)
            .await
            .unwrap();
        let present = attached.is_some_and(|(generation, size)| {
            self.files
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&generation)
                == Some(&size)
        });
        if !present {
            self.fail("I6: step 2 discarded an upload for a generation without its file");
        }
    }

    fn fail(&self, what: &str) -> ! {
        let mut steps = String::new();
        for (i, step) in self.log.iter().enumerate() {
            let _ = writeln!(steps, "  {i:3}: {step}");
        }
        panic!(
            "accounting model: seed {} broke {what}\nsteps:\n{steps}",
            self.seed
        );
    }

    async fn stored_clock(&self) -> UnixTime {
        let stored: i64 = sqlx::query_scalar("SELECT value FROM storage.provider_clock")
            .fetch_one(self.store.pool())
            .await
            .unwrap();
        decode_time(stored)
    }

    /// The provider clock the invariants use: the stored value or the
    /// system time, whichever is later, without consuming a spike.
    async fn provider_clock(&self) -> UnixTime {
        self.stored_clock()
            .await
            .max(UnixTime::from_secs(self.clock.base()))
    }

    /// A random account that has not ended, or `None` if all ended.
    fn live_account(&self, rng: &mut Rng) -> Option<u8> {
        let live: Vec<u8> = (0..ACCOUNTS)
            .filter(|a| !self.ended.contains_key(a))
            .collect();
        (!live.is_empty()).then(|| rng.pick(&live))
    }

    fn generate(&self, rng: &mut Rng) -> Op {
        let roll = rng.below(112);
        let open: Vec<usize> = (0..self.uploads.len()).collect();
        match roll {
            0..=24 => {
                let count = 1 + rng.below(3);
                let mut objects = BTreeSet::new();
                for _ in 0..count {
                    objects.insert(rng.below(SIZES.len()));
                }
                let Some(account) = self.live_account(rng) else {
                    return Op::HoldSweep;
                };
                Op::Lease {
                    account,
                    objects: objects.into_iter().collect(),
                    term: rng.pick(&[
                        Term::Short,
                        Term::Short,
                        Term::Hold,
                        Term::Long,
                        Term::Never,
                    ]),
                    conditional: rng.below(4) == 0,
                }
            }
            25..=39 => Op::Reserve {
                account: u8::try_from(rng.below(usize::from(ACCOUNTS))).unwrap_or(0),
                object: rng.below(SIZES.len()),
                wrong_size: rng.below(10) == 0,
                fresh: rng.below(2) == 0,
            },
            40..=49 if !open.is_empty() => Op::Complete(rng.pick(&open)),
            50..=59 if !open.is_empty() => Op::Attach(rng.pick(&open)),
            60..=62 if !open.is_empty() => Op::Abandon(rng.pick(&open)),
            63..=67 => Op::Lose {
                object: rng.below(SIZES.len()),
                detect: rng.below(2) == 0,
            },
            68..=69 => Op::Truncate(rng.below(SIZES.len())),
            70..=74 => Op::Detect(rng.below(SIZES.len())),
            75..=77 => Op::HoldSweep,
            78..=83 => Op::RetentionSweep,
            84..=90 => Op::Advance(rng.pick(&[1, 299, 300, 301, 600, 900, 3600, 21_600, 30_000])),
            91..=94 => Op::Back(rng.pick(&[1, 300, 600, 3600, 21_600])),
            95..=99 => {
                let secs = rng.pick(&[301, 600, 3600, 21_901, 30_000]);
                let reads = 1 + rng.below(3);
                // An admitting step: a lease, a reservation or an attachment.
                let then = match rng.below(3) {
                    0 => None,
                    _ => {
                        let mut inner;
                        loop {
                            inner = self.generate(rng);
                            if matches!(
                                inner,
                                Op::Lease { .. } | Op::Reserve { .. } | Op::Attach(_)
                            ) {
                                break;
                            }
                        }
                        Some(Box::new(inner))
                    }
                };
                Op::Spike { secs, reads, then }
            }
            100..=105 => {
                let object = rng.below(SIZES.len());
                let uploads: Vec<usize> = self
                    .uploads
                    .iter()
                    .enumerate()
                    .filter(|(_, u)| u.staged.content_id == content_id(object))
                    .map(|(i, _)| i)
                    .collect();
                let then = if !uploads.is_empty() && rng.below(2) == 0 {
                    Op::Attach(rng.pick(&uploads))
                } else {
                    let mut objects = BTreeSet::from([object]);
                    for _ in 0..rng.below(3) {
                        objects.insert(rng.below(SIZES.len()));
                    }
                    let Some(account) = self.live_account(rng) else {
                        return Op::HoldSweep;
                    };
                    Op::Lease {
                        account,
                        objects: objects.into_iter().collect(),
                        term: rng.pick(&[Term::Short, Term::Hold, Term::Long, Term::Never]),
                        conditional: false,
                    }
                };
                Op::LoseThen {
                    object,
                    truncate: rng.below(3) == 0,
                    then: Box::new(then),
                }
            }
            106..=107 => {
                Op::EndAccount(u8::try_from(rng.below(usize::from(ACCOUNTS))).unwrap_or(0))
            }
            108..=111 if !self.ended.is_empty() => {
                let ended: Vec<u8> = self.ended.keys().copied().collect();
                let mut objects = BTreeSet::new();
                for _ in 0..1 + rng.below(3) {
                    objects.insert(rng.below(SIZES.len()));
                }
                Op::LateLease {
                    account: rng.pick(&ended),
                    objects: objects.into_iter().collect(),
                    after: rng.pick(&[0, 1, 299, 300]),
                    conditional: rng.below(2) == 0,
                }
            }
            _ => Op::HoldSweep,
        }
    }

    async fn apply(&mut self, op: &Op) -> String {
        let limits = limits();
        match op {
            Op::Lease {
                account: a,
                objects,
                term,
                conditional,
            } => {
                let now = self.provider_clock().await.as_secs();
                let ids: Vec<ContentId> = objects.iter().map(|&o| content_id(o)).collect();
                let request = LeaseRequest {
                    account: account(*a),
                    objects: &ids,
                    issued_at: UnixTime::from_secs(now),
                    retain_until: term.until(now),
                    limits: &limits,
                    require_present: *conditional,
                };
                let missing = self.missing();
                let outcome = self
                    .store
                    .accept_lease(&request, &|_| true, &*missing, &self.clock)
                    .await
                    .unwrap();
                // As the provider does after the step: a present object
                // whose file is gone or of another length is detached.
                let mut gone = Vec::new();
                match &outcome {
                    LeaseOutcome::Accepted { attached, .. } if !*conditional => {
                        for (i, entry) in attached.iter().enumerate() {
                            if let Some((generation, size)) = entry
                                && missing(vec![(*generation, *size)]).await.unwrap()[0]
                            {
                                gone.push((ids[i], *generation));
                            }
                        }
                    }
                    LeaseOutcome::NotAllPresent { missing: m, .. } => {
                        gone.extend(m.iter().map(|(i, g)| (ids[*i], *g)));
                    }
                    _ => {}
                }
                for (id, generation) in gone {
                    self.store
                        .detach_missing(id, generation, &*no_fence(), &*missing)
                        .await
                        .unwrap();
                }
                outcome_name(&outcome)
            }
            Op::Reserve {
                account: a,
                object,
                wrong_size,
                fresh,
            } => {
                let now = self.provider_clock().await.as_secs();
                let size = SIZES[*object] + u64::from(*wrong_size);
                let mut grant = [0u8; 16];
                grant[..8].copy_from_slice(&self.seed.to_be_bytes());
                grant[8..].copy_from_slice(&(self.uploads.len() as u64).to_be_bytes());
                let mut grant_id = GrantId::from_bytes(grant);
                let mut grant_expires_at = UnixTime::from_secs(now + GRANT_LIFETIME);
                // The hub issues no grant to an ended account: an upload
                // for it can only use a grant issued before it ended.
                let unused = self.ended.get(a).and_then(|unused| unused.first().copied());
                match (unused, self.ended_at.get(a)) {
                    (Some(_), Some(at)) if *fresh => {
                        grant_expires_at = at.saturating_add(GRANT_LIFETIME);
                    }
                    (Some((id, expires_at)), _) => {
                        grant_id = id;
                        grant_expires_at = expires_at;
                    }
                    _ => {}
                }
                let staged = StagedObject {
                    grant_id,
                    generation: GenerationId::random().unwrap(),
                    content_id: content_id(*object),
                    size,
                    media_type: MediaType::Jpeg,
                    grant_expires_at,
                    account: Some(account(*a)),
                };
                let upload_id = UploadId::random().unwrap();
                let reservation = Reservation {
                    grant_id: staged.grant_id,
                    upload_id,
                    generation: staged.generation,
                    grant_expires_at: staged.grant_expires_at,
                    account: account(*a),
                    content_id: staged.content_id,
                    size,
                    limits,
                };
                let outcome = self
                    .store
                    .reserve(&reservation, &|_| true, &self.clock)
                    .await
                    .unwrap();
                // I8: a grant of an ended account reserves nothing.
                if unused.is_some() && outcome == ReserveOutcome::Reserved {
                    self.fail("I8: a grant of an ended account reserved an upload");
                }
                self.files
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(staged.generation, size);
                self.uploads.push(UploadRec {
                    staged,
                    upload_id,
                    wrong_size: *wrong_size,
                });
                format!("{outcome:?} as upload {}", self.uploads.len() - 1)
            }
            Op::Complete(i) => {
                let upload = self.uploads[*i];
                if upload.wrong_size {
                    // Bytes of another size never verify: the upload ends.
                    let released = self
                        .store
                        .release_reservation(upload.staged.grant_id, upload.upload_id, &*no_fence())
                        .await
                        .unwrap();
                    return format!("wrong size, released {released}");
                }
                let outcome: CompleteOutcome = self
                    .store
                    .complete_reservation(&upload.staged, upload.upload_id, &self.clock)
                    .await
                    .unwrap();
                format!("{outcome:?}")
            }
            Op::Attach(i) => {
                let upload = self.uploads[*i];
                let missing = self.missing();
                let outcome = self
                    .store
                    .make_servable(&upload.staged, &limits, &*missing, &self.clock)
                    .await
                    .unwrap();
                self.check_kept(&upload.staged, outcome).await;
                format!("{outcome:?}")
            }
            Op::Abandon(i) => {
                let upload = self.uploads[*i];
                let released = self
                    .store
                    .release_reservation(upload.staged.grant_id, upload.upload_id, &*no_fence())
                    .await
                    .unwrap();
                format!("released {released}")
            }
            Op::Lose { object, .. } | Op::Truncate(object) => {
                let attached = self
                    .store
                    .attached_generation(content_id(*object))
                    .await
                    .unwrap();
                let Some((generation, size)) = attached else {
                    return "nothing attached".to_owned();
                };
                {
                    let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
                    if matches!(op, Op::Truncate(_)) {
                        files.insert(generation, size - 1);
                        return "file truncated".to_owned();
                    }
                    files.remove(&generation);
                }
                if !matches!(op, Op::Lose { detect: true, .. }) {
                    return "file lost".to_owned();
                }
                let missing = self.missing();
                let outcome = self
                    .store
                    .detach_missing(content_id(*object), generation, &*no_fence(), &*missing)
                    .await
                    .unwrap();
                format!("file lost, {outcome:?}")
            }
            Op::LoseThen {
                object,
                truncate,
                then,
            } => {
                let loss = if *truncate {
                    Op::Truncate(*object)
                } else {
                    Op::Lose {
                        object: *object,
                        detect: false,
                    }
                };
                let lost = Box::pin(self.apply(&loss)).await;
                let then = Box::pin(self.apply(then)).await;
                format!("{lost}, then {then}")
            }
            Op::Detect(object) => {
                let attached = self
                    .store
                    .attached_generation(content_id(*object))
                    .await
                    .unwrap();
                let Some((generation, _)) = attached else {
                    return "nothing attached".to_owned();
                };
                let missing = self.missing();
                let outcome = self
                    .store
                    .detach_missing(content_id(*object), generation, &*no_fence(), &*missing)
                    .await
                    .unwrap();
                format!("{outcome:?}")
            }
            Op::HoldSweep => {
                let clock = self.store.clock(&self.clock).await.unwrap();
                let mut removed = 0;
                for id in self.store.expired_holds(clock, 256).await.unwrap() {
                    removed += self.store.reclaim_holds(id, &self.clock).await.unwrap();
                }
                self.swept_at = Some(clock);
                format!("at {}, removed {removed}", clock.as_secs() - T0)
            }
            Op::RetentionSweep => {
                let clock = self.store.clock(&self.clock).await.unwrap();
                let mut decided = 0;
                let page = self.store.deletion_candidates(clock, None, 256).await;
                for id in page.unwrap().ended {
                    self.store.decide_deletion(id, &self.clock).await.unwrap();
                    decided += 1;
                }
                let mut removed = 0;
                for grant in self.store.removable_records(clock, 256).await.unwrap() {
                    let mut outcome = self
                        .store
                        .remove_record(grant, &self.clock, &*free_fence())
                        .await
                        .unwrap();
                    if let RemovalOutcome::Pending(staged) = outcome {
                        // Handled as on restart: the bytes verify.
                        let missing = self.missing();
                        let attached = self
                            .store
                            .make_servable(&staged, &limits, &*missing, &self.clock)
                            .await
                            .unwrap();
                        self.check_kept(&staged, attached).await;
                        outcome = self
                            .store
                            .remove_record(grant, &self.clock, &*free_fence())
                            .await
                            .unwrap();
                    }
                    if matches!(outcome, RemovalOutcome::Removed { .. }) {
                        removed += 1;
                    }
                }
                let revocations = self.store.remove_revocations(&self.clock).await.unwrap();
                let endings = self.store.remove_endings(&self.clock).await.unwrap();
                self.check_endings().await;
                format!(
                    "at {}, decided {decided}, removed {removed} records, {revocations} \
                     revocations and {endings} endings",
                    clock.as_secs() - T0
                )
            }
            Op::Advance(secs) => {
                self.clock.clear_spikes();
                self.clock.set(self.clock.base() + secs);
                format!("system at {}", self.clock.base() - T0)
            }
            Op::Back(secs) => {
                self.clock.clear_spikes();
                self.clock
                    .set(self.clock.base().saturating_sub(*secs).max(T0));
                format!("system at {}", self.clock.base() - T0)
            }
            Op::Spike { secs, reads, .. } => {
                self.clock.spike(self.clock.base() + secs, *reads);
                format!("next {reads} reads at {}", self.clock.base() + secs - T0)
            }
            Op::EndAccount(a) => self.end(*a).await,
            Op::LateLease {
                account: a,
                objects,
                after,
                conditional,
            } => {
                let issued_at = self.ended_at[a].saturating_add(*after);
                let ids: Vec<ContentId> = objects.iter().map(|&o| content_id(o)).collect();
                let request = LeaseRequest {
                    account: account(*a),
                    objects: &ids,
                    issued_at,
                    retain_until: UnixTime::NEVER,
                    limits: &limits,
                    require_present: *conditional,
                };
                let missing = self.missing();
                let outcome = self
                    .store
                    .accept_lease(&request, &|_| true, &*missing, &self.clock)
                    .await
                    .unwrap();
                // I8: a late lease of an ended account changes nothing.
                if !matches!(outcome, LeaseOutcome::AccountEnded | LeaseOutcome::Expired) {
                    self.fail(&format!(
                        "I8: a late lease of the ended account {a} got {}",
                        outcome_name(&outcome)
                    ));
                }
                outcome_name(&outcome)
            }
        }
    }

    /// I10, after a removal of endings, whose reading is the stored clock:
    /// an ended account leaves the list only at a reading 4200 seconds or
    /// more after the first one noted for it. Notes the first readings.
    async fn check_endings(&mut self) {
        let now = self.stored_clock().await;
        let rows: Vec<(Vec<u8>, Option<i64>)> =
            sqlx::query_as("SELECT account, seen_at FROM storage.ended_accounts")
                .fetch_all(self.store.pool())
                .await
                .unwrap();
        let ended: Vec<u8> = self.ended.keys().copied().collect();
        for a in ended {
            let key = account(a).as_bytes().to_vec();
            match rows.iter().find(|(row, _)| *row == key) {
                Some((_, Some(seen))) => {
                    let seen = decode_time(*seen);
                    if *self.first_seen.entry(a).or_insert(seen) != seen {
                        self.fail("I10: the first reading of an ending moved");
                    }
                }
                Some((_, None)) => self.fail("I10: a sweep noted no reading for an ending"),
                // Gone: removed by this sweep, if a reading was noted, or
                // by an earlier one.
                None => {
                    if let Some(seen) = self.first_seen.remove(&a)
                        && now.as_secs() < seen.as_secs() + 4200
                    {
                        self.fail(&format!(
                            "I10: the ending of account {a} left the list too early"
                        ));
                    }
                }
            }
        }
    }

    /// Ends account `a` with the grants of its uploads and two it never
    /// used, and checks I9 against the state before.
    async fn end(&mut self, a: u8) -> String {
        let before = self.provider_clock().await;
        let key = account(a).as_bytes().to_vec();
        // The objects that a live hold with a size of another account
        // keeps, before the ending.
        let kept: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT DISTINCT h.content_id FROM storage.account_holds h \
             JOIN storage.objects o ON o.content_id = h.content_id \
             WHERE h.account <> $1 AND h.size IS NOT NULL AND o.generation IS NOT NULL",
        )
        .bind(&key)
        .fetch_all(self.store.pool())
        .await
        .unwrap();
        let holds: Vec<(Vec<u8>, i64)> = sqlx::query_as(
            "SELECT content_id, retain_until FROM storage.account_holds \
             WHERE account <> $1 AND size IS NOT NULL",
        )
        .bind(&key)
        .fetch_all(self.store.pool())
        .await
        .unwrap();
        let kept: Vec<Vec<u8>> = kept
            .into_iter()
            .filter(|id| {
                holds
                    .iter()
                    .any(|(hid, until)| hid == id && is_live(decode_time(*until), before))
            })
            .collect();
        let mut grants: Vec<(GrantId, UnixTime)> = self
            .uploads
            .iter()
            .filter(|u| u.staged.account == Some(account(a)))
            .map(|u| (u.staged.grant_id, u.staged.grant_expires_at))
            .collect();
        let unused = match self.ended.get(&a) {
            Some(unused) => unused.clone(),
            None => {
                let mut unused = Vec::new();
                for _ in 0..2 {
                    self.unused_grants += 1;
                    // The high bit keeps these apart from the grant ids
                    // of uploads, which count from 0.
                    let mut grant = [0u8; 16];
                    grant[..8].copy_from_slice(&self.seed.to_be_bytes());
                    grant[8..].copy_from_slice(&(self.unused_grants | 1 << 63).to_be_bytes());
                    let expires = UnixTime::from_secs(before.as_secs() + GRANT_LIFETIME);
                    unused.push((GrantId::from_bytes(grant), expires));
                }
                unused
            }
        };
        grants.extend(unused.iter().copied());
        let ended = end_account(self.store.pool(), account(a), &grants)
            .await
            .unwrap();
        self.ended.insert(a, unused);
        let stored = self.stored_clock().await;
        self.ended_at.entry(a).or_insert(stored);
        // I10: the ending put the account on the list.
        let listed: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM storage.ended_accounts WHERE account = $1)",
        )
        .bind(&key)
        .fetch_one(self.store.pool())
        .await
        .unwrap();
        if !listed {
            self.fail("I10: an ended account is not on the list of ended accounts");
        }
        // I9: what another account's live hold kept stays attached and
        // live at the reading the ending stored, or later.
        let now = self.provider_clock().await;
        for id in kept {
            let row: Option<(i64, Option<Vec<u8>>)> = sqlx::query_as(
                "SELECT retain_until, generation FROM storage.objects WHERE content_id = $1",
            )
            .bind(&id)
            .fetch_optional(self.store.pool())
            .await
            .unwrap();
            let still_held: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM storage.account_holds \
                 WHERE content_id = $1 AND account <> $2 AND size IS NOT NULL)",
            )
            .bind(&id)
            .bind(&key)
            .fetch_one(self.store.pool())
            .await
            .unwrap();
            let live_hold = holds
                .iter()
                .any(|(hid, until)| *hid == id && is_live(decode_time(*until), now));
            let served = row.is_some_and(|(until, generation)| {
                generation.is_some() && is_live(decode_time(until), now)
            });
            if still_held && live_hold && !served {
                self.fail("I9: ending an account ended an object another account's hold keeps");
            }
        }
        format!("{ended:?}")
    }

    async fn check(&self) {
        let now = self.provider_clock().await;
        let holds: Vec<HoldRow> = sqlx::query_as(
            "SELECT content_id, account, retain_until, size FROM storage.account_holds",
        )
        .fetch_all(self.store.pool())
        .await
        .unwrap();
        let records: Vec<RecordRow> = sqlx::query_as(
            "SELECT grant_id, account, upload_content_id, upload_size \
                 FROM storage.grant_records WHERE state = 'reserved' OR pending",
        )
        .fetch_all(self.store.pool())
        .await
        .unwrap();
        let objects: Vec<(Vec<u8>, i64, Option<Vec<u8>>)> =
            sqlx::query_as("SELECT content_id, retain_until, generation FROM storage.objects")
                .fetch_all(self.store.pool())
                .await
                .unwrap();
        let true_size = |id: &[u8]| {
            (0..SIZES.len())
                .find(|&o| content_id(o).to_bytes().as_slice() == id)
                .map(|o| SIZES[o])
        };

        // I3, first half: every hold charges its object's size.
        for (id, _, _, size) in &holds {
            if let Some(size) = size
                && Some(u64::try_from(*size).unwrap()) != true_size(id)
            {
                self.fail("I3: a hold charges another size than its object's");
            }
        }

        for a in 0..ACCOUNTS {
            let key = account(a).as_bytes().to_vec();
            let live: Vec<(&Vec<u8>, i64)> = holds
                .iter()
                .filter(|(_, acct, until, size)| {
                    *acct == key && size.is_some() && is_live(decode_time(*until), now)
                })
                .map(|(id, _, _, size)| (id, size.unwrap_or(0)))
                .collect();
            let stored: u64 = live.iter().map(|(_, s)| u64::try_from(*s).unwrap()).sum();
            let mut pending: BTreeSet<(Vec<u8>, i64)> = BTreeSet::new();
            for (grant, acct, id, size) in &records {
                if acct.as_deref() != Some(key.as_slice()) {
                    continue;
                }
                let id = id.clone().unwrap_or_else(|| grant.clone());
                let size = size.unwrap_or(0);
                if !live.iter().any(|(l, s)| **l == id && *s == size) {
                    pending.insert((id, size));
                }
            }
            let pending: u64 = pending
                .iter()
                .map(|(_, s)| u64::try_from(*s).unwrap())
                .sum();
            // I1.
            if stored + pending > LIMIT {
                self.fail(&format!(
                    "I1: account {a} uses {stored} stored and {pending} pending bytes at {}",
                    now.as_secs() - T0
                ));
            }
            // I3, second half: the store counts each object once, as here.
            let usage = self
                .store
                .account_usage(account(a), &Fixed(now))
                .await
                .unwrap();
            if (usage.stored_bytes, usage.pending_bytes) != (stored, pending) {
                self.fail(&format!(
                    "I3: account {a}: the store counts {:?}, the rows give ({stored}, {pending})",
                    (usage.stored_bytes, usage.pending_bytes)
                ));
            }
        }

        // I2: retention never outlives every charge.
        for (id, until, generation) in &objects {
            if generation.is_none() || !is_live(decode_time(*until), now) {
                continue;
            }
            let charged = holds.iter().any(|(hid, _, huntil, size)| {
                hid == id && size.is_some() && is_live(decode_time(*huntil), now)
            });
            if !charged {
                self.fail(&format!(
                    "I2: an attached live object has no live hold with a size at {}",
                    now.as_secs() - T0
                ));
            }
        }

        // I7: no hold outlasts its object.
        for (id, _, until, _) in &holds {
            let object = objects.iter().find(|(oid, _, _)| oid == id);
            if object.is_none_or(|(_, ountil, _)| until > ountil) {
                self.fail("I7: a hold outlasts its object");
            }
        }

        // I8: nothing names an ended account, and it uses nothing.
        for a in self.ended.keys() {
            let key = account(*a).as_bytes().to_vec();
            let named: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM storage.account_holds WHERE account = $1) \
                 OR EXISTS (SELECT 1 FROM storage.grant_records WHERE account = $1) \
                 OR EXISTS (SELECT 1 FROM storage.objects WHERE account = $1)",
            )
            .bind(&key)
            .fetch_one(self.store.pool())
            .await
            .unwrap();
            if named {
                self.fail(&format!("I8: a row names the ended account {a}"));
            }
            let usage = self
                .store
                .account_usage(account(*a), &Fixed(now))
                .await
                .unwrap();
            if usage != ws_storage::AccountUsage::default() {
                self.fail(&format!("I8: the ended account {a} uses {usage:?}"));
            }
        }

        // I4.
        if let Some(swept) = self.swept_at {
            for (_, _, until, size) in &holds {
                if size.is_some() && !is_live(decode_time(*until), swept) {
                    self.fail("I4: a hold with a size that passed before the last sweep");
                }
            }
        }
    }
}

/// The holds and the attached objects at one point of a sequence.
struct Snapshot {
    holds: HashMap<HoldKey, (i64, Option<i64>)>,
    /// Each attached content id, with its generation and recorded size.
    attached: HashMap<Vec<u8>, (GenerationId, u64)>,
}

impl Run {
    async fn snapshot(&self) -> Snapshot {
        let holds: Vec<HoldRow> = sqlx::query_as(
            "SELECT content_id, account, retain_until, size FROM storage.account_holds",
        )
        .fetch_all(self.store.pool())
        .await
        .unwrap();
        let attached: Vec<(Vec<u8>, Vec<u8>, i64)> = sqlx::query_as(
            "SELECT content_id, generation, size FROM storage.objects \
             WHERE generation IS NOT NULL",
        )
        .fetch_all(self.store.pool())
        .await
        .unwrap();
        Snapshot {
            holds: holds
                .into_iter()
                .map(|(id, acct, until, size)| ((id, acct), (until, size)))
                .collect(),
            attached: attached
                .into_iter()
                .map(|(id, generation, size)| {
                    let generation = GenerationId::from_slice(&generation).unwrap();
                    (id, (generation, u64::try_from(size).unwrap()))
                })
                .collect(),
        }
    }

    /// Whether `id` is attached in `snapshot` and its generation's file is
    /// present at the recorded length now. Files change only in the steps
    /// that lose or truncate them, before any admission of the same step,
    /// so the files now are the files the admission saw.
    fn present(&self, snapshot: &Snapshot, id: &[u8]) -> bool {
        snapshot.attached.get(id).is_some_and(|(generation, size)| {
            self.files
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(generation)
                == Some(size)
        })
    }

    /// I5: a size enters a hold only with an admission, which needs the
    /// object attached with its file present at the recorded length.
    async fn check_sized(&self, before: &Snapshot) {
        let after = self.snapshot().await;
        // A step that writes a hold stores its reading in the clock row.
        let reading = self.stored_clock().await;
        for (key, (until, size)) in &after.holds {
            if size.is_none() {
                continue;
            }
            let gained = match before.holds.get(key) {
                None | Some((_, None)) => true,
                Some((old_until, Some(_))) => {
                    old_until != until && !is_live(decode_time(*old_until), reading)
                }
            };
            if gained && !self.present(before, &key.0) && !self.present(&after, &key.0) {
                self.fail("I5: a hold took or kept a size without its object's file");
            }
        }
    }
}

fn outcome_name(outcome: &LeaseOutcome) -> String {
    match outcome {
        LeaseOutcome::Accepted { states, .. } => format!("Accepted {states:?}"),
        other => format!("{other:?}"),
    }
}

/// Empties the provider state for the next sequence.
async fn reset(pool: &PgPool) {
    sqlx::raw_sql(
        "TRUNCATE storage.account_holds, storage.objects, storage.grant_records, \
         storage.generations_to_delete, storage.delisted, storage.revoked_grants, \
         storage.ended_accounts",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("UPDATE storage.provider_clock SET value = $1")
        .bind(encode_time(T0))
        .execute(pool)
        .await
        .unwrap();
}

/// Runs the sequence of `seed` on a migrated database and checks the
/// invariants after every step.
async fn run_sequence(pool: &PgPool, seed: u64) {
    reset(pool).await;
    let clock = ScriptClock::default();
    clock.set(T0);
    let mut run = Run {
        store: PgStateStore::new(pool.clone()),
        clock,
        files: Arc::default(),
        uploads: Vec::new(),
        swept_at: None,
        ended: BTreeMap::new(),
        ended_at: BTreeMap::new(),
        first_seen: BTreeMap::new(),
        unused_grants: 0,
        log: Vec::new(),
        seed,
    };
    let mut rng = Rng(seed);
    for _ in 0..STEPS {
        let op = run.generate(&mut rng);
        let before = run.snapshot().await;
        let mut result = run.apply(&op).await;
        if let Op::Spike {
            then: Some(inner), ..
        } = &op
        {
            let _ = write!(result, ", then {}", run.apply(inner).await);
        }
        run.log.push(format!("{op:?} -> {result}"));
        run.check().await;
        run.check_sized(&before).await;
    }
}

/// Runs the sequences from seed `first` on the test's database.
///
/// A sequence runs one step after another, so it needs one connection at
/// a time. The pool here keeps at most two. The pools of all tests in a
/// test binary draw from one limit of 20 connections that `sqlx::test`
/// sets for the process, and a pool keeps up to five by default: a
/// returned connection reaches the pool a moment later, so a busy test
/// opens more. Four of these long tests then held all 20, mostly idle,
/// and the tests that started after them waited for a connection until
/// the pool gave up after 30 seconds.
async fn run_range(pool_opts: PgPoolOptions, connect_opts: PgConnectOptions, first: u64) {
    let pool = pool_opts
        .max_connections(2)
        // sqlx pings on every acquire by default, and each step acquires
        // about 20 times.
        .test_before_acquire(false)
        .connect_with(connect_opts)
        .await
        .unwrap();
    PgStateStore::new(pool.clone()).migrate().await.unwrap();
    for seed in first..first + SEQUENCES {
        run_sequence(&pool, seed).await;
    }
    // sqlx::test drops the database after the test, which needs every
    // connection closed.
    pool.close().await;
}

#[sqlx::test(migrations = false)]
async fn accounting_model_seeds_0(pool_opts: PgPoolOptions, connect_opts: PgConnectOptions) {
    run_range(pool_opts, connect_opts, 0).await;
}

#[sqlx::test(migrations = false)]
async fn accounting_model_seeds_1(pool_opts: PgPoolOptions, connect_opts: PgConnectOptions) {
    run_range(pool_opts, connect_opts, SEQUENCES).await;
}

#[sqlx::test(migrations = false)]
async fn accounting_model_seeds_2(pool_opts: PgPoolOptions, connect_opts: PgConnectOptions) {
    run_range(pool_opts, connect_opts, 2 * SEQUENCES).await;
}

#[sqlx::test(migrations = false)]
async fn accounting_model_seeds_3(pool_opts: PgPoolOptions, connect_opts: PgConnectOptions) {
    run_range(pool_opts, connect_opts, 3 * SEQUENCES).await;
}

#[sqlx::test(migrations = false)]
async fn accounting_model_seeds_4(pool_opts: PgPoolOptions, connect_opts: PgConnectOptions) {
    run_range(pool_opts, connect_opts, 4 * SEQUENCES).await;
}

#[sqlx::test(migrations = false)]
async fn accounting_model_seeds_5(pool_opts: PgPoolOptions, connect_opts: PgConnectOptions) {
    run_range(pool_opts, connect_opts, 5 * SEQUENCES).await;
}
