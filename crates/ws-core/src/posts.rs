//! The events about published content that other modules consume.
//!
//! [`PostDeleted`] lives here, like [`AccountDeleted`](crate::AccountDeleted),
//! so that a module that keeps records about posts, such as the likes of
//! the social module, can subscribe to it without depending on the posts
//! module, and [`ManifestReleased`] so that the media module learns what
//! the posts and the stories module gave up.

use serde::{Deserialize, Serialize};
use ws_protocol::{AccountId, ContentId};

use crate::Event;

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
