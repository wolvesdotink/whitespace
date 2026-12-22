# 0005: Connecting a storage node to an account

Status: proposed, 2026-12-22. Applies to `crates/modules/media`, `bins/ws-node`, `bins/ws-conformance` and the protocol documents.

## Decision

We let a person connect one `ws-node` to their account, over HTTPS only, after the hub has verified the address, run the conformance checks and confirmed that the node trusts the hub's grant key. Version 1 allows one node per account, photos only, direct loading only, and no proxy. The media module owns the connection record, the directory module signs its provider entry, and no module depends on another.

The alternative we rejected is a protocol-level handshake in which the node's identity key signs a challenge. That needs the identity key to sign something, which storage section 3 says it does not in version 1, and it ties the connect flow to a protocol change. Instead the hub verifies the node over HTTP: it fetches the provider description, checks that the node trusts the hub's grant key by uploading a probe object under a grant, and runs the conformance suite. The person gives the hub the node's address and the node's provider id; the hub reads the identity key from the description and writes the provider entry.

## Criteria

1. The person proves they control the node. The hub must not fetch from addresses a stranger chose without limits.
2. The hub can still fetch and scan every object before publication (plan, "Storage providers", constraint 2).
3. The hub can delist any hash (plan, "Storage providers", constraint 2; storage section 16).
4. Viewers learn when media comes from a node and can choose a proxy (plan, "Storage providers", constraint 1).
5. No module depends on another (architecture test `crates/ws-app/tests/module_boundaries.rs`).
6. Small build steps, each a few hundred lines.

## What "connect" is

The person's device sends a signed request to `POST /media/nodes` with the node's base URL and provider id. The media module creates a `media.nodes` row for the account. No other module reads it. The hub then:

1. Checks the address against the fetcher rules below.
2. Fetches `GET {base}/provider` and verifies that the provider id matches and that the description lists protocol version 1.
3. Uploads a small probe object under a grant for the node's provider id. If the node accepts it, the node trusts the hub's grant key.
4. Runs the conformance checks that need no clock control (the 27 checks of `bins/ws-conformance` minus the later checks its README lists).
5. Signs a provider entry (directory section 9, structure type 51) with the node's identity key read from the description and the base URL as its address.

One node per account. An account has at most one row in `media.nodes`. A node may serve several accounts: the hub issues grants for each account that named it, and the node's `WS_NODE_MAX_ACCOUNT_BYTES` limits each. Version 1 does not enforce one account per node.

Where the record lives: the media module, which already owns grants, manifests and leases. The provider entry lives in the directory module, which signs it. The media module tells the directory module through a `ws-core` trait, as it already tells the posts module through `ManifestUsers`. No module crate depends on another.

Rejected: the identity module owning the record, since it owns accounts. The connection is about storage, and the media module already holds the hosted provider id and the grant key.

## Fetcher rules for the hub

The hub fetches from an address a stranger chose. These rules apply to every HTTP request the hub makes to a node's address, at connect time and later:

1. The address must be `https` with a valid public TLS certificate. No `http`, no self-signed certificates.
2. After DNS resolution, the IP address must be a global unicast address. Refuse loopback (`127.0.0.0/8`, `::1`), private (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `fc00::/7`), link-local (`169.254.0.0/16`, `fe80::/10`) and the cloud metadata address `169.254.169.254`. Refuse IPv4-mapped IPv6 addresses that map to a refused IPv4 address.
3. Resolve DNS once per request. Do not cache a resolved address across requests: a DNS answer that changes between the check and a later fetch must not reach a private address.
4. No redirects. The hub must not follow any redirect from a node (HTTP binding section 8.3 already forbids redirects on downloads).
5. Read at most 64 MiB per response body. Time out after 30 seconds with no received byte.
6. At most 4 concurrent requests to one node per account. At most 16 concurrent requests to one node across all accounts.

A test holds to each rule with a list of addresses the fetcher must refuse.

## What the hub checks at connect time and later

**At connect time:** the full sequence above. If any step fails, the connection is refused with a message that names the step. The person can retry.

**After connection:** the hub fetches objects from the node for the publish gate (storage section 8), sends leases (storage section 10.4) and polls delist pages (storage section 16). Each fetch follows the fetcher rules. If the node is unreachable for a request, the hub retries with backoff. If the node fails to answer a lease for 7 days, the hub marks the connection unhealthy and tells the person. The person sees the state on the footprint screen. If the node fails the next conformance run the hub attempts (once a day while unhealthy), the hub disconnects and tells the person.

## Publishing with a node

