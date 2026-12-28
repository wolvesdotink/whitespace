//! The events about published content that other modules consume.
//!
//! [`PostDeleted`] lives here, like [`AccountDeleted`](crate::AccountDeleted),
//! so that a module that keeps records about posts, such as the likes of
//! the social module, can subscribe to it without depending on the posts
//! module, [`StoryEnded`] for the same of a story, [`PostCollected`],
//! [`TakenOffPage`] and [`StoryMentionChanged`] so that the notifications module
//! tells an author of a collection and of a page that took something off, and
//! follows whom a story mentions, and [`ManifestReleased`]
//! so that the media module learns what the posts and the stories module gave
//! up.

use serde::{Deserialize, Serialize};
use ws_protocol::{AccountId, ContentId};

use crate::{Event, PageKind};

/// `posts.post_deleted`: `account` deleted its post `post_id`. The post id
/// is never published again.
///
/// The posts module publishes it in the transaction that deletes the post,
/// so the event exists if and only if the deletion does. It names the post
/// and its account and nothing else. An account deletion removes an
/// account's posts without this event: a module that keeps records about
/// posts removes those of a deleted account's posts in its handler of
/// [`AccountDeleted`](crate::AccountDeleted).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostDeleted {
    /// The post id, as 66 lowercase hex digits.
    pub post_id: String,
    /// The account of the post, as 32 lowercase hex digits.
    pub account: String,
}

impl PostDeleted {
    /// The deleted post, or `None` if the payload does not hold a post id.
    pub fn post(&self) -> Option<ContentId> {
        ContentId::from_text(&self.post_id).ok()
    }
}

impl Event for PostDeleted {
    const TOPIC: &'static str = "posts.post_deleted";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `posts.post_collected`: staff chose the post `post_id` of `account` for a
/// collection in Explore, also once more after they took it out.
///
/// The posts module publishes it in the transaction that puts the post in. It
/// names no collection: the author reads which one at
/// `GET /posts/collections/mine`, as it stands then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostCollected {
    /// The post id, as 66 lowercase hex digits.
    pub post_id: String,
    /// The account of the post, as 32 lowercase hex digits.
    pub account: String,
}

impl Event for PostCollected {
    const TOPIC: &'static str = "posts.post_collected";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `posts.taken_off_page`: an owner or admin of `page` took the post or story
/// `content_id` of `account` off it.
///
/// The posts and the stories module publish it in the transaction that does so.
/// They publish none if the author did it and none for the deletion of a page. It
/// does not say who did it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakenOffPage {
    /// The id of the post or story, as 66 lowercase hex digits.
    pub content_id: String,
    /// Whether it is a story.
    pub is_story: bool,
    /// The account of its author, as 32 lowercase hex digits.
    pub account: String,
    /// The page, as 32 lowercase hex digits.
    pub page: String,
    /// What the page is of.
    pub of: PageKind,
}

impl Event for TakenOffPage {
    const TOPIC: &'static str = "posts.taken_off_page";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `stories.story_ended`: the story `story_id` of `account` reached its end, its
/// author deleted it, or the project it was in is gone. It shows nowhere again,
/// and its id is never published again.
///
/// The stories module publishes it in the transaction that takes the story away
/// or finds that it ended, which is up to a round of its task after the end. It
/// can publish it more than once for one story. An account deletion publishes
/// none, as for [`PostDeleted`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryEnded {
    /// The story id, as 66 lowercase hex digits.
    pub story_id: String,
    /// The account of the story, as 32 lowercase hex digits.
    pub account: String,
}

impl StoryEnded {
    /// The story, or `None` if the payload does not hold a story id.
    pub fn story(&self) -> Option<ContentId> {
        ContentId::from_text(&self.story_id).ok()
    }
}

impl Event for StoryEnded {
    const TOPIC: &'static str = "stories.story_ended";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `stories.mention_changed`: the story `story_id` mentions somebody since it was
/// published, or mentions nobody any more, because the person took their name
/// out, a block began or one of the two accounts was deleted.
///
/// It says neither which nor whom: the outbox keeps an event after its delivery,
/// and the hub forgets the name. A handler asks
/// [`PublishedStories::lock_mentioned`](crate::PublishedStories::lock_mentioned)
/// for what holds now, so the order of two deliveries changes nothing. A story
/// that ends publishes [`StoryEnded`] instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryMentionChanged {
    /// The story id, as 66 lowercase hex digits.
    pub story_id: String,
}

impl StoryMentionChanged {
    /// The story, or `None` if the payload does not hold a story id.
    pub fn story(&self) -> Option<ContentId> {
        ContentId::from_text(&self.story_id).ok()
    }
}

impl Event for StoryMentionChanged {
    const TOPIC: &'static str = "stories.mention_changed";

    fn accounts(&self) -> Vec<AccountId> {
        Vec::new()
    }
}

/// `media.manifest_released`: a post or a story of `account` that names the
/// manifest `manifest_id` was deleted or withheld, or is served again after
/// a removal.
///
/// The module that owns the content publishes it in the transaction that does
/// so. The media module then asks [`ManifestUsers`](crate::ManifestUsers) who
/// still needs the manifest, and deletes, keeps or serves it. An account
/// deletion publishes none: the media module erases the account's manifests
/// in its own handler.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestReleased {
    /// The manifest id, as 66 lowercase hex digits.
    pub manifest_id: String,
    /// The account of the content, as 32 lowercase hex digits.
    pub account: String,
}

impl ManifestReleased {
    /// The account and the manifest, or `None` if the payload does not hold
    /// both.
    pub fn ids(&self) -> Option<(AccountId, ContentId)> {
        crate::usage::parse_account(&self.account).zip(ContentId::from_text(&self.manifest_id).ok())
    }
}

impl Event for ManifestReleased {
    const TOPIC: &'static str = "media.manifest_released";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_payload_names_the_post_and_its_account_only() {
        assert!(crate::validate_topic(PostDeleted::TOPIC).is_ok());
        let post = ContentId::of(b"a post");
        let event = PostDeleted {
            post_id: post.to_text(),
            account: "ab".repeat(16),
        };
        assert_eq!(
            serde_json::to_value(&event).ok(),
            Some(serde_json::json!({"post_id": post.to_text(), "account": "ab".repeat(16)}))
        );
        assert_eq!(event.post(), Some(post));
        assert_eq!(
            event.accounts(),
            [AccountId::from_bytes([0xab; 16])].to_vec()
        );
        let bad = PostDeleted {
            post_id: "01".to_owned(),
            account: "nope".to_owned(),
        };
        assert_eq!(bad.post(), None);
        assert!(bad.accounts().is_empty());
    }
}
