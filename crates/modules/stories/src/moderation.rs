//! What a moderation case does to a story and reads of it.

use sqlx::PgConnection;
use ws_core::{
    HeldManifest, HeldStory, KeyDirectory, LookupFuture, ManifestRecords, PublishedStories,
    StoryStanding,
};
use ws_protocol::{AccountId, ContentId};

use crate::store::{account_from_db, content_id_from_db, ended_by, key_id_from_db, media_key_of};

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

/// A row of a story that is not deleted: whether it ended and whether it is
/// withheld, its envelope, signer, record and manifest id.
type HeldRow = (bool, bool, Vec<u8>, Vec<u8>, Vec<u8>, Option<Vec<u8>>);

impl PublishedStories for StoryRecords {
    fn lock_live<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<AccountId>> {
        Box::pin(async move {
            let ended = ended_by(self.directory.peek_hub_clock(conn).await?)?;
            let account: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT account FROM stories.stories WHERE story_id = $1
                 AND NOT deleted AND withheld_by IS NULL AND published_at > $2 FOR SHARE",
            )
            .bind(&story_id.to_bytes()[..])
            .bind(ended)
            .fetch_optional(&mut *conn)
            .await?;
            Ok(account.as_deref().map(account_from_db).transpose()?)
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
                "SELECT published_at <= $2, withheld_by IS NOT NULL, envelope, signer_key_id,
                        record, manifest_id
                 FROM stories.stories WHERE story_id = $1 AND NOT deleted",
            )
            .bind(&story_id.to_bytes()[..])
            .bind(ended)
            .fetch_optional(&mut *conn)
            .await?;
            let Some((ended, withheld, envelope, signer, record, manifest_id)) = row else {
                return Ok(None);
            };
            let mut manifest = None;
            if let Some(id) = manifest_id.as_deref().map(content_id_from_db).transpose()? {
                let receipts = self.manifests.manifests(conn, &[id]).await?;
                let delisted = self.manifests.delisted(conn, &[id]).await?;
                manifest = receipts.into_iter().find_map(|(_, receipt)| {
                    Some(HeldManifest {
                        envelope: receipt.envelope?,
                        signer_key_id: receipt.signer,
                        delisted: delisted.iter().map(|(_, object)| *object).collect(),
                    })
                });
            }
            Ok(Some(HeldStory {
                standing: match (ended, withheld) {
                    (true, _) => StoryStanding::Ended,
                    (false, true) => StoryStanding::Withheld,
                    (false, false) => StoryStanding::Live,
                },
                media_key_id: media_key_of(&record)?,
                envelope,
                record,
                signer_key_id: key_id_from_db(&signer)?,
                manifest,
            }))
        })
    }

    fn withhold<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let ended = ended_by(self.directory.peek_hub_clock(conn).await?)?;
            let withheld = sqlx::query(
                "UPDATE stories.stories SET withheld_by = coalesce(withheld_by, $2)
                 WHERE story_id = $1 AND NOT deleted AND published_at > $3",
            )
            .bind(&story_id.to_bytes()[..])
            .bind(&case_id[..])
            .bind(ended)
            .execute(&mut *conn)
            .await?;
            Ok(withheld.rows_affected() > 0)
        })
    }

    fn lift<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            sqlx::query(
                "UPDATE stories.stories SET withheld_by = NULL
                 WHERE story_id = $1 AND withheld_by = $2",
            )
            .bind(&story_id.to_bytes()[..])
            .bind(&case_id[..])
            .execute(&mut *conn)
            .await?;
            Ok(())
        })
    }
}
