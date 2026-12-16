//! A model test of the revocation candidates, the bound and restore.
//!
//! The model keeps every authenticated answer forever, with no cap, no
//! covering and no bound, and answers from the invariant of section 10.4
//! directly: at `now`, resolution may use the earliest R among the
//! authenticated answers that pass section 11.3, and must leave the key
//! out if none passes. The real [`DirectoryState`] and the model take the
//! same random sequences of operations: answers taken from a small pool of
//! pre-signed answers, alone, with an incoming resolution or with a post;
//! moves of the clock floor, many of them to the exact time a check
//! changes its outcome; certificates that renew, retire or revoke a
//! directory key; and restarts from a snapshot, restored in a random
//! order at the same `now` or later.
//!
//! After every step the test checks that the real state never uses an R
//! later than the model allows, never uses one earlier, and never resolves
//! a key the model leaves out. It may be stricter and leave out a key the
//! model resolves; the test counts how often. A restored state runs next
//! to the state that never stopped, takes the same later operations, and
//! must resolve the key exactly as that state does: restored at the same
//! `now`, and also restored later, since nothing happens in between.

mod support;

use std::{
    collections::{BTreeSet, HashMap},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use proptest::{
    prelude::*,
    sample::Index,
    test_runner::{Config, TestCaseError, TestRunner},
};
use support::directory::*;
use support::{DAY, NOW};
use ws_crypto::SigningKey;
use ws_protocol::{
    AccountId, ContentId, KeyId, UnixTime,
    directory::{
        DirectoryState, HubKeyCertificate, HubKeyRole, HubKeyState, HubKeyring, KeyStanding,
        Revocation, RootKeyPins,
    },
    identity::{DeviceCertificate, SignOut, SignedDeviceCertificate},
    post::{Block, KeyStatus, Post, Publication, Receipts, TextBlock},
};

/// The step between the answered at of the pool's answers. The freshness
/// bound spans a little more than four steps.
const STEP: u64 = 20_000;

/// The directory keys that sign the pool's answers.
const SIGNERS: [&str; 3] = [
    "hub-directory-tie-1",
    "hub-directory-tie-2",
    "hub-directory-tie-3",
];

/// When each signer's first certificate ends. The first lasts.
const FIRST_UNTIL: [u64; 3] = [CERT_UNTIL, NOW + 2 * STEP, NOW + 4 * STEP];

/// The name of signer `i`, in the order of key ids: signer 0 has the
/// smallest. Its answers have the smallest envelopes, so one of them is
/// the proof whenever the state took one, and the cap drops its answers
/// last of equal R and answered at.
fn signer_name(i: usize) -> &'static str {
    static SORTED: OnceLock<Vec<&'static str>> = OnceLock::new();
    SORTED.get_or_init(|| {
        let mut names = SIGNERS.to_vec();
        names.sort_by_key(|name| KeyId::of(key(name).verifying_key()));
        names
    })[i]
}

/// The answered at of the pool's answers: `NOW + i * STEP`.
const ANSWERED: usize = 6;

/// The R values of the pool's answers. The last equals the answered at of
/// the first answers.
const RS: [u64; 9] = [
    R,
    R + 10,
    R + 20,
    R + 30,
    R + 40,
    R + 50,
    R + 60,
    R + 70,
    NOW,
];

/// A cache of values signed once, by what they were made from.
type Cache<K, V> = OnceLock<Mutex<HashMap<K, &'static V>>>;

fn t(secs: u64) -> UnixTime {
    UnixTime::from_secs(secs)
}

fn key(name: &'static str) -> &'static SigningKey {
    static KEYS: Cache<&'static str, SigningKey> = OnceLock::new();
    let mut keys = KEYS.get_or_init(Default::default).lock().unwrap();
    keys.entry(name)
        .or_insert_with(|| Box::leak(Box::new(dkey(name))))
}

fn account() -> AccountId {
    AccountId::from_bytes(ACCOUNT)
}

fn device_id() -> KeyId {
    KeyId::of(key("device").verifying_key())
}

fn pins() -> RootKeyPins {
    let mut pins = RootKeyPins::new();
    pins.insert(account(), key("root").verifying_key()).unwrap();
    pins
}

/// The kinds of certificate a signer can get during a sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum CertKind {
    First,
    Renewal,
    Retire,
    Revoke,
}

