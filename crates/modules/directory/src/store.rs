//! The module's records: the signed answers it serves. Every query of the
//! schema `directory` lives here. The identity module's records are read
//! only through [`KeyRecords`] and the hub clock only through
//! [`KeyDirectory`], on the same connection.
//!
//! # What a stored answer is
//!
//! A row of `key_standings`, `root_key_statements` or `provider_entries`
//! is the latest answer the hub signed for its subject, with the facts it
//! states. The hub serves a stored answer only if, in the serving
//! transaction:
//!
//! 1. the facts it states equal the identity module's records, read in
//!    that transaction, or the provider settings of the process;
//! 2. the directory key the process signs with signed it;
//! 3. it is younger than [`REFRESH_AGE_SECS`](crate::fresh::REFRESH_AGE_SECS)
//!    by the hub clock, read in that transaction;
//! 4. the hub may sign with that directory key at that reading
//!    ([`HubKeys::check_signing`]).
//!
//! Otherwise it signs a new answer, stores it and serves it. A failed
//! check 4 refuses the request instead. So the hub never needs to learn
//! of a change to invalidate a stored answer: every request compares.
//!
//! # Isolation
//!
//! Every transaction runs at `READ COMMITTED`, set explicitly by
//! [`begin`]. After a statement waited for a lock, the next statement must
//! see what the lock holder committed: a revocation, or an answer another
//! request signed.
//!
//! # Locking
//!
//! A key standing lookup for a set of device keys takes, in this order:
//!
//! 1. the shared lock on each key's row in the identity module, through
//!    [`KeyRecords::lock_recorded_device`], in ascending order of key id,
//!    each held until the commit. The recording of a revocation takes the
//!    same row exclusively before it reads the hub clock for R;
//! 2. no lock: it reads the stored answers and peeks at the hub clock with
//!    [`KeyDirectory::peek_hub_clock`], which takes no lock and waits for
//!    none;
//! 3. only if an answer must be signed again: the signing lock of each
//!    such key, a transaction-scoped advisory lock of class
//!    [`STANDING_LOCK_CLASS`], in ascending order of the lock's key. Then
//!    it reads the stored answers and peeks at the clock again, since
//!    another lookup may have signed while it waited;
//! 4. only if an answer must still be signed: the hub clock row, through
//!    [`KeyDirectory::hub_clock_at_least`], which locks the row until the
//!    commit when it moves the stored clock forward;
//! 5. the rows of `key_standings` it writes, which only a holder of the
//!    key's signing lock writes.
//!
//! A root key statement takes the signing lock of its account (class
//! [`ROOT_LOCK_CLASS`]), the clock row and its row, in that order, and a
//! provider entry the signing lock of its provider (class
//! [`PROVIDER_LOCK_CLASS`]), the clock row and its row. Neither takes a
//! row lock of the identity module: version 1 has no operation that
//! changes a recorded root key, and the provider settings are the
//! process's own.
//!
//! The other transactions that take these locks:
//!
//! - The identity module takes reservation rows, then device key rows,
//!   shared or exclusive, then the clock row, and nothing after the clock
//!   row that another transaction holds while it waits for a lock.
//! - The posts module takes a post id lock, a device key row shared, the
//!   publication counter, the clock row, then its media key row and the
//!   outbox.
//! - Neither takes a signing lock of this module or a row of its tables.
//!
//! So there is one order: reservation rows and post id locks, device key
//! rows, the publication counter and this module's signing locks (no
//! transaction takes both), the clock row, then the rows each module
//! writes last. Each transaction takes its locks in that order and holds
//! them until it commits, so it waits only for a lock later in the order
//! than every lock it holds, and no chain of waits closes into a cycle.
//! Shared locks on one device key do not conflict with each other, so
//! lookups never wait for each other at step 1.
//!
//! The signing locks are keyed by four bytes of the key id, account or
//! provider id, so two subjects can share a lock. A lookup sorts and
//! dedupes the lock keys, not the subjects, so sharing makes lookups wait
//! for each other, never in a cycle.
//!
//! # No stale "active" answer
//!
//! An answer without a revocation is signed and stored by a transaction
//! that holds the shared lock on the key from step 1 until it commits, and
//! that read the key's revocation, in a statement after the lock was
//! granted, as absent. Its answered at A is a reading of the hub clock
//! taken after that. A revocation of the key is one of two things:
//!
//! - Committed before the lookup's shared lock was granted. Then the
//!   lookup reads it, and its answer carries it with R.
//! - Waiting for the lookup to commit. Then it reads the hub clock after
//!   the lookup committed its reading A, so R is at or after A: the
//!   answer was true when the hub signed it.
//!
//! A lookup that serves a stored answer holds the same lock and reads the
//! revocation the same way. It serves an answer without a revocation only
//! if it read none, so it never serves one after a revocation it could
//! see. A revocation that commits after the lookup committed is in every
//! answer of every later lookup. What a cache outside the hub keeps is
//! bounded by the `max-age` of [`crate::fresh`], as section 13 allows.
//! This holds with any number of processes on one database, and across
//! restarts: nothing but the database is shared or kept.
//!
//! R can equal A: a revocation recorded in the same second as an answer
//! that does not carry it. The answer states the hub's records at A,
//! which held no revocation then.
//!
//! # Serving the same answer to everyone
//!
//! Two lookups that both find an answer stale take its signing lock one
//! after the other. The second reads the answer the first stored and
//! serves it, unless it became stale in between. So at any time one
//! answer per subject is stored, and every lookup that reuses it serves
//! the same bytes. A process with another directory key signs its own:
//! run every process of a hub with the same keys.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{KeyDirectory, KeyRecords, RecordedDevice};
use ws_crypto::{ContentHash, VerifyingKey};
use ws_protocol::directory::{KeyStanding, ProviderEntry, Revocation, RootKeyStatement};
use ws_protocol::identity::{SignedDeviceCertificate, SignedDeviceRevocation, SignedSignOut};
use ws_protocol::{AccountId, KeyId, ProviderId, StructureType, UnixTime};

