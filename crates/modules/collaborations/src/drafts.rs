//! The drafts of the parts of terms that hold.
//!
//! A part is known by its words and not by its place in the terms, so a new
//! version that keeps it keeps its drafts, and one that changes a word of it has
//! another part.

use std::collections::HashMap;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sqlx::{PgConnection, Postgres, Transaction};
use ws_core::{
    ActingRole, AppState, CollaborationChange, CollaborationDrafts, ContentCases, DerivationView,
    DraftStanding, ForPartnership, GoesLive, LookupError, LookupFuture, ManifestRecords,
    ManifestReleased, ManifestUse, ManifestUsers, PaidPart, PartStage, ShowsImage, SignedAnswers,
    SignedRequest, Standing, begin_write, hex, publish,
};
use ws_crypto::ContentHash;
use ws_protocol::story::SignedStory;
use ws_protocol::terms::{Part, Side, Terms};
use ws_protocol::{AccountId, ContentId, Error, KeyId, SignedDerivation, UnixTime};

use crate::answers::Answer;
use crate::error::{Code, Failure, unverified};
use crate::figures::{self, Figures};
use crate::moderation::lookup;
use crate::objections::{self, Objection};
use crate::partnership;
use crate::parts;
use crate::prices;
use crate::store::{Others, id, published, reading};
use crate::submitted::Submitted;
use crate::terms::{Party, changed, last_day_passed, read_side, stored, versions};

/// The seconds of a day of the hub clock.
pub(crate) const DAY: u64 = 86_400;
const DAY_STAMP: i64 = 86_400;

/// Which part of the terms: its words, and which one of several with the same
/// words, from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PartKey {
    pub(crate) words: [u8; 32],
    pub(crate) nth: i16,
}

/// The keys of the parts of `terms`, in their order. None for a partnership,
/// whose parts are owed in each month and have neither a draft nor a price.
pub(crate) fn keys(terms: &Terms) -> Vec<PartKey> {
    if terms.fields().monthly.is_some() {
        return Vec::new();
    }
    let mut seen = HashMap::<[u8; 32], i16>::new();
    let key = |part: &Part| {
        let mut words = vec![part.kind.code(), part.by.code()];
        words.extend(part.last_day.to_be_bytes());
        words.extend(part.shows.as_bytes());
        let words = *ContentHash::of(&words).as_bytes();
        let next = seen.entry(words).or_default();
        let nth = *next;
        *next = next.saturating_add(1);
        PartKey { words, nth }
    };
    terms.fields().parts.iter().map(key).collect()
}

/// The part of `terms` that `key` names.
pub(crate) fn part_of<'a>(terms: &'a Terms, key: &PartKey) -> Option<&'a Part> {
    let mut parts = keys(terms).into_iter().zip(&terms.fields().parts);
    parts.find(|(k, _)| k == key).map(|(_, part)| part)
}

fn part_not_found() -> Failure {
    Failure::refuse(
        Code::PartNotFound,
        "The terms that hold have no such part for the caller to deliver.",
    )
}

fn used() -> Failure {
    Failure::refuse(
        Code::DraftUsed,
        "This is public already, or the draft of another part.",
    )
}

pub(crate) fn stamp(at: UnixTime) -> Result<i64, Failure> {
    i64::try_from(at.as_secs()).map_err(|_| Failure::Internal("the hub clock is out of range"))
}

