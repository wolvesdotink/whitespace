//! Reading live stories: an account's or a project's, and the newest of each
//! followed one.

use std::collections::{HashMap, HashSet};

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    AccountStanding, AppState, BlockCheck, DeviceKeyRecord, FollowGraph, HubDirectory,
    KeyDirectory, ManifestReceipt, ManifestRecords, ObjectHints, PageKind, PageStanding, Reader,
    public_pages, read_as_member, without_blocked,
};
use ws_protocol::story::{MentionOpening, SignedStory, StoryContent};
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

use super::{
    account_deleted, account_from_db, content_id_from_db, ended_by, key_id_from_db, media_key_of,
    time_from_db,
};
use crate::error::Failure;

/// How many live stories of an account one answer holds at most, newest
/// first. The rate limit of publications lets an account publish about
/// 4300 stories in 24 hours; an answer of all of them would be megabytes.
pub const MAX_LIVE_STORIES: i64 = 50;

/// What decides whether the hub serves a story: its id, its account, P,
/// its signer's key id and the manifest it names.
#[derive(Debug, Clone)]
pub(crate) struct Live {
    pub(crate) story_id: ContentId,
    pub(crate) account: AccountId,
    /// The project it is in, whose page shows it in place of its account's.
    pub(crate) project: Option<AccountId>,
    /// Whether it was taken off that project.
    pub(crate) taken_off: bool,
    /// Whether it has the hub's mark of an undisclosed advertisement.
    pub(crate) marked_as_ad: bool,
    pub(crate) published_at: UnixTime,
    pub(crate) signer_key_id: KeyId,
    manifest_id: Option<ContentId>,
    /// Set by [`servable`] for a story with media.
    pub(crate) manifest: Option<ServedManifest>,
}

impl Live {
    /// Whose stories show it: its project's, or its account's.
    pub(crate) fn page(&self) -> AccountId {
        self.project.unwrap_or(self.account)
    }
}

/// The manifest of a story the hub may serve.
#[derive(Debug, Clone)]
pub(crate) struct ServedManifest {
    pub(crate) envelope: Vec<u8>,
    pub(crate) signer_key_id: KeyId,
    pub(crate) received_at: UnixTime,
}

/// A story the hub may serve, with what it serves beside it.
#[derive(Debug, Clone)]
pub(crate) struct Served {
    pub(crate) story: Live,
    pub(crate) envelope: Vec<u8>,
    pub(crate) record: Vec<u8>,
    pub(crate) media_key_id: KeyId,
    /// The display hints of the manifest's originals. Empty for a text story.
    pub(crate) hints: Vec<ObjectHints>,
    /// The objects of the manifest the hub delisted. Empty for a text story.
    pub(crate) delisted: Vec<ContentId>,
    /// The opening of its mention.
    pub(crate) mention: Option<Vec<u8>>,
    /// The organisation that paid for it, while everyone reads its page.
    pub(crate) paid_by: Option<AccountId>,
}

impl Served {
    /// The manifest of a video story, whose derivations a viewer needs.
    pub(crate) fn video_manifest(&self) -> Option<ContentId> {
        match SignedStory::from_bytes(&self.envelope).and_then(|s| s.unverified_content()) {
            Ok(StoryContent::Video { manifest, .. }) => Some(manifest),
            _ => None,
        }
    }
}

