//! The rate limit layer of the hub.
//!
//! Every route belongs to a [`LimitClass`] that its module declares with
//! [`ws_core::limited`]. Each class has a budget per client and, for
//! classes whose routes verify a signature for an account, one per
//! account, with the numbers of [`RateLimits`].
//!
//! - The client budget is checked by [`limit`], the middleware, before the
//!   body is read and before any signature is verified, so that a flood of
//!   requests that do not verify is refused for the price of a table
//!   lookup. The client is the address of [`client_key`]: the peer of the
//!   connection, or the address the trusted proxies name. An IPv6 client
//!   counts against its /64, its /56 and its /48, each with a budget of
//!   its own, see [`ClientKey::with_groups`].
//! - The account budget is checked by [`ws_core::SignedRequest`] once the
//!   signature verified, through the [`AccountLimit`] the middleware puts
//!   into the request. A request that does not verify spends nothing of
//!   the account it names. A route that takes
//!   [`ws_core::UnspentSignedRequest`] checks the budget without spending
//!   before its costly work, and spends it once it knows it serves the
//!   request. An account spends at most one part in [`GROUP_PARTS`] of its
//!   [`LimitClass::MessageSend`] budget on one encrypted group.
//! - What an account puts into the queues of encrypted groups, as messages,
//!   commits and new groups, also spends its size, see
//!   [`RateLimits::messaging`].
//!
//! Each budget is a GCRA bucket (the generic cell rate algorithm, a token
//! bucket that stores one time per key), see [`Quota`]. The state lives in
//! memory only, in three tables of about [`RateLimits::max_keys`] keys each,
//! each split into shards, see [`Shards`] and [`Table`]. No key is ever
//! logged, stored or counted elsewhere: an address or an account id used
//! for limiting never leaves the table. The limits are per process.

use std::collections::hash_map::RandomState;
use std::collections::{BTreeSet, HashMap};
use std::hash::{BuildHasher, Hash};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use axum::RequestExt;
use axum::extract::{ConnectInfo, MatchedPath, RawPathParams, Request, State};
use axum::http::{HeaderMap, Method};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tracing::debug;
use utoipa::openapi::OpenApi as OpenApiDocument;
use ws_core::{AccountLimit, LimitClass, MAX_LISTED_ACCOUNTS, OpenToSuspended, RateLimited};
use ws_protocol::{AccountId, KeyId};

use crate::config::{Quota, RateLimits};

/// A monotonic clock: the time since some fixed point, never going back.
pub trait Clock: Send + Sync + 'static {
    /// The time since the clock's fixed point.
    fn now(&self) -> Duration;
}

/// The process's monotonic clock, counted from when it was made.
#[derive(Debug, Clone, Copy)]
pub struct SystemClock {
    start: Instant,
}

impl SystemClock {
    /// A clock that starts now.
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.start.elapsed()
    }
}

/// A clock that moves only when told to, for tests.
#[derive(Debug, Clone, Default)]
pub struct ManualClock(Arc<AtomicU64>);

impl ManualClock {
    /// A clock at zero.
    pub fn new() -> Self {
        Self::default()
    }

    /// Moves the clock forward by `by`.
    pub fn advance(&self, by: Duration) {
        let nanos = u64::try_from(by.as_nanos()).unwrap_or(u64::MAX);
        self.0.fetch_add(nanos, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Duration {
        Duration::from_nanos(self.0.load(Ordering::SeqCst))
    }
}

/// One step of GCRA by `cost` requests for a key whose theoretical arrival time is `tat`
/// (`None` for a key with no state, which is the same as a full bucket).
///
/// All times are nanoseconds of the monotonic clock. Returns the new
/// theoretical arrival time for an admitted request, or how long the
/// client must wait for a refused one, which leaves the state as it was. A
/// cost above the burst is always refused.
///
/// The quota allows a burst of `burst` requests and one more every
/// `interval`. A request at `now` is admitted when the bucket, after
/// adding it, holds no more than `burst` requests' worth of time.
pub fn gcra(tat: Option<u64>, now: u64, quota: &Quota, cost: u32) -> Result<u64, u64> {
    let tolerance = quota.tolerance_nanos();
    let interval = quota.interval_nanos().saturating_mul(cost.into());
    let next = tat.unwrap_or(now).max(now).saturating_add(interval);
    // `next` is at least `now`. A debt within the tolerance is admitted.
    match next
        .checked_sub(now)
        .map(|debt| debt.checked_sub(tolerance))
    {
        Some(None | Some(0)) => Ok(next),
        Some(Some(wait)) => Err(wait),
        // Cannot happen; refusing is the safe answer.
        None => Err(interval),
    }
}

/// The most entries with a full bucket one call drops, so that the work
/// under the lock stays small after an idle period. Entries left over are
/// dropped by later calls, and until then they change no answer.
pub const MAX_DROPS_PER_CALL: usize = 64;

/// The state of one budget table: for each key, the theoretical arrival
/// time of its next request, at most `capacity` keys.
///
/// A key whose time has passed holds a full bucket, the same as no entry,
/// so every call first drops up to [`MAX_DROPS_PER_CALL`] of those
/// entries, oldest first, from an index ordered by time. Dropping them
/// changes no answer.
///
/// When the table is full of keys that still owe time, a new key evicts
/// the key that owes the least, the one closest to a full bucket. That
/// key loses at most the debt of the least indebted key in the table. So
/// to get their own key evicted early, an attacker must keep `capacity`
/// other keys more indebted than their own at the same time, which needs
/// that many clients or accounts sending at their limits. With that many
/// they could spread their requests over them anyway. A call that brings
/// several new keys, such as the /64, /56 and /48 of a new IPv6 client,
/// does not evict a key it inserted itself while the table holds another.
///
/// Its `Debug` output shows only how many keys it holds, never a key.
pub struct Table<K> {
    capacity: usize,
    times: HashMap<K, u64>,
    by_time: BTreeSet<(u64, K)>,
}

impl<K: Copy + Ord + Hash> Table<K> {
    /// An empty table of at most `capacity` keys, at least 1.
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            times: HashMap::new(),
            by_time: BTreeSet::new(),
        }
    }

    /// How many keys the table holds.
    pub fn len(&self) -> usize {
        self.times.len()
    }

