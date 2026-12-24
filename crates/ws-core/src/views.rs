//! What the posts and the stories module share to count views: the bodies of
//! their routes, the memory that keeps one device from counting twice, and the
//! views that wait to be written.
//!
//! The hub adds one to a number and stores nothing about who looked. The
//! memory of the devices is the one place that joins one with what it saw. It
//! holds a keyed hash of the two for [`VIEW_MEMORY`], never leaves the process,
//! and is gone with it.
//!
//! A report writes nothing itself. Its signature leaves a row with the device
//! key and the time, so a number that changed in the next transaction would
//! name the device, in the row versions and in the write-ahead log. The views of
//! all reports go into [`WaitingViews`], and the hub writes them together.

use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::hash::BuildHasher;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_protocol::{ContentId, KeyId};

use crate::SignedRequest;

/// How many posts or stories one request reports or asks about at most.
pub const MAX_VIEW_IDS: usize = 50;

/// How long a second view of the same content by the same device adds nothing.
pub const VIEW_MEMORY: Duration = Duration::from_secs(600);

/// How long the hub collects views before it writes them. What a hub that
/// crashes loses at most.
pub const VIEW_WRITE_INTERVAL: Duration = Duration::from_secs(30);

/// How many views [`RecentViews`] remembers at most. Beyond that it forgets
/// the oldest first, which then count again.
const MAX_REMEMBERED: usize = 500_000;

/// The posts or the stories that somebody saw on this device.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SeenContent {
    /// 1 to 50 ids, each 66 lowercase hex digits.
    #[schema(min_items = 1, max_items = 50)]
    pub ids: Vec<String>,
}

/// How often some of the caller's posts or stories were viewed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ViewCounts {
    /// One entry for each id of the request that names a post or a story of
    /// the caller, in the order of the request.
    pub counts: Vec<ViewCount>,
}

/// How often one post or story was viewed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ViewCount {
    /// The id of the post or the story, 66 lowercase hex digits.
    pub id: String,
    /// Its views, not its viewers: somebody who comes back later counts again.
    pub views: u64,
}

impl ViewCounts {
    /// The answer to a request for `ids`, of which the hub `found` some.
    pub fn new(ids: &[ContentId], found: &[(ContentId, u64)]) -> Self {
        let count = |id: &ContentId| {
            let (_, views) = found.iter().find(|(found, _)| found == id)?;
            Some(ViewCount {
                id: id.to_text(),
                views: *views,
            })
        };
        Self {
            counts: ids.iter().filter_map(count).collect(),
        }
    }
}

/// The ids that a report names in its body. `None` for a body that is no
/// [`SeenContent`] and for a request with a query.
pub fn seen_ids(signed: &SignedRequest) -> Option<Vec<ContentId>> {
    let seen: SeenContent = serde_json::from_slice(signed.body()).ok()?;
    let ids = view_ids(seen.ids.iter().map(String::as_str))?;
    signed.query_pairs().is_empty().then_some(ids)
}

/// The ids that a question for views names in `ids`, separated by commas.
/// `None` without it, for any other parameter but `organisation`, which
/// [`reading_account`](crate::reading_account) checks, and for a body.
pub fn asked_ids(signed: &SignedRequest) -> Option<Vec<ContentId>> {
    let pairs = signed.query_pairs();
    let known = |(name, _): &(Vec<u8>, Vec<u8>)| name == b"ids" || name == b"organisation";
    let mut lists = signed.query_values(b"ids");
    let (Some(ids), None) = (lists.next(), lists.next()) else {
        return None;
    };
    let ids = view_ids(std::str::from_utf8(ids).ok()?.split(','))?;
    (pairs.iter().all(known) && signed.body().is_empty()).then_some(ids)
}

/// 1 to [`MAX_VIEW_IDS`] ids, each once however often it is named. `None` for
/// any other number and for an id that does not parse.
fn view_ids<'a>(ids: impl IntoIterator<Item = &'a str>) -> Option<Vec<ContentId>> {
    let mut parsed = Vec::new();
    for (index, id) in ids.into_iter().enumerate() {
        let id = ContentId::from_text(id).ok()?;
        if index >= MAX_VIEW_IDS {
            return None;
        }
        if !parsed.contains(&id) {
            parsed.push(id);
        }
    }
    (!parsed.is_empty()).then_some(parsed)
}

