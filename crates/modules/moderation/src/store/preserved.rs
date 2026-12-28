//! What a removal as terrorist content keeps, for article 6 of Regulation (EU)
//! 2021/784: a copy of the content in `moderation.preserved`, made in the
//! transaction of the decision, and the bytes of its media, which the media
//! module holds for the same case. The copy never changes, so the modules
//! that own the content erase it as they always do. The row says until when;
//! no route reads it, only the commands of [`crate::preserved`].

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use ws_core::{HeldContent, MediaDelisting};
use ws_protocol::comment::SignedComment;
use ws_protocol::post::{Block, SignedPost};
use ws_protocol::story::{SignedStory, StoryContent};
use ws_protocol::{AccountId, ContentId};

use super::accounts::BATCH;
use super::cases::COMPLAINT_SECS;
use super::decisions::Restrictions;
use super::{Content, Named, PageOf, begin, id16};
use crate::error::Failure;
use crate::hex;

/// Keeps `content` for the case `case_id`, decided at `decided_at`: for the
/// 184 days in which a decision can be contested, since no six months are
/// longer. Content the hub no longer holds leaves nothing to keep, nor does a
/// profile or a page that is gone: nobody could contest the decision. Returns
/// whether the case keeps something. A second call leaves the copy as it was
/// and keeps it for the longer of the two times.
pub(super) async fn preserve(
    conn: &mut PgConnection,
    with: &Restrictions<'_>,
    case_id: [u8; 16],
    content: &Content,
    decided_at: i64,
) -> Result<bool, Failure> {
    let Some(copy) = copy(conn, with, content).await? else {
        return Ok(false);
    };
    let profile = match &content.author {
        Some(author) => with.profiles.held_profile(conn, author, None).await?,
        None => None,
    };
    let copy = json!({
        "case_id": hex(&case_id),
        "kind": content.named.kind().as_str(),
        "removed_at": decided_at,
        "author": content.author.map(|author| hex(author.as_bytes())),
        "handle": profile.map(|profile| profile.words.handle),
        "content": copy,
    });
    sqlx::query(
        "INSERT INTO moderation.preserved AS p (case_id, until, content) VALUES ($1, $2, $3)
         ON CONFLICT (case_id) DO UPDATE SET until = greatest(p.until, excluded.until)",
    )
    .bind(&case_id[..])
    .bind(decided_at.saturating_add(COMPLAINT_SECS))
    .bind(Json(copy))
    .execute(&mut *conn)
    .await?;
    if let Named::Post(id) | Named::Story(id) = &content.named {
        with.delisting.keep_media(conn, id, case_id).await?;
    }
    if let (Some(pictures), Some(picture)) = (with.pictures, &content.picture) {
        pictures.keep(conn, picture, case_id).await?;
    }
    Ok(true)
}

/// The words and the signed records of `content` as the hub holds them now.
async fn copy(
    conn: &mut PgConnection,
    with: &Restrictions<'_>,
    content: &Content,
) -> Result<Option<Value>, Failure> {
    let unread = |_| Failure::Internal("stored content does not parse");
    let picture = content.picture.map(|picture| picture.to_text());
    Ok(match &content.named {
        Named::Post(id) => {
            let unwired = Failure::Internal("the app has no manifest records");
            let manifests = with.manifests.ok_or(unwired)?;
            let held = with.posts.held_post(conn, id, manifests).await?;
            held.map(|held| {
                let post = SignedPost::from_bytes(&held.envelope).and_then(|p| p.read_stored());
                Ok::<_, Failure>(signed(id, &held, texts(post.map_err(unread)?.blocks())))
            })
            .transpose()?
        }
        Named::Story(id) => {
            let held = with.stories.held_story(conn, id).await?;
            held.map(|held| {
                let story =
                    SignedStory::from_bytes(&held.envelope).and_then(|s| s.unverified_content());
                let block = match story.map_err(unread)? {
                    StoryContent::Text(block) => Block::Text(block),
                    StoryContent::Image { image, .. } => Block::Image(image),
                    StoryContent::Video { video, .. } => Block::Video(video),
                };
                Ok::<_, Failure>(signed(id, &held, texts(&[block])))
            })
            .transpose()?
        }
        Named::Comment {
            comment_id,
            post_id,
        } => {
            let held = with.comments.held_comment(conn, comment_id).await?;
            held.map(|held| {
                let comment =
                    SignedComment::from_bytes(&held.envelope).and_then(|c| c.read_stored());
                Ok::<_, Failure>(json!({
                    "id": comment_id.to_text(),
                    "post_id": post_id.to_text(),
                    "words": [comment.map_err(unread)?.text()],
                    "envelope": base64(&held.envelope),
                    "record": base64(&held.record),
                }))
            })
            .transpose()?
        }
        Named::Profile(words) => {
            let gone = match &content.author {
                Some(author) => with.standing.deleted(conn, &[*author]).await?.len() == 1,
                None => true,
            };
            words.as_ref().filter(|_| !gone).map(|words| {
                json!({"words": {
                    "handle": words.handle,
                    "name": words.display_name,
                    "bio": words.bio,
                    "goal": words.goal,
                    "links": words.links,
                    "title": words.title,
                    "legal_notice": words.legal_notice,
                }, "picture": picture})
            })
        }
        Named::Page { of, id, words } => {
            if with.pages.of(*of).held_page(conn, id).await?.is_none() {
                return Ok(None);
            }
            let owners = match of {
                PageOf::Organisation => with.pages.of(*of).owners(conn, id).await?,
                PageOf::Project => Vec::new(),
            };
            let owners = owners.iter().map(|owner| hex(owner.as_bytes()));
            let owners: Vec<_> = owners.collect();
            Some(json!({
                "id": hex(id), "words": words, "picture": picture, "owners": owners,
            }))
        }
        Named::Request { id, words } => {
            let held = match &content.author {
                Some(author) => with.requests.held_request(conn, id, author).await?,
                None => None,
            };
            held.map(|_| json!({"id": hex(id), "words": words}))
        }
        // No decision removes one, and the case has them itself.
        Named::Messages(_) => None,
    })
}