    /// Whether the table holds no key.
    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }

    /// Spends one request of `key`'s budget under `quota` at `now`, in
    /// nanoseconds, or returns how long to wait.
    pub fn admit(&mut self, key: K, now: u64, quota: &Quota) -> Result<(), u64> {
        self.admit_all(&[(key, *quota)], now)
    }

    /// [`Table::admit`] for what counts as `cost` requests, and as the whole
    /// burst if that is less.
    pub fn admit_cost(&mut self, key: K, now: u64, quota: &Quota, cost: u32) -> Result<(), u64> {
        self.spend(&[(key, *quota)], now, cost.min(quota.requests()))
    }

    /// Whether [`Table::admit`] would admit a request of `key` at `now`,
    /// without spending it: `Ok` or the same wait. Changes nothing.
    pub fn check(&self, key: K, now: u64, quota: &Quota) -> Result<(), u64> {
        gcra(self.times.get(&key).copied(), now, quota, 1).map(|_| ())
    }

    /// Spends one request of every key of `keys`, each under its own
    /// quota, at `now`, or none of them. A refusal returns the longest
    /// wait of the keys that refused, after which every key admits the
    /// request, and leaves every key as it was.
    pub fn admit_all(&mut self, keys: &[(K, Quota)], now: u64) -> Result<(), u64> {
        self.spend(keys, now, 1)
    }

    fn spend(&mut self, keys: &[(K, Quota)], now: u64, cost: u32) -> Result<(), u64> {
        self.drop_full(now);
        let mut wait = 0;
        let mut admitted = Vec::with_capacity(keys.len());
        for (key, quota) in keys {
            let tat = self.times.get(key).copied();
            match gcra(tat, now, quota, cost) {
                Ok(next) => admitted.push((*key, tat, next)),
                Err(more) => wait = wait.max(more),
            }
        }
        if wait > 0 {
            return Err(wait);
        }
        for (key, tat, next) in admitted {
            // A key of this call that an earlier key of it evicted is no
            // longer held, so it comes back as a new key, within capacity.
            let held = tat.is_some_and(|old| self.by_time.remove(&(old, key)));
            if !held && self.times.len() >= self.capacity {
                self.evict_one(keys);
            }
            self.times.insert(key, next);
            self.by_time.insert((next, key));
        }
        Ok(())
    }

    /// Drops up to [`MAX_DROPS_PER_CALL`] keys whose bucket is full again
    /// at `now`.
    fn drop_full(&mut self, now: u64) {
        for _ in 0..MAX_DROPS_PER_CALL {
            match self.by_time.first() {
                Some(&(time, key)) if time <= now => {
                    self.by_time.pop_first();
                    self.times.remove(&key);
                }
                _ => break,
            }
        }
    }

    /// Drops the key that owes the least time, other than the keys of
    /// `call`. Only when the table holds nothing but those does it drop
    /// the one of them that owes the least, so the table never grows past
    /// its capacity. A call of n keys looks at no more than n + 1 entries.
    fn evict_one<Q>(&mut self, call: &[(K, Q)]) {
        let victim = self
            .by_time
            .iter()
            .find(|(_, key)| !call.iter().any(|(own, _)| own == key))
            .or_else(|| self.by_time.first())
            .copied();
        if let Some(entry) = victim {
            self.by_time.remove(&entry);
            self.times.remove(&entry.1);
        }
    }
}

impl<K> std::fmt::Debug for Table<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Table")
            .field("capacity", &self.capacity)
            .field("keys", &self.times.len())
            .finish()
    }
}

/// The most shards of one table.
pub const MAX_SHARDS: usize = 32;

/// A table gets one shard for this many keys of its cap, at least one and
/// at most [`MAX_SHARDS`].
pub const KEYS_PER_SHARD: usize = 1024;

/// One budget table split into shards, each a [`Table`] behind its own
/// lock, so that requests of different clients rarely wait for each
/// other.
///
/// The shard of a key is picked by a hash with a key chosen at random when
/// the process starts, so a client cannot aim its keys at one shard. Each
/// shard holds an even share of the cap, `max_keys` divided by the number
/// of shards and rounded up, and applies the eviction rule of [`Table`]
/// among its own keys. Keys do not spread evenly: every key of one IPv6
/// /48 in one class lands in the same shard, so a single /48 that sends
/// from many /64s can make its shard evict while the whole table holds as
/// little as one shard's share of `max_keys`, a thirty-second of it with
/// [`MAX_SHARDS`] shards. The table never holds more than `max_keys`
/// rounded up to a multiple of the number of shards.
///
/// Its `Debug` output shows only the number of shards and their capacity,
/// never a key.
pub struct Shards<K> {
    tables: Box<[Mutex<Table<K>>]>,
    hasher: RandomState,
}

impl<K: Copy + Ord + Hash> Shards<K> {
    /// A table of about `max_keys` keys: one shard per
    /// [`KEYS_PER_SHARD`] keys, from 1 to [`MAX_SHARDS`].
    pub fn new(max_keys: usize) -> Self {
        let count = (max_keys / KEYS_PER_SHARD).clamp(1, MAX_SHARDS);
        let capacity = max_keys.max(1).div_ceil(count);
        Self {
            tables: (0..count)
                .map(|_| Mutex::new(Table::new(capacity)))
                .collect(),
            hasher: RandomState::new(),
        }
    }

    /// How many shards the table has.
    pub fn count(&self) -> usize {
        self.tables.len()
    }

    /// The shard of `group`, locked. Keys that must be admitted together
    /// share a group, so they share a shard.
    pub fn lock(&self, group: &impl Hash) -> MutexGuard<'_, Table<K>> {
        let hash = self.hasher.hash_one(group);
        // `new` makes 1 to MAX_SHARDS shards, so the count is not 0 and the
        // remainder is the index of a shard.
        let index = (hash % self.tables.len() as u64) as usize;
        self.tables[index]
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// How many keys the shards hold together.
    pub fn len(&self) -> usize {
        self.tables
            .iter()
            .map(|table| table.lock().unwrap_or_else(PoisonError::into_inner).len())
            .fold(0, usize::saturating_add)
    }

    /// Whether no shard holds a key.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<K> std::fmt::Debug for Shards<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Waits for no lock: the caller may hold one.
        let capacity = self
            .tables
            .first()
            .and_then(|table| table.try_lock().ok().map(|table| table.capacity));
        f.debug_struct("Shards")
            .field("shards", &self.tables.len())
            .field("capacity_per_shard", &capacity)
            .finish()
    }
}

/// How many times the class budget an IPv6 /56 gets.
pub const V6_56_FACTOR: u32 = 4;

