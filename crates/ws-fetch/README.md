# ws-fetch

Guarded HTTPS fetcher for a storage node's address. The hub fetches from an address a stranger chose; this crate makes one HTTPS request under the rules of `docs/decisions/0005-connect-a-node.md`, "Fetcher rules for the hub", and gives the caller the status, the headers it needs and a body no longer than the caller allowed, or a refusal.

Build step 4 of that decision. Nothing calls it yet; the media module will use it to fetch objects from a connected node and to deliver leases.

## Rules

Each rule names where the decision states it.

1. **Address** (rule 1). `check_address` takes a base URL as text and returns a `CheckedAddress` or an `AddressError`. It calls `ws_protocol::check_base_url` for the syntax of directory section 9.3 (one spelling per address, lower-case host, no trailing `/`, strict path segments, no user info, query or fragment). On top of that syntax it adds: scheme `https` only (not `http`); a DNS name, never an IP literal in any spelling (dotted decimal, bracketed IPv6); port 443 only or absent; `localhost` and names under `.localhost` (RFC 6761) refused before DNS.

2. **Range** (rule 2). `is_global` checks an `IpAddr` against the IANA IPv4 and IPv6 special-purpose address registries. Each refused range sits in one table with its name, its prefix and its length. For IPv6 everything outside `2000::/3` is refused, so the forms that embed an IPv4 address and unassigned addresses are too. See the table in the source.

3. **Resolve, check, connect** (rule 2). The `Resolver` trait (a name to a list of IP addresses; the fetcher adds port 443 itself) lets tests substitute a fake; `SystemResolver` calls `tokio::net::lookup_host` with the name made absolute, so the system's search domains do not apply. The fetcher resolves the name once, refuses if the list is empty, refuses if more than 32 addresses are returned, checks every answer as global, then tries the checked addresses in order inside one connect deadline (10 seconds for resolve, TCP and TLS together, capped by the total deadline). Each address gets an equal share of the time left, so one that never answers does not keep the next from being tried. Trying several addresses is safe because all of them passed the range rule before the first connection. TLS 1.3 verifies the name against the system's roots.

4. **Request** (rules 3, 4, 5). `GET` and `POST` only. `GET` with a body is refused. The request body is at most `MAX_LEASE_BATCH_LEN` (the largest thing the hub sends a node). The request path follows the same segment rules as `check_base_url` (no empty segment, no `.` or `..`, no percent-encoded `/`, `\` or `.`, no query, no backslash, no control character), validated before a slot is taken. Every header value must be a valid `HeaderValue` (no line break). The caller gives the method, the path under the base, headers from a closed list (`Content-Type` for POST bodies, `Whitespace-Grant` for the upload check at connect time), the body, the max answer body and the total deadline. The fetcher sends `Accept-Encoding: identity` and `Connection: close`. It refuses unless every `Content-Encoding` value is `identity` and every `Transfer-Encoding` token is `chunked`. Redirects are not followed: a 3xx is returned as an answer. The answer body is capped; a body longer than the cap is refused, not silently cut. The response head is at most 16 KiB and 64 headers. One connection per request, closed after it.

5. **Times** (rule 5). One connect deadline of 10 seconds covers DNS resolution, TCP and TLS together, never past the total deadline. 10 seconds for the response head, after the time the request body takes at 1 Mbit/s, 30 seconds without a received byte, and the caller's total deadline. `deadline_for_size` computes the deadline from an expected size at 1 Mbit/s, plus 20 seconds for the connect and head budgets, so the smallest fetch is not doomed. Formula: `ceil(size_bytes * 8 / 1_000_000) + 20`.

6. **Slots** (rule 6). `Slots` bounds concurrent fetches in total and per node (keyed by the checked host name). A per-node semaphore is created when a name is first seen and forgotten when its last reference (holder or waiter) goes away. A request that finds no slot waits up to 5 seconds, capped by the caller's total deadline, and is then refused with `no_slot`; when the caller's deadline ended the wait the error is `deadline`. Callers bound how many fetches wait by limiting the tasks they spawn.

## Refusal codes

| Code | Cause |
|---|---|
| `invalid_request` | The caller's method, header, path or body is not allowed |
| `name_not_resolved` | DNS resolution failed or returned no address |
| `address_not_global` | A resolved address is in a special-purpose range |
| `connect_timeout` | DNS resolution, TCP or TLS timed out |
| `tls` | The TLS handshake failed |
| `head_timeout` | The response head did not arrive in 10 seconds |
| `idle_timeout` | 30 seconds without a byte during the body |
| `deadline` | The caller's total deadline passed |
| `encoded` | The answer carries a compressed encoding |
| `too_large` | The body exceeds the caller's cap |
| `too_many_addresses` | The name resolved to more than 32 addresses |
| `no_slot` | No fetch slot available within 5 seconds |
| `no_roots` | The system holds no certificate root |
| `tls_setup` | TLS 1.3 cannot be set up |
| `unavailable` | The node is unreachable |

`AddressError` has its own codes (`address_length`, `not_https`, `ip_literal`, `port`, `bad_name`, `malformed`), separate from `FetchError`. User info, query, fragment, upper-case hosts, trailing slashes and other syntax violations end as `malformed` through `ws_protocol::check_base_url`.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Resolver as a seam | A trait the system resolver implements and tests replace | A seam on the address check: the check is a pure function over the input, cheap to test without a seam; the resolver touches the system and needs a seam for fast, deterministic tests |
| One connection per request | A new connection each time, closed after | A pool: adds state the stranger's timing can observe; the later HTTP/2 step changes the picture |
| Try addresses in order | Connect to the checked addresses in order inside the connect deadline | First address only: breaks dual-stack nodes from an IPv4-only hub; trying several is safe because all passed the range rule |
| Slots with per-node enforcement | A per-node semaphore keyed by the checked host name, forgotten when its last reference (holder or waiter) goes away | The per-node map left for the later caller: the total bound alone lets one slow node consume every slot |
| No public bypass | The constructor always applies the address and range rules; there is no flag, feature or variable that allows loopback | A test-only feature: features unify across the workspace, and integration tests do not see `cfg(test)` |
| Resolver returns IP addresses | The resolver returns `Vec<IpAddr>` and the fetcher builds `SocketAddr::new(ip, 443)` | Returning `Vec<SocketAddr>`: a custom resolver could pass a non-443 port or a non-zero IPv6 scope id |
| Address and path syntax from ws-protocol | `check_address` calls `ws_protocol::check_base_url` for section 9.3 and adds the fetcher's own rules; request paths use `ws_protocol::check_path` | A second copy of the syntax in this crate: two copies of a security rule drift |

## Not verified

The successful path over real TLS to a global address cannot run on this machine or in CI. The fetcher's composition (resolve, check, connect, TLS, request, timeouts) is tested through fake resolvers, counting connectors and in-memory duplex streams. The TLS stack is the same as `crates/ws-hetzner` uses and is tested there against a real connection.

## Not here yet

Each is a later change: any caller in the media module; any route; the node's side; the egress rule in `infra/`; the per-account bound (belongs to the caller); a proxy for viewers; HTTP/2.