/// The side of the caller submits `content` for the part `part` of the version
/// `number`, which holds. Returns whether the draft is new: a repeat finds it.
pub(crate) async fn submit(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
    (number, part): (u32, usize),
    content: &Submitted,
) -> Result<bool, Failure> {
    // First, since a retry can come when a story is too old to pass again.
    if submitted_before(state, signed, request, &content.id()).await? {
        return Ok(false);
    }
    let passed_at = content.check(state, signed).await?;
    let (account, manifest) = content.names()?;
    let mut tx = begin_write(state.pool()).await?;
    // Before the accounts, as a publication locks it. From here to the commit
    // nobody deletes the manifest, and after it the draft names it.
    if let Some(manifest) = &manifest {
        let receipt = records(state)?.lock_manifest(&mut tx, manifest).await?;
        if receipt.is_none_or(|receipt| receipt.is_deleted()) {
            // It went since the check, which says so when asked again.
            return Err(Failure::Busy);
        }
    }
    // So that what follows a deletion of the mentioned account finds the draft.
    if let Some(opening) = content.mention() {
        let standing = Others::of(state)?.standing;
        let account = [opening.account()];
        let mentioned = standing.lock_standing(&mut tx, &account).await?;
        if mentioned.contains(&Standing::Deleted) {
            return Err(Failure::Busy);
        }
    }
    let mut party = Party::on(tx, state, signed, request).await?;
    let content_id = content.id().to_bytes();
    let earlier: Option<([u8; 16], i16)> =
        sqlx::query_as("SELECT request, side FROM collaborations.drafts WHERE content_id = $1")
            .bind(&content_id[..])
            .fetch_optional(&mut *party.tx)
            .await?;
    let side = i16::from(party.side.code());
    let now = match (earlier, passed_at) {
        (Some(earlier), _) if earlier == (*request, side) => return Ok(false),
        (None, Some(passed_at)) => passed_at,
        _ => return Err(used()),
    };
    let (held, terms) = party.held().await?.ok_or_else(changed)?;
    if held != number {
        return Err(changed());
    }
    let key = keys(&terms).get(part).copied();
    let agreed = terms.fields().parts.get(part);
    let agreed = agreed.filter(|part| part.kind == content.kind() && part.by == party.side);
    let (key, agreed) = key.zip(agreed).ok_or_else(part_not_found)?;
    if account != party.account() {
        return Err(unverified(Error::WrongAccount));
    }
    let stages = prices::stages(state, &mut party.tx, request, &terms).await?;
    let paid = stages
        .get(&key.of_money())
        .filter(|_| agreed.price.is_some());
    if prices::last_day(agreed, paid, now) < now.as_secs() / DAY {
        return Err(last_day_passed());
    }
    if agreed.price.is_some() && !content.is_labelled()? {
        return Err(Failure::refuse(
            Code::MissingPartnershipLabel,
            "This part has a price, so what it shows carries the paid-partnership label.",
        ));
    }
    let newest: Option<(i32, bool, bool)> = sqlx::query_as(
        "SELECT number, answer IS NULL AND envelope IS NOT NULL, live_at IS NOT NULL FROM collaborations.drafts
         WHERE request = $1 AND part = $2 AND nth = $3 ORDER BY number DESC LIMIT 1",
    )
    .bind(&request[..])
    .bind(&key.words[..])
    .bind(key.nth)
    .fetch_optional(&mut *party.tx)
    .await?;
    if let Some((.., true)) = newest {
        return Err(Failure::refuse(Code::PartLive, "This part is live."));
    }
    if let Some((_, true, _)) = newest {
        return Err(Failure::refuse(
            Code::DraftWaits,
            "A draft of this part waits for the answer of the other side.",
        ));
    }
    if agreed.price.is_some() {
        if paid.is_some_and(|paid| paid.stage == PartStage::Objected) {
            return Err(prices::objected());
        }
        let paid = paid.filter(|paid| paid.stage == PartStage::Waits);
        let paid = paid.ok_or(Failure::refuse(
            Code::PartNotPaid,
            "The money for this part is not there.",
        ))?;
        if paid.asks_since.is_some() {
            return Err(Failure::refuse(
                Code::PartDisputed,
                "The bank of whoever paid asks for the money for this part, and has not decided yet.",
            ));
        }
    }
    let answer_days = u64::from(terms.fields().answer_days);
    let answer_by = now.saturating_add(answer_days.saturating_mul(DAY));
    let stored = sqlx::query(
        "INSERT INTO collaborations.drafts
             (content_id, request, part, nth, number, side, last_day, envelope, manifest_id,
              submitted_at, answer_by, due_at, kind, mention)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $11 - $12, $13, $14)
         ON CONFLICT (content_id) DO NOTHING",
    )
    .bind(&content_id[..])
    .bind(&request[..])
    .bind(&key.words[..])
    .bind(key.nth)
    .bind(newest.map_or(0, |(number, ..)| number).saturating_add(1))
    .bind(side)
    .bind(i64::from(agreed.last_day))
    .bind(content.as_bytes())
    .bind(manifest.map(|id| id.to_bytes().to_vec()))
    .bind(stamp(now)?)
    .bind(stamp(answer_by)?)
    .bind(DAY_STAMP)
    .bind(i16::from(content.kind().code()))
    .bind(content.mention().map(|opening| opening.to_bytes().to_vec()))
    .execute(&mut *party.tx)
    .await?;
    if stored.rows_affected() == 0 {
        return Err(used());
    }
    let earlier = release_earlier(&mut party.tx, request, &key, &content_id);
    for earlier in earlier
        .await?
        .into_iter()
        .filter(|id| Some(id) != manifest.as_ref())
    {
        let event = ManifestReleased {
            manifest_id: earlier.to_text(),
            account: hex(account.as_bytes()),
        };
        published(publish(&mut party.tx, &event).await)?;
    }
    let clock = party.directory;
    clock.hub_clock_at_least(&mut party.tx, now).await?;
    party.commit(CollaborationChange::DraftSubmitted).await?;
    Ok(true)
}