/// How many times the class budget an IPv6 /48 gets.
pub const V6_48_FACTOR: u32 = 16;

/// One group gets one part in this many of the budget an account has for
/// sending messages: 60 a minute of 300 (messaging section 13.1).
pub const GROUP_PARTS: u32 = 5;

/// The least that a request that puts something into queues counts for, in KiB.
/// The signature of a real message alone takes as much in a request, so this
/// touches only messages that no device can read, each of which still costs
/// the hub a row for each queue.
pub const LEAST_KIB: u32 = 6;

/// The group a message goes to, or the device key that counts for itself, as
/// a hash of its id with a key chosen at random when the process starts.
pub type PartHash = u64;

/// Whose budget a signed request spends: a class, the account, and a part of
/// it with a budget of its own, if one counts.
type BudgetKey = (LimitClass, AccountId, Option<PartHash>);

/// Who a client is, for its budget.
///
/// Its `Debug` output names only the kind of key, never the address or
/// prefix.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ClientKey {
    /// An IPv4 address, also one written as an IPv4-mapped IPv6 address.
    V4(u32),
    /// The /64 prefix of an IPv6 address. One subscriber usually gets a
    /// whole /64, so its addresses count as one client.
    V6Net64(u64),
    /// The /56 prefix of an IPv6 address, the top 56 bits.
    V6Net56(u64),
    /// The /48 prefix of an IPv6 address, the top 48 bits.
    V6Net48(u64),
    /// With trusted proxies, a request whose `X-Forwarded-For` is missing
    /// or whose client entry is not an address. All such requests share
    /// this key, which is never the proxy's own. When the hub is reachable
    /// only through the proxies, an outside client cannot send a request
    /// without the header, so it cannot spend this key: only requests that
    /// skip the proxies, or proxy routes that leave the header out, share
    /// it. A proxy that writes an entry that is no address, such as nginx
    /// behind a Unix socket, which writes `unix:`, puts every client of it
    /// under this key, the same as `trusted_hops` set too low.
    Unparsed,
    /// A request without a known peer. The server always knows the peer,
    /// so only requests that bypass it, such as in tests, share this key.
    Unknown,
}

impl std::fmt::Debug for ClientKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::V4(_) => "V4(..)",
            Self::V6Net64(_) => "V6Net64(..)",
            Self::V6Net56(_) => "V6Net56(..)",
            Self::V6Net48(_) => "V6Net48(..)",
            Self::Unparsed => "Unparsed",
            Self::Unknown => "Unknown",
        })
    }
}

impl ClientKey {
    /// The key of `address`: the address for IPv4, the /64 for IPv6.
    pub fn of(address: IpAddr) -> Self {
        match address {
            IpAddr::V4(v4) => Self::V4(u32::from(v4)),
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => Self::V4(u32::from(v4)),
                None => Self::V6Net64((u128::from(v6) >> 64) as u64),
            },
        }
    }

    /// Every key a request of this client counts against, each with how
    /// many times the class budget it gets.
    ///
    /// An IPv6 /64 also counts against its /56, at [`V6_56_FACTOR`] times
    /// the budget, and its /48, at [`V6_48_FACTOR`] times. A /48 costs
    /// little to get and holds 65536 /64s, so without the wider keys one
    /// /48 would get 65536 times every budget. Every other key counts
    /// alone.
    pub fn with_groups(self) -> impl Iterator<Item = (ClientKey, u32)> {
        let groups = match self {
            Self::V6Net64(prefix) => [
                Some((Self::V6Net56(prefix >> 8), V6_56_FACTOR)),
                Some((Self::V6Net48(prefix >> 16), V6_48_FACTOR)),
            ],
            _ => [None, None],
        };
        std::iter::once((self, 1)).chain(groups.into_iter().flatten())
    }

    /// The widest key this key belongs to: the /48 of an IPv6 prefix, the
    /// key itself otherwise. The keys of [`ClientKey::with_groups`] share
    /// it, so they land in one shard.
    pub fn widest(self) -> Self {
        match self {
            Self::V6Net64(prefix) => Self::V6Net48(prefix >> 16),
            Self::V6Net56(prefix) => Self::V6Net48(prefix >> 8),
            other => other,
        }
    }
}

/// The client of a request: the peer address, or with `trusted_hops`
/// proxies in front of the hub, the address the outermost of them put
/// into `X-Forwarded-For`.
///
/// Each proxy appends the address it got the connection from, so with
/// `trusted_hops` proxies the last `trusted_hops` addresses of the chain
/// `X-Forwarded-For` entries then peer, counted from the end, came from
/// them, and the one before is the client. Entries further left came from
/// the client and are never read. A chain shorter than that uses its
/// first entry.
///
/// The header lines are split on the comma byte, so no byte a client
/// writes can merge or hide entries and change the count from the right.
/// The entries are read from the right, without collecting them, and only
/// the selected entry is decoded. With `trusted_hops` above 0, a request
/// without the header, or whose selected entry is not an address, gets
/// [`ClientKey::Unparsed`], never the peer's key: the peer is the proxy.
pub fn client_key(peer: Option<IpAddr>, headers: &HeaderMap, trusted_hops: u8) -> ClientKey {
    // The chain is the entries followed by the peer. Its last
    // `trusted_hops` places belong to the proxies, so the client is entry
    // `trusted_hops - 1` counted from the right, or the leftmost entry of
    // a shorter chain. With no trusted proxy, the peer is the client.
    let Some(from_right) = usize::from(trusted_hops).checked_sub(1) else {
        return peer.map_or(ClientKey::Unknown, ClientKey::of);
    };
    let mut selected = None;
    let entries = headers
        .get_all("x-forwarded-for")
        .iter()
        .rev()
        .flat_map(|value| value.as_bytes().rsplit(|byte| *byte == b','));
    for (index, entry) in entries.enumerate() {
        selected = Some(entry);
        if index == from_right {
            break;
        }
    }
    selected
        .and_then(parse_forwarded)
        .map_or(ClientKey::Unparsed, ClientKey::of)
}

