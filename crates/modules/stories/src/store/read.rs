//! Reading live stories: an account's, and the newest of each followed
//! account.

use std::collections::{HashMap, HashSet};

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    AccountStanding, AppState, DeviceKeyRecord, FollowGraph, HubDirectory, KeyDirectory,
    ManifestReceipt, ManifestRecords, ObjectHints, PageStanding, Reader,
};
use ws_protocol::story::{SignedStory, StoryContent};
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
    pub(crate) published_at: UnixTime,
    pub(crate) signer_key_id: KeyId,
    manifest_id: Option<ContentId>,
    /// Set by [`servable`] for a story with media.
    pub(crate) manifest: Option<ServedManifest>,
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
/// signer's key id and the manifest id.
type LiveRow = (Vec<u8>, Vec<u8>, i64, Vec<u8>, Option<Vec<u8>>);

/// The stories of `accounts` that are not deleted, not withheld by a
/// moderator's removal and not ended at `now`, at most `per_account` of each
/// account, newest first: by P, and in one second by story id, highest first.
/// One read of `stories_by_account` per account, which stops after
/// `per_account` rows.
async fn unended(
    conn: &mut PgConnection,
    accounts: &[AccountId],
    now: UnixTime,
    per_account: i64,
) -> Result<Vec<Live>, Failure> {
    let accounts: Vec<&[u8]> = accounts.iter().map(|a| &a.as_bytes()[..]).collect();
    let rows: Vec<LiveRow> = sqlx::query_as(
        "SELECT s.story_id, s.account, s.published_at, s.signer_key_id, s.manifest_id
         FROM unnest($1::bytea[]) AS f(account)
         CROSS JOIN LATERAL (
             SELECT story_id, account, published_at, signer_key_id, manifest_id
             FROM stories.stories
             WHERE account = f.account AND NOT deleted AND withheld_by IS NULL
                   AND published_at > $2
             ORDER BY published_at DESC, story_id DESC
             LIMIT $3) AS s
         ORDER BY s.published_at DESC, s.story_id DESC",
    )
    .bind(&accounts)
    .bind(ended_by(now)?)
    .bind(per_account)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|(story_id, account, published_at, signer, manifest_id)| {
            Ok(Live {
                story_id: content_id_from_db(&story_id)?,
                account: account_from_db(&account)?,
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
async fn shown(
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

/// The live stories of `account`, newest first, at most [`MAX_LIVE_STORIES`]:
/// of the newest stories that are not deleted, not withheld and not ended by
/// the hub clock, those [`servable`] keeps. One snapshot. Fails with `sign_in_required`
/// for an account that keeps its stories from `reader`, whether it has any
/// or not. None for an account [`shown`] leaves out.
pub(crate) async fn live(
    state: &AppState,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    manifest_records: &dyn ManifestRecords,
    standing: &dyn AccountStanding,
    reader: &Reader,
    account: AccountId,
) -> Result<Vec<Served>, Failure> {
    let mut tx = begin_snapshot(state.pool()).await?;
    if shown(&mut tx, state, standing, vec![account])
        .await?
        .is_empty()
    {
        return Ok(Vec::new());
    }
    if !reader.may_read(&mut tx, &account).await? {
        return Err(Failure::SignInRequired);
    }
    let now = directory.peek_hub_clock(&mut tx).await?;
    let stories = unended(&mut tx, &[account], now, MAX_LIVE_STORIES).await?;
    let stories = servable(&mut tx, directory, hub, manifest_records, stories, now).await?;
    let ids: Vec<Vec<u8>> = stories
        .iter()
        .map(|s| s.story_id.to_bytes().to_vec())
        .collect();
    let rows: Vec<(Vec<u8>, Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT story_id, envelope, record
         FROM stories.stories WHERE story_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await?;
    let manifests = manifest_ids(&stories);
    let (hints, delisted) = if manifests.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        (
            manifest_records.image_hints(&mut tx, &manifests).await?,
            manifest_records.delisted(&mut tx, &manifests).await?,
        )
    };
    tx.commit().await?;

    let mut bodies: HashMap<Vec<u8>, (Vec<u8>, Vec<u8>)> = rows
        .into_iter()
        .map(|(id, envelope, record)| (id, (envelope, record)))
        .collect();
    stories
        .into_iter()
        .map(|story| {
            let (envelope, record) = bodies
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
                story,
            })
        })
        .collect()
}

/// How many accounts one answer of `GET /stories/following` holds at
/// most. With 3000 followed accounts, more would need one in six of them
/// to have posted a story in the last 24 hours, and the row is scrolled by
/// hand.
pub const MAX_FOLLOWED_WITH_STORIES: usize = 500;

/// The newest live story of each account `reader` follows that has one,
/// newest first by P and in one second by story id, highest first, at
/// most [`MAX_FOLLOWED_WITH_STORIES`]. An account is in it exactly when
/// [`live`] would serve it a story in the same snapshot, and its story is
/// the first that [`live`] would serve. One snapshot, which writes
/// nothing.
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
) -> Result<Vec<Live>, Failure> {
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
    let newest = unended(&mut tx, &follows, now, 1).await?;
    let mut found: Vec<Live> = Vec::new();
    // Accounts whose newest story is withheld. One may have an older story
    // that [`live`] serves: read those accounts as it reads them.
    let mut withheld: Vec<AccountId> = Vec::new();
    // `newest` has the order of the answer, so once the answer is full no
    // later account can enter it, and its keys and manifest stay unread.
    let mut newest = newest.into_iter();
    while found.len() < MAX_FOLLOWED_WITH_STORIES && newest.len() > 0 {
        let batch: Vec<Live> = newest.by_ref().take(MAX_FOLLOWED_WITH_STORIES).collect();
        let accounts: Vec<AccountId> = batch.iter().map(|s| s.account).collect();
        let kept = servable(&mut tx, directory, hub, manifest_records, batch, now).await?;
        let shown: HashSet<AccountId> = kept.iter().map(|s| s.account).collect();
        withheld.extend(accounts.into_iter().filter(|a| !shown.contains(a)));
        found.extend(kept);
    }
    if !withheld.is_empty() {
        let older = unended(&mut tx, &withheld, now, MAX_LIVE_STORIES).await?;
        let mut shown = HashSet::new();
        let kept = servable(&mut tx, directory, hub, manifest_records, older, now).await?;
        found.extend(kept.into_iter().filter(|s| shown.insert(s.account)));
    }
    tx.commit().await?;
    found.sort_by(|a, b| {
        (b.published_at, b.story_id.to_bytes()).cmp(&(a.published_at, a.story_id.to_bytes()))
    });
    found.truncate(MAX_FOLLOWED_WITH_STORIES);
    Ok(found)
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