/// Whether the side that `signed` acts for submitted the draft `content` for
/// `request`. Whoever is no side learns nothing.
async fn submitted_before(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
    content: &ContentId,
) -> Result<bool, Failure> {
    let standing = Others::of(state)?.standing;
    let (mut tx, account) = reading(state, signed).await?;
    let versions = versions(&mut tx, standing, &account, request, false).await?;
    let found: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM collaborations.drafts
                        WHERE content_id = $1 AND request = $2 AND side = $3)",
    )
    .bind(&content.to_bytes()[..])
    .bind(&request[..])
    .bind(i16::from(versions.side.code()))
    .fetch_one(&mut *tx)
    .await?;
    Ok(found)
}

/// Forgets the posts of the drafts of a part before `newest`, which takes their
/// place. Returns the manifests they named.
async fn release_earlier(
    conn: &mut PgConnection,
    request: &[u8; 16],
    key: &PartKey,
    newest: &[u8],
) -> Result<Vec<ContentId>, Failure> {
    let manifests: Vec<Option<Vec<u8>>> = sqlx::query_scalar(
        "UPDATE collaborations.drafts d SET envelope = NULL, manifest_id = NULL, mention = NULL
         FROM (SELECT content_id, manifest_id FROM collaborations.drafts
               WHERE request = $1 AND part = $2 AND nth = $3 AND content_id <> $4
                 AND envelope IS NOT NULL) before
         WHERE d.content_id = before.content_id RETURNING before.manifest_id",
    )
    .bind(&request[..])
    .bind(&key.words[..])
    .bind(key.nth)
    .bind(newest)
    .fetch_all(conn)
    .await?;
    manifests.iter().flatten().map(|id| read_id(id)).collect()
}

/// One draft as both sides read it.
pub(crate) struct Draft {
    pub(crate) id: ContentId,
    pub(crate) submitted_at: i64,
    pub(crate) answer_by: i64,
    /// What the other side said, and when.
    pub(crate) answer: Option<(Answer, i64)>,
    /// The words beside a wish for changes, unless their writer is gone.
    pub(crate) note: Option<String>,
    /// When it went live.
    pub(crate) live_at: Option<i64>,
    /// When the hub takes the figures of the part, if the terms that hold share
    /// them.
    pub(crate) figures_due: Option<i64>,
    pub(crate) figures: Option<Figures>,
    /// The record of `figures` that the hub signed for whoever reads the parts.
    pub(crate) record: Option<Vec<u8>>,
    /// Since when nobody but its author can read what it became. That is
    /// `live_at` for one that the hub withholds since its publication.
    pub(crate) gone_at: Option<i64>,
}

/// The columns of a [`Draft`]. The array is the one that
/// [`Figures::from_row`] reads.
type DraftRow = (
    Vec<u8>,
    i64,
    i64,
    Option<i16>,
    Option<i64>,
    Option<String>,
    Option<i64>,
    Option<i64>,
    Option<[i64; 3]>,
    Option<i64>,
);