/// A hub key certificate, signed once.
fn certificate(signer: usize, kind: CertKind) -> &'static [u8] {
    static SIGNED: Cache<(usize, CertKind), [u8]> = OnceLock::new();
    let mut signed = SIGNED.get_or_init(Default::default).lock().unwrap();
    signed.entry((signer, kind)).or_insert_with(|| {
        let (issued, until, state) = match kind {
            CertKind::First => (CERT_ISSUED, FIRST_UNTIL[signer], HubKeyState::Active),
            CertKind::Renewal => (NOW, NOW + 80 * DAY, HubKeyState::Active),
            CertKind::Retire => (NOW, NOW + 80 * DAY, HubKeyState::Retired(t(NOW))),
            CertKind::Revoke => (NOW, NOW + 80 * DAY, HubKeyState::Revoked(t(NOW))),
        };
        let bytes = HubKeyCertificate::new(
            HubKeyRole::Directory,
            key(signer_name(signer)).verifying_key(),
            t(issued),
            t(until),
            state,
        )
        .unwrap()
        .sign(key("hub-root"))
        .unwrap()
        .as_bytes()
        .to_vec();
        Box::leak(bytes.into_boxed_slice())
    })
}

/// The certificate of the hub media key, for posts.
fn media_certificate() -> &'static [u8] {
    static SIGNED: OnceLock<Vec<u8>> = OnceLock::new();
    SIGNED.get_or_init(|| {
        HubKeyCertificate::new(
            HubKeyRole::Media,
            key("hub-media").verifying_key(),
            t(CERT_ISSUED),
            t(CERT_UNTIL),
            HubKeyState::Active,
        )
        .unwrap()
        .sign(key("hub-root"))
        .unwrap()
        .as_bytes()
        .to_vec()
    })
}

fn device_certificate() -> &'static SignedDeviceCertificate {
    static SIGNED: OnceLock<SignedDeviceCertificate> = OnceLock::new();
    SIGNED.get_or_init(|| {
        DeviceCertificate::new(account(), key("device").verifying_key(), t(CERTIFIED_AT))
            .unwrap()
            .sign(key("root"))
            .unwrap()
    })
}

fn sign_out() -> Revocation {
    static SIGNED: OnceLock<Revocation> = OnceLock::new();
    SIGNED
        .get_or_init(|| {
            Revocation::SignOut(
                SignOut::new(account(), t(R - 10))
                    .sign(key("device"))
                    .unwrap(),
            )
        })
        .clone()
}

/// An answer of the pool: its signer, its answered at and its R, or no
/// revocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Answer {
    signer: usize,
    answered: usize,
    r: Option<usize>,
}

impl Answer {
    fn answered_at(self) -> u64 {
        NOW + self.answered as u64 * STEP
    }

    /// The envelope, signed once.
    fn bytes(self) -> &'static [u8] {
        static SIGNED: Cache<Answer, [u8]> = OnceLock::new();
        let mut signed = SIGNED.get_or_init(Default::default).lock().unwrap();
        signed.entry(self).or_insert_with(|| {
            let bytes = KeyStanding::new(
                account(),
                t(self.answered_at()),
                t(CERTIFIED_AT),
                device_certificate().clone(),
                self.r.map(|r| (t(RS[r]), sign_out())),
            )
            .unwrap()
            .sign(key(signer_name(self.signer)))
            .unwrap()
            .as_bytes()
            .to_vec();
            Box::leak(bytes.into_boxed_slice())
        })
    }
}

/// The receipt times of the posts: one second before each R, and each R.
fn receipts() -> Vec<u64> {
    RS.iter().flat_map(|r| [r - 1, *r]).collect()
}

