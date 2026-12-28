//! The pictures of pages. The hub holds each at hosted storage for no account,
//! as it holds a preview ([`previews`]): the provider serves it to nobody, so
//! that whether somebody may see it is asked at every read, and a row of
//! `media.pictures` keeps its bytes.
//!
//! A write locks, in this order, the standing of who sets the picture, their
//! place in the page, the page by an advisory lock, and its rows.

use ws_core::{ContentCases, HeldPicture, PageStanding, ProfileField, Reader, SignedRequest};

use super::derivation::refuse_delisted;
use super::*;
use crate::derivation::hub;
use crate::routes::standing as standing_of;
use crate::scan::detail;

/// The most bytes a picture has.
pub(crate) const MAX_BYTES: usize = 128 * 1024;

/// The pixels a picture may have on each side.
pub(crate) const SIDES: std::ops::RangeInclusive<u32> = 64..=384;

/// The first key of the advisory lock of a page's picture, "mdpc" in ASCII.
const PICTURE_LOCK_CLASS: i32 = 0x6d64_7063;

/// Whether somebody may have the picture of a page.
pub(crate) enum Access {
    /// They may, and it has this many bytes.
    Open(ScanSize),
    /// Only with a reading pass.
    SignedIn,
    /// The page does not show it, or the hub shows the page to nobody.
    Closed,
}

/// Refuses who does not edit `page`: neither their own page nor one of an
/// organisation or a project they are an owner or an admin of. They do so, and
/// their account stands, until the transaction on `conn` ends.
async fn lock_editor(
    state: &AppState,
    conn: &mut PgConnection,
    signed: &SignedRequest,
    page: &AccountId,
) -> Result<(), Failure> {
    let caller = signed.caller().account();
    lock_standing(conn, standing_of(state)?, &caller).await?;
    if caller == *page {
        return Ok(());
    }
    for pages in state.all_pages() {
        if pages.edited_by(conn, page, &caller).await? {
            return Ok(());
        }
    }
    Err(Failure::refuse(
        Code::NotFound,
        "The caller edits no page with this id.",
    ))
}