/// An address as an `X-Forwarded-For` entry writes it, with spaces or tabs
/// around it: `192.0.2.1`, `192.0.2.1:443`, `2001:db8::1`, `[2001:db8::1]`
/// or `[2001:db8::1]:443`. An IPv6 address may carry a zone, as in
/// `fe80::1%eth0`, which is dropped.
fn parse_forwarded(entry: &[u8]) -> Option<IpAddr> {
    let text = std::str::from_utf8(entry).ok()?.trim_matches([' ', '\t']);
    if let Ok(address) = text.parse::<IpAddr>() {
        return Some(address);
    }
    if let Ok(address) = text.parse::<SocketAddr>() {
        return Some(address.ip());
    }
    let host = match text.strip_prefix('[') {
        Some(bracketed) => {
            let (host, rest) = bracketed.split_once(']')?;
            let port_ok = rest.is_empty()
                || rest
                    .strip_prefix(':')
                    .is_some_and(|port| port.parse::<u16>().is_ok());
            if !port_ok {
                return None;
            }
            host
        }
        None => text,
    };
    let (address, zone) = host.split_once('%').unwrap_or((host, ""));
    if !zone.is_empty() && !address.contains(':') {
        return None;
    }
    address.parse::<std::net::Ipv6Addr>().ok().map(IpAddr::V6)
}

/// The limiter of one process: the numbers, the class of each route, the
/// tables and the clock.
pub struct RateLimiter {
    limits: RateLimits,
    routes: HashMap<(Method, String), LimitClass>,
    clients: Shards<(LimitClass, ClientKey)>,
    accounts: Shards<BudgetKey>,
    messaging: Shards<AccountId>,
    clock: Arc<dyn Clock>,
}

impl std::fmt::Debug for RateLimiter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RateLimiter")
            .field("limits", &self.limits)
            .field("routes", &self.routes.len())
            .finish_non_exhaustive()
    }
}

/// A documented route without a rate limit class, or with an unknown one.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the route {method} {path} has no rate limit class; wrap its routes! in ws_core::limited")]
pub struct UnclassifiedRoute {
    /// The method.
    pub method: &'static str,
    /// The path template.
    pub path: String,
}

/// The class of every operation of `openapi`.
///
/// # Errors
///
/// [`UnclassifiedRoute`] for the first operation without a class, or with
/// a class that does not exist.
pub fn route_classes(
    openapi: &OpenApiDocument,
) -> Result<HashMap<(Method, String), LimitClass>, UnclassifiedRoute> {
    let mut classes = HashMap::new();
    for (path, item) in &openapi.paths.paths {
        for (method, operation) in ws_core::operations(item) {
            let unclassified = || UnclassifiedRoute {
                method,
                path: path.clone(),
            };
            let class = ws_core::operation_class(operation)
                .ok()
                .flatten()
                .ok_or_else(unclassified)?;
            let method = Method::from_bytes(method.as_bytes()).map_err(|_| unclassified())?;
            classes.insert((method, path.clone()), class);
        }
    }
    Ok(classes)
}

impl RateLimiter {
    /// A limiter with `limits` for the routes of `routes`, on `clock`.
    pub fn new(
        limits: RateLimits,
        routes: HashMap<(Method, String), LimitClass>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            clients: Shards::new(limits.max_keys),
            accounts: Shards::new(limits.max_keys),
            messaging: Shards::new(limits.max_keys),
            limits,
            routes,
            clock,
        }
    }

    /// The class of the route that matched `path` for `method`, or
    /// [`LimitClass::Other`]. A `HEAD` request counts as the `GET` it
    /// runs.
    pub fn class_of(&self, method: &Method, path: Option<&str>) -> LimitClass {
        let Some(path) = path else {
            return LimitClass::Other;
        };
        let method = if method == Method::HEAD {
            &Method::GET
        } else {
            method
        };
        self.routes
            .get(&(method.clone(), path.to_owned()))
            .copied()
            .unwrap_or(LimitClass::Other)
    }

    fn now(&self) -> u64 {
        u64::try_from(self.clock.now().as_nanos()).unwrap_or(u64::MAX)
    }

    /// The group that the path of `request` names, percent-decoded as its
    /// handler reads it, or another spelling would have a budget of its own.
    async fn group_of(&self, request: &mut Request) -> Option<PartHash> {
        let params = request.extract_parts::<RawPathParams>().await.ok()?;
        let group = params.iter().find(|(name, _)| *name == "group");
        group.map(|(_, id)| self.accounts.hasher.hash_one(id))
    }

    /// Spends `cost` requests of `client`'s budget in `class`: of every key
    /// of [`ClientKey::with_groups`], or of none.
    ///
    /// # Errors
    ///
    /// [`RateLimited`] when one of the keys has none left.
    pub fn admit_client(
        &self,
        class: LimitClass,
        client: ClientKey,
        cost: u32,
    ) -> Result<(), RateLimited> {
        let Some(quota) = self.limits.class(class).client else {
            return Ok(());
        };
        let keys: Vec<_> = client
            .with_groups()
            .map(|(key, factor)| ((class, key), quota.times(factor)))
            .collect();
        let now = self.now();
        self.clients
            .lock(&(class, client.widest()))
            .spend(&keys, now, cost)
            .map_err(|wait| refuse(class, "client", wait))
    }

    /// The key and the quota of the budget that a request signed by `device`
    /// of `account` spends in `class`.
    fn signer_budget(
        &self,
        class: LimitClass,
        account: AccountId,
        device: KeyId,
    ) -> Option<(BudgetKey, Quota)> {
        let quota = self.limits.class(class).account?;
        let counted = class.counts_device_keys();
        let device = counted.then(|| self.accounts.hasher.hash_one(device));
        Some(((class, account, device), quota))
    }

    /// Spends one request of the budget of `account`, or of its key `device`,
    /// in `class`, and of the part of it for `group` if the request sends to
    /// one, or of none. Then spends its `body` bytes, if the class puts them
    /// into queues. A request refused for its bytes stays spent.
    ///
    /// # Errors
    ///
    /// [`RateLimited`] when one of them has none left.
    pub fn admit_account(
        &self,
        class: LimitClass,
        account: AccountId,
        device: KeyId,
        group: Option<PartHash>,
        body: usize,
    ) -> Result<(), RateLimited> {
        let now = self.now();
        if let Some((key, quota)) = self.signer_budget(class, account, device) {
            let part = |group| ((class, account, Some(group)), quota.part(GROUP_PARTS));
            let mut keys = vec![(key, quota)];
            keys.extend(group.map(part));
            self.accounts
                .lock(&(class, account))
                .admit_all(&keys, now)
                .map_err(|wait| refuse(class, "account", wait))?;
        }
        let Some(quota) = self.bytes_of(class) else {
            return Ok(());
        };
        let kib = u32::try_from(body.div_ceil(1024)).unwrap_or(u32::MAX);
        self.messaging
            .lock(&account)
            .admit_cost(account, now, &quota, kib.max(LEAST_KIB))
            .map_err(|wait| refuse(class, "bytes", wait))
    }

    /// The budget for what the requests of `class` put into queues, if they do.
    fn bytes_of(&self, class: LimitClass) -> Option<Quota> {
        let fills = matches!(
            class,
            LimitClass::GroupCreate | LimitClass::GroupCommit | LimitClass::MessageSend
        );
        self.limits.messaging.filter(|_| fills)
    }

    /// The answer [`RateLimiter::admit_account`] would give without a group,
    /// without spending anything.
    ///
    /// # Errors
    ///
    /// [`RateLimited`] when none is left.
    pub fn check_account(
        &self,
        class: LimitClass,
        account: AccountId,
        device: KeyId,
    ) -> Result<(), RateLimited> {
        let Some((key, quota)) = self.signer_budget(class, account, device) else {
            return Ok(());
        };
        let now = self.now();
        self.accounts
            .lock(&(class, account))
            .check(key, now, &quota)
            .map_err(|wait| refuse(class, "account", wait))
    }

    /// How many keys each table holds: clients, then accounts.
    pub fn tracked(&self) -> (usize, usize) {
        (self.clients.len(), self.accounts.len())
    }
}