/// Which device saw which content in the last [`VIEW_MEMORY`]. One lives in
/// each [`AppState`](crate::AppState), so each process of a hub has its own.
pub struct RecentViews {
    started: Instant,
    hasher: RandomState,
    seen: Mutex<Seen>,
}

#[derive(Default)]
struct Seen {
    hashes: HashSet<u64>,
    /// The same hashes with the time each came, oldest first.
    by_age: VecDeque<(Duration, u64)>,
}

impl RecentViews {
    /// An empty memory.
    pub(crate) fn new() -> Self {
        Self {
            started: Instant::now(),
            hasher: RandomState::new(),
            seen: Mutex::default(),
        }
    }

    /// Those of `ids` that `device` did not see before in the last
    /// [`VIEW_MEMORY`], and remembers them.
    pub fn first(&self, device: KeyId, ids: Vec<ContentId>) -> Vec<ContentId> {
        self.first_at(device, ids, self.started.elapsed(), MAX_REMEMBERED)
    }

    fn first_at(
        &self,
        device: KeyId,
        mut ids: Vec<ContentId>,
        now: Duration,
        most: usize,
    ) -> Vec<ContentId> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        while let Some(&(at, hash)) = seen.by_age.front()
            && now.saturating_sub(at) >= VIEW_MEMORY
        {
            seen.by_age.pop_front();
            seen.hashes.remove(&hash);
        }
        ids.retain(|id| {
            let hash = self.hasher.hash_one((device, id));
            if !seen.hashes.insert(hash) {
                return false;
            }
            seen.by_age.push_back((now, hash));
            if seen.by_age.len() > most
                && let Some((_, oldest)) = seen.by_age.pop_front()
            {
                seen.hashes.remove(&oldest);
            }
            true
        });
        ids
    }
}

/// The views the hub counted and did not write yet: how many of each post, or
/// of each story, and not whose. [`AppState`](crate::AppState) holds one for
/// posts and one for stories.
#[derive(Default)]
pub struct WaitingViews(Mutex<BTreeMap<ContentId, i64>>);

impl WaitingViews {
    /// Adds a view to each of `ids`.
    pub fn add(&self, ids: Vec<ContentId>) {
        let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for id in ids {
            let views = waiting.entry(id).or_default();
            *views = views.saturating_add(1);
        }
    }

    /// Takes all of them out, for the one transaction that writes them, in the
    /// order of the ids and so not in the order in which they came.
    pub fn take(&self) -> BTreeMap<ContentId, i64> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_counts_once_until_its_view_is_forgotten() {
        let memory = RecentViews::new();
        let (phone, laptop) = (KeyId::from_bytes([1; 32]), KeyId::from_bytes([2; 32]));
        let [a, b, c] = [b"a", b"b", b"c"].map(|text| ContentId::of(text));
        let at = |device, ids: &[ContentId], secs| {
            memory.first_at(device, ids.to_vec(), Duration::from_secs(secs), 3)
        };
        assert_eq!(at(phone, &[a, b], 0), [a, b]);
        assert_eq!(at(phone, &[a, b], 599), []);
        assert_eq!(at(laptop, &[a], 599), [a]);
        assert_eq!(at(phone, &[a], 600), [a]);
        // The memory holds three: the laptop's view of a goes first.
        assert_eq!(at(phone, &[b, c], 601), [b, c]);
        assert_eq!(at(laptop, &[a], 602), [a]);
    }

    #[test]
    fn a_request_names_1_to_50_ids() {
        let ids: Vec<String> = (0..51u8).map(|n| ContentId::of(&[n]).to_text()).collect();
        let parsed = |ids: &[String]| view_ids(ids.iter().map(String::as_str)).map(|ids| ids.len());
        assert_eq!(parsed(&ids[..50]), Some(50));
        assert_eq!(parsed(&ids), None);
        assert_eq!(parsed(&[]), None);
        assert_eq!(parsed(&[ids[0].clone(), ids[0].clone()]), Some(1));
        assert_eq!(parsed(&[ids[0].to_uppercase()]), None);
    }
}