/// Whether one of the `cases` that withhold a picture is decided and its owner
/// may know of it.
async fn told(
    cases: &dyn ContentCases,
    conn: &mut PgConnection,
    by: &[Vec<u8>],
) -> Result<bool, Failure> {
    for case in by {
        let case = <[u8; 16]>::try_from(&case[..]);
        let case = case.map_err(|_| Failure::Internal("a case id of the wrong length"))?;
        if cases.told(conn, case).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Refuses `picture` if a decision that stands removed it from `page`, unless
/// its owner may not know of that yet.
async fn refuse_removed(
    state: &AppState,
    conn: &mut PgConnection,
    page: &AccountId,
    picture: &ContentId,
) -> Result<(), Failure> {
    let by: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT DISTINCT unnest(removed_by) FROM media.pictures
         WHERE page = $1 AND content_id = $2",
    )
    .bind(&page.as_bytes()[..])
    .bind(&picture.to_bytes()[..])
    .fetch_all(&mut *conn)
    .await?;
    let removed = match state.content_cases() {
        Some(cases) => told(cases, conn, &by).await?,
        None => !by.is_empty(),
    };
    if removed {
        return Err(Failure::refuse(
            Code::PictureRemoved,
            "A moderation decision removed this picture from this page. Choose another one.",
        ));
    }
    Ok(())
}

/// Makes `bytes` the picture of `page`, in place of an earlier one, after a
/// scan. Setting the picture the page has changes nothing. One that a decision
/// removed which its owner may not know of yet is set again and stays removed.
pub(crate) async fn set(
    state: &AppState,
    signed: &SignedRequest,
    page: &AccountId,
    bytes: Vec<u8>,
) -> Result<ContentId, Failure> {
    let hub = hub(state)?;
    if bytes.len() > MAX_BYTES {
        return Err(Failure::refuse(
            Code::OverLimit,
            "A picture has at most 128 KiB.",
        ));
    }
    let picture = ContentId::of(&bytes);
    let size = i64::try_from(bytes.len()).map_err(|_| Failure::Internal("a size above i64"))?;
    // Before the scan and the upload, which a stranger could otherwise ask for.
    let mut tx = begin(hub.pool).await?;
    lock_editor(state, &mut tx, signed, page).await?;
    refuse_removed(state, &mut tx, page, &picture).await?;
    refuse_delisted(&mut *tx, &[picture]).await?;
    tx.commit().await?;
    let caller = signed.caller().account();
    let now = {
        let _turn = hub.hosted.scans.account_turn(caller).await;
        let _slot = hub.hosted.scans.slot().await?;
        let scanned = scan_bytes(
            hub.pool,
            hub.hosted,
            &picture,
            bytes.clone(),
            ImageType::Jpeg,
        );
        match scanned.await? {
            (Verdict::Accepted, Some(Shown { hints, .. }))
                if hints.width == hints.height && SIDES.contains(&hints.width) => {}
            (Verdict::Accepted, _) => {
                return Err(Failure::refuse(
                    Code::PictureDimensions,
                    "A picture is a square of 64 to 384 pixels on a side.",
                ));
            }
            (Verdict::Refused(code), _) => return Err(Failure::refuse(code, detail(code))),
        }
        previews::upload(&hub, &picture, MediaType::Jpeg, bytes).await?
    };
    let mut tx = begin(hub.pool).await?;
    lock_editor(state, &mut tx, signed, page).await?;
    lock_picture(&mut tx, page).await?;
    refuse_removed(state, &mut tx, page, &picture).await?;
    refuse_delisted(&mut *tx, &[picture]).await?;
    let now_shown: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT content_id FROM media.pictures WHERE page = $1 AND NOT ended FOR UPDATE",
    )
    .bind(&page.as_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    if now_shown.as_deref() != Some(&picture.to_bytes()[..]) {
        end(&mut tx, page).await?;
        sqlx::query(
            "INSERT INTO media.pictures (page, content_id, size, set_by, set_at, removed_by)
             VALUES ($1, $2, $3, $4, $5,
                     ARRAY(SELECT DISTINCT unnest(removed_by) FROM media.pictures
                           WHERE page = $1 AND content_id = $2))",
        )
        .bind(&page.as_bytes()[..])
        .bind(&picture.to_bytes()[..])
        .bind(size)
        .bind(&caller.as_bytes()[..])
        .bind(db_time(now)?)
        .execute(&mut *tx)
        .await?;
    }
    previews::end_upload(&mut tx, &picture).await?;
    tx.commit().await?;
    Ok(picture)
}

/// Lets one transaction at a time change the picture of `page`, until it ends.
async fn lock_picture(conn: &mut PgConnection, page: &AccountId) -> Result<(), Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(PICTURE_LOCK_CLASS)
        .bind(account_lock_key(page))
        .execute(conn)
        .await?;
    Ok(())
}

/// Takes the picture of `page` away for who edits the page. Without one it
/// changes nothing.
pub(crate) async fn remove(
    state: &AppState,
    signed: &SignedRequest,
    page: &AccountId,
) -> Result<(), Failure> {
    let mut tx = begin(state.pool()).await?;
    lock_editor(state, &mut tx, signed, page).await?;
    lock_picture(&mut tx, page).await?;
    end(&mut tx, page).await?;
    tx.commit().await?;
    Ok(())
}