/// A post without media received at `received`, and its publication
/// record, signed once.
fn post(received: u64) -> &'static (Vec<u8>, Vec<u8>) {
    static SIGNED: Cache<u64, (Vec<u8>, Vec<u8>)> = OnceLock::new();
    let mut signed = SIGNED.get_or_init(Default::default).lock().unwrap();
    signed.entry(received).or_insert_with(|| {
        let blocks = vec![Block::Text(TextBlock::new("A model post.").unwrap())];
        let post = Post::new(account(), t(received - 10), None, blocks)
            .unwrap()
            .sign(key("device"))
            .unwrap();
        let record = Publication::new(
            ContentId::of(post.as_bytes()),
            account(),
            Receipts::new(t(received), None),
            t(received),
        )
        .unwrap()
        .sign(key("hub-media"))
        .unwrap();
        Box::leak(Box::new((
            record.as_bytes().to_vec(),
            post.as_bytes().to_vec(),
        )))
    })
}

/// How an answer reaches the state.
#[derive(Debug, Clone)]
enum Via {
    Standing,
    Resolve,
    Post(Index),
}

/// An answer of the pool to take, chosen when the step runs.
#[derive(Debug, Clone)]
struct Pick {
    signer: usize,
    /// Which answered at: among those not in the future and still fresh
    /// at the step's `now` unless `any`, else among all.
    answered: Index,
    any: bool,
    r: Option<usize>,
}

impl Pick {
    fn resolve(&self, now: u64) -> Answer {
        let usable: Vec<usize> = (0..ANSWERED)
            .filter(|&i| {
                let at = NOW + i as u64 * STEP;
                at <= now + 300 && now < at + DAY + 300
            })
            .collect();
        let answered = if self.any || usable.is_empty() {
            self.answered.index(ANSWERED)
        } else {
            usable[self.answered.index(usable.len())]
        };
        Answer {
            signer: self.signer,
            answered,
            r: self.r,
        }
    }
}

#[derive(Debug, Clone)]
enum Op {
    /// The state takes an answer of the pool.
    Take(Pick, Via),
    /// The state takes several answers at one time: for each entry, an
    /// answer of its signer with one of the answered at that are not in
    /// the future and still fresh. R rises with the answered at, across
    /// signers, from R index `first_r`, so that no answer covers another
    /// of its signer and the cap must drop some. The answer with the
    /// latest answered at has the greatest R, which the cap drops first.
    ///
    /// With `top`, that signer gives one more answer, at the latest
    /// answered at and with an R above all the others, and the entries
    /// come from the other signers at earlier answered at. The cap drops
    /// that answer, it outlives the others, and if its signer is signer 0
    /// it is the proof.
    Burst {
        entries: Vec<(usize, Index)>,
        first_r: usize,
        top: Option<usize>,
    },
    /// The floor moves to one of the times at which a check changes.
    Advance(Index),
    /// The floor moves by a small amount.
    Nudge(u64),
    /// The keyring learns a certificate.
    Certificate(usize, CertKind),
    /// Snapshot, drop the state, and restore the snapshot in the order
    /// that `seed` gives, at now or at a later time.
    Restart { seed: u64, later: Option<Index> },
}

fn pick() -> impl Strategy<Value = Pick> {
    (
        // Signer 0 rarely answers alone, so that the answer a burst gives
        // it is often the smallest it ever gave: the proof.
        prop_oneof![1 => Just(0usize), 3 => Just(1), 3 => Just(2)],
        any::<Index>(),
        prop::bool::weighted(0.15),
        prop_oneof![9 => (0..RS.len()).prop_map(Some), 1 => Just(None)],
    )
        .prop_map(|(signer, answered, any, r)| Pick {
            signer,
            answered,
            any,
            r,
        })
}