/// Opens a read of one snapshot that writes nothing.
async fn begin_snapshot(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// A row as [`unended`] selects it: the story id, the account, P, the
/// signer's key id, the manifest id, the project, whether it was taken off and
/// whether it has the hub's mark.
type LiveRow = (
    Vec<u8>,
    Vec<u8>,
    i64,
    Vec<u8>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    bool,
    bool,
);

/// The stories of `accounts`, people, organisations and projects, that are not deleted, not withheld by a
/// moderator's removal and not ended at `now`, at most `per_account` of each
/// account, newest first: by P, and in one second by story id, highest first.
/// One read of `stories_by_account` and one of `stories_by_project` per
/// account, which stop after `per_account` rows: no id names both. What is for
/// the members of a project alone only for one of `read_as_member`, and what was
/// taken off a project only for its author `member`.
async fn unended(
    conn: &mut PgConnection,
    accounts: &[AccountId],
    (member, read_as_member): (Option<&AccountId>, &[AccountId]),
    now: UnixTime,
    per_account: i64,
) -> Result<Vec<Live>, Failure> {
    let ids = |ids: &[AccountId]| -> Vec<Vec<u8>> {
        ids.iter().map(|id| id.as_bytes().to_vec()).collect()
    };
    let rows: Vec<LiveRow> = sqlx::query_as(
        "SELECT s.story_id, s.account, s.published_at, s.signer_key_id, s.manifest_id, s.project,
                s.taken_off, s.marked_as_ad
         FROM unnest($1::bytea[]) AS f(account)
         CROSS JOIN LATERAL (
             (SELECT story_id, account, published_at, signer_key_id, manifest_id, project,
                    taken_off, marked_as_ad
             FROM stories.stories
             WHERE account = f.account AND project IS NULL AND NOT deleted
                   AND withheld_by IS NULL AND published_at > $2
             ORDER BY published_at DESC, story_id DESC
             LIMIT $3)
             UNION ALL
             (SELECT story_id, account, published_at, signer_key_id, manifest_id, project,
                    taken_off, marked_as_ad
             FROM stories.stories
             WHERE project = f.account AND NOT deleted AND withheld_by IS NULL
                   AND published_at > $2 AND (NOT for_members OR project = ANY($4))
                   AND (NOT taken_off OR account = $5)
             ORDER BY published_at DESC, story_id DESC
             LIMIT $3)) AS s
         ORDER BY s.published_at DESC, s.story_id DESC",
    )
    .bind(ids(accounts))
    .bind(ended_by(now)?)
    .bind(per_account)
    .bind(ids(read_as_member))
    .bind(member.map(|member| member.as_bytes().to_vec()))
    .fetch_all(&mut *conn)
    .await?;
    live_rows(rows)
}

/// The stories of `rows`, their manifests not read yet.
fn live_rows(rows: Vec<LiveRow>) -> Result<Vec<Live>, Failure> {
    rows.into_iter()
        .map(|row| {
            let (story_id, account, published_at, signer, manifest_id, project, taken_off, marked) =
                row;
            Ok(Live {
                story_id: content_id_from_db(&story_id)?,
                account: account_from_db(&account)?,
                project: project.as_deref().map(account_from_db).transpose()?,
                taken_off,
                marked_as_ad: marked,
                published_at: time_from_db(published_at)?,
                signer_key_id: key_id_from_db(&signer)?,
                manifest_id: manifest_id.as_deref().map(content_id_from_db).transpose()?,
                manifest: None,
            })
        })
        .collect()
}

/// The manifests that `stories` name, each once.
fn manifest_ids(stories: &[Live]) -> Vec<ContentId> {
    let mut ids: Vec<ContentId> = stories.iter().filter_map(|s| s.manifest_id).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The stories of `stories` the hub may serve by [`may_serve`]: their
/// signing key acts for their account, has no revocation recorded at or
/// before P, and no hub key certificate names it. The same holds for the
/// signing key of the story's manifest, at the manifest's receipt
/// time, and the manifest is live at `now`: the hub serves none from the
/// expiry time its creator signed (section 17.2 of
/// `docs/protocol/storage.md`), which can come before the story's end.
/// The deletion of an account removes its keys in its transaction, so
/// from its commit no story of the account passes, also before the
/// erasure has run.
async fn servable(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    manifest_records: &dyn ManifestRecords,
    stories: Vec<Live>,
    now: UnixTime,
) -> Result<Vec<Live>, Failure> {
    let manifests = manifest_ids(&stories);
    let receipts: HashMap<ContentId, ManifestReceipt> = if manifests.is_empty() {
        HashMap::new()
    } else {
        let found = manifest_records.manifests(conn, &manifests).await?;
        found.into_iter().collect()
    };
    let mut signers: Vec<KeyId> = stories.iter().map(|s| s.signer_key_id).collect();
    signers.extend(receipts.values().map(|r| r.signer));
    signers.sort_unstable();
    signers.dedup();
    let found = directory.device_keys(conn, &signers).await?;
    let mut keys: HashMap<KeyId, DeviceKeyRecord> = found.into_iter().collect();
    for hub_key in hub.certified_hub_keys(&signers) {
        keys.remove(&hub_key);
    }
    let may = |signer: &KeyId, account: &AccountId, at: UnixTime| {
        let key = keys.get(signer).map(|key| (&key.account, key.revoked_at));
        may_serve(key, account, at)
    };
    let kept = stories.into_iter().filter_map(|mut story| {
        if !may(&story.signer_key_id, &story.account, story.published_at) {
            return None;
        }
        if let Some(id) = story.manifest_id {
            let receipt = receipts.get(&id)?;
            if !may(&receipt.signer, &story.account, receipt.received_at)
                || receipt.expires_at.is_some_and(|at| now >= at)
            {
                return None;
            }
            story.manifest = Some(ServedManifest {
                envelope: receipt.envelope.clone()?,
                signer_key_id: receipt.signer,
                received_at: receipt.received_at,
            });
        }
        Some(story)
    });
    Ok(kept.collect())
}

/// Those of `accounts` whose stories the hub serves at all: not an account that
/// a moderator closed, nor an organisation while its page is not public.
pub(super) async fn shown(
    conn: &mut PgConnection,
    state: &AppState,
    standing: &dyn AccountStanding,
    mut accounts: Vec<AccountId>,
) -> Result<Vec<AccountId>, Failure> {
    let mut hidden: HashSet<AccountId> = HashSet::new();
    hidden.extend(standing.hidden(conn, &accounts).await?);
    for pages in state.pages() {
        let known = pages.known(conn, &accounts).await?;
        hidden.extend(
            known
                .iter()
                .filter(|(_, standing)| *standing != PageStanding::Shown)
                .map(|(page, _)| page),
        );
    }
    accounts.retain(|account| !hidden.contains(account));
    Ok(accounts)
}

/// `stories` without those in a project that is gone, and those in one whose
/// author [`shown`] leaves out or keeps their stories from `reader`, as they
/// are not on that author's page.
async fn by_shown_authors(
    conn: &mut PgConnection,
    state: &AppState,
    standing: &dyn AccountStanding,
    reader: &Reader,
    mut stories: Vec<Live>,
) -> Result<Vec<Live>, Failure> {
    let in_projects = stories.iter().filter_map(|s| Some((s.account, s.project?)));
    let (authors, projects): (Vec<AccountId>, Vec<AccountId>) = in_projects.unzip();
    if authors.is_empty() {
        return Ok(stories);
    }
    // A deleted project has no page, so [`shown`] takes its id for a person's.
    let mut open: HashSet<AccountId> = HashSet::new();
    for pages in state.pages() {
        let known = pages.known(conn, &projects).await?;
        open.extend(known.iter().map(|(page, _)| *page));
    }
    let closed = reader.closed_to(conn, &authors).await?;
    let shown = shown(conn, state, standing, authors).await?;
    stories.retain(|story| {
        story.project.is_none_or(|project| {
            open.contains(&project)
                && shown.contains(&story.account)
                && !closed.contains(&story.account)
        })
    });
    Ok(stories)
}

/// The live stories of `account`, a person, an organisation or a project,
/// newest first, at most [`MAX_LIVE_STORIES`]:
/// of the newest stories that are not deleted, not withheld and not ended by
/// the hub clock, those [`servable`] and [`by_shown_authors`] keep. One
/// snapshot. Fails with `sign_in_required`
/// for an account that keeps its stories from `reader`, whether it has any
/// or not. A mention of an account that is closed or deleted is left out. None
/// for an account [`shown`] leaves out, unless it is a project that `member`
/// reads as one of its members.
pub(crate) async fn live(
    state: &AppState,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    manifest_records: &dyn ManifestRecords,
    standing: &dyn AccountStanding,
    (reader, member): (&Reader, Option<&AccountId>),
    account: AccountId,
) -> Result<Vec<Served>, Failure> {
    let mut tx = begin_snapshot(state.pool()).await?;
    let read = read_as_member(&state.pages(), &mut tx, member, &[account]).await?;
    if read.is_empty()
        && shown(&mut tx, state, standing, vec![account])
            .await?
            .is_empty()
    {
        return Ok(Vec::new());
    }
    if !reader.may_read(&mut tx, &account).await? {
        return Err(Failure::SignInRequired);
    }
    let now = directory.peek_hub_clock(&mut tx).await?;
    let stories = unended(&mut tx, &[account], (member, &read), now, MAX_LIVE_STORIES).await?;
    let stories = servable(&mut tx, directory, hub, manifest_records, stories, now).await?;
    let stories = by_shown_authors(&mut tx, state, standing, reader, stories).await?;
    let served = with_bodies(state, &mut tx, manifest_records, standing, stories).await?;
    tx.commit().await?;
    Ok(served)
}

/// The live stories of `account` that its device key `device` signed, for itself:
/// as [`live`], but in whatever project they are, also taken off it. The caller
/// has refused an account that a moderator closed. One snapshot.
///
/// # Errors
///
/// `account_deleted` if the hub deleted `account`.
pub(crate) async fn live_by_device(
    state: &AppState,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    manifest_records: &dyn ManifestRecords,
    standing: &dyn AccountStanding,
    (account, device): (&AccountId, &KeyId),
) -> Result<Vec<Served>, Failure> {
    let mut tx = begin_snapshot(state.pool()).await?;
    let ids = std::slice::from_ref(account);
    if !standing.deleted(&mut tx, ids).await?.is_empty() {
        return Err(account_deleted());
    }
    let now = directory.peek_hub_clock(&mut tx).await?;
    let rows: Vec<LiveRow> = sqlx::query_as(
        "SELECT story_id, account, published_at, signer_key_id, manifest_id, project,
                taken_off, marked_as_ad
         FROM stories.stories
         WHERE account = $1 AND signer_key_id = $2 AND NOT deleted AND withheld_by IS NULL
               AND published_at > $3
         ORDER BY published_at DESC, story_id DESC
         LIMIT $4",
    )
    .bind(&account.as_bytes()[..])
    .bind(&device.as_bytes()[..])
    .bind(ended_by(now)?)
    .bind(MAX_LIVE_STORIES)
    .fetch_all(&mut *tx)
    .await?;
    let stories = live_rows(rows)?;
    let stories = servable(&mut tx, directory, hub, manifest_records, stories, now).await?;
    let served = with_bodies(state, &mut tx, manifest_records, standing, stories).await?;
    tx.commit().await?;
    Ok(served)
}

/// `stories` with what the hub serves beside each. A mention of an account that
/// is closed or deleted is left out.
async fn with_bodies(
    state: &AppState,
    conn: &mut PgConnection,
    manifest_records: &dyn ManifestRecords,
    standing: &dyn AccountStanding,
    stories: Vec<Live>,
) -> Result<Vec<Served>, Failure> {
    let ids: Vec<Vec<u8>> = stories
        .iter()
        .map(|s| s.story_id.to_bytes().to_vec())
        .collect();
    let rows: Vec<BodyRow> = sqlx::query_as(
        "SELECT story_id, envelope, record, mention, paid_by
         FROM stories.stories LEFT JOIN stories.paid USING (story_id)
         WHERE story_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    let openings = rows
        .iter()
        .filter_map(|(.., mention, _)| mention.as_deref());
    let mentioned = openings.map(mentioned_in).collect::<Result<Vec<_>, _>>()?;
    let hidden = standing.hidden(&mut *conn, &mentioned).await?;
    let payers = rows.iter().filter_map(|(.., payer)| payer.as_deref());
    let payers = payers.map(account_from_db).collect::<Result<Vec<_>, _>>()?;
    let public = public_pages(&state.pages(), &mut *conn, &payers).await?;
    let manifests = manifest_ids(&stories);
    let (hints, delisted) = if manifests.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        (
            manifest_records.image_hints(&mut *conn, &manifests).await?,
            manifest_records.delisted(&mut *conn, &manifests).await?,
        )
    };
    let mut bodies: HashMap<Vec<u8>, _> = rows
        .into_iter()
        .map(|(id, envelope, record, mention, payer)| (id, (envelope, record, mention, payer)))
        .collect();
    stories
        .into_iter()
        .map(|story| {
            let (envelope, record, mention, payer) = bodies
                .remove(&story.story_id.to_bytes()[..])
                .ok_or(Failure::Internal("a live story without its envelope"))?;
            let named = |manifest: ContentId| story.manifest_id == Some(manifest);
            Ok(Served {
                media_key_id: media_key_of(&record)?,
                envelope,
                record,
                hints: hints
                    .iter()
                    .filter(|h| named(h.manifest_id))
                    .cloned()
                    .collect(),
                delisted: delisted
                    .iter()
                    .filter(|(manifest, _)| named(*manifest))
                    .map(|(_, object)| *object)
                    .collect(),
                mention: match mention {
                    Some(opening) if hidden.contains(&mentioned_in(&opening)?) => None,
                    mention => mention,
                },
                paid_by: public
                    .iter()
                    .find(|page| payer.as_deref() == Some(&page.as_bytes()[..]))
                    .copied(),
                story,
            })
        })
        .collect()
}

/// The bytes of a story: its id, its envelope, its record and the opening of its
/// mention. Then who paid for it.
type BodyRow = (Vec<u8>, Vec<u8>, Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>);

/// The account a stored opening names.
fn mentioned_in(opening: &[u8]) -> Result<AccountId, Failure> {
    MentionOpening::from_bytes(opening)
        .map(|opening| opening.account())
        .map_err(|_| Failure::Internal("a stored opening does not parse"))
}

/// How many accounts one answer of `GET /stories/following` holds at
/// most. With 3000 followed accounts, more would need one in six of them
/// to have posted a story in the last 24 hours, and the row is scrolled by
/// hand.
pub const MAX_FOLLOWED_WITH_STORIES: usize = 500;

/// The newest live story of each account and project `reader` follows that has
/// one, with what it is a page of,
/// newest first by P and in one second by story id, highest first, at
/// most [`MAX_FOLLOWED_WITH_STORIES`]. An account is in it exactly when
/// [`live`] would serve it a story in the same snapshot, and its story is
/// the first that [`live`] would serve. For a project the stories of the
/// `reader` themself do not count, nor those of an account that one of the two
/// blocks. One snapshot, which writes nothing.
///
/// # Errors
///
/// `account_deleted` if the hub deleted `reader`.
pub(crate) async fn following(
    state: &AppState,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    manifest_records: &dyn ManifestRecords,
    graph: &dyn FollowGraph,
    standing: &dyn AccountStanding,
    reader: &AccountId,
) -> Result<Vec<(Live, PageKind)>, Failure> {
    let mut tx = begin_snapshot(state.pool()).await?;
    // The snapshot starts with this read, so it sees a deletion that
    // committed after the request's signature was checked.
    if !standing
        .deleted(&mut tx, std::slice::from_ref(reader))
        .await?
        .is_empty()
    {
        return Err(account_deleted());
    }
    let follows = graph.following(&mut tx, reader).await?;
    let follows = shown(&mut tx, state, standing, follows).await?;
    let now = directory.peek_hub_clock(&mut tx).await?;
    let newest = unended(&mut tx, &follows, (None, &[]), now, 1).await?;
    let mut found: Vec<Live> = Vec::new();
    // Accounts whose newest story does not count. One may have an older story
    // that [`live`] serves: read those accounts as it reads them.
    let mut others: Vec<AccountId> = Vec::new();
    let blocks = state.block_check();
    let blocks = blocks.ok_or(Failure::Internal("the app has no block check"))?;
    let row = (standing, blocks, reader);
    // `newest` has the order of the answer, so once the answer is full no
    // later account can enter it, and its keys and manifest stay unread.
    let mut newest = newest.into_iter();
    while found.len() < MAX_FOLLOWED_WITH_STORIES && newest.len() > 0 {
        let batch: Vec<Live> = newest.by_ref().take(MAX_FOLLOWED_WITH_STORIES).collect();
        let accounts: Vec<AccountId> = batch.iter().map(Live::page).collect();
        let kept = servable(&mut tx, directory, hub, manifest_records, batch, now).await?;
        let kept = for_row(&mut tx, state, row, kept).await?;
        let shown: HashSet<AccountId> = kept.iter().map(Live::page).collect();
        others.extend(accounts.into_iter().filter(|a| !shown.contains(a)));
        found.extend(kept);
    }
    if !others.is_empty() {
        let older = unended(&mut tx, &others, (None, &[]), now, MAX_LIVE_STORIES).await?;
        let mut shown = HashSet::new();
        let kept = servable(&mut tx, directory, hub, manifest_records, older, now).await?;
        let kept = for_row(&mut tx, state, row, kept).await?;
        found.extend(kept.into_iter().filter(|s| shown.insert(s.page())));
    }
    found.sort_by(|a, b| {
        (b.published_at, b.story_id.to_bytes()).cmp(&(a.published_at, a.story_id.to_bytes()))
    });
    found.truncate(MAX_FOLLOWED_WITH_STORIES);
    let ids: Vec<AccountId> = found.iter().map(Live::page).collect();
    let mut kinds: HashMap<AccountId, PageKind> = HashMap::new();
    for pages in state.pages() {
        let known = pages.known(&mut tx, &ids).await?;
        kinds.extend(known.into_iter().map(|(page, _)| (page, pages.kind())));
    }
    tx.commit().await?;
    let kind = |story: &Live| kinds.get(&story.page()).copied();
    Ok(found
        .into_iter()
        .map(|story| {
            let kind = kind(&story).unwrap_or(PageKind::Person);
            (story, kind)
        })
        .collect())
}

/// Those of `stories` that count for the row of `reader`, see [`following`].
async fn for_row(
    conn: &mut PgConnection,
    state: &AppState,
    (standing, blocks, reader): (&dyn AccountStanding, &dyn BlockCheck, &AccountId),
    stories: Vec<Live>,
) -> Result<Vec<Live>, Failure> {
    let signed_in = Reader::signed_in();
    let mut stories = by_shown_authors(conn, state, standing, &signed_in, stories).await?;
    stories.retain(|story| story.project.is_none() || story.account != *reader);
    let author = |story: &Live| story.project.map(|_| story.account);
    Ok(without_blocked(conn, blocks, reader, stories, author).await?)
}

/// Whether the hub may serve what a device key signed for `account` and
/// the hub received at `received_at`, given the key's account and
/// revocation time: the key acts for the account and no revocation is
/// recorded at or before the receipt time, which for a story is P.
pub(crate) fn may_serve(
    key: Option<(&AccountId, Option<UnixTime>)>,
    account: &AccountId,
    received_at: UnixTime,
) -> bool {
    key.is_some_and(|(key_account, revoked_at)| {
        key_account == account && revoked_at.is_none_or(|r| r > received_at)
    })
}
