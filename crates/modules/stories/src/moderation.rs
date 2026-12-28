//! What a moderation case does to a story and reads of it, and which stories
//! are live, for the modules that keep records about them.

use sqlx::{PgConnection, Postgres, Transaction};
use ws_core::{
    HeldManifest, HeldStory, KeyDirectory, LiveStory, LookupFuture, ManifestRecords,
    PublishedStories, StoryMention, StoryStanding,
};
use ws_protocol::story::SignedStory;
use ws_protocol::{AccountId, ContentId};

use crate::error::Failure;
use crate::store::{
    account_from_db, content_id_from_db, ended_by, key_id_from_db, media_key_of, release_manifest,
};

/// The module's [`PublishedStories`], by the hub clock of a
/// [`KeyDirectory`] and with the manifests of the media module.
pub struct StoryRecords {
    directory: Box<dyn KeyDirectory>,
    manifests: Box<dyn ManifestRecords>,
}

impl std::fmt::Debug for StoryRecords {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoryRecords").finish_non_exhaustive()
    }
}

impl StoryRecords {
    /// The stories, live by the hub clock of `directory`, with their
    /// manifests from `manifests`.
    pub fn new(directory: impl KeyDirectory, manifests: impl ManifestRecords) -> Self {
        Self {
            directory: Box::new(directory),
            manifests: Box::new(manifests),
        }
    }
}

/// A row of a story whose bytes the hub holds: whether its author deleted it,
/// whether it ended and whether it is withheld, its envelope, signer, record
/// and manifest id, whether it has the hub's mark, and who paid for it.
type HeldRow = (
    bool,
    bool,
    bool,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Option<Vec<u8>>,
    bool,
    Option<Vec<u8>>,
);

/// The account of a story and the manifest it names.
type Named = (Vec<u8>, Option<Vec<u8>>);

/// A live story's id, its account and the project whose members alone read it.
type LiveRow = (Vec<u8>, Vec<u8>, Option<Vec<u8>>);

/// A story that mentions somebody: its id, author and project, and whether
/// only the project's members read it.
type MentionRow = (Vec<u8>, Vec<u8>, Option<Vec<u8>>, bool);

/// Reads the [`LiveRow`]s of the stories a condition on `$1` names. `$2` is the
/// publication time up to which they have ended.
macro_rules! live {
    ($which:literal $(, $lock:literal)?) => {
        concat!(
            "SELECT story_id, account, CASE WHEN for_members THEN project END
             FROM stories.stories WHERE ",
            $which,
            " AND NOT deleted AND withheld_by IS NULL AND NOT taken_off AND published_at > $2",
            $($lock)?
        )
    };
}

fn live_from_db((id, account, project): &LiveRow) -> Result<(ContentId, LiveStory), Failure> {
    let author = account_from_db(account)?;
    let project = project.as_deref().map(account_from_db).transpose()?;
    Ok((content_id_from_db(id)?, LiveStory { author, project }))
}

fn to_db(ids: &[ContentId]) -> Vec<Vec<u8>> {
    ids.iter().map(|id| id.to_bytes().to_vec()).collect()
}

impl PublishedStories for StoryRecords {
    fn sent_at<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<i64>> {
        let sent =
            sqlx::query_scalar("SELECT published_at FROM stories.stories WHERE story_id = $1");
        let id = story_id.to_bytes();
        Box::pin(async move { Ok(sent.bind(id.to_vec()).fetch_optional(conn).await?) })
    }

    fn published_by<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        person: &'a AccountId,
        story_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<ContentId>> {
        Box::pin(async move {
            let found: Vec<Vec<u8>> = sqlx::query_scalar(
                "SELECT story_id FROM stories.stories
                 WHERE story_id = ANY($1) AND published_by = $2",
            )
            .bind(to_db(story_ids))
            .bind(&person.as_bytes()[..])
            .fetch_all(&mut *conn)
            .await?;
            let ids = found.iter().map(|id| content_id_from_db(id));
            Ok(ids.collect::<Result<_, _>>()?)
        })
    }