Walk of one photo post, bytes on the person's node:

1. **Grant.** The app asks the hub for an upload grant. The hub signs a grant that names the node's provider id (`crates/modules/media/src/routes.rs`, `POST /media/grants`). Today the grant always names the hosted provider id. The change: the media module reads the account's `media.nodes` row and, for a media type the node supports, names the node's provider id.
2. **Upload.** The app reads the base URL from the provider entry in the directory, verifies the provider entry's signature, and uploads straight to the node with the grant in the `Whitespace-Grant` header (HTTP binding section 5). The app verifies the node's TLS certificate. The node verifies the grant against the hub's grant key from its configuration (`bins/ws-node/README.md`, `WS_NODE_HUB_GRANT_KEY`).
3. **Fetch and scan.** The app tells the hub the upload is done. The hub fetches the object from the node by content id, following the fetcher rules, verifies it against the grant's content id and size, and scans it (`crates/modules/media/src/scan.rs`). Today the hub fetches only from the hosted provider. The change: the fetch uses the base URL from the provider entry.
4. **Manifest and lease.** The app signs the manifest with the node's provider id as the location of each object entry (storage section 7.3). Today the hub refuses a location other than the hosted provider with `unsupported_location` (`crates/modules/media/src/routes.rs:387`). The change: accept the node's provider id. The hub signs a lease for the node and delivers it over `POST {base}/v1/leases` (HTTP binding section 6). The node acknowledges.
5. **Provider entry.** The viewer gets the post, verifies the manifest, looks up the node's provider id in the directory and finds the provider entry the hub signed at connect time (directory section 9, structure type 51). It reads the base URL from it.
6. **Download.** The viewer fetches the object from the node and verifies it against the content id (storage section 5.3).
7. **Preview.** The hub holds the blurhash, dominant colour and small preview it made at scan time. When the node is slow or offline, the feed shows the preview (plan, "Storage providers").

**Stories.** The manifest's expiry time and the lease's retain-until work the same way. The node's sweep deletes objects whose retain-until plus 300 seconds has passed, as `ws-storage` already does. The conformance suite must check story expiry on a self-hosted node: upload an object, send a lease with a short retain-until, advance the provider clock past it, and verify that the node answers 404. This needs the "later checks" the conformance README lists under clock control.

**What assumes the hosted provider today:**

| Place | Assumption | Change needed |
|---|---|---|
| `media/src/routes.rs:387`, manifest registration | Refuses any location but the hosted provider | Accept the account's node |
| `media/src/routes.rs`, grant route | Always names the hosted provider id | Name the account's node when the account has one and the type is supported |
| `media/src/scan.rs`, fetch for scan | Fetches from the in-process provider | Fetch over HTTP from the node using the fetcher |
| `media/src/store.rs`, lease delivery | Delivers to the in-process provider | Deliver over HTTP to the node |
| `media/src/store.rs`, renewal | Renews leases at the in-process provider | Renew at the node over HTTP |
| `bins/ws-node/README.md`, "Not here yet" | Lists the connect flow as not built | Remove the item |
| `docs/protocol/directory.md` section 9 | Defines the provider entry; nothing writes one for a node | The hub writes one at connect time |

## Delisting and the law

The platform stays responsible for what the app shows (plan, "Storage providers", constraint 2). Three things enforce it:

1. **The hub fetches and scans at publish time.** No object reaches a viewer through the app without the hub checking it first (storage section 8, the publish gate).
2. **Delist pages.** The node polls the hub for delist pages (HTTP binding section 7.1; `bins/ws-node` already does this). A delisted content id is refused on upload and reported absent on every lease. The hub adds the node's content ids to the per-provider delist list (`crates/modules/media/src`, "Delisting").
3. **The app refuses delisted hashes.** A viewer's app does not display a delisted object, whatever the node serves (storage section 16). The hub tells viewers which objects are delisted wherever it serves a manifest (HTTP binding section 7.2).

A node that ignores delisting can still serve the bytes to anyone who knows the content id. It cannot make the app show them. The hub can stop listing the node as a location and disconnect it.

What a moderator sees of a reported post whose bytes are on an offline node: the preview the hub holds, the manifest, and the post. The moderator can decide on the preview and the report. The hub delists the content ids at once; the node applies the delisting when it comes back online and polls.

**For legal review:** whether the platform's responsibility under the Digital Services Act extends to bytes a node keeps after delisting, and what the terms must say about a node operator's duty to apply delist pages.

## Viewers and privacy