impl Draft {
    fn from_row(row: DraftRow) -> Result<Self, Failure> {
        let (
            id,
            submitted_at,
            answer_by,
            answer,
            answered_at,
            note,
            live_at,
            due,
            figures,
            gone_at,
        ) = row;
        let answer = answer.map(Answer::from_row).transpose()?;
        Ok(Self {
            id: read_id(&id)?,
            submitted_at,
            answer_by,
            answer: answer.zip(answered_at),
            note,
            live_at,
            figures_due: due,
            figures: figures.map(Figures::from_row).transpose()?,
            record: None,
            gone_at,
        })
    }
}

/// The parts of the terms that hold.
pub(crate) struct Parts {
    /// The number of the version that holds, if one does.
    pub(crate) holds: Option<u32>,
    /// In the order of the terms.
    pub(crate) parts: Vec<PartNow>,
    /// The commission that a new version would state, on a hub that is open for
    /// paid work.
    pub(crate) commission: Option<u16>,
}

/// Where one part stands.
pub(crate) struct PartNow {
    /// The newest first.
    pub(crate) drafts: Vec<Draft>,
    /// The key and where the money is of a part with a price: `None` before
    /// somebody paid.
    pub(crate) money: Option<([u8; 32], Option<PaidPart>)>,
    /// Its last day, if it is another than the one in the terms.
    pub(crate) last_day: Option<u32>,
    /// Until when the reader can object to it, if it is live.
    pub(crate) object_until: Option<i64>,
    /// What one side has against it.
    pub(crate) objection: Option<Objection>,
}

/// The parts of `request` for the side that `signed` acts for. Of a request that
/// a decision withholds nobody reads drafts, and those of a side that the hub
/// deleted are gone at once. Both sides read where the money is.
pub(crate) async fn read(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
) -> Result<Parts, Failure> {
    let standing = Others::of(state)?.standing;
    let (mut tx, account) = reading(state, signed).await?;
    let versions = versions(&mut tx, standing, &account, request, false).await?;
    let mut shown = versions.versions.iter();
    let held = shown.find(|version| versions.holds == Some(version.number));
    let terms = held.map(|version| stored(&version.terms)).transpose()?;
    let commission = if prices::open(state).is_ok() {
        Some(prices::commission(state, &mut tx, terms.as_ref()).await?)
    } else {
        None
    };
    let mut parts = Vec::new();
    if let Some(terms) = &terms {
        let directory = state
            .key_directory()
            .ok_or(Failure::Internal("the app has no key directory"))?;
        let now = directory.peek_hub_clock(&mut tx).await?;
        let mut drafts = if versions.removed {
            HashMap::new()
        } else {
            let only = versions.other_gone.then_some(versions.side);
            drafts_of(&mut tx, request, only).await?
        };
        figures::fill(state, &mut tx, terms, &mut drafts).await?;
        let stages = prices::stages(state, &mut tx, request, terms).await?;
        let live = prices::live_parts(&mut tx, request).await?;
        let mut objections = objections::of(&mut tx, request).await?;
        let hides = versions.removed || versions.other_gone;
        for (key, part) in keys(terms).into_iter().zip(&terms.fields().parts) {
            let name = part.price.map(|_| key.of_money());
            let paid = name.and_then(|name| stages.get(&name).copied());
            let live = name.and_then(|name| live.get(&name).copied());
            let waits = paid.filter(|paid| paid.stage == PartStage::Waits && live.is_none());
            let last_day = prices::moved_day(part, waits.as_ref(), now);
            let objection = name.and_then(|name| objections.remove(&name));
            let own = paid.filter(|paid| paid.payer == Some(account));
            let mut drafts = drafts.remove(&key).unwrap_or_default();
            if part.by != versions.side {
                // Only its author reads that the hub withholds it since then.
                for draft in &mut drafts {
                    draft.gone_at = draft.gone_at.filter(|_| draft.gone_at != draft.live_at);
                }
            }
            for draft in &mut drafts {
                draft.live_at = (draft.live_at).map(|at| prices::went_live(paid.as_ref(), at));
            }
            parts.push(PartNow {
                drafts,
                money: name.map(|name| (name, paid)),
                last_day: last_day.filter(|day| u64::from(*day) >= now.as_secs() / DAY),
                object_until: own.and_then(|paid| prices::object_until(&paid, live)),
                objection: objection.map(|objection| {
                    if hides {
                        objection.without_other(versions.side)
                    } else {
                        objection
                    }
                }),
            });
        }
    }
    Ok(Parts {
        holds: held.map(|version| version.number),
        parts,
        commission,
    })
}

