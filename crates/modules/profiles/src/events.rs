//! The events the module publishes through the outbox of `ws-core`.
//!
//! Each change of a profile publishes exactly one event, in the same
//! transaction as the change, so the event exists if and only if the
//! change does. A request that changes nothing publishes nothing.
//!
//! The payloads are the contract with subscribers, and they carry no more
//! than the public routes show at the moment of the change:
//!
//! | Topic | Payload |
//! |---|---|
//! | `profiles.profile_created` | `account`, `handle`, `changed` |
//! | `profiles.profile_updated` | `account`, `handle`, `changed` |
//! | `profiles.profile_deleted` | `account` |
//!
//! `account` is 32 lowercase hex digits. `handle` is the profile's handle
//! after the change, which the public routes show. `changed` names the
//! fields that changed, in the order `handle`, `display_name`, `bio`: for
//! a created profile, every field it has. The topic says the kind of
//! change. No payload names a handle the account gave up, and the deletion
//! event names no handle at all: a held handle answers 404 to everyone,
//! and an event must not keep the link between an account and a handle
//! the profile no longer shows. Nor does a payload carry the new values
//! of the display name or bio, or the time: a subscriber that needs a
//! value reads it from the public routes, and the outbox records when the
//! event happened.

use serde::{Deserialize, Serialize};
use ws_core::Event;
use ws_protocol::AccountId;

use crate::text::parse_account;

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

/// `profiles.profile_created`: an account created its profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileCreated {
    /// The account.
    pub account: String,
    /// The profile's handle.
    pub handle: String,
    /// The fields the profile has, in the order handle, display name, bio.
    pub changed: Vec<ProfileField>,
}

impl Event for ProfileCreated {
    const TOPIC: &'static str = "profiles.profile_created";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// `profiles.profile_updated`: an account changed its profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileUpdated {
    /// The account.
    pub account: String,
    /// The profile's handle after the change. Never the handle before it.
    pub handle: String,
    /// The fields that changed, in the order handle, display name, bio.
    pub changed: Vec<ProfileField>,
}

impl Event for ProfileUpdated {
    const TOPIC: &'static str = "profiles.profile_updated";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// `profiles.profile_deleted`: an account deleted its profile. It names
/// no handle: the handle is now held for the account, and a held handle
/// shows nothing to anyone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileDeleted {
    /// The account.
    pub account: String,
}

impl Event for ProfileDeleted {
    const TOPIC: &'static str = "profiles.profile_deleted";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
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
        let account = "ab".repeat(16);
        let created = ProfileCreated {
            account: account.clone(),
            handle: "new.fern".to_owned(),
            changed: vec![ProfileField::Handle, ProfileField::DisplayName],
        };
        let updated = ProfileUpdated {
            account: account.clone(),
            handle: "new.fern".to_owned(),
            changed: vec![ProfileField::Handle, ProfileField::Bio],
        };
        let deleted = ProfileDeleted {
            account: account.clone(),
        };
        let json = |value: serde_json::Result<serde_json::Value>| value.unwrap_or_default();
        assert_eq!(
            json(serde_json::to_value(&created)),
            serde_json::json!({
                "account": account,
                "handle": "new.fern",
                "changed": ["handle", "display_name"],
            })
        );
        assert_eq!(
            json(serde_json::to_value(&updated)),
            serde_json::json!({
                "account": account,
                "handle": "new.fern",
                "changed": ["handle", "bio"],
            })
        );
        assert_eq!(
            json(serde_json::to_value(&deleted)),
            serde_json::json!({"account": account})
        );
    }
}