use crate::env::Env;
use crate::error::Failure;
use crate::fresh;
use crate::hooks::hook;
use crate::keys::HubKeys;
use crate::settings::{DirectoryKey, ProviderSetting};
use crate::text;

/// The advisory lock class of the signing lock of a device key.
pub(crate) const STANDING_LOCK_CLASS: i32 = 0x6469_7201;
/// The advisory lock class of the signing lock of an account's root key.
pub(crate) const ROOT_LOCK_CLASS: i32 = 0x6469_7202;
/// The advisory lock class of the signing lock of a provider.
pub(crate) const PROVIDER_LOCK_CLASS: i32 = 0x6469_7203;

/// What a lookup needs besides its subject.
pub(crate) struct Context<'a> {
    pub(crate) pool: &'a PgPool,
    pub(crate) records: &'a dyn KeyRecords,
    pub(crate) clock: &'a dyn KeyDirectory,
    pub(crate) keys: &'a HubKeys,
    pub(crate) signer: &'a DirectoryKey,
    pub(crate) env: &'a Env,
}

impl Context<'_> {
    /// Refuses with `hub_key_unusable` unless the hub may sign with its
    /// directory key at `at`.
    fn check_signing(&self, at: UnixTime) -> Result<(), Failure> {
        self.keys
            .check_signing(
                ws_protocol::directory::HubKeyRole::Directory,
                &self.signer.key_id(),
                at,
            )
            .map_err(|err| Failure::HubKeyUnusable(err.to_string()))
    }
}

/// A signed answer the hub serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Answer {
    pub(crate) envelope: Vec<u8>,
    pub(crate) answered_at: UnixTime,
}

/// Answers and the hub clock reading they are served at.
#[derive(Debug, Clone)]
pub(crate) struct Served<T> {
    pub(crate) answers: T,
    pub(crate) now: UnixTime,
}