/// The columns of a [`PartKey`], then those of a [`Draft`].
type Row = (
    [u8; 32],
    i16,
    Vec<u8>,
    i64,
    i64,
    Option<i16>,
    Option<i64>,
    Option<String>,
    Option<i64>,
    Option<i64>,
    Option<[i64; 3]>,
    Option<i64>,
);

/// The drafts of `request` by their part, the newest first. With `only`, those
/// of one side, whose other side is gone with its notes.
pub(crate) async fn drafts_of(
    conn: &mut PgConnection,
    request: &[u8; 16],
    only: Option<Side>,
) -> Result<HashMap<PartKey, Vec<Draft>>, Failure> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT part, nth, content_id, submitted_at, answer_by, answer, answered_at,
                CASE WHEN $2::smallint IS NULL THEN note END AS note, live_at, figures_due,
                CASE WHEN figures_at IS NOT NULL THEN ARRAY[figures_at, likes, views] END,
                gone_at
         FROM collaborations.drafts
         WHERE request = $1 AND ($2::smallint IS NULL OR side = $2) ORDER BY number DESC",
    )
    .bind(&request[..])
    .bind(only.map(|side| i16::from(side.code())))
    .fetch_all(conn)
    .await?;
    let mut drafts = HashMap::<PartKey, Vec<Draft>>::new();
    for (words, nth, id, submitted, by, answer, answered, note, live, due, figures, gone) in rows {
        let row = (
            id, submitted, by, answer, answered, note, live, due, figures, gone,
        );
        let key = PartKey { words, nth };
        let draft = Draft::from_row(row)?;
        drafts.entry(key).or_default().push(draft);
    }
    Ok(drafts)
}

/// The manifest of a draft as the hub holds it.
pub(crate) struct DraftManifest {
    pub(crate) envelope: Vec<u8>,
    pub(crate) received_at: i64,
    /// Those of its objects that nobody shows.
    pub(crate) delisted: Vec<ContentId>,
}

/// A draft with what a viewer verifies it with.
pub(crate) struct Whole {
    pub(crate) content: Submitted,
    pub(crate) submitted_at: i64,
    pub(crate) manifest: Option<DraftManifest>,
    /// What plays its videos and sounds.
    pub(crate) derivations: Vec<DerivationView>,
    pub(crate) directory: SignedAnswers,
}

/// The side, the kind, the envelope, the mention, the time and the manifest of a
/// [`Whole`].
type WholeRow = (i16, i16, Vec<u8>, Option<Vec<u8>>, i64, Option<Vec<u8>>);

pub(crate) fn draft_not_found() -> Failure {
    Failure::refuse(
        Code::DraftNotFound,
        "The request has no such draft that the caller reads.",
    )
}

/// The draft `draft` of `request` for the side that `signed` acts for, by the
/// rules of [`read`].
pub(crate) async fn read_one(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
    draft: &ContentId,
) -> Result<Whole, Failure> {
    let standing = Others::of(state)?.standing;
    let (mut tx, account) = reading(state, signed).await?;
    let versions = versions(&mut tx, standing, &account, request, false).await?;
    let only = versions.other_gone.then(|| i16::from(versions.side.code()));
    let row: Option<WholeRow> = sqlx::query_as(
        "SELECT side, kind, envelope, mention, submitted_at, manifest_id FROM collaborations.drafts
         WHERE content_id = $1 AND request = $2 AND envelope IS NOT NULL
           AND ($3::smallint IS NULL OR side = $3)",
    )
    .bind(&draft.to_bytes()[..])
    .bind(&request[..])
    .bind(only)
    .fetch_optional(&mut *tx)
    .await?;
    let row = row.filter(|_| !versions.removed);
    let row = row.ok_or_else(draft_not_found)?;
    let (side, kind, envelope, mention, submitted_at, manifest) = row;
    let content = Submitted::stored(kind, &envelope, mention.as_deref())?;
    let mut signers = vec![content.signer()];
    let (mut found, mut plays) = (None, None);
    if let Some(id) = manifest {
        let id = read_id(&id)?;
        let own = read_side(side)? == versions.side;
        let (manifest, signer) = manifest_of(state, &mut tx, &id, own).await?;
        signers.push(signer);
        // The other side reads the same of a picture that a list knows and of an
        // object that staff delisted.
        plays = (own || manifest.delisted.is_empty()).then_some(id);
        found = Some(manifest);
    }
    tx.commit().await?;
    let derivations = match plays {
        Some(id) => records(state)?.derivations(state, id).await?,
        None => Vec::new(),
    };
    let media = derivations
        .iter()
        .map(signed_by)
        .collect::<Result<Vec<_>, _>>()?;
    let hub = state
        .hub_directory()
        .ok_or(Failure::Internal("the app has no hub directory"))?;
    Ok(Whole {
        content,
        submitted_at,
        manifest: found,
        derivations,
        directory: hub.answers(state, &signers, &media).await?,
    })
}

