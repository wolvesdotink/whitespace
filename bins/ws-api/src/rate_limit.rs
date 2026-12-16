//! The rate limit layer of the hub.
//!
//! Every route belongs to a [`LimitClass`] that its module declares with
//! [`ws_core::limited`]. Each class has a budget per client and, for
//! signed routes, one per account, with the numbers of
//! [`RateLimits`](crate::config::RateLimits).
//!
//! - The client budget is checked by [`limit`], the middleware, before the
//!   body is read and before any signature is verified, so that a flood of
//!   requests that do not verify is refused for the price of a table
//!   lookup. The client is the address of [`client_key`]: the peer of the
//!   connection, or the address the trusted proxies name, with IPv6
//!   addresses grouped by their /64 prefix.
//! - The account budget is checked by [`ws_core::SignedRequest`] once the
//!   signature verified, through the [`AccountLimit`] the middleware puts
//!   into the request. A request that does not verify spends nothing of
//!   the account it names.
//!
//! Each budget is a GCRA bucket (the generic cell rate algorithm, a token
//! bucket that stores one time per key), see [`Quota`]. The state lives in
//! memory only, in two tables of at most
//! [`RateLimits::max_keys`](crate::config::RateLimits::max_keys) keys
//! each, see [`Table`]. No key is ever logged, stored or counted
//! elsewhere: an address or an account id used for limiting never leaves
//! the table. The limits are per process.

use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, MatchedPath, Request, State};
use axum::http::{HeaderMap, Method};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tracing::debug;
use utoipa::openapi::OpenApi as OpenApiDocument;
use ws_core::{AccountLimit, LimitClass, RateLimited};
use ws_protocol::AccountId;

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

/// One step of GCRA for a key whose theoretical arrival time is `tat`
/// (`None` for a key with no state, which is the same as a full bucket).
///
/// All times are nanoseconds of the monotonic clock. Returns the new
/// theoretical arrival time for an admitted request, or how long the
/// client must wait for a refused one, which leaves the state as it was.
///
/// The quota allows a burst of `burst` requests and one more every
/// `interval`. A request at `now` is admitted when the bucket, after
/// adding it, holds no more than `burst` requests' worth of time.
pub fn gcra(tat: Option<u64>, now: u64, quota: &Quota) -> Result<u64, u64> {
    let interval = quota.interval_nanos();
    let tolerance = quota.tolerance_nanos();
    let next = tat.unwrap_or(now).max(now).saturating_add(interval);
    let debt = next - now;
    if debt <= tolerance {
        Ok(next)
    } else {
        Err(debt - tolerance)
    }
}

/// The state of one budget table: for each key, the theoretical arrival
/// time of its next request, at most `capacity` keys.
///
/// A key whose time has passed holds a full bucket, the same as no entry,
/// so every call first drops those entries, oldest first, from an index
/// ordered by time. Dropping them changes no answer.
///
/// When the table is full of keys that still owe time, a new key evicts
/// the key that owes the least, the one closest to a full bucket. That
/// key loses at most the debt of the least indebted key in the table. So
/// to get their own key evicted early, an attacker must keep `capacity`
/// other keys more indebted than their own at the same time, which needs
/// that many clients or accounts sending at their limits. With that many
/// they could spread their requests over them anyway.
#[derive(Debug)]
pub struct Table<K> {
    capacity: usize,
    times: HashMap<K, u64>,
    by_time: BTreeSet<(u64, K)>,
}

impl<K: Copy + Ord + std::hash::Hash> Table<K> {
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
        self.drop_full(now);
        let tat = self.times.get(&key).copied();
        let next = gcra(tat, now, quota)?;
        match tat {
            Some(old) => {
                self.by_time.remove(&(old, key));
            }
            None => {
                if self.times.len() >= self.capacity {
                    self.evict_one();
                }
            }
        }
        self.times.insert(key, next);
        self.by_time.insert((next, key));
        Ok(())
    }

    /// Drops every key whose bucket is full again at `now`.
    fn drop_full(&mut self, now: u64) {
        while let Some(&(time, key)) = self.by_time.first() {
            if time > now {
                break;
            }
            self.by_time.pop_first();
            self.times.remove(&key);
        }
    }

    /// Drops the key that owes the least time.
    fn evict_one(&mut self) {
        if let Some((_, key)) = self.by_time.pop_first() {
            self.times.remove(&key);
        }
    }
}