fn op() -> impl Strategy<Value = Op> {
    let via = prop_oneof![
        5 => Just(Via::Standing),
        2 => Just(Via::Resolve),
        1 => any::<Index>().prop_map(Via::Post),
    ];
    let kind = prop_oneof![
        3 => Just(CertKind::Renewal),
        1 => Just(CertKind::Retire),
        1 => Just(CertKind::Revoke),
    ];
    let restart = (any::<u64>(), prop::option::weighted(0.4, any::<Index>()))
        .prop_map(|(seed, later)| Op::Restart { seed, later });
    prop_oneof![
        12 => (pick(), via).prop_map(|(p, v)| Op::Take(p, v)),
        4 => (
            prop::collection::vec((0..SIGNERS.len(), any::<Index>()), 3..8),
            0..3usize,
            prop_oneof![2 => Just(None), 2 => Just(Some(0)), 1 => Just(Some(1)), 1 => Just(Some(2))],
        )
            .prop_map(|(entries, first_r, top)| Op::Burst {
                entries,
                first_r,
                top
            }),
        5 => any::<Index>().prop_map(Op::Advance),
        1 => prop::sample::select(vec![0u64, 1, 299, 300, 301]).prop_map(Op::Nudge),
        1 => (0..SIGNERS.len(), kind).prop_map(|(s, k)| Op::Certificate(s, k)),
        3 => restart,
    ]
}

/// What the model knows of one signer's certificates.
#[derive(Debug, Clone, Copy)]
struct Signer {
    issued_from: u64,
    valid_until: u64,
    /// 0 active, 1 retired, 2 revoked.
    state: u8,
}

/// The reference model.
#[derive(Debug, Clone)]
struct Model {
    signers: [Signer; 3],
    /// Every authenticated answer with a revocation, forever.
    authenticated: BTreeSet<Answer>,
    /// The certificates added, in order, to rebuild the keyring.
    certificates: Vec<&'static [u8]>,
}

impl Model {
    fn new() -> Self {
        let signers = core::array::from_fn(|i| Signer {
            issued_from: CERT_ISSUED,
            valid_until: FIRST_UNTIL[i],
            state: 0,
        });
        let mut certificates = vec![media_certificate()];
        certificates.extend((0..SIGNERS.len()).map(|s| certificate(s, CertKind::First)));
        Self {
            signers,
            authenticated: BTreeSet::new(),
            certificates,
        }
    }

    fn add_certificate(&mut self, signer: usize, kind: CertKind) {
        let s = &mut self.signers[signer];
        s.issued_from = s.issued_from.min(NOW);
        s.valid_until = s.valid_until.max(NOW + 80 * DAY);
        s.state = s.state.max(match kind {
            CertKind::First | CertKind::Renewal => 0,
            CertKind::Retire => 1,
            CertKind::Revoke => 2,
        });
        self.certificates.push(certificate(signer, kind));
    }

    /// Every check of section 11.3 for `a` at `now` but the end of its
    /// signer's certificates, by the times alone. The embedded envelopes
    /// pass at every time the test reaches.
    fn passes_but_validity(&self, a: Answer, now: u64) -> bool {
        let s = self.signers[a.signer];
        let at = a.answered_at();
        s.state == 0
            && now.saturating_add(300) >= s.issued_from
            && at.saturating_add(300) >= s.issued_from
            && at <= now.saturating_add(300)
            && now < at.saturating_add(DAY + 300)
    }

    fn valid(&self, a: Answer, now: u64) -> bool {
        now < self.signers[a.signer].valid_until.saturating_add(300)
    }

    fn passes(&self, a: Answer, now: u64) -> bool {
        self.passes_but_validity(a, now) && self.valid(a, now)
    }

    fn pending(&self, a: Answer, now: u64) -> bool {
        self.passes_but_validity(a, now) && !self.valid(a, now)
    }

    /// Takes an answer the state was given at `now`.
    fn take(&mut self, a: Answer, now: u64) {
        if a.r.is_some() && (self.passes(a, now) || self.pending(a, now)) {
            self.authenticated.insert(a);
        }
    }