A node's operator sees the IP address of every viewer who loads media from it (HTTP binding section 11). The plan accepts this and requires a notice and a proxy option.

**The notice.** When a person follows someone who self-hosts, the app shows once: "This account stores its media on its own server. When you view their posts, the server operator can see your IP address. You can route media through our proxy instead." The setting is per followed account.

**The default.** Direct loading by default: version 1 ships without the proxy. The notice tells the person that a proxy will come. The alternative, proxy by default, would have the platform pay the traffic of every node viewer from the start. The proxy is built in a later step.

**The proxy.** A process on the hub's servers, or a route of `ws-api`, that fetches the object from the node on the viewer's behalf. The viewer's address never reaches the node. The proxy caches nothing that links a viewer to an object (principle 3). It verifies the object against its content id before serving it. What it costs appears on the cost page as proxy traffic under `infrastructure`.

**Abuse: requests to third parties.** A node's address in a manifest is a location hint (storage section 7.3). A malicious node address could make viewers' phones send requests to a third party. The fetcher rules (HTTPS only, global unicast only, no redirects) limit this on the hub side. On the viewer side: the viewer fetches only from addresses listed in a provider entry the hub directory key signed (directory section 9, structure type 51). The third party must have a valid public TLS certificate for that address, and the request is a `GET` for a content id that the third party does not serve, so it answers 404 and the viewer tries the next location. The rate of requests is bounded by the number of viewers who open the post. A person who changes their node address to point at a third party and then publishes a post causes at most one `GET` per viewer per object before the viewer gives up on that location.

## Moving and leaving

Locations are hints (storage section 7.3). A person who moves from hosted storage to a node, or back, or between nodes:

1. **New posts** go to the new provider. The hub issues grants for it.
2. **Existing posts** keep their manifest locations. A viewer that cannot reach the old location tries the next one, or the hub serves the preview. The person can re-upload each object to the new provider, sign a new manifest and re-register it. A tool in the app walks the person's manifests and does this.
3. **Bytes on the old provider** stay until their leases end, then are deleted by the sweep.

A node that disappears for good: the person's posts show the preview. The hub marks the connection unhealthy and then disconnected. The person can re-upload to hosted storage.

