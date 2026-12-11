//! The events the module publishes through the outbox of `ws-core`.
//!
//! Each change of a profile publishes exactly one event, in the same
//! transaction as the change, so the event exists if and only if the
//! change does. A request that changes nothing publishes nothing.
//!
//! Account ids are 32 lowercase hex digits. `at` is the module clock
//! reading the change was recorded at, in seconds since the Unix epoch.
//! The payloads name what changed, not the new values: a subscriber that
//! needs a value reads it from the public routes, so no event carries more
//! than the profile shows.

use serde::{Deserialize, Serialize};
use ws_core::Event;

/// `profiles.profile_created`: an account created its profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileCreated {
    /// The account.
    pub account: String,
    /// The profile's handle.
    pub handle: String,
    /// When.
    pub at: u64,
}

impl Event for ProfileCreated {
    const TOPIC: &'static str = "profiles.profile_created";
}

/// A field of a profile, as named in events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileField {
    /// The handle.
    Handle,
    /// The display name.
    DisplayName,
    /// The bio.
    Bio,
}

/// `profiles.profile_updated`: an account changed its profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileUpdated {
    /// The account.
    pub account: String,
    /// The fields that changed, in the order handle, display name, bio.
    pub changed: Vec<ProfileField>,
    /// The handle before the change, if the handle changed.
    pub old_handle: Option<String>,
    /// The handle after the change, if the handle changed.
    pub new_handle: Option<String>,
    /// When.
    pub at: u64,
}

impl Event for ProfileUpdated {
    const TOPIC: &'static str = "profiles.profile_updated";
}

/// `profiles.profile_deleted`: an account deleted its profile. Its handle
/// is now held for the account for 30 days.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileDeleted {
    /// The account.
    pub account: String,
    /// The handle the profile had.
    pub handle: String,
    /// When.
    pub at: u64,
}

impl Event for ProfileDeleted {
    const TOPIC: &'static str = "profiles.profile_deleted";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_are_valid_and_payloads_have_their_documented_shape() {
        for topic in [
            ProfileCreated::TOPIC,
            ProfileUpdated::TOPIC,
            ProfileDeleted::TOPIC,
        ] {
            assert!(ws_core::validate_topic(topic).is_ok(), "{topic}");
        }
        let updated = ProfileUpdated {
            account: "ab".repeat(16),
            changed: vec![ProfileField::Handle, ProfileField::DisplayName],
            old_handle: Some("old.fern".to_owned()),
            new_handle: Some("new.fern".to_owned()),
            at: 7,
        };
        assert_eq!(
            serde_json::to_value(&updated).unwrap_or_default(),
            serde_json::json!({
                "account": "ab".repeat(16),
                "changed": ["handle", "display_name"],
                "old_handle": "old.fern",
                "new_handle": "new.fern",
                "at": 7,
            })
        );
    }
}
