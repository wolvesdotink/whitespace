# ws-fetch

HTTPS for a hub and its storage nodes: the guarded fetcher for an address a stranger named, the check of a node before the hub connects it, and `HubClient`, a node's client for its hub.

The hub fetches from an address a stranger chose; this crate makes one request under the rules of [decision 0005](../../docs/decisions/0005-connect-a-node.md), "Fetcher rules for the hub", and gives the caller the status, the media type and a body no longer than the caller allowed, or a refusal. The organisations module checks an organisation's website with it. The media module checks nodes with it, and will fetch objects from a connected node and deliver leases with it. `ws-web-push` sends wake-ups with it, to the push services of browsers and to the servers of distributors.

`Http2Client`, `HubClient` and `OperatorClient` are no part of the guarded fetcher: `ws-phone-push` calls Apple's push service with the first and Google's with the second, and `ws-stripe` calls Stripe with the second. Their code names the hosts. The third calls a service that the operator of the process names in the settings, such as a storage bucket.

## Use

`check_address` turns a base URL into a `CheckedAddress`. A `Fetcher`, built once with its `Slots`, takes a `FetchRequest` for it. `deadline_for_size` gives the total deadline for an expected size. Its `Egress` says which process connects: the caller's own, or the fetch process below.

`Fetcher::has_txt` asks the system's resolver whether a TXT record of a name is a given value, which proves an organisation's website by its DNS. It answers yes or no, never what the records hold.

`check_node` runs the hub's checks 3 and 4 of the decision through a `Fetcher`, for the account of a `Trial`: the description, an upload, a lease of one hour and a read back, all within `NODE_CHECK_TIME`. The object is random bytes, never the caller's. A failure is a `NodeCheckError`: show a person the message of its variant, never the `FetchError` inside, which tells whether a name leads into the hub's network. The caller counts attempts, and holds no transaction and no lock meanwhile. `confirm_provider` runs check 3 alone, for the daily check of a connected node. `fetch_object` and `deliver_lease` are what a publication and a renewal ask of it, with the same errors; the caller checks the bytes against the content id and an acknowledgement against its lease. `upload_object` sends a node an object of up to 1 GiB, such as a video, under a grant of the caller's. Its body is `Pieces`: a size, and a channel that brings the bytes. The capacity of that channel and the size of a piece are what the caller keeps in memory.

`Trial` signs the grant and the lease of that check. `ws-conformance` uses it too, with an HTTP client of its own.

`HubClient` is for the other direction. A node's operator names the hub, so none of the address rules below apply: it takes `https` with any host and port, and plain `http` only to a loopback address. `post` and `send` serve a host that the hub's own code names, such as Google's. Each request has a connection of its own, and it shares the fetcher's TLS, answer and time rules (3, 5 and 6). Its base must never come from a request.

`Http2Client` sends `POST` requests over HTTP/2 to one service. It takes a base as `HubClient` does, opens one connection at the first request, keeps it and opens another after a failure. The answer and time rules (5 and 6) hold for it, but it offers TLS 1.2 beside 1.3. Its base must never come from a request either.

`OperatorClient` sends any method, with a body and headers of the caller's, to the service at one base, and returns the whole head of the answer. It takes a base as `HubClient` does, so a service in the operator's own network needs a certificate that the system trusts, unless it listens on loopback. It keeps connections for 30 seconds and shares the TLS, answer and time rules. It sends each request once; whether to repeat one is for the caller, who knows if that is safe. Its base must never come from a request.

## The fetch process

`Fetcher` with `Egress::Process(socket)` makes no connection itself. It checks the request, holds the slot and hands the request over the Unix socket to the program `ws-fetch` (`src/main.rs`), which resolves, checks, connects, speaks TLS and HTTP, and returns the answer or the `FetchError`. The body of a request passes through as it comes, at most 64 KiB at a time. One connection to the socket is one fetch, or one question for a TXT record, and one process. It ends after its answer or when the hub hangs up, and systemd ends one that does not, after `RuntimeMaxSec` of the unit, which must stay above the longest deadline. The hub waits 2 seconds past the deadline: a process that has said nothing by then is `FetchError::NoProcess`, the hub's fault and never the node's. No attempt to connect a node counts for it. The owner of a website still waits the minute between two checks.

The process is worth something only with what confines it, which `deploy/` sets up on the hub's server: the user `ws-fetch`, the units `ws-fetch.socket` and `ws-fetch@.service`, and the rule of `deploy/files/ws-fetch.nft`. So a fault in this crate, in its checks as in its TLS and HTTP, reaches neither the database nor the files nor the metadata address nor another fetch, and holds no secret but what the one request carries.

`ws-api` uses it if `WS_FETCH_SOCKET` names the socket, for nodes and for organisations' websites. `ws-worker` uses it in the same way for the servers of distributors, which strangers choose. The other pushes connect from `ws-worker` itself: the code names their hosts.

## Rules