**Account deletion with a node.** The hub stops renewing leases at the node. The node keeps the objects until their leases end, then the sweep deletes their bytes within one hour (storage section 10.4). Today the hub tells only its own hosted provider of a deletion (`crates/modules/media/README.md`, "Account deletion"; the hosted provider ends the account's holds and stops serving at once). A provider the hub does not run learns nothing of a deletion in version 1 (HTTP binding section 13, item 11). The change needed: none for version 1. The hub simply stops renewing, and the objects go when their leases expire. The media README's "Not here yet" already names this. A deletion signal to the node is a later step (open question 5).

**Disconnecting.** The person removes the node from their account. The hub stops issuing grants and renewing leases for it. New posts go to hosted storage. Existing posts keep their locations until the person moves them.

## The connect flow and the footprint screen

**Connect flow in the app:**

1. The person taps "Connect a storage node" in settings.
2. The app shows: "Enter the address of your node and its provider id. You find both in the node's log at startup." Two fields: `https://` address and provider id. The address must match the syntax of the directory protocol (directory section 9.3): `https`, a DNS name or IP, an optional port and path.
3. The app sends the signed request to the hub. The hub runs the checks. Progress: "Checking address", "Verifying provider", "Running conformance checks".
4. On success: "Connected. New uploads go to your node."
5. On failure, one message per step:
   - "The address is not reachable" or "The address must be HTTPS with a public certificate."
   - "The provider id does not match the node at this address."
   - "The node does not trust this hub's grant key. Add it to WS_NODE_HUB_GRANT_KEY and restart the node."
   - "A conformance check failed: {name} ({binding section})."
   - "You already have a connected node. Disconnect it first."
   The person fixes and retries.

**Footprint screen.** The plan names it under "Cost transparency": "A personal 'Your footprint' screen: storage used, data served, and the estimated monthly cost of the account." For hosted storage the numbers come from the usage route (`GET /costs/usage`, costs README). For a node: the hub knows bytes stored (from leases) and objects (from manifests), but not bytes served, since the node serves viewers directly. The screen shows: bytes stored on the node (the sum of the sizes of objects with live leases at the node), objects, and when the node last answered a lease.

## Abuse and limits

- One node per account in version 1. A later version may allow more.
- A person may change their node at most once per hour.
- The hub's fetches to a node follow the rate limits of the fetcher rules (4 per account, 16 per node).
- The hub's lease deliveries to a node follow the same backoff as for the hosted provider.
- A node that answers slowly: the 30-second timeout of the fetcher rules. A scan that waits too long ends at the request timeout, as for the hosted provider.
- A node that serves different bytes to different viewers: the content id prevents wrong bytes (storage section 5.3). What it does not prevent: a node that serves correct bytes slowly, or not at all, to some viewers. The viewer falls back to the preview.

## Metering and money

Self-hosting changes the costs:

- **Storage** is the person's own. The hub does not charge stored bytes at the node. The costs module's `stored_byte_seconds` come from the hosted provider's holds (`crates/ws-storage/src/meter.rs`). Objects on a node have no such holds.
- **The hub still pays for:** the fetch and scan at publish time (one read of each object), lease delivery, delist page signing, the preview it stores, and proxy traffic once the proxy exists. These count as platform costs under `infrastructure`.
- **Commission.** The plan says commission is "at cost" (plan, "Commission at cost"). A person who self-hosts takes storage off the platform's bill. The footprint screen shows what connecting a node saves. The commission calculation in phase 7 accounts for this: the costs module's metering does not charge stored bytes at a node, so the person's footprint is smaller, and the platform's total cost is lower by the storage it no longer provides.
- **What the cost page shows.** The plan asks for "the share of media served from self-hosted nodes" on the public cost page. The hub does not know bytes served from a node, since the viewer fetches directly (costs README, "Not here yet"). The cost page shows the number of accounts with a connected node, not served bytes.

## Build steps

Each is a few hundred lines and needs only the ones before it.

1. **The fetcher with its rules.** A new crate or module in `ws-core` or a utility beside the media module. The address validation, DNS check, TLS requirement, no-redirect rule, size and timeout limits. Tests against each rule.
2. **The connection record and the connect route.** `media.nodes` table, `POST /media/nodes` route, `DELETE /media/nodes` route. The hub runs the fetcher checks, fetches the description, uploads the probe, and runs the conformance checks. Rate limit class for the new routes.
3. **The provider entry in the directory.** The directory module signs a provider entry when the media module tells it through a `ws-core` trait. The entry holds the node's identity key and base URL.
4. **Grants and leases for another provider.** The grant route reads `media.nodes` and names the node's provider id. The lease delivery goes over HTTP to the node using the fetcher. The lease renewal does the same.
5. **The hub's fetch and scan from a node.** The scan fetches over HTTP from the node instead of from the in-process provider. The `unsupported_location` check accepts the account's node.
6. **The app's connect screen.** The settings screen, the two fields, the progress, the error messages.
7. **The viewer's notice and the setting.** The notice when following someone who self-hosts. The per-account setting for proxy or direct. Direct only in this step.
8. **The footprint screen.** The screen with hosted and node storage, objects, last answer.
9. **The proxy.** A route or process that fetches on the viewer's behalf, with the fetcher rules, caching nothing that links a viewer to an object.
10. **The conformance checks for story expiry.** Clock-controlled checks in `ws-conformance` that upload, lease with a short retain-until, advance the clock and verify deletion.

## Changes needed in the plan and the protocols

- **Plan, "Storage providers".** Add: how the connect flow works, the proxy option and its default, the footprint screen's node section.
- **Storage protocol, section 20.** Close question 1 (the HTTP binding answers it) and add a question for how the hub fetches from a node address safely (the fetcher rules).
- **HTTP binding, section 13.** Add the reference provider's behaviour for a node: the hub fetches over HTTP, delivers leases over HTTP, and polls delist pages as the node already does in reverse.
- **Directory protocol, section 9.** No change to the format. The hub writes provider entries for nodes; the protocol already defines the entry.

## Open questions for the owner

1. **One node per account or more?** This decision allows one. A household or an organisation may want one node for several accounts, which version 1 allows from the node's side. Several nodes per account is a later question.
2. **Direct loading by default or proxy by default?** This decision ships without the proxy and defaults to direct. The alternative costs the platform the traffic of every node viewer from the start.
3. **Photos only in version 1, or also video?** The hub scans only JPEG, PNG and WebP today (`crates/modules/media/src/scan.rs`). Video needs `media_type_not_supported` to change. This decision covers photos only.
4. **What the terms say about a node operator's duty to apply delist pages.** For legal review.
5. **Whether to signal a deletion to a node.** Version 1 relies on lease expiry. A signal is faster but needs a new message or a protocol change.
6. **The probe object at connect time.** Its size and content, and whether the hub deletes it afterwards through a delist or lets the upload hold expire.
