//! Whether a picture is on a list of known pictures of child abuse, see
//! `docs/decisions/0010-known-images.md`. Without a list the hub asks nobody
//! and keeps nothing.
//!
//! The scan of a picture asks, and keeps the answer before the verdict, so
//! every picture with a verdict of a hub with a list was asked about or waits
//! ([`ask_waiting`]). No answer never refuses a picture. A match does not
//! either: the hub serves the picture to nobody ([`withheld`]) and goes on, so
//! that its author learns nothing from the upload. The content that shows it is
//! withheld as it is published, or by [`hold_matched`] if it was published
//! before the match. The picture of a page is withheld alone, always so
//! ([`hold_pictures`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sqlx::{PgConnection, PgPool};
use tracing::warn;
use ws_core::{AppState, KnownImage, MatchedImage, ModerationScanner, ShowsImage};
use ws_protocol::ContentId;

use crate::error::Failure;
use crate::store::{begin, lock_manifest};
use crate::text::{account_from_db, content_id_from_db};

/// How long the hub waits for the list.
const PATIENCE: Duration = Duration::from_secs(10);

/// The most pictures one pass asks about again.
const PASS: i64 = 500;

/// The list a hub asks.
#[derive(Clone)]
pub(crate) struct List {
    scanner: Arc<dyn ModerationScanner>,
    /// The question of an upload got no answer. Then no upload waits for the
    /// list until any question gets one. A question of a pass that fails says
    /// nothing here: the list can fail for that one picture alone.
    away: Arc<AtomicBool>,
}

/// What the hub knows of a picture after it asked.
enum Answer {
    None,
    Clear,
    Match(KnownImage),
}

impl List {
    pub(crate) fn new(scanner: Arc<dyn ModerationScanner>) -> Self {
        let away = Arc::default();
        Self { scanner, away }
    }

    async fn ask(&self, fingerprints: &[[u8; 32]]) -> Answer {
        let found = tokio::time::timeout(PATIENCE, self.scanner.find(fingerprints)).await;
        let answer = match found {
            Ok(Ok(None)) => Answer::Clear,
            Ok(Ok(Some(known))) => Answer::Match(known),
            Ok(Err(error)) => {
                warn!(%error, "media: a picture waits for the list of known pictures");
                Answer::None
            }
            Err(_) => {
                warn!("media: the list of known pictures did not answer in time");
                Answer::None
            }
        };
        if !matches!(answer, Answer::None) {
            self.away.store(false, Ordering::Relaxed);
        }
        answer
    }

    /// Asks about the picture `id` and keeps the answer. One without a
    /// fingerprint is not asked about.
    pub(crate) async fn check(
        &self,
        pool: &PgPool,
        id: &ContentId,
        fingerprints: &[[u8; 32]],
    ) -> Result<(), Failure> {
        if fingerprints.is_empty() {
            return Ok(());
        }
        let id = id.to_bytes();
        if self.away.load(Ordering::Relaxed) {
            return keep(pool, &id, &Answer::None, fingerprints).await;
        }
        let answer = self.ask(fingerprints).await;
        keep(pool, &id, &answer, fingerprints).await?;
        if matches!(answer, Answer::None) {
            self.away.store(true, Ordering::Relaxed);
            asked_in_vain(pool, &id).await?;
        }
        Ok(())
    }
}

/// Keeps `answer`. What a list or a person said of a match stays.
async fn keep(
    pool: &PgPool,
    id: &[u8],
    answer: &Answer,
    fingerprints: &[[u8; 32]],
) -> Result<(), Failure> {
    let (state, waits, known) = match answer {
        Answer::None => ("waiting", Some(fingerprints.as_flattened()), None),
        Answer::Clear => ("clear", None, None),
        Answer::Match(known) => ("match", None, Some(known)),
    };
    sqlx::query(
        "INSERT INTO media.known_images AS k (content_id, state, fingerprints, list, category, exact)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (content_id) DO UPDATE SET state = excluded.state, since = now(),
             fingerprints = excluded.fingerprints, list = excluded.list,
             category = excluded.category, exact = excluded.exact
         WHERE k.state IN ('waiting', 'clear') AND k.state <> excluded.state",
    )
    .bind(id)
    .bind(state)
    .bind(waits)
    .bind(known.map(|known| &known.list))
    .bind(known.map(|known| &known.category))
    .bind(known.map(|known| known.exact))
    .execute(pool)
    .await?;
    Ok(())
}

