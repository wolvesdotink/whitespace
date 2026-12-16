//! The events the module publishes through the outbox of `ws-core`.
//!
//! A registration and a deletion each publish exactly one event, in the
//! same transaction as the change, so the event exists if and only if the
//! change does. A retry that returns the first receipt, a second deletion,
//! and a refused or failed request publish nothing.
//!
//! Every payload names the manifest and its account and nothing else: the
//! manifest id as 66 lowercase hex digits, the account as 32.
//!
//! | Topic | Payload |
//! |---|---|
//! | `media.manifest_registered` | `manifest_id`, `account` |
//! | `media.manifest_deleted` | `manifest_id`, `account` |

use serde::{Deserialize, Serialize};
use ws_core::Event;
use ws_protocol::AccountId;

/// The account of a payload, 32 lowercase hex digits.
fn account(text: &str) -> Vec<AccountId> {
    crate::text::parse_hex::<16>(text.as_bytes())
        .map(AccountId::from_bytes)
        .into_iter()
        .collect()
}

/// `media.manifest_registered`: the hub accepted a manifest of `account`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestRegistered {
    /// The manifest id.
    pub manifest_id: String,
    /// The account the manifest names.
    pub account: String,
}

impl Event for ManifestRegistered {
    const TOPIC: &'static str = "media.manifest_registered";

    fn accounts(&self) -> Vec<AccountId> {
        account(&self.account)
    }
}

/// `media.manifest_deleted`: `account` deleted its manifest. The manifest
/// id is never accepted again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestDeleted {
    /// The manifest id.
    pub manifest_id: String,
    /// The account of the manifest.
    pub account: String,
}

impl Event for ManifestDeleted {
    const TOPIC: &'static str = "media.manifest_deleted";

    fn accounts(&self) -> Vec<AccountId> {
        account(&self.account)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_are_valid_and_payloads_name_the_manifest_and_account_only() {
        for topic in [ManifestRegistered::TOPIC, ManifestDeleted::TOPIC] {
            assert!(ws_core::validate_topic(topic).is_ok(), "{topic}");
        }
        let (manifest_id, account) = ("01".repeat(33), "ab".repeat(16));
        let expected = serde_json::json!({"manifest_id": manifest_id, "account": account});
        let registered = ManifestRegistered {
            manifest_id: manifest_id.clone(),
            account: account.clone(),
        };
        assert_eq!(
            serde_json::to_value(registered).ok(),
            Some(expected.clone())
        );
        let deleted = ManifestDeleted {
            manifest_id,
            account,
        };
        assert_eq!(serde_json::to_value(&deleted).ok(), Some(expected));
        // The outbox records the account next to each event, so an account
        // deletion removes them.
        let id = AccountId::from_bytes([0xab; 16]);
        assert_eq!(deleted.accounts(), vec![id]);
        assert_eq!(
            ManifestRegistered {
                manifest_id: deleted.manifest_id.clone(),
                account: deleted.account.clone(),
            }
            .accounts(),
            vec![id]
        );
    }
}
