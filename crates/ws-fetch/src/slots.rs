//! The slot rule: how many fetches run at once, in total and per node.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

use crate::request::{FetchError, after, within};

/// How long a request waits for a slot. Below the connect timeout, so a
/// full hub refuses a fetch sooner than a dead node does.
const SLOT_WAIT: Duration = Duration::from_secs(5);

/// The slots of the hub's fetches: a bound on all of them and one on the
/// fetches from one node, by its DNS name, so that a slow node cannot take
/// every slot.
pub struct Slots {
    total: Arc<Semaphore>,
    per_node: NonZeroU32,
    nodes: Nodes,
}

/// The nodes that a fetch holds or waits for. A node is forgotten with its
/// last fetch.
type Nodes = Arc<Mutex<HashMap<String, Node>>>;

struct Node {
    slots: Arc<Semaphore>,
    /// The [`NodeRef`]s of this node.
    refs: usize,
}

fn lock(nodes: &Nodes) -> MutexGuard<'_, HashMap<String, Node>> {
    nodes.lock().unwrap_or_else(PoisonError::into_inner)
}

fn semaphore(slots: NonZeroU32) -> Arc<Semaphore> {
    let slots = usize::try_from(slots.get()).unwrap_or(Semaphore::MAX_PERMITS);
    Arc::new(Semaphore::new(slots.min(Semaphore::MAX_PERMITS)))
}

impl Slots {
    /// Slots for `total` fetches at once, `per_node` of them from one node.
    pub fn new(total: NonZeroU32, per_node: NonZeroU32) -> Self {
        Self {
            total: semaphore(total),
            per_node,
            nodes: Nodes::default(),
        }
    }

    /// Waits for a slot for the node `name`, at most [`SLOT_WAIT`] and not
    /// past `deadline`.
    pub(crate) async fn acquire(
        &self,
        name: &str,
        deadline: Instant,
    ) -> Result<SlotGuard, FetchError> {
        let end = after(SLOT_WAIT);
        let (node, slots) = NodeRef::new(&self.nodes, name, self.per_node);
        let mut permits = Vec::with_capacity(2);
        // The node's slot first: a fetch that waits for its node must not
        // hold one of the total.
        for semaphore in [slots, Arc::clone(&self.total)] {
            let permit = within(semaphore.acquire_owned(), end, deadline, FetchError::NoSlot)
                .await?
                .map_err(|_| FetchError::NoSlot)?;
            permits.push(permit);
        }
        Ok(SlotGuard {
            _permits: permits,
            _node: node,
        })
    }
}

/// Keeps a node in the map while a fetch holds or waits for its slots,
/// also when the fetch is dropped while it waits.
struct NodeRef {
    name: String,
    nodes: Nodes,
}

impl NodeRef {
    fn new(nodes: &Nodes, name: &str, per_node: NonZeroU32) -> (Self, Arc<Semaphore>) {
        let mut map = lock(nodes);
        let node = map.entry(name.to_owned()).or_insert_with(|| Node {
            slots: semaphore(per_node),
            refs: 0,
        });
        node.refs = node.refs.saturating_add(1);
        let slots = Arc::clone(&node.slots);
        let nodes = Arc::clone(nodes);
        let name = name.to_owned();
        (Self { name, nodes }, slots)
    }
}

impl Drop for NodeRef {
    fn drop(&mut self) {
        let mut map = lock(&self.nodes);
        if let Some(node) = map.get_mut(&self.name) {
            node.refs = node.refs.saturating_sub(1);
            if node.refs == 0 {
                map.remove(&self.name);
            }
        }
    }
}

/// A slot. Dropping it frees the slot.
pub(crate) struct SlotGuard {
    _permits: Vec<OwnedSemaphorePermit>,
    _node: NodeRef,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slots(total: u32, per_node: u32) -> Slots {
        Slots::new(total.try_into().unwrap(), per_node.try_into().unwrap())
    }

    /// The error of a fetch that finds no slot for `name`, with time left
    /// after the slot wait and without.
    async fn refusals(slots: &Slots, name: &str) -> [Option<FetchError>; 2] {
        [
            slots.acquire(name, after(2 * SLOT_WAIT)).await.err(),
            slots.acquire(name, after(SLOT_WAIT / 2)).await.err(),
        ]
    }

    #[tokio::test(start_paused = true)]
    async fn one_node_and_all_nodes_are_bounded() {
        let slots = slots(2, 1);
        let far = after(Duration::from_secs(600));
        let full = [Some(FetchError::NoSlot), Some(FetchError::Deadline)];

        let a = slots.acquire("a.example.com", far).await;
        assert_eq!(refusals(&slots, "a.example.com").await, full, "one node");
        let b = slots.acquire("b.example.com", far).await;
        assert!(b.is_ok(), "a full node keeps no other node out");
        assert_eq!(refusals(&slots, "c.example.com").await, full, "in total");
        drop(a);
        assert!(slots.acquire("a.example.com", far).await.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn a_fetch_dropped_while_it_waits_leaves_nothing() {
        let slots = slots(1, 1);
        let far = after(Duration::from_secs(600));
        let held = slots.acquire("a.example.com", far).await;
        for name in ["a.example.com", "b.example.com"] {
            let wait = tokio::time::timeout(SLOT_WAIT / 2, slots.acquire(name, far)).await;
            assert!(wait.is_err(), "{name} did not wait");
        }
        drop(held);
        assert!(lock(&slots.nodes).is_empty());
        assert_eq!(slots.total.available_permits(), 1);
    }
}