fn signed<S>(id: &ContentId, held: &HeldContent<S>, words: Vec<&str>) -> Value {
    json!({
        "id": id.to_text(),
        "words": words,
        "envelope": base64(&held.envelope),
        "record": base64(&held.record),
        "manifest": held.manifest.as_ref().map(|manifest| base64(&manifest.envelope)),
    })
}

/// What `blocks` say in words, the descriptions of their media included.
fn texts(blocks: &[Block]) -> Vec<&str> {
    let said = blocks.iter().flat_map(|block| match block {
        Block::Text(block) => [Some(block.text()), None],
        Block::Image(block) => [block.alt_text(), None],
        Block::Video(block) => [block.alt_text(), None],
        Block::Audio(block) => [Some(block.title()), block.alt_text()],
        Block::Unsupported(_) => [None, None],
    });
    said.flatten().collect()
}

fn base64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Ends what the case `case_id` keeps, if it does.
pub(super) async fn release(
    conn: &mut PgConnection,
    delisting: &dyn MediaDelisting,
    case_id: [u8; 16],
) -> Result<(), Failure> {
    sqlx::query("DELETE FROM moderation.preserved WHERE case_id = $1")
        .bind(&case_id[..])
        .execute(&mut *conn)
        .await?;
    Ok(delisting.release_media(conn, case_id).await?)
}

/// Ends what the case `case_id` keeps if only orders of authorities started it
/// and none of them is one any more. A removal as terrorist content keeps its
/// copy, and so does a case whose keeping an owner made longer, and one of a
/// known picture.
pub(super) async fn release_unordered(
    conn: &mut PgConnection,
    delisting: &dyn MediaDelisting,
    case_id: [u8; 16],
) -> Result<(), Failure> {
    // An order that joins the case waits for its row, or committed before the
    // next statement.
    sqlx::query("SELECT 1 FROM moderation.cases WHERE case_id = $1 FOR NO KEY UPDATE")
        .bind(&case_id[..])
        .execute(&mut *conn)
        .await?;
    let unordered: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT FROM moderation.preserved p JOIN moderation.decisions d USING (case_id)
             WHERE case_id = $1 AND NOT d.terrorist AND p.until IN (d.decided_at + $2, d.told_at + $2)
               AND NOT EXISTS (SELECT FROM moderation.known_images k WHERE k.case_id = $1)
               AND NOT EXISTS (SELECT FROM moderation.ordered n
                               JOIN moderation.orders o USING (order_id)
                               WHERE n.case_id = $1 AND o.kind = 'terrorist' AND o.holds))",
    )
    .bind(&case_id[..])
    .bind(COMPLAINT_SECS)
    .fetch_one(&mut *conn)
    .await?;
    if unordered {
        release(conn, delisting, case_id).await?;
    }
    Ok(())
}

/// Ends what every case kept whose time is over, each with its media in one
/// transaction. Of a removal that its author may not read yet the time begins once
/// they can.
pub(crate) async fn clear_preserved(
    pool: &PgPool,
    delisting: &dyn MediaDelisting,
) -> Result<(), Failure> {
    loop {
        let mut tx = begin(pool).await?;
        let due: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT case_id FROM moderation.preserved
             WHERE until <= extract(epoch FROM now())
               AND NOT EXISTS (SELECT FROM moderation.decisions d
                               WHERE d.case_id = preserved.case_id AND d.untold)
             ORDER BY until LIMIT 1 FOR UPDATE",
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(case_id) = due else {
            return Ok(());
        };
        release(&mut tx, delisting, id16(case_id)?).await?;
        tx.commit().await?;
    }
}

/// The case, the kind of content and the first end of what is kept of each
/// removal of content of `account` after the case id `after`, by case id, at
/// most [`BATCH`], without a removal its author may not read yet. After its first end it is left out, so that nobody reads
/// here that an authority asked for longer.
pub(crate) async fn export_preserved(
    conn: &mut PgConnection,
    account: &AccountId,
    after: &[u8],
) -> Result<Vec<(Vec<u8>, String, i64)>, Failure> {
    Ok(sqlx::query_as(
        "SELECT case_id, c.kind, coalesce(d.told_at, d.decided_at) + $4
         FROM moderation.preserved JOIN moderation.cases c USING (case_id)
              JOIN moderation.decisions d USING (case_id)
         WHERE c.author = $1 AND case_id > $2 AND NOT d.untold
               AND coalesce(d.told_at, d.decided_at) + $4 > extract(epoch FROM now())
         ORDER BY case_id LIMIT $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(after)
    .bind(BATCH)
    .bind(COMPLAINT_SECS)
    .fetch_all(conn)
    .await?)
}