/// Whether the page `page` shows `picture` to `reader`, or to `member`, who
/// signed the request, also while only those who belong to it read the page.
pub(crate) async fn access(
    state: &AppState,
    reader: &Reader,
    member: Option<&AccountId>,
    page: &AccountId,
    picture: &ContentId,
) -> Result<Access, Failure> {
    let hosted = hub(state)?.hosted;
    let mut conn = state.pool().acquire().await?;
    let size: Option<i64> = sqlx::query_scalar(
        "SELECT size FROM media.pictures p
         WHERE page = $1 AND content_id = $2 AND NOT ended AND removed_by = '{}'
           AND NOT EXISTS (SELECT FROM media.delisted d WHERE d.content_id = p.content_id)
           AND NOT EXISTS (SELECT FROM media.known_images k
                           WHERE k.content_id = p.content_id AND k.state = 'match')",
    )
    .bind(&page.as_bytes()[..])
    .bind(&picture.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    let size = size.map(text::u64_from_db).transpose()?;
    let Some(size) = size.and_then(|size| ScanSize::new(size, &*hosted.scanner)) else {
        return Ok(Access::Closed);
    };
    if member == Some(page) {
        return Ok(Access::Open(size));
    }
    for pages in state.all_pages() {
        let known = pages.known(&mut conn, &[*page]).await?;
        let Some((_, standing)) = known.first() else {
            continue;
        };
        if *standing == PageStanding::Shown {
            return Ok(if reader.is_signed_in() {
                Access::Open(size)
            } else {
                Access::SignedIn
            });
        }
        let Some(member) = member else {
            return Ok(Access::Closed);
        };
        let belongs = pages.has_member(&mut conn, page, member).await?
            || !pages.read_by(&mut conn, &[*page], member).await?.is_empty();
        return Ok(if belongs {
            Access::Open(size)
        } else {
            Access::Closed
        });
    }
    let standing = standing_of(state)?;
    if !standing.hidden(&mut conn, &[*page]).await?.is_empty() {
        return Ok(Access::Closed);
    }
    let profiles = state
        .published_profiles()
        .ok_or(Failure::Internal("the app has no published profiles"))?;
    let profile = profiles.held_profile(&mut conn, page, None).await?;
    if profile.is_none_or(|held| held.withheld.contains(&ProfileField::Handle)) {
        return Ok(Access::Closed);
    }
    Ok(if reader.may_read(&mut conn, page).await? {
        Access::Open(size)
    } else {
        Access::SignedIn
    })
}

/// The bytes of `picture`, of `size` bytes, whoever may see it.
pub(crate) async fn bytes(
    hosted: &HostedMedia,
    picture: ContentId,
    size: ScanSize,
) -> Result<Option<Vec<u8>>, Failure> {
    let bytes = hosted.storage.kept_object(picture, size).await;
    Ok(bytes
        .map_err(storage)?
        .filter(|bytes| ContentId::of(bytes) == picture))
}

/// For [`ws_core::PagePictures::for_case`].
pub(crate) async fn for_case(
    pool: &PgPool,
    hosted: &HostedMedia,
    picture: ContentId,
) -> Result<Option<Vec<u8>>, Failure> {
    let size: Option<i64> = sqlx::query_scalar(
        "SELECT size FROM media.pictures p WHERE content_id = $1 AND kept
           AND NOT EXISTS (SELECT FROM media.delisted d WHERE d.content_id = p.content_id) LIMIT 1",
    )
    .bind(&picture.to_bytes()[..])
    .fetch_optional(pool)
    .await?;
    let size = size.map(text::u64_from_db).transpose()?;
    match size.and_then(|size| ScanSize::new(size, &*hosted.scanner)) {
        Some(size) => bytes(hosted, picture, size).await,
        None => Ok(None),
    }
}

/// A row as [`HeldPicture`] has it: the page, the content id, when it was set
/// and the cases that removed it.
type HeldRow = (Vec<u8>, Vec<u8>, i64, Vec<Vec<u8>>);

fn held_row((page, picture, set_at, removed_by): HeldRow) -> Result<HeldPicture, Failure> {
    let case = removed_by.into_iter().next().map(<[u8; 16]>::try_from);
    Ok(HeldPicture {
        page: text::account_from_db(&page)?,
        picture: text::content_id_from_db(&picture)?,
        set_at,
        removed_by: case
            .transpose()
            .map_err(|_| Failure::Internal("a case id of the wrong length"))?,
    })
}

/// For [`ws_core::PagePictures::held`].
pub(crate) async fn held(
    conn: &mut PgConnection,
    pages: &[AccountId],
) -> Result<Vec<HeldPicture>, Failure> {
    let ids: Vec<&[u8]> = pages.iter().map(|page| &page.as_bytes()[..]).collect();
    let rows: Vec<HeldRow> = sqlx::query_as(
        "SELECT page, content_id, set_at, removed_by FROM media.pictures
         WHERE page = ANY($1) AND NOT ended",
    )
    .bind(ids)
    .fetch_all(conn)
    .await?;
    rows.into_iter().map(held_row).collect()
}

/// For [`ws_core::PagePictures::lock_shown`].
pub(crate) async fn lock_shown(
    conn: &mut PgConnection,
    page: &AccountId,
) -> Result<Option<HeldPicture>, Failure> {
    let row: Option<HeldRow> = sqlx::query_as(
        "SELECT page, content_id, set_at, removed_by FROM media.pictures
         WHERE page = $1 AND NOT ended AND removed_by = '{}' FOR SHARE",
    )
    .bind(&page.as_bytes()[..])
    .fetch_optional(conn)
    .await?;
    row.map(held_row).transpose()
}

/// For [`ws_core::PagePictures::withhold`].
pub(crate) async fn withhold(
    conn: &mut PgConnection,
    page: &AccountId,
    picture: &ContentId,
    case_id: [u8; 16],
) -> Result<bool, Failure> {
    let withheld = sqlx::query(
        "UPDATE media.pictures SET removed_by = array_append(array_remove(removed_by, $3), $3)
         WHERE page = $1 AND content_id = $2 AND NOT ended",
    )
    .bind(&page.as_bytes()[..])
    .bind(&picture.to_bytes()[..])
    .bind(&case_id[..])
    .execute(conn)
    .await?;
    Ok(withheld.rows_affected() == 1)
}

/// For [`ws_core::PagePictures::lift`].
pub(crate) async fn lift(
    conn: &mut PgConnection,
    page: &AccountId,
    case_id: [u8; 16],
) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE media.pictures SET removed_by = array_remove(removed_by, $2)
         WHERE page = $1 AND $2 = ANY(removed_by)",
    )
    .bind(&page.as_bytes()[..])
    .bind(&case_id[..])
    .execute(conn)
    .await?;
    Ok(())
}