1. **Address** (`src/address.rs`). The syntax is `ws_protocol::check_base_url`. On top of it: `https`, a DNS name and never an IP literal, port 443 or none stated, not `localhost` or a name under it.
2. **Range** (`src/ranges.rs`). Every address the name resolves to must be global unicast, and there are at most 32. For IPv6 everything outside `2000::/3` is refused, which covers the forms that embed an IPv4 address. The name is resolved as an absolute one, so the hub's own search domains do not apply.
3. **Connection** (`src/request.rs`). A new one per request, to an address that was checked, on port 443, with TLS 1.3 against the system's roots. The addresses are tried in order; each gets an equal share of the connect time that is left, so one that never answers does not keep the next from being tried.
4. **Request**. `GET` without a body, or `POST` with at most a lease batch. `Fetcher::upload` sends a `POST` of up to 1 GiB as its pieces come and states its length, which a node asks for. Of the caller's headers only `Content-Type` and `Whitespace-Grant` are taken. The path follows the syntax of a base URL's path. `Fetcher::push` is the one other form: a `POST` to a push service with a body of the hub's own, which is empty for a browser, with the path and query as the service gave them and the caller's headers. Every other rule holds for it too.
5. **Answer**. A redirect is returned, not followed. An answer with a content or transfer coding other than `identity` and `chunked` is refused, and so is one over the caller's cap, before its body if it declares its length; that refusal carries the status, because an error page is often larger than the file asked for. The head is at most 16 KiB and 64 headers.
6. **Times**. 10 seconds to resolve, connect and shake hands; 10 for the head, after the time the request body takes at 1 Mbit/s, or three minutes after the last piece of an upload; 30 without a received byte, or without room for the next piece of an upload; and the caller's total deadline over all of it.
7. **Slots** (`src/slots.rs`). A bound in total and one per DNS name. A request waits up to 5 seconds for a slot. The bound per account is the caller's.

`FetchError::code` and `AddressError::code` give a stable code for logs.

## Decisions

| Chosen | Rejected, and why |
|---|---|
| A question for TXT records written here, over TCP to the first resolver in `/etc/resolv.conf` (`src/txt.rs`) | A DNS library: a second resolver with a cache and far more code, for one question whose answer the system's resolver already checked. UDP: an answer can be cut short or forged |
| `Fetcher::push` beside `fetch`, for the endpoints of push services | A query and an empty path segment in `FetchRequest`, which no request to a node needs |
| The whole fetch in the process | A process that only opens the connection and hands it to the hub: smaller, and needs no resolver, but the TLS and HTTP of strangers stay beside the database's password |
| A process per fetch, started by systemd | One that runs all the time: a node that takes it over reads every other fetch |
| A user of its own and a rule for it | A rule for the hub's user that leaves only the database open: no process, but the database is what must stay out of reach |
| `Egress` as an argument | A socket looked for at a fixed path: a hub that does not find it would connect itself, and nobody would know |
| An upload in pieces through the hub and the process | The body in memory, as every other request has it: a few videos of 1 GiB would take all of a server. A file that the process opens: it can reach no file of the hub, and storage in a bucket has none |
| Up to an hour for one upload, by the grant, and 30 seconds for a node that takes nothing | The time of the size at 1 Mbit/s alone, 2 hours and 23 minutes for 1 GiB: the node refuses what comes after the hour. A shorter time: a line at home sends 1 GiB in the hour at 2.4 Mbit/s |
| One connection per request to an address a stranger named | A pool: it adds state whose timing a stranger can observe |
| The address and path syntax of `ws-protocol` | A second copy here: two copies of a security rule drift |
| `HubClient` as a type of its own, which takes no `CheckedAddress` | A switch on `Fetcher` that turns the address rules off: one wrong caller would send the hub to a stranger's address unchecked. An HTTPS client in `ws-storage-http`: a second copy of the TLS and answer rules |
| `OperatorClient` as a type of its own | A flag on `Fetcher` that lets private addresses through: passed by mistake, it would open the hub's network to a stranger's address |
| It keeps connections, up to 32 | One per request, as `HubClient`: a storage backend reads a file in many requests, and each would wait for a handshake |
| TLS 1.2 beside 1.3 for `Http2Client` alone, for the owner to confirm | 1.3 alone, as everywhere else: Apple promises "TLS 1.2 or later", and if its service had no 1.3, no iPhone would be woken |
| HTTP/2 with hyper's own feature, which brings the crates `h2` and `fnv` | HTTP/1.1: Apple does not speak it. An HTTP/2 library beside hyper: a second stack |
| `check_node` and `ws-conformance` share what they sign and how they read a lease answer (`Trial`), not the requests | A trait for the transport, which the suite would fill with plain HTTP: it opens the hub's check to a client without the address rules |
| `check_node` sends nothing but `GET /provider` before the answer names the provider | All steps at once, which is faster, but posts a grant and a body to a host that never agreed |
| No way to allow loopback in the fetcher: tests replace the network inside the crate | A feature or a flag for tests: features unify across the workspace, so a release could carry it |

## Not verified

No test runs TLS to a global address: neither CI nor a development machine has such a node. The fetcher's tests run the composition over a fake network and the request over an in-memory stream; those of `check_node` run both over TLS in memory, to a node that is not `ws-node`. `HubClient`, which shares the handshake, is tested over TLS on loopback. `deploy/prove/run.sh` shows the fetch process under its real units and firewall, up to a server that speaks no TLS.