/// The hub media key that signed a derivation, whose certificate a viewer needs.
fn signed_by(of: &DerivationView) -> Result<KeyId, Failure> {
    let bytes = URL_SAFE_NO_PAD.decode(&of.derivation).ok();
    let signed = bytes.and_then(|bytes| SignedDerivation::from_bytes(&bytes).ok());
    let signed = signed.ok_or(Failure::Internal("a stored derivation does not parse"))?;
    Ok(signed.signer_key_id())
}

fn records(state: &AppState) -> Result<&dyn ManifestRecords, Failure> {
    let records = state.manifest_records();
    records.ok_or(Failure::Internal("the app has no manifest records"))
}

/// The manifest `id` of a draft and the key that signed it. For the other side a
/// picture that a list of known pictures knows is delisted: the hub serves it to
/// nobody, but cannot stop somebody's own computer that holds it.
async fn manifest_of(
    state: &AppState,
    conn: &mut PgConnection,
    id: &ContentId,
    own: bool,
) -> Result<(DraftManifest, KeyId), Failure> {
    let records = records(state)?;
    let ids = std::slice::from_ref(id);
    let receipt = records.manifests(conn, ids).await?.pop();
    let missing = Failure::Internal("the manifest of a draft is gone");
    let (_, receipt) = receipt.ok_or(missing)?;
    let envelope = receipt.envelope;
    let envelope = envelope.ok_or(Failure::Internal("the manifest of a draft is deleted"))?;
    let delisted = records.delisted(conn, ids).await?;
    let mut delisted: Vec<_> = delisted.into_iter().map(|(_, object)| object).collect();
    if !own {
        let known = records.matched_images(conn, id).await?;
        delisted.extend(known.into_iter().map(|picture| picture.content_id));
    }
    // Neither the place of an object nor a repeat says why it is there.
    delisted.sort_unstable();
    delisted.dedup();
    let manifest = DraftManifest {
        envelope,
        received_at: stamp(receipt.received_at)?,
        delisted,
    };
    Ok((manifest, receipt.signer))
}

/// The two sides of a request, the one whose draft it is, and the story that ran it.
type Reader = ([u8; 16], [u8; 16], i16, Option<Vec<u8>>);

/// The module's [`CollaborationDrafts`], for the app state.
#[derive(Debug, Clone, Copy, Default)]
pub struct DraftRecords;