/// For [`ws_core::PagePictures::end`]. [`drop_unneeded`] removes the bytes.
pub(crate) async fn end(conn: &mut PgConnection, page: &AccountId) -> Result<(), Failure> {
    sqlx::query("UPDATE media.pictures SET ended = TRUE WHERE page = $1 AND NOT ended")
        .bind(&page.as_bytes()[..])
        .execute(conn)
        .await?;
    Ok(())
}

/// For [`ws_core::PagePictures::keep`].
pub(crate) async fn keep(
    conn: &mut PgConnection,
    picture: &ContentId,
    case_id: [u8; 16],
) -> Result<(), Failure> {
    sqlx::query(
        "INSERT INTO media.preserved (case_id, content_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
    )
    .bind(&case_id[..])
    .bind(&picture.to_bytes()[..])
    .execute(conn)
    .await?;
    Ok(())
}

/// Lets the provider's sweep delete the pictures that ended and that no case
/// in `cases` needs any more. The row of a removed one stays without its
/// bytes, so that the page does not take them again. A report locks the
/// picture it is about, so a picture that ended has all its cases by now.
pub(crate) async fn drop_unneeded(pool: &PgPool, cases: &dyn ContentCases) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let ended: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT content_id FROM media.pictures WHERE ended AND kept
         ORDER BY seq FOR UPDATE SKIP LOCKED",
    )
    .fetch_all(&mut *tx)
    .await?;
    let ended: Vec<ContentId> = ended
        .iter()
        .map(|id| text::content_id_from_db(id))
        .collect::<Result<_, _>>()?;
    if ended.is_empty() {
        return Ok(());
    }
    let needed = cases.needed_pictures(&mut tx, &ended).await?;
    let done = ended.iter().filter(|id| !needed.contains(id));
    let done: Vec<Vec<u8>> = done.map(|id| id.to_bytes().to_vec()).collect();
    for sql in [
        "DELETE FROM media.pictures
         WHERE ended AND kept AND removed_by = '{}' AND content_id = ANY($1)",
        "UPDATE media.pictures SET kept = FALSE
         WHERE ended AND kept AND removed_by <> '{}' AND content_id = ANY($1)",
    ] {
        sqlx::query(sql).bind(&done).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// A picture as the export names it: the page, the content id, when it was
/// set, whether it ended and the cases that removed it. Of one that a list
/// of known pictures knows it does not say so: the statement of the decision
/// does, once there is one to read.
pub(crate) type ExportedPicture = (Vec<u8>, Vec<u8>, i64, bool, Vec<Vec<u8>>);

/// The pictures of the page of `account` and those they set for others.
pub(crate) async fn export(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Vec<ExportedPicture>, Failure> {
    Ok(sqlx::query_as(
        "SELECT page, content_id, set_at, ended,
                CASE WHEN EXISTS (SELECT FROM media.known_images k
                                  WHERE k.content_id = p.content_id AND k.state = 'match')
                     THEN '{}' ELSE removed_by END
         FROM media.pictures p WHERE page = $1 OR set_by = $1 ORDER BY seq",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(conn)
    .await?)
}
