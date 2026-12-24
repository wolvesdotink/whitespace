//! Cases about content with a picture that a list of known pictures knows
//! (`docs/decisions/0010-known-images.md`): the hub withholds the content
//! first, and a person decides then.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    KnownImage, ManifestRecords, MatchedImage, PagePictures, PostStanding, ProfileField,
    ProfileRemoved, PublishedPosts, PublishedStories, ShowsImage, StaffAction, StaffCaller,
    StaffLog, StaffLogEntry, StaffResource, StoryStanding, publish,
};
use ws_protocol::{AccountId, ContentId};

use super::cases::COMPLAINT_SECS;
use super::decisions::{
    Basis, Decision, Restrictions, Ruling, decision_of, publish_picture_removed, publish_removed,
};
use super::own::published_by;
use super::preserved::{preserve, release};
use super::{
    Content, Named, PAGE, PageOf, begin, case_content, db_now, id16, lock_author, open_case,
    random_id,
};
use crate::error::{Code, Failure};
use crate::hex;
use crate::{NOTICE_WAITS_SECS, StartedBy};

/// For [`ws_core::ContentCases::hold`]. Keeps a copy of the content and its
/// media from here on, as a removal as terrorist content does, so that neither
/// its author nor the end of its account or its lease takes them from who
/// decides.
pub(crate) async fn hold(
    tx: &mut Transaction<'static, Postgres>,
    with: &Restrictions<'_>,
    shows: ShowsImage,
    account: &AccountId,
    matched: &[MatchedImage],
) -> Result<(), Failure> {
    let published = |named| Content {
        author: Some(*account),
        named,
        picture: None,
    };
    let (mut content, set_at) = match shows {
        ShowsImage::Post(id) => (published(Named::Post(id)), None),
        ShowsImage::Story(id) => (published(Named::Story(id)), None),
        ShowsImage::Picture(picture) => match page_with(tx, with, account, picture).await? {
            Some((content, set_at)) => (content, Some(set_at)),
            None => return Ok(()),
        },
    };
    let Some(id) = content.content_id() else {
        return Ok(());
    };
    let kind = content.named.kind().as_str();
    let ids: Vec<Vec<u8>> = matched
        .iter()
        .map(|image| image.content_id.to_bytes().to_vec())
        .collect();
    let (seen, last, open): (i64, Option<Vec<u8>>, Option<Vec<u8>>) = sqlx::query_as(
        "SELECT (SELECT count(DISTINCT k.content_id)
                 FROM moderation.known_images k JOIN moderation.cases c USING (case_id)
                 WHERE c.kind = $1 AND c.content_id = $2 AND k.content_id = ANY($3)),
                (SELECT case_id
                 FROM moderation.known_images k JOIN moderation.cases c USING (case_id)
                 WHERE c.kind = $1 AND c.content_id = $2 AND k.content_id = ANY($3)
                 ORDER BY k.held_at DESC LIMIT 1),
                (SELECT case_id FROM moderation.cases
                 WHERE kind = $1 AND content_id = $2 AND state = 'open')",
    )
    .bind(kind)
    .bind(id.to_bytes())
    .bind(&ids)
    .fetch_one(&mut **tx)
    .await?;
    if usize::try_from(seen) == Ok(matched.len()) {
        // The page took the same picture again.
        if let Some(case_id) = last {
            let case_id = id16(case_id)?;
            with.withhold_picture(tx, account, &content, case_id)
                .await?;
        }
        return Ok(());
    }
    let case_id = match open {
        Some(open) => id16(open)?,
        None => random_id()?,
    };
    let sent_at = match shows {
        ShowsImage::Post(id) => {
            with.posts.withhold(tx, &id, case_id).await?;
            with.posts.sent_at(tx, &id).await?
        }
        ShowsImage::Story(id) => {
            with.stories.withhold(tx, &id, case_id).await?;
            with.stories.sent_at(tx, &id).await?
        }
        ShowsImage::Picture(_) => {
            // Before the picture, as the end of an account locks them.
            lock_author(tx, with.standing, content.author).await?;
            if !with
                .withhold_picture(tx, account, &content, case_id)
                .await?
            {
                return Ok(());
            }
            set_at
        }
    };
    let author = lock_author(tx, with.standing, content.author).await?;
    let now = db_now(tx).await?;
    if !preserve(tx, with, case_id, &content, now).await? {
        return Ok(());
    }
    content.author = author;
    if open_case(tx, case_id, &content, StartedBy::Scan, None, sent_at).await? != case_id {
        // A report opened one, or a decision closed it, since the look above.
        return Err(Failure::Busy);
    }
    for image in matched {
        sqlx::query(
            "INSERT INTO moderation.known_images VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT DO NOTHING",
        )
        .bind(&case_id[..])
        .bind(image.content_id.to_bytes())
        .bind(&image.known.list)
        .bind(&image.known.category)
        .bind(image.known.exact)
        .bind(now)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// The page `page` as a case names it, if `picture` is its picture, and when
/// that was set. Also one that not everybody reads.
async fn page_with(
    conn: &mut PgConnection,
    with: &Restrictions<'_>,
    page: &AccountId,
    picture: ContentId,
) -> Result<Option<(Content, i64)>, Failure> {
    let held = match with.pictures {
        Some(pictures) => pictures.held(conn, &[*page]).await?,
        None => Vec::new(),
    };
    let Some(held) = held.into_iter().find(|held| held.picture == picture) else {
        return Ok(None);
    };
    let content = |author, named| Content {
        author,
        named,
        picture: Some(picture),
    };
    let id = *page.as_bytes();
    for of in [PageOf::Organisation, PageOf::Project] {
        if let Some(now) = with.pages.of(of).held_page(conn, &id).await? {
            let words = now.words;
            let content = content(None, Named::Page { of, id, words });
            return Ok(Some((content, held.set_at)));
        }
    }
    let profile = with.profiles.held_profile(conn, page, None).await?;
    Ok(profile.map(|now| {
        let named = Named::Profile(Some(now.words));
        (content(Some(*page), named), held.set_at)
    }))
}

/// The known pictures of the case `case_id`.
pub(super) async fn matched(
    conn: &mut PgConnection,
    case_id: [u8; 16],
) -> Result<Vec<MatchedImage>, Failure> {
    let rows: Vec<(Vec<u8>, String, String, bool)> = sqlx::query_as(
        "SELECT content_id, list, category, exact FROM moderation.known_images
         WHERE case_id = $1 ORDER BY content_id",
    )
    .bind(&case_id[..])
    .fetch_all(conn)
    .await?;
    let images = rows.into_iter().map(|(id, list, category, exact)| {
        Ok(MatchedImage {
            content_id: stored_id(&id)?,
            known: KnownImage {
                list,
                category,
                exact,
            },
        })
    });
    images.collect()
}

/// Refuses the picture `image` of the case `case_id` if a list knows it and the
/// caller did not say that they `expect` one. If they did, the staff log holds
/// that they asked to see it, once this returns.
pub(crate) async fn expect_known(
    pool: &PgPool,
    (log, caller): (&dyn StaffLog, StaffCaller),
    case_id: [u8; 16],
    image: &ContentId,
    expected: bool,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let known = matched(&mut tx, case_id).await?;
    if !known.iter().any(|known| known.content_id == *image) {
        return Ok(());
    }
    if !expected {
        return Err(Failure::refuse(
            Code::KnownImage,
            "A list of known pictures knows this one. Ask with known=true to see it.",
        ));
    }
    let entry = StaffLogEntry {
        action: StaffAction::MatchView,
        resource: StaffResource::Case(case_id),
    };
    log.append(&mut tx, caller, entry).await?;
    Ok(tx.commit().await?)
}

fn stored_id(bytes: &[u8]) -> Result<ContentId, Failure> {
    ContentId::from_bytes(bytes).map_err(|_| Failure::Internal("a stored id does not parse"))
}

/// Ends the hold of the case `case_id`, whose row the caller locked: a person
/// said that its pictures `refuted` are none that a list knows. The caller
/// lifted the content, or removes it for another reason.
pub(super) async fn refute(
    tx: &mut Transaction<'static, Postgres>,
    with: &Restrictions<'_>,
    case_id: [u8; 16],
    refuted: &[MatchedImage],
) -> Result<(), Failure> {
    let ids: Vec<ContentId> = refuted.iter().map(|image| image.content_id).collect();
    with.delisting.refute_images(tx, &ids).await?;
    release(tx, with.delisting, case_id).await
}

/// Refuses a removal of a case with known pictures, if `held`, that does not say
/// whether they are those that the list knows, and any other decision that does.
/// A right match of the picture of a page removes at least that.
pub(super) fn refuse_match(
    held: bool,
    content: &Content,
    decision: &Decision,
) -> Result<(), Failure> {
    let named = decision.fields.contains(&ProfileField::Picture);
    if held && decision.matched == Some(true) && content.picture.is_some() && !named {
        return Err(Failure::invalid_decision(
            "/fields",
            "A removal of a page whose picture the list knows names the picture.",
        ));
    }
    let detail = match (&decision.ruling, decision.matched) {
        (Ruling::Removed(..), None) if held => {
            "A removal says whether the known pictures of the case are those that the list knows."
        }
        (Ruling::Removed(Basis::Guideline(_), _), Some(true)) if held => {
            "Pictures of child abuse are illegal content."
        }
        (Ruling::Removed(..), Some(_)) if held => return Ok(()),
        (_, Some(_)) => "Only a removal of a case with known pictures says whether they are.",
        (_, None) => return Ok(()),
    };
    Err(Failure::invalid_decision("/matched", detail))
}

/// Lets the author of the removal of the case `case_id` read it, which said
/// that its pictures are those that a list knows: for the owner `by`, whom the
/// staff log names, or since the time is over. What the case keeps stays from
/// now on for as long as they can contest it. Changes nothing if they read it
/// already. Refuses a case without such a removal.
pub(crate) async fn tell(
    pool: &PgPool,
    with: &Restrictions<'_>,
    by: Option<(&dyn StaffLog, StaffCaller)>,
    case_id: [u8; 16],
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    // An account deletion took the author off first, or waits for the event.
    sqlx::query("SELECT 1 FROM moderation.cases WHERE case_id = $1 FOR UPDATE")
        .bind(&case_id[..])
        .execute(&mut *tx)
        .await?;
    let (content, _) = case_content(&mut tx, case_id).await?;
    let told: Option<(bool, bool, i64)> = sqlx::query_as(
        "UPDATE moderation.decisions
         SET told_at = greatest(decided_at, floor(extract(epoch FROM now()))::bigint)
         WHERE case_id = $1 AND untold RETURNING withheld, delist_media, told_at",
    )
    .bind(&case_id[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some((withheld, delists, told_at)) = told else {
        let decided = decision_of(&mut tx, case_id).await?;
        return match decided.and_then(|decided| decided.decision.matched) {
            Some(true) => Ok(()),
            Some(false) | None => Err(Failure::refuse(
                Code::CaseNotFound,
                "No removal of a known picture has this case id.",
            )),
        };
    };
    sqlx::query("UPDATE moderation.preserved SET until = greatest(until, $2) WHERE case_id = $1")
        .bind(&case_id[..])
        .bind(told_at.saturating_add(COMPLAINT_SECS))
        .execute(&mut *tx)
        .await?;
    let account = content.author.map(|author| hex(author.as_bytes()));
    if withheld {
        match (&content.named, account) {
            (Named::Page { of, id, .. }, _) => {
                let told = with.whom_to_tell(&mut tx, *of, id).await?;
                publish_picture_removed(&mut tx, case_id, &told).await
            }
            (Named::Profile(_), Some(account)) => {
                let case_id = hex(&case_id);
                let event = ProfileRemoved { case_id, account };
                publish(&mut tx, &event).await.map(drop)
            }
            (Named::Post(id), Some(account)) => {
                publish_removed(&mut tx, case_id, Some(id), Some(account), delists).await
            }
            (_, Some(account)) => {
                publish_removed(&mut tx, case_id, None, Some(account), delists).await
            }
            (_, None) => Ok(()),
        }
        .map_err(|_| Failure::Internal("publishing an event failed"))?;
    }
    if let Some((log, caller)) = by {
        let entry = StaffLogEntry {
            action: StaffAction::MatchTell,
            resource: StaffResource::Case(case_id),
        };
        log.append(&mut tx, caller, entry).await?;
    }
    Ok(tx.commit().await?)
}

/// [`tell`] for each removal that waited for [`NOTICE_WAITS_SECS`].
pub(crate) async fn tell_due(pool: &PgPool, with: &Restrictions<'_>) -> Result<(), Failure> {
    let due: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT case_id FROM moderation.decisions
         WHERE untold AND decided_at <= floor(extract(epoch FROM now()))::bigint - $1",
    )
    .bind(NOTICE_WAITS_SECS)
    .fetch_all(pool)
    .await?;
    for case_id in due {
        tell(pool, with, None, id16(case_id)?).await?;
    }
    Ok(())
}

/// For [`ws_core::ContentCases::told`].
pub(crate) async fn told(conn: &mut PgConnection, case_id: [u8; 16]) -> Result<bool, sqlx::Error> {
    let sql = "SELECT NOT EXISTS (SELECT FROM moderation.cases
                                  WHERE case_id = $1 AND state = 'open')
                      AND NOT EXISTS (SELECT FROM moderation.decisions
                                      WHERE case_id = $1 AND untold)";
    let told = sqlx::query_scalar(sql).bind(&case_id[..]);
    told.fetch_one(conn).await
}

/// Whether a case names a story, the content id and the picture of what it names,
/// and since when that waits.
type HeldRow = (bool, Vec<u8>, Option<Vec<u8>>, i64);

/// The last [`PAGE`] posts and stories of `author`, and pictures of its page,
/// that wait for a person to look at them, or whose removal they may not read yet ([`tell`]), and since
/// when, the last one first, without what the author
/// deleted meanwhile and without a story that ended. With `member` only those
/// that this member of the organisation `author` published.
pub(crate) async fn held(
    pool: &PgPool,
    (posts, stories): (&dyn PublishedPosts, &dyn PublishedStories),
    pictures: Option<&dyn PagePictures>,
    manifests: &dyn ManifestRecords,
    author: &AccountId,
    member: Option<&AccountId>,
) -> Result<Vec<(ShowsImage, i64)>, Failure> {
    let theirs = match member {
        Some(member) => Some(published_by(pool, author, member, posts, stories).await?),
        None => None,
    };
    let mut conn = pool.acquire().await?;
    let rows: Vec<HeldRow> = sqlx::query_as(
        "SELECT c.kind = 'story', c.content_id, c.picture, min(k.held_at) AS held_at
         FROM moderation.cases c JOIN moderation.known_images k USING (case_id)
         WHERE (c.author = $1 OR c.organisation = $1)
           AND (c.state = 'open' OR EXISTS (SELECT FROM moderation.decisions d
                                            WHERE d.case_id = c.case_id AND d.untold))
           AND ($2::bytea[] IS NULL OR c.content_id = ANY($2))
         GROUP BY c.case_id ORDER BY held_at DESC, c.case_id LIMIT $3",
    )
    .bind(&author.as_bytes()[..])
    .bind(theirs)
    .bind(PAGE)
    .fetch_all(&mut *conn)
    .await?;
    let mut held = Vec::new();
    for (story, id, picture, since) in rows {
        let id = stored_id(&id)?;
        if let Some(picture) = picture {
            let picture = stored_id(&picture)?;
            let now = match pictures {
                Some(pictures) => pictures.held(&mut conn, &[*author]).await?,
                None => Vec::new(),
            };
            if now.iter().any(|now| now.picture == picture) {
                held.push((ShowsImage::Picture(picture), since));
            }
            continue;
        }
        let waits = if story {
            let story = stories.held_story(&mut conn, &id).await?;
            story.is_some_and(|story| story.standing == StoryStanding::Withheld)
        } else {
            let post = posts.held_post(&mut conn, &id, manifests).await?;
            post.is_some_and(|post| post.standing == PostStanding::Withheld)
        };
        if waits {
            let shows = if story {
                ShowsImage::Story
            } else {
                ShowsImage::Post
            };
            held.push((shows(id), since));
        }
    }
    Ok(held)
}