/// The refusal for a wait of `wait` nanoseconds. The log line names the
/// class and the kind of budget, never the key.
fn refuse(class: LimitClass, scope: &'static str, wait: u64) -> RateLimited {
    debug!(class = class.as_str(), scope, "rate limited");
    RateLimited::new(Duration::from_nanos(wait))
}

/// The routes that take a list of accounts, see [`ws_core::listed_accounts`].
const LISTS: [&str; 2] = ["/directory/root-keys", "/profiles/by-account"];

/// As how many requests one to the route `matched` with `query` counts: a list
/// as one for each account it names. A query that is no list, which the route
/// refuses, counts as the longest list at most, so that nobody spends the
/// budget of a whole address with one request.
fn cost_of(matched: Option<&str>, query: Option<&str>) -> u32 {
    let query = query.filter(|_| matched.is_some_and(|path| LISTS.contains(&path)));
    let pairs = query.map_or(1, |query| {
        query.split('&').filter(|pair| !pair.is_empty()).count()
    });
    u32::try_from(pairs.clamp(1, MAX_LISTED_ACCOUNTS)).unwrap_or(u32::MAX)
}

/// The middleware: finds the class of the matched route, or
/// [`LimitClass::Preflight`] for a CORS preflight to a route's path, spends
/// what the request costs of the client's budget or answers 429, and puts the account
/// budget of the class, and whether a suspended account may send the
/// request, into the request for [`ws_core::SignedRequest`].
pub async fn limit(
    State(limiter): State<Arc<RateLimiter>>,
    mut request: Request,
    next: Next,
) -> Response {
    // A preflight to a path no route matches stays in `other`: a browser's
    // fails there anyway, and a scanner must not get the larger budget for
    // one more header.
    let matched = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    let class = if matched.is_some() && crate::cors::is_preflight(&request) {
        LimitClass::Preflight
    } else {
        limiter.class_of(request.method(), matched)
    };
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip());
    let client = client_key(peer, request.headers(), limiter.limits.trusted_proxy_hops);
    // Only a read gets to the list that its query names.
    let cost = match *request.method() {
        Method::GET | Method::HEAD => cost_of(matched, request.uri().query()),
        _ => 1,
    };
    if let Err(refused) = limiter.admit_client(class, client, cost) {
        return refused.into_response();
    }
    if limiter.limits.class(class).account.is_some() || limiter.bytes_of(class).is_some() {
        let group = match class {
            LimitClass::MessageSend => limiter.group_of(&mut request).await,
            _ => None,
        };
        let admit = Arc::clone(&limiter);
        let check = Arc::clone(&limiter);
        request.extensions_mut().insert(AccountLimit::new(
            move |account, device, body| admit.admit_account(class, account, device, group, body),
            move |account, device| check.check_account(class, account, device),
        ));
    }
    if class.open_to_suspended(request.method()) {
        request.extensions_mut().insert(OpenToSuspended);
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use axum::http::HeaderValue;
    use proptest::prelude::*;

    use super::*;

    const SEC: u64 = 1_000_000_000;

    fn quota(requests: u32, per_secs: u32) -> Quota {
        Quota::new(requests, per_secs).unwrap_or_else(|err| panic!("{err}"))
    }

    #[test]
    fn a_fresh_key_gets_its_burst_then_one_per_interval() {
        let quota = quota(3, 30);
        let mut table = Table::new(10);
        for _ in 0..3 {
            assert_eq!(table.admit("a", 0, &quota), Ok(()));
        }
        // The next request is due one interval, 10 s, after the first.
        assert_eq!(table.admit("a", 0, &quota), Err(10 * SEC));
        assert_eq!(table.admit("a", 9 * SEC, &quota), Err(SEC));
        assert_eq!(table.admit("a", 10 * SEC, &quota), Ok(()));
        assert_eq!(table.admit("a", 10 * SEC, &quota), Err(10 * SEC));
        // A refused request costs nothing.
        assert_eq!(table.admit("a", 20 * SEC, &quota), Ok(()));
    }

    #[test]
    fn one_call_drops_a_bounded_number_of_full_buckets() {
        let quota = quota(1, 1);
        let count = 3 * MAX_DROPS_PER_CALL as u32;
        let mut table = Table::new(10_000);
        for key in 0..count {
            assert_eq!(table.admit(key, 0, &quota), Ok(()));
        }
        // Every bucket is full again, and each call drops at most its
        // share. The answers stay right meanwhile.
        let later = 10 * SEC;
        assert_eq!(table.admit(0, later, &quota), Ok(()));
        assert_eq!(table.len(), count as usize - MAX_DROPS_PER_CALL + 1);
        assert_eq!(table.admit(count - 1, later, &quota), Ok(()));
        assert_eq!(table.len(), count as usize - 2 * MAX_DROPS_PER_CALL + 1);
        assert_eq!(table.admit(0, later, &quota), Err(SEC));
    }

    #[test]
    fn a_full_table_evicts_the_key_closest_to_a_full_bucket() {
        let quota = quota(2, 20);
        let mut table = Table::new(2);
        // "heavy" spends its whole burst, "light" one request.
        assert_eq!(table.admit("heavy", 0, &quota), Ok(()));
        assert_eq!(table.admit("heavy", 0, &quota), Ok(()));
        assert_eq!(table.admit("light", 0, &quota), Ok(()));
        // A new key evicts "light", which owed the least.
        assert_eq!(table.admit("new", SEC, &quota), Ok(()));
        assert_eq!(table.len(), 2);
        assert!(table.admit("heavy", SEC, &quota).is_err());
        // "light" starts again with a full bucket, which it nearly had.
        assert_eq!(table.admit("light", SEC, &quota), Ok(()));
        assert!(table.admit("heavy", SEC, &quota).is_err());
    }

    #[test]
    fn a_call_does_not_evict_a_key_it_just_inserted() {
        let one = quota(1, 60);
        let mut table = Table::new(2);
        // "old" owes more than a key that spends one request now.
        assert_eq!(table.admit("old", 0, &quota(2, 600)), Ok(()));
        assert_eq!(table.admit("old", 0, &quota(2, 600)), Ok(()));
        // A new client brings two new keys into the full table. The second
        // evicts "old", not the first, which owes the least.
        assert_eq!(table.admit_all(&[("n64", one), ("n56", one)], SEC), Ok(()));
        assert_eq!(table.len(), 2);
        assert_eq!(table.admit("n64", SEC, &one), Err(60 * SEC));
        assert_eq!(table.admit("n56", SEC, &one), Err(60 * SEC));
        // A table smaller than the call still keeps to its capacity.
        let mut tiny = Table::new(1);
        assert_eq!(tiny.admit_all(&[("a", one), ("b", one)], 0), Ok(()));
        assert_eq!(tiny.len(), 1);
    }

    #[test]
    fn a_key_of_the_call_that_the_call_evicted_comes_back_within_capacity() {
        let two = quota(2, 60);
        let mut tiny = Table::new(1);
        assert_eq!(tiny.admit("b", 0, &two), Ok(()));
        // Inserting "a" evicts "b", the only key held; "b" then comes back
        // as a new key and evicts "a", so the table keeps to its capacity.
        assert_eq!(tiny.admit_all(&[("a", two), ("b", two)], 0), Ok(()));
        assert_eq!(tiny.len(), 1);
        // "b" kept the debt of both its requests.
        assert_eq!(tiny.admit("b", 0, &two), Err(30 * SEC));
    }

    #[test]
    fn debug_output_holds_no_address_and_no_account() {
        let quota = quota(1, 60);
        let address = Ipv4Addr::new(192, 0, 2, 77);
        let v6 = ip("2001:db8:abcd:12::1");
        let account = AccountId::from_bytes([0xa7; 16]);
        let mut secrets: Vec<String> = vec![
            address.to_string(),
            u32::from(address).to_string(),
            format!("{:x}", u32::from(address)),
            "2001".to_owned(),
            "db8".to_owned(),
            "abcd".to_owned(),
            "a7a7".to_owned(),
            "167".to_owned(),
        ];
        for key in ClientKey::of(v6).with_groups().map(|(key, _)| key) {
            let (ClientKey::V6Net64(n) | ClientKey::V6Net56(n) | ClientKey::V6Net48(n)) = key
            else {
                panic!("not an IPv6 key");
            };
            secrets.push(n.to_string());
            secrets.push(format!("{n:x}"));
        }
        let mut clients = Table::new(10);
        let client_keys: Vec<_> = ClientKey::of(IpAddr::V4(address))
            .with_groups()
            .chain(ClientKey::of(v6).with_groups())
            .collect();
        for (key, _) in &client_keys {
            assert_eq!(clients.admit(*key, 0, &quota), Ok(()));
        }
        let accounts_shards: Shards<(LimitClass, AccountId)> = Shards::new(1000);
        assert_eq!(
            accounts_shards
                .lock(&account)
                .admit((LimitClass::Feed, account), 0, &quota),
            Ok(())
        );
        let mut accounts = Table::new(10);
        assert_eq!(accounts.admit(account, 0, &quota), Ok(()));
        let outputs = [
            format!("{clients:?}"),
            format!("{accounts:?}"),
            format!("{accounts_shards:?}"),
            format!("{:?}", client_keys),
        ];
        for output in &outputs {
            for secret in &secrets {
                assert!(!output.contains(secret.as_str()), "{output} holds {secret}");
            }
        }
        assert_eq!(format!("{clients:?}"), "Table { capacity: 10, keys: 4 }");
    }

    #[test]
    fn admitting_several_keys_spends_all_or_none() {
        let one = quota(1, 60);
        let two = quota(2, 60);
        let mut table = Table::new(10);
        assert_eq!(table.admit_all(&[("a", one), ("wide", two)], 0), Ok(()));
        // "a" refuses, so "wide" keeps its second request.
        assert_eq!(
            table.admit_all(&[("a", one), ("wide", two)], 0),
            Err(60 * SEC)
        );
        assert_eq!(table.admit_all(&[("b", one), ("wide", two)], 0), Ok(()));
        // Now "wide" refuses, and "c" keeps its request. The wait is the
        // longest of the refusals.
        assert_eq!(
            table.admit_all(&[("c", one), ("wide", two)], 0),
            Err(30 * SEC)
        );
        assert_eq!(table.admit("c", 0, &one), Ok(()));
    }

    #[test]
    fn shards_split_the_cap_and_keep_a_group_together() {
        let shards: Shards<(u8, u32)> = Shards::new(100_000);
        assert_eq!(shards.count(), MAX_SHARDS);
        assert_eq!(Shards::<u8>::new(1000).count(), 1);
        assert_eq!(Shards::<u8>::new(4096).count(), 4);
        let quota = quota(1, 60);
        for key in 0..1000u32 {
            let group = key / 10;
            assert_eq!(
                shards.lock(&group).admit((0, key), 0, &quota),
                Ok(()),
                "{key}"
            );
        }
        assert_eq!(shards.len(), 1000);
        // A key is found again in the shard of its group.
        assert!(shards.lock(&7u32).admit((0, 75), 0, &quota).is_err());
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap_or(IpAddr::V6(Ipv6Addr::UNSPECIFIED))
    }

    #[test]
    fn ipv6_groups_by_64_and_mapped_ipv4_is_ipv4() {
        let a = ip("2001:db8:1:2:aaaa::1");
        let b = ip("2001:db8:1:2:ffff:1:2:3");
        let c = ip("2001:db8:1:3::1");
        assert_eq!(ClientKey::of(a), ClientKey::of(b));
        assert_ne!(ClientKey::of(a), ClientKey::of(c));
        let mapped = ip("::ffff:192.0.2.7");
        let v4 = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7));
        assert_eq!(ClientKey::of(mapped), ClientKey::of(v4));
        assert_ne!(
            ClientKey::of(v4),
            ClientKey::of(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 8)))
        );
    }

    #[test]
    fn the_account_check_spends_nothing() {
        let class = LimitClass::Feed;
        let limits = RateLimits::off().with_class(
            class,
            crate::config::ClassLimits {
                client: None,
                account: Some(quota(1, 60)),
            },
        );
        let (limiter, _clock) = limiter(limits);
        let account = AccountId::from_bytes([7; 16]);
        let device = KeyId::from_bytes([8; 32]);
        for _ in 0..3 {
            assert!(limiter.check_account(class, account, device).is_ok());
        }
        assert_eq!(limiter.tracked(), (0, 0));
        let admitted = limiter.admit_account(class, account, device, None, 0);
        assert!(admitted.is_ok());
        let refused = limiter.check_account(class, account, device);
        assert_eq!(refused.map_err(|r| r.retry_after_secs()), Err(60));
        // A class without an account budget always passes.
        assert!(
            limiter
                .check_account(LimitClass::Follow, account, device)
                .is_ok()
        );
    }

    #[test]
    fn an_ipv6_client_counts_against_its_64_56_and_48() {
        let key = ClientKey::of(ip("2001:db8:1:2ff::1"));
        let groups: Vec<_> = key.with_groups().collect();
        assert_eq!(
            groups,
            [
                (ClientKey::V6Net64(0x2001_0db8_0001_02ff), 1),
                (ClientKey::V6Net56(0x20_010d_b800_0102), V6_56_FACTOR),
                (ClientKey::V6Net48(0x2001_0db8_0001), V6_48_FACTOR),
            ]
        );
        // Every key of the group has the /48 as its widest.
        for (group, _) in groups {
            assert_eq!(group.widest(), ClientKey::V6Net48(0x2001_0db8_0001));
        }
        // Another /56 of the same /48 shares only the /48.
        let other: Vec<_> = ClientKey::of(ip("2001:db8:1:3ff::1"))
            .with_groups()
            .collect();
        assert_ne!(other[1], (ClientKey::V6Net56(0x20_010d_b800_0102), 4));
        assert_eq!(other[2], (ClientKey::V6Net48(0x2001_0db8_0001), 16));
        // IPv4 and the shared keys count alone.
        for key in [
            ClientKey::of(ip("192.0.2.1")),
            ClientKey::Unparsed,
            ClientKey::Unknown,
        ] {
            assert_eq!(key.with_groups().collect::<Vec<_>>(), [(key, 1)]);
            assert_eq!(key.widest(), key);
        }
    }

    fn limiter(limits: RateLimits) -> (RateLimiter, ManualClock) {
        let clock = ManualClock::new();
        let limiter = RateLimiter::new(limits, HashMap::new(), Arc::new(clock.clone()));
        (limiter, clock)
    }

    fn one_class(class: LimitClass, client: Quota) -> RateLimits {
        RateLimits::off().with_class(
            class,
            crate::config::ClassLimits {
                client: Some(client),
                account: None,
            },
        )
    }

    #[test]
    fn a_48_gets_16_times_the_budget_however_many_64s_it_uses() {
        let class = LimitClass::AccountCreation;
        let (limiter, clock) = limiter(one_class(class, quota(2, 60)));
        let net64 = |n: u16| ClientKey::of(ip(&format!("2001:db8:7:{n:x}::1")));
        let mut admitted = 0;
        for n in 0..1000 {
            if limiter.admit_client(class, net64(n), 1).is_ok() {
                admitted += 1;
            }
        }
        assert_eq!(admitted, 2 * V6_48_FACTOR);
        // The /48's interval: 60 s over 32 requests.
        clock.advance(Duration::from_millis(1875));
        assert!(limiter.admit_client(class, net64(5000), 1).is_ok());
        assert!(limiter.admit_client(class, net64(5001), 1).is_err());
        // Another /48 has its own budget.
        let other = ClientKey::of(ip("2001:db8:8::1"));
        assert!(limiter.admit_client(class, other, 1).is_ok());
    }

    #[test]
    fn a_56_gets_4_times_the_budget_and_a_refusal_spends_no_level() {
        let class = LimitClass::AccountCreation;
        let (limiter, _clock) = limiter(one_class(class, quota(1, 60)));
        let in_56 = |n: u8| ClientKey::of(ip(&format!("2001:db8:9:{n:x}::1")));
        for n in 0..4 {
            assert!(limiter.admit_client(class, in_56(n), 1).is_ok(), "{n}");
        }
        // The /56 is spent. The fifth /64 is refused, and its own /64 and
        // the /48 keep the request.
        assert!(limiter.admit_client(class, in_56(4), 1).is_err());
        for n in 0..12u16 {
            let other_56 = ClientKey::of(ip(&format!("2001:db8:9:{:x}::1", (n + 1) << 8)));
            assert!(limiter.admit_client(class, other_56, 1).is_ok(), "{n}");
        }
        // 4 + 12 requests spent the /48.
        let last = ClientKey::of(ip("2001:db8:9:ff00::1"));
        assert!(limiter.admit_client(class, last, 1).is_err());
    }

    #[test]
    fn every_list_of_accounts_counts_each_of_them() {
        let spec: serde_json::Value =
            serde_json::from_str(include_str!("../../../api/openapi.json"))
                .unwrap_or_else(|err| panic!("{err}"));
        let takes_a_list = |item: &serde_json::Value| {
            let parameters = item["get"]["parameters"].as_array();
            parameters.into_iter().flatten().any(|parameter| {
                parameter["name"] == "account" && parameter["schema"]["type"] == "array"
            })
        };
        let paths = spec["paths"].as_object().into_iter().flatten();
        let lists: Vec<_> = paths.filter(|(_, item)| takes_a_list(item)).collect();
        assert_eq!(lists.len(), LISTS.len());
        for (path, _) in lists {
            assert_eq!(
                cost_of(Some(path), Some("account=1&account=2")),
                2,
                "{path}"
            );
        }
    }

    fn forwarded(values: &[&[u8]]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(
                "x-forwarded-for",
                HeaderValue::from_bytes(value).unwrap_or(HeaderValue::from_static("")),
            );
        }
        headers
    }

    fn key(text: &str) -> ClientKey {
        ClientKey::of(text.parse().unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED)))
    }

    #[test]
    fn the_forwarded_header_counts_only_with_trusted_hops() {
        let peer = Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)));
        let headers = forwarded(&[b"198.51.100.9, 203.0.113.5", b"10.0.0.2"]);
        // No trusted hop: the header is ignored.
        assert_eq!(client_key(peer, &headers, 0), key("10.0.0.1"));
        // One proxy: it appended the last entry.
        assert_eq!(client_key(peer, &headers, 1), key("10.0.0.2"));
        // Two proxies: the outer one appended the entry before.
        assert_eq!(client_key(peer, &headers, 2), key("203.0.113.5"));
        assert_eq!(client_key(peer, &headers, 3), key("198.51.100.9"));
        // A chain shorter than the hops uses its first entry.
        assert_eq!(client_key(peer, &headers, 9), key("198.51.100.9"));
        // No header: a key of its own, never the proxy's.
        assert_eq!(client_key(peer, &HeaderMap::new(), 2), ClientKey::Unparsed);
        assert_eq!(client_key(None, &HeaderMap::new(), 0), ClientKey::Unknown);
    }

    #[test]
    fn forwarded_entries_may_carry_ports_brackets_and_zones() {
        let peer = Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)));
        for (entry, expected) in [
            ("192.0.2.1:443", key("192.0.2.1")),
            ("\t192.0.2.1 ", key("192.0.2.1")),
            ("[2001:db8::1]:443", key("2001:db8::1")),
            ("[2001:db8::1]", key("2001:db8::1")),
            ("2001:db8::1", key("2001:db8::1")),
            ("fe80::1%eth0", key("fe80::1")),
            ("[fe80::1%25eth0]:8080", key("fe80::1")),
            ("unknown", ClientKey::Unparsed),
            ("", ClientKey::Unparsed),
            ("[2001:db8::1]:99999", ClientKey::Unparsed),
            ("[2001:db8::1]x", ClientKey::Unparsed),
            ("192.0.2.1%eth0", ClientKey::Unparsed),
        ] {
            assert_eq!(
                client_key(peer, &forwarded(&[entry.as_bytes()]), 1),
                expected,
                "{entry}"
            );
        }
    }

    #[test]
    fn empty_entries_trailing_commas_and_lines_count_as_places() {
        let peer = Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)));
        // A trailing comma leaves an empty last entry.
        let headers = forwarded(&[b"198.51.100.7,"]);
        assert_eq!(client_key(peer, &headers, 1), ClientKey::Unparsed);
        assert_eq!(client_key(peer, &headers, 2), key("198.51.100.7"));
        // An empty line is one empty entry, and lines keep their order.
        let headers = forwarded(&[b"203.0.113.1", b"", b"198.51.100.7, 192.0.2.4"]);
        assert_eq!(client_key(peer, &headers, 1), key("192.0.2.4"));
        assert_eq!(client_key(peer, &headers, 2), key("198.51.100.7"));
        assert_eq!(client_key(peer, &headers, 3), ClientKey::Unparsed);
        assert_eq!(client_key(peer, &headers, 4), key("203.0.113.1"));
        assert_eq!(client_key(peer, &headers, 16), key("203.0.113.1"));
        // Two commas in a row leave an empty entry between them.
        let headers = forwarded(&[b"198.51.100.7,,192.0.2.4"]);
        assert_eq!(client_key(peer, &headers, 2), ClientKey::Unparsed);
        assert_eq!(client_key(peer, &headers, 3), key("198.51.100.7"));
    }

    #[test]
    fn a_client_cannot_make_itself_count_as_the_proxy() {
        let proxy = Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)));
        // nginx joins what the client sent and the client's address into
        // one line. A byte outside visible ASCII must not hide the entry
        // the proxy appended.
        let headers = forwarded(&[b"\x80, 198.51.100.7"]);
        assert_eq!(client_key(proxy, &headers, 1), key("198.51.100.7"));
        let headers = forwarded(&[b"\xff\xfe,,", b"198.51.100.7"]);
        assert_eq!(client_key(proxy, &headers, 1), key("198.51.100.7"));
        // A selected entry that is no address is never the proxy.
        let headers = forwarded(&[b"198.51.100.7, \x80"]);
        assert_eq!(client_key(proxy, &headers, 1), ClientKey::Unparsed);
        assert_ne!(client_key(proxy, &headers, 1), key("10.0.0.1"));
    }

    /// The times of a request sequence: gaps in milliseconds, so the
    /// sequence never goes back.
    fn sequences() -> impl Strategy<Value = (u32, u32, Vec<u64>)> {
        (
            1u32..20,
            1u32..120,
            prop::collection::vec(0u64..3000, 1..200),
        )
    }

    proptest! {
        /// In every window of the sequence, the limiter admits at most
        /// the burst plus one request per interval of the window's length.
        #[test]
        fn never_admits_more_than_burst_plus_rate((requests, per, gaps) in sequences()) {
            let quota = quota(requests, per);
            let mut table = Table::new(4);
            let mut now = 0u64;
            let mut admitted = Vec::new();
            for gap in gaps {
                now += gap * 1_000_000;
                if table.admit(1u8, now, &quota).is_ok() {
                    admitted.push(now);
                }
            }
            let interval = quota.interval_nanos();
            for (i, start) in admitted.iter().enumerate() {
                for (j, end) in admitted.iter().enumerate().skip(i) {
                    let count = (j - i + 1) as u64;
                    let allowed = u64::from(requests) + (end - start) / interval;
                    prop_assert!(
                        count <= allowed,
                        "{count} admitted in {} ns, allowed {allowed}",
                        end - start,
                    );
                }
            }
        }

        /// The wait a refusal names is exact: one nanosecond earlier is
        /// still refused, and at the named time the request passes.
        #[test]
        fn the_wait_is_exact((requests, per, gaps) in sequences()) {
            let quota = quota(requests, per);
            let mut table = Table::new(4);
            let mut now = 0u64;
            for gap in gaps {
                now += gap * 1_000_000;
                if let Err(wait) = table.admit(1u8, now, &quota) {
                    prop_assert!(wait > 0);
                    prop_assert!(table.admit(1u8, now + wait - 1, &quota).is_err());
                    now += wait;
                    prop_assert!(table.admit(1u8, now, &quota).is_ok());
                }
            }
        }
    }
}
