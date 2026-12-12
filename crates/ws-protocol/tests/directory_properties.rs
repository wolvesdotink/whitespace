//! Property tests for the key directory formats: round trips, tamper
//! detection, panic-free parsing, the freshness bound, the keyring merge,
//! and the R a directory state resolves.

mod support;

use std::sync::OnceLock;

use proptest::prelude::*;
use proptest::sample::Index;
use support::directory::*;
use support::{DAY, EnvelopeSpec, NOW};
use ws_crypto::SigningKey;
use ws_protocol::{
    AccountId, Error, Extension, KeyId, ProviderId, StructureType, UnixTime,
    directory::{
        DirectoryState, HubKeyCertificate, HubKeyRole, HubKeyState, HubKeyring, KeyStanding,
        ProviderEntry, Revocation, RootKeyPins, RootKeyStatement, SignedHubKeyCertificate,
        SignedKeyStanding, SignedProviderEntry, SignedRootKeyStatement,
    },
    identity::{SignedDeviceCertificate, SignedSignOut},
    post::KeyStatus,
};

// Signing is the slow part, ML-DSA-87 most of all, so properties that sign
// run fewer cases.
const SIGNING_CASES: u32 = 24;

fn cached(name: &'static str) -> &'static SigningKey {
    static KEYS: OnceLock<Vec<(&'static str, SigningKey)>> = OnceLock::new();
    let keys = KEYS.get_or_init(|| {
        ["hub-root", "hub-directory", "root", "provider", "device"]
            .into_iter()
            .map(|n| (n, dkey(n)))
            .collect()
    });
    &keys.iter().find(|(n, _)| *n == name).expect("cached key").1
}

fn t(secs: u64) -> UnixTime {
    UnixTime::from_secs(secs)
}

fn keyring() -> &'static HubKeyring {
    static KEYRING: OnceLock<HubKeyring> = OnceLock::new();
    KEYRING.get_or_init(|| {
        let mut keyring = HubKeyring::new(cached("hub-root").verifying_key()).unwrap();
        let certificate = HubKeyCertificate::new(
            HubKeyRole::Directory,
            cached("hub-directory").verifying_key(),
            t(CERT_ISSUED),
            t(CERT_UNTIL),
            HubKeyState::Active,
        )
        .unwrap()
        .sign(cached("hub-root"))
        .unwrap();
        keyring.add(certificate.as_bytes(), t(NOW)).unwrap();
        keyring
    })
}

fn pins() -> RootKeyPins {
    let mut pins = RootKeyPins::new();
    pins.insert(
        AccountId::from_bytes(ACCOUNT),
        cached("root").verifying_key(),
    )
    .unwrap();
    pins
}

fn extensions() -> impl Strategy<Value = Vec<Extension>> {
    prop::collection::btree_map(0u16..200, prop::collection::vec(any::<u8>(), 0..16), 0..3)
        .prop_map(|map| {
            map.into_iter()
                .map(|(k, v)| Extension::new(2 * k + 1, &v).unwrap())
                .collect()
        })
}

/// An answered at within the freshness bound of `NOW`, either side.
fn answered() -> impl Strategy<Value = u64> {
    (NOW - DAY)..=(NOW + 300)
}

fn flip_bit(bytes: &mut [u8], index: Index, bit: u8) {
    let i = index.index(bytes.len());
    bytes[i] ^= 1 << bit;
}

fn certificate() -> impl Strategy<Value = HubKeyCertificate> {
    (
        prop_oneof![
            Just(HubKeyRole::Grant),
            Just(HubKeyRole::Media),
            Just(HubKeyRole::Directory),
            (4u8..=255).prop_map(|c| HubKeyRole::from_code(c).unwrap()),
        ],
        (NOW - 80 * DAY)..=(NOW + 300),
        1u64..=90 * DAY,
        prop_oneof![
            Just(HubKeyState::Active),
            (1u64..=NOW).prop_map(|s| HubKeyState::Retired(t(s))),
            (1u64..=NOW).prop_map(|s| HubKeyState::Revoked(t(s))),
        ],
        extensions(),
    )
        .prop_map(|(role, issued, life, state, ext)| {
            HubKeyCertificate::new(
                role,
                cached("hub-directory").verifying_key(),
                t(issued),
                t(issued + life),
                state,
            )
            .unwrap()
            .with_extensions(ext)
            .unwrap()
        })
}

fn device_certificate() -> SignedDeviceCertificate {
    SignedDeviceCertificate::from_bytes(&device_cert()).unwrap()
}

fn standing() -> impl Strategy<Value = KeyStanding> {
    (answered(), extensions(), any::<bool>()).prop_map(|(answered, ext, revoked)| {
        let revocation = revoked.then(|| {
            let bytes = envelope(
                StructureType::SignOut,
                sign_out_payload(ACCOUNT, CERTIFIED_AT),
                "device",
            );
            (
                t(CERTIFIED_AT + 1),
                ws_protocol::directory::Revocation::SignOut(
                    ws_protocol::identity::SignedSignOut::from_bytes(&bytes).unwrap(),
                ),
            )
        });
        KeyStanding::new(
            AccountId::from_bytes(ACCOUNT),
            t(answered),
            t(CERTIFIED_AT),
            device_certificate(),
            revocation,
        )
        .unwrap()
        .with_extensions(ext)
        .unwrap()
    })
}

fn root_statement() -> impl Strategy<Value = RootKeyStatement> {
    (any::<[u8; 16]>(), answered(), extensions()).prop_map(|(account, answered, ext)| {
        RootKeyStatement::new(
            AccountId::from_bytes(account),
            cached("root").verifying_key(),
            t(CERTIFIED_AT),
            t(answered),
        )
        .unwrap()
        .with_extensions(ext)
        .unwrap()
    })
}

fn address() -> impl Strategy<Value = String> {
    (
        "(https|http)",
        "[a-z][a-z0-9-]{0,8}[a-z0-9](\\.[a-z][a-z0-9]{0,8}){0,2}",
        "(/[a-z0-9]{1,8}){0,2}",
    )
        .prop_map(|(scheme, host, path)| format!("{scheme}://{host}{path}"))
}

fn provider_entry() -> impl Strategy<Value = ProviderEntry> {
    (
        answered(),
        prop::collection::btree_set(address(), 1..=4),
        extensions(),
    )
        .prop_map(|(answered, addresses, ext)| {
            ProviderEntry::new(
                cached("provider").verifying_key(),
                t(answered),
                addresses.into_iter().collect(),
            )
            .unwrap()
            .with_extensions(ext)
            .unwrap()
        })
}

fn provider_id() -> ProviderId {
    ProviderId::of(cached("provider").verifying_key())
}

/// Opens `bytes` as every directory structure with every plausible key.
fn opens_as_anything(bytes: &[u8]) -> bool {
    let now = t(NOW);
    let cert = SignedHubKeyCertificate::from_bytes(bytes)
        .and_then(|s| s.verify(cached("hub-root").verifying_key(), now));
    let standing =
        SignedKeyStanding::from_bytes(bytes).and_then(|s| s.verify(keyring(), &pins(), now));
    let root = SignedRootKeyStatement::from_bytes(bytes).and_then(|s| s.verify(keyring(), now));
    let provider = SignedProviderEntry::from_bytes(bytes)
        .and_then(|s| s.verify(keyring(), &provider_id(), now));
    cert.is_ok() || standing.is_ok() || root.is_ok() || provider.is_ok()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(SIGNING_CASES))]

    #[test]
    fn certificate_round_trips_and_resists_bit_flips(
        c in certificate(), index in any::<Index>(), bit in 0u8..8,
    ) {
        let signed = c.sign(cached("hub-root")).unwrap();
        let verified = signed.verify(cached("hub-root").verifying_key(), t(NOW)).unwrap();
        prop_assert_eq!(verified.contents(), &c);
        let mut bytes = signed.as_bytes().to_vec();
        flip_bit(&mut bytes, index, bit);
        prop_assert!(!opens_as_anything(&bytes));
    }

    #[test]
    fn standing_round_trips_and_resists_bit_flips(
        s in standing(), index in any::<Index>(), bit in 0u8..8,
    ) {
        let signed = s.sign(cached("hub-directory")).unwrap();
        let verified = signed.verify(keyring(), &pins(), t(NOW)).unwrap();
        prop_assert_eq!(verified.contents(), &s);
        let mut bytes = signed.as_bytes().to_vec();
        flip_bit(&mut bytes, index, bit);
        prop_assert!(!opens_as_anything(&bytes));
    }

    #[test]
    fn root_statement_round_trips_and_resists_bit_flips(
        r in root_statement(), index in any::<Index>(), bit in 0u8..8,
    ) {
        let signed = r.sign(cached("hub-directory")).unwrap();
        let verified = signed.verify(keyring(), t(NOW)).unwrap();
        prop_assert_eq!(verified.contents(), &r);
        let mut bytes = signed.as_bytes().to_vec();
        flip_bit(&mut bytes, index, bit);
        prop_assert!(!opens_as_anything(&bytes));
    }

    #[test]
    fn provider_entry_round_trips_and_resists_bit_flips(
        p in provider_entry(), index in any::<Index>(), bit in 0u8..8,
    ) {
        let signed = p.sign(cached("hub-directory")).unwrap();
        let verified = signed.verify(keyring(), &provider_id(), t(NOW)).unwrap();
        prop_assert_eq!(verified.contents(), &p);
        let mut bytes = signed.as_bytes().to_vec();
        flip_bit(&mut bytes, index, bit);
        prop_assert!(!opens_as_anything(&bytes));
    }

    /// An answer is fresh exactly until its answered at plus the bound
    /// plus the clock skew.
    #[test]
    fn freshness_ends_at_the_bound(s in standing(), later in 0u64..3 * DAY) {
        let signed = s.sign(cached("hub-directory")).unwrap();
        let answered = s.answered_at().as_secs();
        let now = answered + later;
        let result = signed.verify(keyring(), &pins(), t(now)).map(|_| ());
        if now >= answered + FRESH {
            prop_assert_eq!(result, Err(Error::Expired));
        } else if now + 300 < answered {
            prop_assert_eq!(result, Err(Error::NotYetValid));
        } else {
            prop_assert_eq!(result, Ok(()));
        }
    }

    #[test]
    fn truncated_standing_payloads_are_malformed(s in standing(), cut in any::<Index>()) {
        let payload = s.to_payload_bytes().unwrap();
        let len = cut.index(payload.len());
        let bytes = EnvelopeSpec::new(
            StructureType::KeyStanding,
            payload[..len.max(1)].to_vec(),
            cached("hub-directory"),
        )
        .build();
        let result = SignedKeyStanding::from_bytes(&bytes)
            .and_then(|s| s.verify(keyring(), &pins(), t(NOW)));
        prop_assert_eq!(result.map(|_| ()), Err(Error::Malformed));
    }

    #[test]
    fn signed_payloads_of_random_bytes_never_panic(
        payload in prop::collection::vec(any::<u8>(), 1..2700),
        structure in 0usize..4,
    ) {
        let (structure, signer) = [
            (StructureType::HubKeyCertificate, "hub-root"),
            (StructureType::KeyStanding, "hub-directory"),
            (StructureType::RootKeyStatement, "hub-directory"),
            (StructureType::ProviderEntry, "hub-directory"),
        ][structure];
        let bytes = EnvelopeSpec::new(structure, payload, cached(signer)).build();
        let _ = opens_as_anything(&bytes);
    }

    /// A key's standing does not depend on the order in which the keyring
    /// adds its certificates.
    #[test]
    fn keyring_merge_ignores_order(
        states in prop::collection::vec(
            prop_oneof![
                Just((1u8, 0u64)),
                (1u64..NOW).prop_map(|s| (2u8, s)),
                (1u64..NOW).prop_map(|s| (3u8, s)),
            ],
            1..4,
        ),
        lifetimes in prop::collection::vec(1u64..=90 * DAY, 4),
        rotate in 0usize..4,
    ) {
        let key = dkey_bytes("hub-media");
        let certificates: Vec<Vec<u8>> = states
            .iter()
            .zip(&lifetimes)
            .map(|(&(state, since), &life)| {
                envelope(
                    StructureType::HubKeyCertificate,
                    hub_cert_payload(2, &key, CERT_ISSUED, CERT_ISSUED + life, state, since),
                    "hub-root",
                )
            })
            .collect();
        let build = |order: &[Vec<u8>]| {
            let mut keyring = HubKeyring::new(cached("hub-root").verifying_key()).unwrap();
            for c in order {
                keyring.add(c, t(NOW)).unwrap();
            }
            let s = keyring
                .standing(&KeyId::from_bytes(dkey_id("hub-media")))
                .unwrap()
                .clone();
            (s.state(), s.valid_until())
        };
        let mut rotated = certificates.clone();
        rotated.rotate_left(rotate % certificates.len());
        let mut reversed = certificates.clone();
        reversed.reverse();
        let first = build(&certificates);
        prop_assert_eq!(first, build(&rotated));
        prop_assert_eq!(first, build(&reversed));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn random_envelopes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..300)) {
        let _ = opens_as_anything(&bytes);
    }
}