/// Begins a transaction at `READ COMMITTED`, see the module docs.
async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// The second key of a signing lock: four bytes of the subject.
fn lock_key(bytes: &[u8]) -> i32 {
    i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// Takes the signing locks of class `class` with the keys `keys`, in
/// ascending order, each once.
async fn lock_signing(
    conn: &mut PgConnection,
    class: i32,
    mut keys: Vec<i32>,
) -> Result<(), Failure> {
    keys.sort_unstable();
    keys.dedup();
    for key in keys {
        sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
            .bind(class)
            .bind(key)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

fn hash(bytes: &[u8]) -> [u8; 32] {
    *ContentHash::of(bytes).as_bytes()
}

// Key standings.

/// What a key standing answer for one key must state, from the identity
/// module's records.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Expected {
    account: AccountId,
    certified_at: UnixTime,
    certificate_hash: [u8; 32],
    revocation: Option<(UnixTime, [u8; 32])>,
}

impl Expected {
    fn of(device: &RecordedDevice) -> Self {
        Self {
            account: device.account,
            certified_at: device.certified_at,
            certificate_hash: hash(&device.certificate),
            revocation: device
                .revocation
                .as_ref()
                .map(|r| (r.revoked_at, hash(&r.envelope))),
        }
    }
}

/// A stored key standing answer and what it states.
#[derive(Debug, Clone)]
struct StoredStanding {
    states: Expected,
    signer: KeyId,
    answer: Answer,
}

/// Whether the hub may serve `stored` for a key whose records say
/// `expected`, signed by `signer`, at `now`. See the module docs.
fn standing_reusable(
    stored: Option<&StoredStanding>,
    expected: &Expected,
    signer: &KeyId,
    now: UnixTime,
) -> bool {
    stored.is_some_and(|stored| {
        stored.signer == *signer
            && stored.states == *expected
            && fresh::reusable(stored.answer.answered_at, now)
    })
}

type StandingRow = (
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    i64,
    i64,
    Vec<u8>,
    Option<i64>,
    Option<Vec<u8>>,
    Vec<u8>,
);

async fn stored_standings(
    conn: &mut PgConnection,
    ids: &[KeyId],
) -> Result<Vec<(KeyId, StoredStanding)>, Failure> {
    let keys: Vec<Vec<u8>> = ids.iter().map(|id| id.as_bytes().to_vec()).collect();
    let rows: Vec<StandingRow> = sqlx::query_as(
        "SELECT key_id, account, signer_key_id, answered_at, certified_at, certificate_hash,
                revoked_at, revocation_hash, answer
         FROM directory.key_standings WHERE key_id = ANY($1)",
    )
    .bind(&keys)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|row| {
            let (id, account, signer, answered_at, certified_at, cert, revoked_at, rev, answer) =
                row;
            let fixed = |bytes: Vec<u8>| {
                <[u8; 32]>::try_from(bytes)
                    .map_err(|_| Failure::Internal("a hash of the wrong length in the database"))
            };
            let revocation = match (revoked_at, rev) {
                (Some(at), Some(rev)) => Some((text::time_from_db(at)?, fixed(rev)?)),
                (None, None) => None,
                _ => return Err(Failure::Internal("half a revocation in the database")),
            };
            Ok((
                text::key_id_from_db(&id)?,
                StoredStanding {
                    states: Expected {
                        account: text::account_from_db(&account)?,
                        certified_at: text::time_from_db(certified_at)?,
                        certificate_hash: fixed(cert)?,
                        revocation,
                    },
                    signer: text::key_id_from_db(&signer)?,
                    answer: Answer {
                        envelope: answer,
                        answered_at: text::time_from_db(answered_at)?,
                    },
                },
            ))
        })
        .collect()
}

/// The revocation envelope as the protocol's type: a device revocation or
/// a sign-out, by its structure type.
fn revocation(envelope: &[u8]) -> Result<Revocation, Failure> {
    let wrong = |_| Failure::Internal("a recorded revocation that does not parse");
    let layout = SignedSignOut::from_bytes(envelope).map_err(wrong)?;
    match layout.structure_type_code() {
        c if c == StructureType::DeviceRevocation.code() => Ok(Revocation::Device(
            SignedDeviceRevocation::from_bytes(envelope).map_err(wrong)?,
        )),
        c if c == StructureType::SignOut.code() => Ok(Revocation::SignOut(layout)),
        _ => Err(Failure::Internal(
            "a recorded revocation of another structure type",
        )),
    }
}

/// Signs the key standing answer of `device` at `at`.
fn sign_standing(
    device: &RecordedDevice,
    at: UnixTime,
    signer: &DirectoryKey,
) -> Result<Answer, Failure> {
    let certificate = SignedDeviceCertificate::from_bytes(&device.certificate)
        .map_err(|_| Failure::Internal("a recorded certificate that does not parse"))?;
    let revoked = device
        .revocation
        .as_ref()
        .map(|r| Ok::<_, Failure>((r.revoked_at, revocation(&r.envelope)?)))
        .transpose()?;
    let envelope = KeyStanding::new(
        device.account,
        at,
        device.certified_at,
        certificate,
        revoked,
    )
    .and_then(|standing| standing.sign(signer.signing_key()))
    .map_err(|_| Failure::Internal("signing a key standing answer failed"))?;
    Ok(Answer {
        envelope: envelope.as_bytes().to_vec(),
        answered_at: at,
    })
}

async fn store_standing(
    conn: &mut PgConnection,
    key_id: &KeyId,
    states: &Expected,
    signer: &KeyId,
    answer: &Answer,
) -> Result<(), Failure> {
    sqlx::query(
        "INSERT INTO directory.key_standings
             (key_id, account, signer_key_id, answered_at, certified_at, certificate_hash,
              revoked_at, revocation_hash, answer)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (key_id) DO UPDATE SET
             account = EXCLUDED.account, signer_key_id = EXCLUDED.signer_key_id,
             answered_at = EXCLUDED.answered_at, certified_at = EXCLUDED.certified_at,
             certificate_hash = EXCLUDED.certificate_hash, revoked_at = EXCLUDED.revoked_at,
             revocation_hash = EXCLUDED.revocation_hash, answer = EXCLUDED.answer",
    )
    .bind(&key_id.as_bytes()[..])
    .bind(&states.account.as_bytes()[..])
    .bind(&signer.as_bytes()[..])
    .bind(text::time_to_db(answer.answered_at)?)
    .bind(text::time_to_db(states.certified_at)?)
    .bind(&states.certificate_hash[..])
    .bind(
        states
            .revocation
            .map(|(at, _)| text::time_to_db(at))
            .transpose()?,
    )
    .bind(states.revocation.as_ref().map(|(_, h)| h.to_vec()))
    .bind(&answer.envelope)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The key standing answers of `ids`, sorted and deduplicated, in the
/// transaction `tx`, by the steps of the module docs. A key the identity
/// module has no record of gets no answer.
async fn standings_in(
    tx: &mut PgConnection,
    cx: &Context<'_>,
    mut ids: Vec<KeyId>,
) -> Result<Served<Vec<(KeyId, Answer)>>, Failure> {
    ids.sort_unstable();
    ids.dedup();
    // Step 1: the shared locks, in ascending order of key id.
    let mut recorded: Vec<(KeyId, RecordedDevice, Expected)> = Vec::with_capacity(ids.len());
    for id in &ids {
        if let Some(device) = cx.records.lock_recorded_device(&mut *tx, id).await? {
            let expected = Expected::of(&device);
            recorded.push((*id, device, expected));
        }
    }
    hook!(cx.env, StandingsLocked);
    let signer = cx.signer.key_id();
    let present: Vec<KeyId> = recorded.iter().map(|(id, _, _)| *id).collect();

    // Step 2: what is stored, at a peeked time.
    let mut now = cx.clock.peek_hub_clock(&mut *tx).await?;
    cx.check_signing(now)?;
    let mut stored = stored_standings(&mut *tx, &present).await?;
    let find = |stored: &[(KeyId, StoredStanding)], id: &KeyId| {
        stored
            .iter()
            .find(|(key, _)| key == id)
            .map(|(_, s)| s.clone())
    };
    let mut stale: Vec<usize> = (0..recorded.len())
        .filter(|&i| {
            let (id, _, expected) = &recorded[i];
            !standing_reusable(find(&stored, id).as_ref(), expected, &signer, now)
        })
        .collect();

    if !stale.is_empty() {
        // Step 3: the signing locks, then look again.
        let locks = stale
            .iter()
            .map(|&i| lock_key(recorded[i].0.as_bytes()))
            .collect();
        lock_signing(&mut *tx, STANDING_LOCK_CLASS, locks).await?;
        let stale_ids: Vec<KeyId> = stale.iter().map(|&i| recorded[i].0).collect();
        let fresh_rows = stored_standings(&mut *tx, &stale_ids).await?;
        now = cx.clock.peek_hub_clock(&mut *tx).await?;
        cx.check_signing(now)?;
        stored.retain(|(id, _)| !stale_ids.contains(id));
        stored.extend(fresh_rows);
        stale.retain(|&i| {
            let (id, _, expected) = &recorded[i];
            !standing_reusable(find(&stored, id).as_ref(), expected, &signer, now)
        });
        if !stale.is_empty() {
            // Step 4: the stored clock reading the answers carry.
            let at = cx.clock.hub_clock_at_least(&mut *tx, now).await?;
            cx.check_signing(at)?;
            now = at;
            hook!(cx.env, StandingsSigning);
            for &i in &stale {
                let (id, device, expected) = &recorded[i];
                let answer = sign_standing(device, at, cx.signer)?;
                // Step 5.
                store_standing(&mut *tx, id, expected, &signer, &answer).await?;
                stored.retain(|(key, _)| key != id);
                stored.push((
                    *id,
                    StoredStanding {
                        states: expected.clone(),
                        signer,
                        answer,
                    },
                ));
            }
            hook!(cx.env, StandingsStored);
        }
    }
    let answers = present
        .iter()
        .filter_map(|id| find(&stored, id).map(|s| (*id, s.answer)))
        .collect();
    Ok(Served { answers, now })
}

/// The key standing answers of the device keys `ids`, each once, in
/// ascending order of key id. A key the hub has no record of gets none.
pub(crate) async fn key_standings(
    cx: &Context<'_>,
    ids: &[KeyId],
) -> Result<Served<Vec<(KeyId, Answer)>>, Failure> {
    let mut tx = begin(cx.pool).await?;
    let served = standings_in(&mut tx, cx, ids.to_vec()).await?;
    tx.commit().await?;
    Ok(served)
}

/// The key standing answers of every device key of `account`, in
/// ascending order of key id, or `None` if the account does not exist.
pub(crate) async fn account_standings(
    cx: &Context<'_>,
    account: &AccountId,
) -> Result<Option<Served<Vec<(KeyId, Answer)>>>, Failure> {
    let mut tx = begin(cx.pool).await?;
    let Some(ids) = cx.records.account_device_keys(&mut tx, account).await? else {
        return Ok(None);
    };
    let served = standings_in(&mut tx, cx, ids).await?;
    tx.commit().await?;
    Ok(Some(served))
}

/// A stored root key statement: its signer, the recorded at and root key
/// hash it states, and the answer.
type StoredRoot = (KeyId, UnixTime, Vec<u8>, Answer);

/// A row of `root_key_statements`: signer, answered at, recorded at, root
/// key hash and answer.
type RootRow = (Vec<u8>, i64, i64, Vec<u8>, Vec<u8>);

async fn stored_root(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<StoredRoot>, Failure> {
    let row: Option<RootRow> = sqlx::query_as(
        "SELECT signer_key_id, answered_at, recorded_at, root_key_hash, answer
         FROM directory.root_key_statements WHERE account = $1",
    )
    .bind(&account.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|(signer, answered_at, recorded_at, root_hash, answer)| {
        Ok((
            text::key_id_from_db(&signer)?,
            text::time_from_db(recorded_at)?,
            root_hash,
            Answer {
                envelope: answer,
                answered_at: text::time_from_db(answered_at)?,
            },
        ))
    })
    .transpose()
}

/// A stored provider entry: its signer, the hash of what it states, and
/// the answer.
type StoredProvider = (KeyId, Vec<u8>, Answer);

/// A row of `provider_entries`: signer, answered at, entry hash and answer.
type ProviderRow = (Vec<u8>, i64, Vec<u8>, Vec<u8>);

async fn stored_provider(
    conn: &mut PgConnection,
    provider: &ProviderId,
) -> Result<Option<StoredProvider>, Failure> {
    let row: Option<ProviderRow> = sqlx::query_as(
        "SELECT signer_key_id, answered_at, entry_hash, answer
         FROM directory.provider_entries WHERE provider = $1",
    )
    .bind(&provider.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|(signer, answered_at, entry_hash, answer)| {
        Ok((
            text::key_id_from_db(&signer)?,
            entry_hash,
            Answer {
                envelope: answer,
                answered_at: text::time_from_db(answered_at)?,
            },
        ))
    })
    .transpose()
}

// Root key statements.

/// The root key statement of `account`, or `None` if it does not exist.
pub(crate) async fn root_key_statement(
    cx: &Context<'_>,
    account: &AccountId,
) -> Result<Option<Served<Answer>>, Failure> {
    let mut tx = begin(cx.pool).await?;
    let Some(recorded) = cx.records.root_key(&mut tx, account).await? else {
        return Ok(None);
    };
    let root_hash = hash(&recorded.root_key);
    let signer = cx.signer.key_id();
    let reusable = |stored: &Option<StoredRoot>, now| {
        stored
            .as_ref()
            .is_some_and(|(by, recorded_at, hash, answer)| {
                *by == signer
                    && *recorded_at == recorded.recorded_at
                    && hash.as_slice() == root_hash
                    && fresh::reusable(answer.answered_at, now)
            })
    };
    let mut now = cx.clock.peek_hub_clock(&mut tx).await?;
    cx.check_signing(now)?;
    let mut stored = stored_root(&mut tx, account).await?;
    if !reusable(&stored, now) {
        lock_signing(&mut tx, ROOT_LOCK_CLASS, vec![lock_key(account.as_bytes())]).await?;
        stored = stored_root(&mut tx, account).await?;
        now = cx.clock.peek_hub_clock(&mut tx).await?;
        cx.check_signing(now)?;
        if !reusable(&stored, now) {
            let at = cx.clock.hub_clock_at_least(&mut tx, now).await?;
            cx.check_signing(at)?;
            now = at;
            let root_key = VerifyingKey::from_bytes(&recorded.root_key)
                .map_err(|_| Failure::Internal("a recorded root key that does not parse"))?;
            let envelope = RootKeyStatement::new(*account, &root_key, recorded.recorded_at, at)
                .and_then(|statement| statement.sign(cx.signer.signing_key()))
                .map_err(|_| Failure::Internal("signing a root key statement failed"))?;
            let answer = Answer {
                envelope: envelope.as_bytes().to_vec(),
                answered_at: at,
            };
            sqlx::query(
                "INSERT INTO directory.root_key_statements
                     (account, signer_key_id, answered_at, recorded_at, root_key_hash, answer)
                 VALUES ($1, $2, $3, $4, $5, $6)
                 ON CONFLICT (account) DO UPDATE SET
                     signer_key_id = EXCLUDED.signer_key_id, answered_at = EXCLUDED.answered_at,
                     recorded_at = EXCLUDED.recorded_at, root_key_hash = EXCLUDED.root_key_hash,
                     answer = EXCLUDED.answer",
            )
            .bind(&account.as_bytes()[..])
            .bind(&signer.as_bytes()[..])
            .bind(text::time_to_db(at)?)
            .bind(text::time_to_db(recorded.recorded_at)?)
            .bind(&root_hash[..])
            .bind(&answer.envelope)
            .execute(&mut *tx)
            .await?;
            stored = Some((signer, recorded.recorded_at, root_hash.to_vec(), answer));
        }
    }
    tx.commit().await?;
    let (_, _, _, answer) = stored.ok_or(Failure::Internal("no root key statement to serve"))?;
    Ok(Some(Served {
        answers: answer,
        now,
    }))
}

// Provider entries.

/// The provider entry of `setting`.
pub(crate) async fn provider_entry(
    cx: &Context<'_>,
    setting: &ProviderSetting,
) -> Result<Served<Answer>, Failure> {
    let provider: ProviderId = setting.provider();
    let signer = cx.signer.key_id();
    let mut tx = begin(cx.pool).await?;
    let reusable = |stored: &Option<StoredProvider>, now| {
        stored.as_ref().is_some_and(|(by, digest, answer)| {
            *by == signer
                && digest.as_slice() == setting.digest()
                && fresh::reusable(answer.answered_at, now)
        })
    };
    let mut now = cx.clock.peek_hub_clock(&mut tx).await?;
    cx.check_signing(now)?;
    let mut stored = stored_provider(&mut tx, &provider).await?;
    if !reusable(&stored, now) {
        lock_signing(
            &mut tx,
            PROVIDER_LOCK_CLASS,
            vec![lock_key(provider.as_bytes())],
        )
        .await?;
        stored = stored_provider(&mut tx, &provider).await?;
        now = cx.clock.peek_hub_clock(&mut tx).await?;
        cx.check_signing(now)?;
        if !reusable(&stored, now) {
            let at = cx.clock.hub_clock_at_least(&mut tx, now).await?;
            cx.check_signing(at)?;
            now = at;
            let envelope =
                ProviderEntry::new(setting.identity_key(), at, setting.addresses().to_vec())
                    .and_then(|entry| entry.sign(cx.signer.signing_key()))
                    .map_err(|_| Failure::Internal("signing a provider entry failed"))?;
            let answer = Answer {
                envelope: envelope.as_bytes().to_vec(),
                answered_at: at,
            };
            sqlx::query(
                "INSERT INTO directory.provider_entries
                     (provider, signer_key_id, answered_at, entry_hash, answer)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (provider) DO UPDATE SET
                     signer_key_id = EXCLUDED.signer_key_id, answered_at = EXCLUDED.answered_at,
                     entry_hash = EXCLUDED.entry_hash, answer = EXCLUDED.answer",
            )
            .bind(&provider.as_bytes()[..])
            .bind(&signer.as_bytes()[..])
            .bind(text::time_to_db(at)?)
            .bind(&setting.digest()[..])
            .bind(&answer.envelope)
            .execute(&mut *tx)
            .await?;
            stored = Some((signer, setting.digest().to_vec(), answer));
        }
    }
    tx.commit().await?;
    let (_, _, answer) = stored.ok_or(Failure::Internal("no provider entry to serve"))?;
    Ok(Served {
        answers: answer,
        now,
    })
}

#[cfg(test)]
mod unit {
    use super::*;

    fn expected(revoked_at: Option<u64>) -> Expected {
        Expected {
            account: AccountId::from_bytes([1; 16]),
            certified_at: UnixTime::from_secs(100),
            certificate_hash: [2; 32],
            revocation: revoked_at.map(|at| (UnixTime::from_secs(at), [3; 32])),
        }
    }

    fn stored(states: Expected, signer: KeyId, answered_at: u64) -> StoredStanding {
        StoredStanding {
            states,
            signer,
            answer: Answer {
                envelope: Vec::new(),
                answered_at: UnixTime::from_secs(answered_at),
            },
        }
    }

    #[test]
    fn a_stored_answer_is_reused_only_when_it_states_the_records() {
        let signer = KeyId::from_bytes([9; 32]);
        let other = KeyId::from_bytes([8; 32]);
        let now = UnixTime::from_secs(1_000);
        let active = expected(None);
        let revoked = expected(Some(500));
        assert!(standing_reusable(
            Some(&stored(active.clone(), signer, 900)),
            &active,
            &signer,
            now
        ));
        // A revocation the stored answer does not carry.
        assert!(!standing_reusable(
            Some(&stored(active.clone(), signer, 900)),
            &revoked,
            &signer,
            now
        ));
        // Another R, or another revocation envelope.
        assert!(!standing_reusable(
            Some(&stored(expected(Some(501)), signer, 900)),
            &revoked,
            &signer,
            now
        ));
        let mut other_envelope = revoked.clone();
        other_envelope.revocation = Some((UnixTime::from_secs(500), [4; 32]));
        assert!(!standing_reusable(
            Some(&stored(other_envelope, signer, 900)),
            &revoked,
            &signer,
            now
        ));
        // Another certificate or account.
        let mut cert = active.clone();
        cert.certificate_hash = [5; 32];
        assert!(!standing_reusable(
            Some(&stored(cert, signer, 900)),
            &active,
            &signer,
            now
        ));
        let mut account = active.clone();
        account.account = AccountId::from_bytes([6; 16]);
        assert!(!standing_reusable(
            Some(&stored(account, signer, 900)),
            &active,
            &signer,
            now
        ));
        // Another directory key, or none stored.
        assert!(!standing_reusable(
            Some(&stored(active.clone(), other, 900)),
            &active,
            &signer,
            now
        ));
        assert!(!standing_reusable(None, &active, &signer, now));
    }

    #[test]
    fn a_stored_answer_is_reused_below_the_refresh_age_only() {
        let signer = KeyId::from_bytes([9; 32]);
        let active = expected(None);
        let at = 1_800_000_000;
        let row = stored(active.clone(), signer, at);
        let age = |secs| UnixTime::from_secs(at + secs);
        let refresh = fresh::REFRESH_AGE_SECS;
        assert!(standing_reusable(
            Some(&row),
            &active,
            &signer,
            age(refresh - 1)
        ));
        assert!(!standing_reusable(
            Some(&row),
            &active,
            &signer,
            age(refresh)
        ));
        assert!(!standing_reusable(
            Some(&row),
            &active,
            &signer,
            age(refresh + 1)
        ));
    }

    #[test]
    fn signing_locks_are_taken_by_their_key() {
        assert_eq!(lock_key(&[0x80, 0, 0, 1, 7]), i32::MIN + 1);
        assert_eq!(lock_key(&[0, 0, 0, 2]), 2);
    }
}