    /// Whether the revocation is known, and the earliest R among the
    /// authenticated answers that pass at `now`.
    fn allowed(&self, now: u64) -> (bool, Option<u64>) {
        let earliest = self
            .authenticated
            .iter()
            .filter(|a| self.passes(**a, now))
            .filter_map(|a| a.r.map(|r| RS[r]))
            .min();
        (!self.authenticated.is_empty(), earliest)
    }

    /// The times at which a check of the model changes its outcome, and
    /// the second before each.
    fn boundaries(&self) -> Vec<u64> {
        let mut out = Vec::new();
        for i in 0..ANSWERED {
            let at = NOW + i as u64 * STEP;
            out.extend([at - 301, at - 300, at + DAY + 299, at + DAY + 300]);
        }
        for s in &self.signers {
            out.extend([s.valid_until + 299, s.valid_until + 300]);
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

#[derive(Default)]
struct Stats {
    sequences: AtomicU64,
    steps: AtomicU64,
    resolved_by_model: AtomicU64,
    stricter: AtomicU64,
    with_bound: AtomicU64,
    restarts_same_time: AtomicU64,
    restarts_later: AtomicU64,
    posts: AtomicU64,
}

/// Picks a time after `now` from the boundaries, if any.
fn pick_later(model: &Model, now: u64, index: &Index) -> Option<u64> {
    let later: Vec<u64> = model
        .boundaries()
        .into_iter()
        .filter(|&b| b > now)
        .collect();
    (!later.is_empty()).then(|| later[index.index(later.len())])
}

/// Shuffles `items` with a small generator seeded by `seed`.
fn shuffle<T>(items: &mut [T], mut seed: u64) {
    for i in (1..items.len()).rev() {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let j = ((seed >> 33) % (i as u64 + 1)) as usize;
        items.swap(i, j);
    }
}

/// Checks one resolution of the device key against the model at `now`:
/// the state uses exactly the model's R or leaves the key out, and a key
/// with a known revocation is never active.
fn check_standing(
    got: Option<(AccountId, KeyStatus)>,
    model: &Model,
    now: u64,
) -> Result<(), TestCaseError> {
    let (known, earliest) = model.allowed(now);
    match got {
        None => {}
        Some((_, KeyStatus::Active)) => {
            prop_assert!(!known, "a revoked key active at {now}");
        }
        Some((_, KeyStatus::RevokedAt(r))) => {
            prop_assert!(known, "an R at {now} without a known revocation");
            prop_assert_eq!(
                Some(r.as_secs()),
                earliest,
                "at {}: the state used R {}, the model allows {:?}",
                now,
                r.as_secs(),
                earliest
            );
        }
    }
    Ok(())
}

/// Checks every state against the model at `now`, and the states against
/// each other.
fn check(
    states: &mut [DirectoryState],
    model: &Model,
    now: u64,
    stats: &Stats,
) -> Result<(), TestCaseError> {
    let (_, earliest) = model.allowed(now);
    let mut results = Vec::new();
    for state in states.iter_mut() {
        let got = state.resolve([], t(now)).unwrap().device_key(&device_id());
        check_standing(got, model, now)?;
        results.push(got);
    }
    for other in &results[1..] {
        prop_assert_eq!(
            other,
            &results[0],
            "at {}: a restored state and the state that never stopped differ",
            now
        );
    }
    stats.steps.fetch_add(1, Ordering::Relaxed);
    if states[0]
        .revocation_evidence()
        .any(|record| record[4] & 0x04 != 0)
    {
        stats.with_bound.fetch_add(1, Ordering::Relaxed);
    }
    if earliest.is_some() {
        stats.resolved_by_model.fetch_add(1, Ordering::Relaxed);
        if results[0].is_none() {
            stats.stricter.fetch_add(1, Ordering::Relaxed);
        }
    }
    Ok(())
}

fn keyring_from(certificates: &[&[u8]], now: u64) -> HubKeyring {
    let mut keyring = HubKeyring::new(key("hub-root").verifying_key()).unwrap();
    for c in certificates {
        keyring.add(c, t(now)).unwrap();
    }
    keyring
}

fn run_sequence(ops: &[Op], stats: &Stats) -> Result<(), TestCaseError> {
    let mut model = Model::new();
    let mut now = NOW;
    let mut states = vec![DirectoryState::new(
        keyring_from(&model.certificates, now),
        pins(),
    )];
    for op in ops {
        match op {
            Op::Take(pick, via) => {
                let a = &pick.resolve(now);
                model.take(*a, now);
                match via {
                    Via::Standing => {
                        for state in states.iter_mut() {
                            let ok = state.verify_standing(a.bytes(), t(now)).is_ok();
                            prop_assert_eq!(
                                ok,
                                model.passes(*a, now),
                                "section 11.3 for {:?} at {}",
                                a,
                                now
                            );
                        }
                    }
                    Via::Resolve => {
                        // The model took the answer already, so what the
                        // resolution returns with the answer coming in is
                        // held to the model as every later one is.
                        for state in states.iter_mut() {
                            let got = state
                                .resolve([a.bytes()], t(now))
                                .unwrap()
                                .device_key(&device_id());
                            check_standing(got, &model, now)?;
                        }
                    }
                    Via::Post(index) => {
                        let receipts = receipts();
                        let received = receipts[index.index(receipts.len())];
                        let (record, post_bytes) = post(received);
                        let (known, earliest) = model.allowed(now);
                        for state in states.iter_mut() {
                            let expected = state
                                .clone()
                                .resolve([a.bytes()], t(now))
                                .unwrap()
                                .device_key(&device_id());
                            let should_verify = match expected {
                                None => false,
                                Some((_, KeyStatus::Active)) => true,
                                Some((_, KeyStatus::RevokedAt(r))) => received < r.as_secs(),
                            };
                            let got = state.verify_published_post(
                                record,
                                post_bytes,
                                None,
                                [a.bytes()],
                                None,
                                None,
                                t(now),
                            );
                            // By the model alone: once a revocation is
                            // known, a post verifies only if a passing
                            // answer gives an R and the hub received the
                            // post before the earliest such R.
                            if known && got.is_ok() {
                                prop_assert!(
                                    earliest.is_some_and(|r| received < r),
                                    "a post received at {} verified at {}, the model allows R {:?}",
                                    received,
                                    now,
                                    earliest
                                );
                            }
                            // And the two entry points agree.
                            prop_assert_eq!(
                                got.is_ok(),
                                should_verify,
                                "a post received at {} at {}: {:?}",
                                received,
                                now,
                                got.err()
                            );
                        }
                        stats.posts.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            Op::Burst {
                entries,
                first_r,
                top,
            } => {
                let usable: Vec<usize> = (0..ANSWERED)
                    .filter(|&i| {
                        let at = NOW + i as u64 * STEP;
                        at <= now + 300 && now < at + DAY + 300
                    })
                    .collect();
                // With a top answer, the entries take the earlier answered
                // at and the other signers.
                let levels = match top {
                    Some(_) if usable.len() >= 2 => usable.len() - 1,
                    Some(_) => 0,
                    None => usable.len(),
                };
                let mut chosen: Vec<(usize, usize, usize)> = entries
                    .iter()
                    .filter(|_| levels > 0)
                    .map(|(signer, i)| {
                        let level = i.index(levels);
                        let signer = match top {
                            Some(x) if *signer == *x => (x + 1) % SIGNERS.len(),
                            _ => *signer,
                        };
                        (usable[level], signer, first_r + level)
                    })
                    .collect();
                chosen.sort_unstable();
                chosen.dedup();
                if let (Some(x), Some(&last)) = (top, usable.last()) {
                    chosen.push((last, *x, first_r + usable.len()));
                }
                for (answered, signer, r) in chosen {
                    let a = Answer {
                        signer,
                        answered,
                        r: Some(r.min(RS.len() - 1)),
                    };
                    model.take(a, now);
                    for state in states.iter_mut() {
                        let _ = state.verify_standing(a.bytes(), t(now));
                    }
                }
            }
            Op::Advance(index) => {
                if let Some(later) = pick_later(&model, now, index) {
                    now = later;
                }
            }
            Op::Nudge(by) => now += by,
            Op::Certificate(signer, kind) => {
                model.add_certificate(*signer, *kind);
                let bytes = certificate(*signer, *kind);
                for state in states.iter_mut() {
                    state.keyring_mut().add(bytes, t(now)).unwrap();
                }
            }
            Op::Restart { seed, later } => {
                let primary = &states[0];
                let mut records: Vec<Vec<u8>> = primary.revocation_evidence().collect();
                let floor = primary.clock_floor();
                shuffle(&mut records, *seed);
                let restore_at = later
                    .as_ref()
                    .and_then(|i| pick_later(&model, now, i))
                    .unwrap_or(now);
                let mut restored =
                    DirectoryState::new(keyring_from(&model.certificates, restore_at), pins())
                        .with_clock_floor(floor);
                for record in &records {
                    restored
                        .restore_revocation(record, t(restore_at))
                        .map_err(|e| TestCaseError::fail(format!("restore: {e:?}")))?;
                }
                // The state that never stopped, the last of `states`, runs
                // on next to the restored one through every later restart
                // and takes the same later operations. Nothing happens
                // between a snapshot and a later restore, so the two must
                // agree then too. The snapshot comes from the first state,
                // which is the restored one after the first restart, so a
                // chain of restarts is held to the state that never stopped.
                let original = states.pop().unwrap();
                states = vec![restored, original];
                if restore_at == now {
                    stats.restarts_same_time.fetch_add(1, Ordering::Relaxed);
                } else {
                    now = restore_at;
                    stats.restarts_later.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        check(&mut states, &model, now, stats)?;
    }
    stats.sequences.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

#[expect(
    clippy::print_stderr,
    reason = "reports how much of the model the run reached"
)]
fn run(cases: u32, max_len: usize) {
    let stats = Stats::default();
    let config = Config {
        cases,
        failure_persistence: None,
        max_shrink_iters: 2_000,
        max_shrink_time: 90_000,
        ..Config::default()
    };
    let mut runner = TestRunner::new(config);
    let result = runner.run(&prop::collection::vec(op(), 1..max_len), |ops| {
        run_sequence(&ops, &stats)
    });
    let load = |a: &AtomicU64| a.load(Ordering::Relaxed);
    eprintln!(
        "model test: {} sequences, {} steps, {} steps where the model resolves the key, \
         {} of them where the state was stricter, {} steps with a bound, \
         {} restarts at the same time, {} later, {} posts",
        load(&stats.sequences),
        load(&stats.steps),
        load(&stats.resolved_by_model),
        load(&stats.stricter),
        load(&stats.with_bound),
        load(&stats.restarts_same_time),
        load(&stats.restarts_later),
        load(&stats.posts),
    );
    if let Err(e) = result {
        panic!("{e}");
    }
}

// Four tests of 16 sequences each, so the test harness runs them in
// parallel: one sequence costs about two seconds in a debug build, almost
// all of it in signature verification.

#[test]
fn the_state_never_resolves_beyond_the_model_1() {
    run(16, 40);
}

#[test]
fn the_state_never_resolves_beyond_the_model_2() {
    run(16, 40);
}

#[test]
fn the_state_never_resolves_beyond_the_model_3() {
    run(16, 40);
}

#[test]
fn the_state_never_resolves_beyond_the_model_4() {
    run(16, 40);
}

/// The same with many more and longer sequences: about a minute in a
/// release build, far longer in a debug build. Run it with:
///
/// ```sh
/// cargo test -p ws-protocol --release --test directory_model -- --ignored
/// ```
#[test]
#[ignore]
fn the_state_never_resolves_beyond_the_model_exhaustive() {
    run(2_000, 80);
}