/// What a verifier receives in the R property, with what happens before
/// and after it.
#[derive(Debug, Clone)]
enum Event {
    /// One answer.
    Single {
        /// Seconds the clock floor moves on before the answer arrives.
        wait: u64,
        /// The change of the R index from the previous answer's.
        step_r: i64,
        /// How many seconds before its arrival the hub answered.
        lag: u64,
        /// Whether the answer comes with a post, through `resolve`, or
        /// alone, through `verify_standing`.
        with_post: bool,
        /// Whether the verifier restarts from its stored state after it,
        /// and in which order it restores the evidence.
        restart: Option<bool>,
    },
    /// `len` answers, one [`STEP`] apart, each with the next R index: none
    /// makes another redundant, so the cap of four cannot keep them all.
    Chain { len: u64, with_post: bool },
}

/// The pool step of the R property. Seven steps are less than the
/// freshness bound, so an answer that arrives seven steps after the last
/// of a chain finds the chain's earlier answers expired and its last one
/// fresh.
const STEP: u64 = 12_000;

/// A revocation answer for the device key with R `R + 10 * r_index`,
/// answered at `answered`, signed by `hub-directory`. Signing is slow, so
/// answers are kept once signed.
fn answer(answered: u64, r_index: u64) -> Vec<u8> {
    use std::{collections::HashMap, sync::Mutex};
    type Signed = Mutex<HashMap<(u64, u64), Vec<u8>>>;
    static SIGNED: OnceLock<Signed> = OnceLock::new();
    static SIGN_OUT: OnceLock<SignedSignOut> = OnceLock::new();
    let sign_out = SIGN_OUT.get_or_init(|| {
        let bytes = envelope(
            StructureType::SignOut,
            sign_out_payload(ACCOUNT, R - 10),
            "device",
        );
        SignedSignOut::from_bytes(&bytes).unwrap()
    });
    let mut signed = SIGNED.get_or_init(Default::default).lock().unwrap();
    signed
        .entry((answered, r_index))
        .or_insert_with(|| {
            KeyStanding::new(
                AccountId::from_bytes(ACCOUNT),
                t(answered),
                t(CERTIFIED_AT),
                device_certificate(),
                Some((t(R + 10 * r_index), Revocation::SignOut(sign_out.clone()))),
            )
            .unwrap()
            .sign(cached("hub-directory"))
            .unwrap()
            .as_bytes()
            .to_vec()
        })
        .clone()
}

