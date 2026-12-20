//! The event of the moderation module that the modules serving content
//! consume.
//!
//! [`PostRemoved`] lives here, like [`PostDeleted`](crate::PostDeleted),
//! so that the posts module can subscribe to it without depending on the
//! moderation module.

use serde::{Deserialize, Serialize};
use ws_protocol::{AccountId, ContentId};

use crate::Event;

/// `moderation.post_removed`: a moderator decided in the case `case_id`
/// that the post `post_id` of `account` is no longer shown.
///
/// The moderation module publishes it in the transaction that records the
/// decision and withholds the post through
/// [`PublishedPosts::withhold`](crate::PublishedPosts::withhold), so the
/// event exists if and only if a decision withheld a post. When
/// `delist_media` is set, the decision also put every object of the
/// post's manifest on the hub's delist list through
/// [`MediaDelisting`](crate::MediaDelisting), and the media module tells
/// its hosted provider of every listed object it has not told yet
/// (section 16 of `docs/protocol/storage.md`).
/// The posts module's handler withholds the post for an event that a hub
/// of an earlier version published without withholding it, and changes
/// nothing for the others.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostRemoved {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The post id, as 66 lowercase hex digits.
    pub post_id: String,
    /// The account of the post, as 32 lowercase hex digits.
    pub account: String,
    /// Whether the moderator chose to delist the post's media: only for a
    /// removal on the ground `illegal`. Absent in events stored before
    /// the choice existed, which is false.
    #[serde(default)]
    pub delist_media: bool,
}

impl PostRemoved {
    /// The removed post, or `None` if the payload does not hold a post id.
    pub fn post(&self) -> Option<ContentId> {
        ContentId::from_text(&self.post_id).ok()
    }

    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        // 16 bytes in 32 hex digits, the form of an account id.
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for PostRemoved {
    const TOPIC: &'static str = "moderation.post_removed";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}
