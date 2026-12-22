# ws-fetch

Guarded HTTPS fetcher for an address a stranger named. The hub fetches from an address a stranger chose; this crate makes one request under the rules of [decision 0005](../../docs/decisions/0005-connect-a-node.md), "Fetcher rules for the hub", and gives the caller the status, the media type and a body no longer than the caller allowed, or a refusal. The organisations module checks an organisation's website with it. The media module will fetch objects from a connected node and deliver leases with it.

## Use

`check_address` turns a base URL into a `CheckedAddress`. A `Fetcher`, built once with its `Slots`, takes a `FetchRequest` for it. `deadline_for_size` gives the total deadline for an expected size.

## Rules

1. **Address** (`src/address.rs`). The syntax is `ws_protocol::check_base_url`. On top of it: `https`, a DNS name and never an IP literal, port 443 or none stated, not `localhost` or a name under it.
2. **Range** (`src/ranges.rs`). Every address the name resolves to must be global unicast, and there are at most 32. For IPv6 everything outside `2000::/3` is refused, which covers the forms that embed an IPv4 address. The name is resolved as an absolute one, so the hub's own search domains do not apply.
3. **Connection** (`src/request.rs`). A new one per request, to an address that was checked, on port 443, with TLS 1.3 against the system's roots. The addresses are tried in order; each gets an equal share of the connect time that is left, so one that never answers does not keep the next from being tried.
4. **Request**. `GET` without a body, or `POST` with at most a lease batch. Of the caller's headers only `Content-Type` and `Whitespace-Grant` are taken. The path follows the syntax of a base URL's path.
5. **Answer**. A redirect is returned, not followed. An answer with a content or transfer coding other than `identity` and `chunked` is refused, and so is one over the caller's cap, before its body if it declares its length; that refusal carries the status, because an error page is often larger than the file asked for. The head is at most 16 KiB and 64 headers.
6. **Times**. 10 seconds to resolve, connect and shake hands; 10 for the head, after the time the request body takes at 1 Mbit/s; 30 without a received byte; and the caller's total deadline over all of it.
7. **Slots** (`src/slots.rs`). A bound in total and one per DNS name. A request waits up to 5 seconds for a slot. The bound per account is the caller's.

`FetchError::code` and `AddressError::code` give a stable code for logs.

## Decisions

| Chosen | Rejected, and why |
|---|---|
| One connection per request | A pool: it adds state whose timing a stranger can observe |
| The address and path syntax of `ws-protocol` | A second copy here: two copies of a security rule drift |
| No way to allow loopback: tests replace the network inside the crate | A feature or a flag for tests: features unify across the workspace, so a release could carry it |

## Not verified

No test runs TLS to a global address: neither CI nor a development machine has such a node. The tests run the composition over a fake network and the request over an in-memory stream.