impl CollaborationDrafts for DraftRecords {
    fn draft_project<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        content: &'a ContentId,
        author: &'a AccountId,
    ) -> LookupFuture<'a, Option<[u8; 16]>> {
        Box::pin(async move {
            let paid = prices::project_of_paid(state, conn, content, author);
            paid.await.map_err(lookup)
        })
    }

    fn public_with_part<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        projects: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<[u8; 16]>> {
        Box::pin(async move { prices::agreed(conn, projects).await.map_err(lookup) })
    }

    fn lock_draft<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        content: &'a ContentId,
    ) -> LookupFuture<'a, DraftStanding> {
        Box::pin(async move { parts::lock_draft(conn, content).await.map_err(lookup) })
    }

    fn lock_story<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story: &'a SignedStory,
        mentioned: Option<&'a AccountId>,
        draft: Option<&'a ContentId>,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let may = parts::lock_story(conn, story, mentioned, draft);
            may.await.map_err(lookup)
        })
    }

    fn draft_goes_live<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        content: &'a ContentId,
        story: Option<&'a ContentId>,
        at: UnixTime,
        is_withheld: bool,
    ) -> LookupFuture<'a, GoesLive> {
        Box::pin(async move {
            let live = parts::go_live(state, conn, content, story, at, is_withheld);
            live.await.map_err(lookup)
        })
    }

    fn stories_ended<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        ended: &'a [(ContentId, Option<u64>)],
        now: UnixTime,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            let taken = figures::take_last(state, conn, ended, now);
            taken.await.map_err(lookup)
        })
    }

    fn story_removal_changed<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        story: &'a ContentId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let changed = parts::story_removal_changed(tx, story);
            changed.await.map_err(lookup)
        })
    }

    fn request_removal_changed<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        request: &'a [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            let changed = parts::request_removal_changed(tx, request);
            changed.await.map_err(lookup)
        })
    }

    fn counts_for_partnership<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        post: ForPartnership<'a>,
    ) -> LookupFuture<'a, Option<AccountId>> {
        Box::pin(async move { partnership::count(state, conn, post).await.map_err(lookup) })
    }

    fn has_open_part<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
        account: Option<&'a AccountId>,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let open = parts::has_open_part(state, conn, project, account);
            open.await.map_err(lookup)
        })
    }

    fn draft_author<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        content: &'a ContentId,
        person: &'a AccountId,
    ) -> LookupFuture<'a, Option<AccountId>> {
        Box::pin(async move {
            let row: Option<Reader> = sqlx::query_as(
                "SELECT r.sender, r.recipient, d.side, d.story_id
                 FROM collaborations.drafts d JOIN collaborations.requests r ON r.id = d.request
                 WHERE d.content_id = $1 AND d.envelope IS NOT NULL AND r.removed_by = '{}'",
            )
            .bind(&content.to_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?;
            let Some((sender, recipient, side, story)) = row else {
                return Ok(None);
            };
            let cases = state.content_cases();
            let cases = cases.ok_or(LookupError::Internal("the app has no cases"))?;
            if parts::is_removed(conn, cases, story).await? {
                return Ok(None);
            }
            let sides = [sender, recipient].map(AccountId::from_bytes);
            let [first, second] = sides;
            let author = if side == 1 { first } else { second };
            for side in sides {
                let mut reads = side == *person;
                if let (false, Some(roles)) = (reads, state.acts_for()) {
                    let acts = roles.acts_for(conn, person, &side, ActingRole::Admin);
                    reads = acts.await?;
                }
                if reads {
                    return Ok(Some(author));
                }
            }
            Ok(None)
        })
    }
}

/// A draft in the export of an account.
pub(crate) struct Exported {
    pub(crate) by: Side,
    pub(crate) last_day: i32,
    pub(crate) draft: Draft,
    /// The signed post or story, if the account submitted it.
    pub(crate) envelope: Option<Vec<u8>>,
    /// What that post or story says in words.
    pub(crate) words: Option<Vec<String>>,
    /// The opening of whom that story mentions.
    pub(crate) mention: Option<Vec<u8>>,
}

/// The columns of an [`Exported`].
type ExportedRow = (
    i16,
    i16,
    i32,
    Option<Vec<u8>>,
    Vec<u8>,
    i64,
    i64,
    Option<i16>,
    Option<i64>,
    Option<String>,
    Option<i64>,
    Option<Vec<u8>>,
    Option<[i64; 3]>,
    Option<i64>,
);