/// Notes that the list just gave no answer about the picture `id`, so that the
/// next pass begins with another one.
async fn asked_in_vain(pool: &PgPool, id: &[u8]) -> Result<(), Failure> {
    sqlx::query("UPDATE media.known_images SET asked = now() WHERE content_id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Asks about the pictures that wait, those it never asked about first and then
/// those it asked about longest ago, until the list gives no answer. So a
/// picture for which the list always fails ends a pass, and holds up no other.
pub(crate) async fn ask_waiting(pool: &PgPool, list: &List) -> Result<(), Failure> {
    let waiting: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT content_id, fingerprints FROM media.known_images WHERE state = 'waiting'
         ORDER BY asked NULLS FIRST, since LIMIT $1",
    )
    .bind(PASS)
    .fetch_all(pool)
    .await?;
    for (id, fingerprints) in waiting {
        let fingerprints = fingerprints.as_chunks::<32>().0;
        let answer = list.ask(fingerprints).await;
        if matches!(answer, Answer::None) {
            return asked_in_vain(pool, &id).await;
        }
        keep(pool, &id, &answer, fingerprints).await?;
    }
    Ok(())
}

/// The pictures of `manifest_id` that a list knows, for
/// [`ws_core::ManifestRecords::matched_images`].
pub(crate) async fn matched(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
) -> Result<Vec<MatchedImage>, Failure> {
    let rows: Vec<MatchedRow> = sqlx::query_as(
        "SELECT DISTINCT content_id, k.list, k.category, k.exact
         FROM media.manifest_objects o JOIN media.known_images k USING (content_id)
         WHERE o.manifest_id = $1 AND k.state = 'match'",
    )
    .bind(manifest_id.to_bytes().to_vec())
    .fetch_all(conn)
    .await?;
    rows.into_iter().map(matched_row).collect()
}

/// The content id of a matched picture, the list, its category and whether the
/// match is exact.
type MatchedRow = (Vec<u8>, String, String, bool);

fn matched_row((id, list, category, exact): MatchedRow) -> Result<MatchedImage, Failure> {
    Ok(MatchedImage {
        content_id: content_id_from_db(&id)?,
        known: KnownImage {
            list,
            category,
            exact,
        },
    })
}

/// For [`ws_core::MediaDelisting::refute_images`].
pub(crate) async fn refute(conn: &mut PgConnection, images: &[ContentId]) -> Result<(), Failure> {
    let ids: Vec<Vec<u8>> = images.iter().map(|id| id.to_bytes().to_vec()).collect();
    sqlx::query(
        "UPDATE media.known_images SET state = 'refuted'
         WHERE content_id = ANY($1) AND state = 'match'",
    )
    .bind(&ids)
    .execute(conn)
    .await?;
    Ok(())
}

/// Withholds each post and story that shows a matched picture and was published
/// before the match. One that fails is tried again in the next pass, and holds
/// up no other picture.
pub(crate) async fn hold_matched(state: &AppState) -> Result<(), Failure> {
    let pool = state.pool();
    let matched: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT content_id FROM media.known_images WHERE state = 'match' AND NOT held
         ORDER BY since LIMIT $1",
    )
    .bind(PASS)
    .fetch_all(pool)
    .await?;
    for id in matched {
        if let Err(failure) = hold_shown(state, &id).await {
            warn!(
                ?failure,
                "media: withholding what shows a known picture failed"
            );
            continue;
        }
        sqlx::query("UPDATE media.known_images SET held = true WHERE content_id = $1")
            .bind(&id)
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Withholds each post and story that shows the picture `id`. The lock of a
/// manifest waits for the publications in progress that name it, which are
/// found then, and each later one reads the match. It is not held while the
/// content is locked, which a publication locks first.
async fn hold_shown(state: &AppState, id: &[u8]) -> Result<(), Failure> {
    let users = state.manifest_users();
    let users = users.ok_or(Failure::Internal("the app has no manifest users"))?;
    let cases = state.content_cases();
    let cases = cases.ok_or(Failure::Internal("the app has no moderation cases"))?;
    let manifests: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT DISTINCT manifest_id FROM media.manifest_objects WHERE content_id = $1",
    )
    .bind(id)
    .fetch_all(state.pool())
    .await?;
    for manifest in manifests {
        let manifest = content_id_from_db(&manifest)?;
        let mut tx = begin(state.pool()).await?;
        lock_manifest(&mut tx, &manifest).await?;
        let contents = users.contents(&mut tx, &manifest).await?;
        let known = matched(&mut tx, &manifest).await?;
        tx.commit().await?;
        for (content, account) in contents {
            let mut tx = begin(state.pool()).await?;
            cases
                .hold(state, &mut tx, content, &account, &known)
                .await?;
            tx.commit().await?;
        }
    }
    Ok(())
}

/// The page that shows a matched picture, and a [`MatchedRow`].
type ShownRow = (Vec<u8>, Vec<u8>, String, String, bool);

/// Withholds each picture that a page shows and a list knows. Until the pass
/// that does, the hub serves it to nobody, whoever set it before or after the
/// match, so an upload waits for no case. One that fails is tried again in the
/// next pass, and holds up no other.
pub(crate) async fn hold_pictures(state: &AppState) -> Result<(), Failure> {
    // In no order, so that those that have no case to open hold up no other.
    let shown: Vec<ShownRow> = sqlx::query_as(
        "SELECT p.page, content_id, k.list, k.category, k.exact
         FROM media.known_images k JOIN media.pictures p USING (content_id)
         WHERE k.state = 'match' AND p.kept AND NOT p.ended AND p.removed_by = '{}'
         ORDER BY random() LIMIT $1",
    )
    .bind(PASS)
    .fetch_all(state.pool())
    .await?;
    for (page, id, list, category, exact) in shown {
        let cases = state.content_cases();
        let cases = cases.ok_or(Failure::Internal("the app has no moderation cases"))?;
        let page = account_from_db(&page)?;
        let image = matched_row((id, list, category, exact))?;
        let shows = ShowsImage::Picture(image.content_id);
        let mut tx = begin(state.pool()).await?;
        match cases.hold(state, &mut tx, shows, &page, &[image]).await {
            Ok(()) => tx.commit().await?,
            Err(error) => warn!(%error, "media: withholding a known picture of a page failed"),
        }
    }
    Ok(())
}

/// Whether nobody gets the object `id`: it is a picture that is on a list, or it
/// stands beside one, such as the video of a poster, or the hub made it from
/// either. An object stands beside one if a manifest lists both, unless a live
/// manifest without such a picture lists it too: else whoever names somebody
/// else's photo beside a known picture would take that photo from everybody.
/// For [`ws_storage::PgStateStore::withheld_by`], on the provider's own
/// connection.
pub fn withheld(conn: &mut PgConnection, id: ContentId) -> ws_storage::WithheldFuture<'_> {
    Box::pin(async move {
        // A manifest lists its own objects below position 64, and after them up
        // to thousands that the hub made, of which none is on a list.
        sqlx::query_scalar(
            "WITH known AS (SELECT content_id FROM media.known_images WHERE state = 'match'),
                  one AS (SELECT $1 AS content_id
                          UNION SELECT source FROM media.derived_objects WHERE content_id = $1),
                  listing AS (SELECT o.manifest_id, m.deleted_at IS NULL AS live,
                                     EXISTS (SELECT 1 FROM media.manifest_objects b
                                             JOIN known USING (content_id)
                                             WHERE b.manifest_id = o.manifest_id AND b.position < 64) AS beside
                              FROM one JOIN media.manifest_objects o USING (content_id)
                              JOIN media.manifests m USING (manifest_id))
             SELECT CASE WHEN EXISTS (SELECT 1 FROM one JOIN known USING (content_id)) THEN true
                         WHEN EXISTS (SELECT 1 FROM listing WHERE live AND NOT beside) THEN false
                         ELSE EXISTS (SELECT 1 FROM listing WHERE beside) END",
        )
        .bind(id.to_bytes().to_vec())
        .fetch_one(conn)
        .await
    })
}