/// Who a client is, for its budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ClientKey {
    /// An IPv4 address, also one written as an IPv4-mapped IPv6 address.
    V4(u32),
    /// The /64 prefix of an IPv6 address. One subscriber usually gets a
    /// whole /64, so its addresses count as one client.
    V6(u64),
    /// A request without a known address. The server always knows the
    /// peer, so only requests that bypass it, such as in tests, share
    /// this key.
    Unknown,
}

impl ClientKey {
    /// The key of `address`.
    pub fn of(address: IpAddr) -> Self {
        match address {
            IpAddr::V4(v4) => Self::V4(u32::from(v4)),
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => Self::V4(u32::from(v4)),
                None => Self::V6((u128::from(v6) >> 64) as u64),
            },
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
/// first entry. An entry that is not an IP address, with or without a
/// port, makes the peer the client.
pub fn client_key(peer: Option<IpAddr>, headers: &HeaderMap, trusted_hops: u8) -> ClientKey {
    let peer_key = peer.map_or(ClientKey::Unknown, ClientKey::of);
    if trusted_hops == 0 {
        return peer_key;
    }
    let entries: Vec<&str> = headers
        .get_all("x-forwarded-for")
        .iter()
        .flat_map(|value| value.to_str().unwrap_or("").split(','))
        .map(str::trim)
        .collect();
    if entries.is_empty() {
        return peer_key;
    }
    // The chain is the entries followed by the peer. Its last
    // `trusted_hops` places belong to the proxies.
    let index = entries.len().saturating_sub(usize::from(trusted_hops));
    parse_forwarded(entries[index]).map_or(peer_key, ClientKey::of)
}

/// An address as an `X-Forwarded-For` entry writes it: `192.0.2.1`,
/// `192.0.2.1:443`, `2001:db8::1` or `[2001:db8::1]:443`.
fn parse_forwarded(entry: &str) -> Option<IpAddr> {
    entry
        .parse::<IpAddr>()
        .ok()
        .or_else(|| entry.parse::<SocketAddr>().ok().map(|addr| addr.ip()))
}

/// The limiter of one process: the numbers, the class of each route, the
/// two tables and the clock.
pub struct RateLimiter {
    limits: RateLimits,
    routes: HashMap<(Method, String), LimitClass>,
    clients: Mutex<Table<(LimitClass, ClientKey)>>,
    accounts: Mutex<Table<(LimitClass, AccountId)>>,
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
            clients: Mutex::new(Table::new(limits.max_keys)),
            accounts: Mutex::new(Table::new(limits.max_keys)),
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

    /// Spends one request of `client`'s budget in `class`.
    ///
    /// # Errors
    ///
    /// [`RateLimited`] when none is left.
    pub fn admit_client(&self, class: LimitClass, client: ClientKey) -> Result<(), RateLimited> {
        let Some(quota) = self.limits.class(class).client else {
            return Ok(());
        };
        let now = self.now();
        self.clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .admit((class, client), now, &quota)
            .map_err(|wait| refuse(class, "client", wait))
    }

    /// Spends one request of `account`'s budget in `class`.
    ///
    /// # Errors
    ///
    /// [`RateLimited`] when none is left.
    pub fn admit_account(&self, class: LimitClass, account: AccountId) -> Result<(), RateLimited> {
        let Some(quota) = self.limits.class(class).account else {
            return Ok(());
        };
        let now = self.now();
        self.accounts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .admit((class, account), now, &quota)
            .map_err(|wait| refuse(class, "account", wait))
    }

    /// How many keys each table holds: clients, then accounts.
    pub fn tracked(&self) -> (usize, usize) {
        let clients = self
            .clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len();
        let accounts = self
            .accounts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len();
        (clients, accounts)
    }
}

/// The refusal for a wait of `wait` nanoseconds. The log line names the
/// class and the kind of budget, never the key.
fn refuse(class: LimitClass, scope: &'static str, wait: u64) -> RateLimited {
    debug!(class = class.as_str(), scope, "rate limited");
    RateLimited::new(Duration::from_nanos(wait))
}

/// The middleware: finds the class of the matched route, spends one
/// request of the client's budget or answers 429, and puts the account
/// budget of the class into the request for [`ws_core::SignedRequest`].
pub async fn limit(
    State(limiter): State<Arc<RateLimiter>>,
    mut request: Request,
    next: Next,
) -> Response {
    let class = limiter.class_of(
        request.method(),
        request
            .extensions()
            .get::<MatchedPath>()
            .map(MatchedPath::as_str),
    );
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip());
    let client = client_key(peer, request.headers(), limiter.limits.trusted_proxy_hops);
    if let Err(refused) = limiter.admit_client(class, client) {
        return refused.into_response();
    }
    if limiter.limits.class(class).account.is_some() {
        let limiter = Arc::clone(&limiter);
        request
            .extensions_mut()
            .insert(AccountLimit::new(move |account| {
                limiter.admit_account(class, account)
            }));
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
    fn keys_do_not_share_budgets() {
        let quota = quota(1, 60);
        let mut table = Table::new(10);
        assert_eq!(table.admit("a", 0, &quota), Ok(()));
        assert!(table.admit("a", 0, &quota).is_err());
        assert_eq!(table.admit("b", 0, &quota), Ok(()));
    }

    #[test]
    fn full_buckets_leave_the_table() {
        let quota = quota(2, 2);
        let mut table = Table::new(10);
        assert_eq!(table.admit("a", 0, &quota), Ok(()));
        assert_eq!(table.admit("b", 0, &quota), Ok(()));
        assert_eq!(table.len(), 2);
        assert_eq!(table.admit("c", 5 * SEC, &quota), Ok(()));
        assert_eq!(table.len(), 1);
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
    fn ipv6_groups_by_64_and_mapped_ipv4_is_ipv4() {
        let a: IpAddr = "2001:db8:1:2:aaaa::1"
            .parse()
            .unwrap_or(IpAddr::V6(Ipv6Addr::UNSPECIFIED));
        let b: IpAddr = "2001:db8:1:2:ffff:1:2:3"
            .parse()
            .unwrap_or(IpAddr::V6(Ipv6Addr::UNSPECIFIED));
        let c: IpAddr = "2001:db8:1:3::1"
            .parse()
            .unwrap_or(IpAddr::V6(Ipv6Addr::UNSPECIFIED));
        assert_eq!(ClientKey::of(a), ClientKey::of(b));
        assert_ne!(ClientKey::of(a), ClientKey::of(c));
        let mapped: IpAddr = "::ffff:192.0.2.7"
            .parse()
            .unwrap_or(IpAddr::V6(Ipv6Addr::UNSPECIFIED));
        let v4 = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7));
        assert_eq!(ClientKey::of(mapped), ClientKey::of(v4));
        assert_ne!(
            ClientKey::of(v4),
            ClientKey::of(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 8)))
        );
    }

    fn forwarded(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(
                "x-forwarded-for",
                HeaderValue::from_str(value).unwrap_or(HeaderValue::from_static("")),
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
        let headers = forwarded(&["198.51.100.9, 203.0.113.5", "10.0.0.2"]);
        // No trusted hop: the header is ignored.
        assert_eq!(client_key(peer, &headers, 0), key("10.0.0.1"));
        // One proxy: it appended the last entry.
        assert_eq!(client_key(peer, &headers, 1), key("10.0.0.2"));
        // Two proxies: the outer one appended the entry before.
        assert_eq!(client_key(peer, &headers, 2), key("203.0.113.5"));
        assert_eq!(client_key(peer, &headers, 3), key("198.51.100.9"));
        // A chain shorter than the hops uses its first entry.
        assert_eq!(client_key(peer, &headers, 9), key("198.51.100.9"));
        // No header: the peer.
        assert_eq!(client_key(peer, &HeaderMap::new(), 2), key("10.0.0.1"));
        assert_eq!(client_key(None, &HeaderMap::new(), 0), ClientKey::Unknown);
    }

    #[test]
    fn forwarded_entries_may_carry_ports_and_bad_ones_fall_back_to_the_peer() {
        let peer = Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)));
        for (entry, expected) in [
            ("192.0.2.1:443", key("192.0.2.1")),
            ("[2001:db8::1]:443", key("2001:db8::1")),
            ("2001:db8::1", key("2001:db8::1")),
            ("unknown", key("10.0.0.1")),
            ("", key("10.0.0.1")),
        ] {
            assert_eq!(
                client_key(peer, &forwarded(&[entry]), 1),
                expected,
                "{entry}"
            );
        }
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