/// The drafts of `request` for the export of `account`, the oldest first: all
/// it submitted, and those of the other side. If a decision withholds the
/// request, only those of the other side that the account wrote a note to, and
/// no note of the other side.
pub(crate) async fn exported(
    conn: &mut PgConnection,
    account: &AccountId,
    request: &[u8; 16],
) -> Result<Vec<Exported>, Failure> {
    let rows: Vec<ExportedRow> = sqlx::query_as(
        "SELECT d.side, d.kind, d.last_day, CASE WHEN own.side = d.side THEN d.envelope END,
                d.content_id, d.submitted_at, d.answer_by, d.answer, d.answered_at,
                CASE WHEN own.side <> d.side OR r.removed_by = '{}' THEN d.note END, d.live_at,
                CASE WHEN own.side = d.side THEN d.mention END,
                CASE WHEN d.figures_at IS NOT NULL THEN ARRAY[d.figures_at, d.likes, d.views] END,
                CASE WHEN own.side = d.side OR d.gone_at > d.live_at THEN d.gone_at END
         FROM collaborations.requests r
         CROSS JOIN LATERAL (SELECT CASE WHEN r.sender = $2 THEN 1 ELSE 2 END AS side) own
         JOIN collaborations.drafts d ON d.request = r.id
         WHERE r.id = $1 AND (own.side = d.side OR r.removed_by = '{}' OR d.note IS NOT NULL)
         ORDER BY d.submitted_at, d.content_id",
    )
    .bind(&request[..])
    .bind(id(account))
    .fetch_all(conn)
    .await?;
    let read = |row: ExportedRow| {
        let (
            side,
            kind,
            last_day,
            envelope,
            id,
            submitted,
            by,
            answer,
            at,
            note,
            live,
            mention,
            figures,
            gone,
        ) = row;
        let draft = (
            id, submitted, by, answer, at, note, live, None, figures, gone,
        );
        let content = envelope.as_deref();
        let content = content.map(|bytes| Submitted::stored(kind, bytes, mention.as_deref()));
        Ok(Exported {
            words: content.transpose()?.map(|c| c.said()).transpose()?,
            by: read_side(side)?,
            last_day,
            draft: Draft::from_row(draft)?,
            envelope,
            mention,
        })
    };
    rows.into_iter().map(read).collect()
}

pub(crate) fn read_id(stored: &[u8]) -> Result<ContentId, Failure> {
    ContentId::from_bytes(stored)
        .map_err(|_| Failure::Internal("a stored content id does not parse"))
}

/// The module's word on top of `P`, the answers of the posts module, to the
/// media module: a draft that the hub holds needs its manifest as a post does,
/// and as a withheld one while a removal of its request stands, or while `C`,
/// the answers of the moderation module, say that one of the story that ran it
/// does. The app wraps the posts
/// module's answers in it.
#[derive(Debug, Clone, Copy, Default)]
pub struct DraftManifests<P, C>(pub P, pub C);

impl<P: ManifestUsers, C: ContentCases> ManifestUsers for DraftManifests<P, C> {
    fn manifest_use<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, ManifestUse> {
        Box::pin(async move {
            let drafts: Vec<(bool, Option<Vec<u8>>)> = sqlx::query_as(
                "SELECT r.removed_by <> '{}', d.story_id
                 FROM collaborations.drafts d JOIN collaborations.requests r ON r.id = d.request
                 WHERE d.manifest_id = $1",
            )
            .bind(&manifest_id.to_bytes()[..])
            .fetch_all(&mut *conn)
            .await?;
            let mut needed = self.0.manifest_use(conn, manifest_id).await?;
            for (is_removed, story) in drafts {
                let withheld = is_removed || parts::is_removed(conn, &self.1, story).await?;
                needed = needed.max(if withheld {
                    ManifestUse::Withheld
                } else {
                    ManifestUse::Served
                });
            }
            Ok(needed)
        })
    }

    fn content_manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        content_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<ContentId>> {
        Box::pin(async move {
            if let Some(manifest) = self.0.content_manifest(conn, content_id).await? {
                return Ok(Some(manifest));
            }
            let found: Option<Option<Vec<u8>>> = sqlx::query_scalar(
                "SELECT manifest_id FROM collaborations.drafts WHERE content_id = $1",
            )
            .bind(&content_id.to_bytes()[..])
            .fetch_optional(conn)
            .await?;
            let id = found.flatten().map(|id| ContentId::from_bytes(&id));
            let unread = |_| LookupError::Internal("a stored manifest id does not parse");
            id.transpose().map_err(unread)
        })
    }

    fn contents<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, Vec<(ShowsImage, AccountId)>> {
        self.0.contents(conn, manifest_id)
    }
}