    fn lock_live<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<LiveStory>> {
        Box::pin(async move {
            let ended = ended_by(self.directory.peek_hub_clock(conn).await?)?;
            let row: Option<LiveRow> = sqlx::query_as(live!("story_id = $1", " FOR SHARE"))
                .bind(&story_id.to_bytes()[..])
                .bind(ended)
                .fetch_optional(&mut *conn)
                .await?;
            Ok(row
                .as_ref()
                .map(live_from_db)
                .transpose()?
                .map(|(_, story)| story))
        })
    }

    fn live_among<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, LiveStory)>> {
        Box::pin(async move {
            let ended = ended_by(self.directory.peek_hub_clock(conn).await?)?;
            let found: Vec<LiveRow> = sqlx::query_as(live!("story_id = ANY($1)"))
                .bind(to_db(story_ids))
                .bind(ended)
                .fetch_all(&mut *conn)
                .await?;
            Ok(found
                .iter()
                .map(live_from_db)
                .collect::<Result<_, Failure>>()?)
        })
    }

    fn for_members<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, AccountId)>> {
        Box::pin(async move {
            let found: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
                "SELECT story_id, project FROM stories.stories
                 WHERE story_id = ANY($1) AND for_members",
            )
            .bind(to_db(story_ids))
            .fetch_all(&mut *conn)
            .await?;
            let stories = found
                .iter()
                .map(|(id, project)| Ok((content_id_from_db(id)?, account_from_db(project)?)));
            Ok(stories.collect::<Result<_, Failure>>()?)
        })
    }

    fn held_story<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<HeldStory>> {
        Box::pin(async move {
            let ended = ended_by(self.directory.peek_hub_clock(conn).await?)?;
            let row: Option<HeldRow> = sqlx::query_as(
                "SELECT author_deleted, published_at <= $2, withheld_by IS NOT NULL, envelope,
                        signer_key_id, record, manifest_id, marked_as_ad, paid_by
                 FROM stories.stories LEFT JOIN stories.paid USING (story_id)
                 WHERE story_id = $1 AND NOT deleted",
            )
            .bind(&story_id.to_bytes()[..])
            .bind(ended)
            .fetch_optional(&mut *conn)
            .await?;
            let Some(row) = row else {
                return Ok(None);
            };
            let (deleted, ended, withheld, envelope, signer, ..) = row;
            let (.., record, manifest_id, marked_as_ad, payer) = row;
            let manifest = match manifest_id.as_deref().map(content_id_from_db).transpose()? {
                Some(id) => HeldManifest::read(&*self.manifests, conn, id).await?,
                None => None,
            };
            Ok(Some(HeldStory {
                standing: match (ended, withheld) {
                    _ if deleted => StoryStanding::Deleted,
                    (true, _) => StoryStanding::Ended,
                    (false, true) => StoryStanding::Withheld,
                    (false, false) => StoryStanding::Live,
                },
                topic: None,
                area: None,
                marked_as_ad,
                paid_by: payer.as_deref().map(account_from_db).transpose()?,
                media_key_id: media_key_of(&record)?,
                envelope,
                record,
                signer_key_id: key_id_from_db(&signer)?,
                manifest,
            }))
        })
    }

    fn mention<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<Vec<u8>>> {
        let opening = sqlx::query_scalar(
            "SELECT mention FROM stories.stories WHERE story_id = $1 AND mention IS NOT NULL",
        );
        let id = story_id.to_bytes();
        Box::pin(async move { Ok(opening.bind(id.to_vec()).fetch_optional(conn).await?) })
    }

    fn lock_mentioned<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<AccountId>> {
        Box::pin(async move {
            let account: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT substr(mention, 1, 16) FROM stories.stories
                 WHERE story_id = $1 AND mention IS NOT NULL AND NOT taken_off
                       AND NOT author_deleted AND NOT kept
                 FOR SHARE",
            )
            .bind(&story_id.to_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?;
            Ok(account.as_deref().map(account_from_db).transpose()?)
        })
    }

    fn mentions_of<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        story_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<StoryMention>> {
        Box::pin(async move {
            let ended = ended_by(self.directory.peek_hub_clock(conn).await?)?;
            let found: Vec<MentionRow> = sqlx::query_as(
                "SELECT story_id, account, project, for_members FROM stories.stories
                 WHERE story_id = ANY($1) AND substr(mention, 1, 16) = $2 AND NOT deleted
                       AND withheld_by IS NULL AND NOT taken_off AND published_at > $3",
            )
            .bind(to_db(story_ids))
            .bind(&account.as_bytes()[..])
            .bind(ended)
            .fetch_all(&mut *conn)
            .await?;
            let stories = found.iter().map(|(id, author, project, for_members)| {
                Ok(StoryMention {
                    story_id: content_id_from_db(id)?,
                    author: account_from_db(author)?,
                    project: project.as_deref().map(account_from_db).transpose()?,
                    for_members: *for_members,
                })
            });
            Ok(stories.collect::<Result<_, Failure>>()?)
        })
    }

    fn withhold<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        story_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let ended = ended_by(self.directory.peek_hub_clock(tx).await?)?;
            let withheld: Option<Named> = sqlx::query_as(
                "UPDATE stories.stories SET withheld_by = coalesce(withheld_by, $2)
                 WHERE story_id = $1 AND NOT deleted AND published_at > $3
                 RETURNING account, manifest_id",
            )
            .bind(&story_id.to_bytes()[..])
            .bind(&case_id[..])
            .bind(ended)
            .fetch_optional(&mut **tx)
            .await?;
            let Some((account, manifest)) = withheld else {
                return Ok(false);
            };
            release_manifest(tx, &account, manifest.as_deref()).await?;
            Ok(true)
        })
    }

    fn lift<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        story_id: &'a ContentId,
        case_id: [u8; 16],
        next: Option<[u8; 16]>,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            // Also while another case withholds it, so that of two lifts at
            // once the later one sees what the first left.
            sqlx::query("SELECT 1 FROM stories.stories WHERE story_id = $1 FOR UPDATE")
                .bind(&story_id.to_bytes()[..])
                .execute(&mut **tx)
                .await?;
            let lifted: Option<Named> = sqlx::query_as(
                "UPDATE stories.stories SET withheld_by = $3
                 WHERE story_id = $1 AND withheld_by = $2 AND NOT author_deleted
                 RETURNING account, manifest_id",
            )
            .bind(&story_id.to_bytes()[..])
            .bind(&case_id[..])
            .bind(next.as_ref().map(|next| &next[..]))
            .fetch_optional(&mut **tx)
            .await?;
            if let Some((account, manifest)) = lifted {
                release_manifest(tx, &account, manifest.as_deref()).await?;
            }
            Ok(())
        })
    }

    fn mark_as_ad<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story_id: &'a ContentId,
        marked: bool,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let ended = ended_by(self.directory.peek_hub_clock(conn).await?)?;
            let envelope: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT envelope FROM stories.stories
                 WHERE story_id = $1 AND NOT deleted AND marked_as_ad <> $2
                       AND NOT ($2 AND (author_deleted OR withheld_by IS NOT NULL
                                        OR published_at <= $3))
                 FOR UPDATE",
            )
            .bind(&story_id.to_bytes()[..])
            .bind(marked)
            .bind(ended)
            .fetch_optional(&mut *conn)
            .await?;
            let Some(envelope) = envelope else {
                return Ok(false);
            };
            let story = SignedStory::from_bytes(&envelope)
                .and_then(|signed| signed.read_stored())
                .map_err(|_| Failure::Internal("a stored story does not parse"))?;
            if marked && story.paid_partnership() {
                return Ok(false);
            }
            sqlx::query("UPDATE stories.stories SET marked_as_ad = $2 WHERE story_id = $1")
                .bind(&story_id.to_bytes()[..])
                .bind(marked)
                .execute(&mut *conn)
                .await?;
            Ok(true)
        })
    }
}