fn event() -> impl Strategy<Value = Event> {
    let wait = prop::sample::select(vec![0, STEP, STEP, 7 * STEP, 7 * STEP, 7 * STEP]);
    let step_r = prop::sample::select(vec![1i64, 1, 1, 1, 0, -1, -3]);
    let lag = prop::sample::select(vec![0u64, 300]);
    let restart = prop_oneof![5 => Just(None), 1 => any::<bool>().prop_map(Some)];
    let single = (wait, step_r, lag, any::<bool>(), restart).prop_map(
        |(wait, step_r, lag, with_post, restart)| Event::Single {
            wait,
            step_r,
            lag,
            with_post,
            restart,
        },
    );
    let chain =
        (5u64..7, any::<bool>()).prop_map(|(len, with_post)| Event::Chain { len, with_post });
    prop_oneof![3 => single, 2 => chain]
}

/// Section 11.3 for an answer of [`answer`] at `now`, by its times alone:
/// the signer and the embedded envelopes pass at every time the property
/// reaches. Checked against the real verification at each arrival.
fn passes(answered: u64, now: u64) -> bool {
    answered <= now + 300 && now < answered + FRESH
}

fn restart(state: &DirectoryState, now: u64, reverse: bool) -> DirectoryState {
    let mut evidence: Vec<Vec<u8>> = state.revocation_evidence().collect();
    if reverse {
        evidence.reverse();
    }
    let mut restarted =
        DirectoryState::new(state.keyring().clone(), pins()).with_clock_floor(state.clock_floor());
    for e in &evidence {
        restarted.restore_revocation(e, t(now)).unwrap();
    }
    restarted
}

/// The invariant at `now`: the R that resolution uses is no later than
/// the earliest R among the authenticated answers that pass section 11.3.
fn check(
    state: &mut DirectoryState,
    authenticated: &[(u64, u64)],
    now: u64,
) -> Result<(), TestCaseError> {
    let earliest = authenticated
        .iter()
        .filter(|(answered, _)| passes(*answered, now))
        .map(|(_, r)| R + 10 * r)
        .min();
    let device = KeyId::from_bytes(dkey_id("device"));
    let resolved = state.resolve([], t(now)).unwrap().device_key(&device);
    match (resolved, earliest) {
        (None, _) | (Some((_, KeyStatus::RevokedAt(_))), None) => {}
        (Some((_, KeyStatus::RevokedAt(r))), Some(earliest)) => {
            prop_assert!(
                r.as_secs() <= earliest,
                "R {} after {}",
                r.as_secs(),
                earliest
            );
        }
        (Some((_, KeyStatus::Active)), _) => prop_assert!(false, "a revoked key active"),
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]

    /// For any sequence of authenticated answers and any now, the R that
    /// resolution uses is never later than the earliest R among the
    /// answers received so far that pass section 11.3 at that now, and the
    /// key is left out where the state cannot know it. The events favour
    /// chains of answers whose answered at and R both increase, which the
    /// cap of four candidates cannot all keep.
    #[test]
    fn resolution_never_uses_a_later_r_than_a_passing_answer(
        start_r in 0u64..3,
        events in prop::collection::vec(event(), 1..5),
    ) {
        let mut state = DirectoryState::new(keyring().clone(), pins());
        // Late enough that every answer is answered after its R.
        let mut now = NOW + STEP;
        let mut r_index = start_r;
        // Answered at and R index of each answer the state authenticated
        // when it received it.
        let mut authenticated: Vec<(u64, u64)> = Vec::new();
        for event in events {
            // The answers of the event: wait, answered at, R index, with a
            // post; then the restart after them.
            let (answers, restart_after) = match event {
                Event::Single { wait, step_r, lag, with_post, restart } => {
                    r_index = r_index.saturating_add_signed(step_r).min(20);
                    (vec![(wait, lag, r_index, with_post)], restart)
                }
                Event::Chain { len, with_post } => {
                    let answers = (0..len)
                        .map(|_| {
                            r_index = (r_index + 1).min(20);
                            (STEP, 0, r_index, with_post)
                        })
                        .collect();
                    (answers, None)
                }
            };
            for (wait, lag, r_index, with_post) in answers {
                now += wait;
                let answered = now - lag;
                let bytes = answer(answered, r_index);
                let verified = SignedKeyStanding::from_bytes(&bytes)
                    .and_then(|s| s.verify(state.keyring(), &pins(), t(now)))
                    .is_ok();
                prop_assert_eq!(verified, passes(answered, now));
                if verified {
                    authenticated.push((answered, r_index));
                }
                if with_post {
                    state.resolve([bytes.as_slice()], t(now)).unwrap();
                } else {
                    let _ = state.verify_standing(&bytes, t(now));
                }
                check(&mut state, &authenticated, now)?;
            }
            if let Some(reverse) = restart_after {
                state = restart(&state, now, reverse);
                check(&mut state, &authenticated, now)?;
            }
        }
    }
}
