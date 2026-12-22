# 0005: Connecting a storage node to an account

Status: proposed, 2026-12-22. Applies to `crates/modules/media`, `bins/ws-node`, `bins/ws-conformance`, the protocol documents and `infra/`.

## Decision

We let a person connect one `ws-node` to their account, after the node's operator runs a command that names the account and the hub and produces a signed connection statement. The person gives that statement to the app, which sends it to the hub. The hub verifies the statement and the address, runs one upload check, and records the connection. Version 1 allows one node per account, photos only, direct loading only after the viewer agreed for that account, and no proxy. The media module owns the connection record, the directory module reads connected nodes through a `ws-core` trait to sign their provider entries, and no module depends on another.

The hub keeps a **provider record** per provider id: the node's verifying key, its current base URL and the last accepted `issued_at`. No account id on the record. It lives while any account has this provider as its upload target, or any live manifest names it, or its last accepted `issued_at` is younger than the replay window (60 minutes plus 300 seconds); when none of the three holds, the hub drops it. Apart from the record, each account has at most one **upload target**: a provider id (the node new uploads go to), or none (hosted storage). `POST /media/nodes` with a statement of the node that is already the target, under the same key and with a newer `issued_at`, updates the base URL in place; with another node's statement it is refused until the person disconnects. `DELETE /media/nodes` ends the upload target only: old posts keep loading from the node while it serves them, and the hub keeps renewing their leases at the provider record as long as a live manifest names it.

The connection statement is signed by the node's ML-DSA-65 identity key, which the node generates at first start and keeps with its state; its provider id is the key id of that identity key and is no longer a free setting (`WS_NODE_PROVIDER_ID` goes away). The statement proves that the operator controls the node and agrees to serve this account. The rejected alternative is the first version's: no signature, the hub checks only over HTTP, which proves nothing about who controls the node and lets any account connect anyone's node.

## Criteria

1. The person proves they control the node. The node's operator proves they agree to serve the account.
2. The hub can still fetch and scan every object before publication (plan, "Storage providers", constraint 2).
3. The hub can delist any hash (plan, "Storage providers", constraint 2; storage section 16).
4. Viewers learn when media comes from a node and choose whether to load from it (plan, "Storage providers", constraint 1).
5. No module depends on another (architecture test `crates/ws-app/tests/module_boundaries.rs`).
6. Small build steps, each a few hundred lines.

## The node's identity key

The node generates an ML-DSA-65 identity key at its first start and stores it with its state. Its provider id is the key id of that key (directory section 9: "the provider id, which is the key id of the identity key"). `WS_NODE_PROVIDER_ID` is removed: the provider id follows from the key. The provider description at `GET {base}/provider` claims the provider id but carries no identity key (HTTP binding section 3.2: the description holds only the provider id, versions, limits and extensions). The identity key is not in the description because the provider identity key signs nothing in version 1 (storage section 3). This decision gives it its first signature: the connection statement.

The connection statement is a new signed structure. It belongs in the storage protocol or the directory protocol; the storage protocol defines the other structures the provider identity key could sign (storage section 20, question 7: "receipts"), and the connection statement is about storage, so the storage protocol should define it. It needs a type code from the unassigned range (storage section 6.5: codes 6 to 15 are not assigned) and a context string under `whitespace/storage/`.

Fields of the connection statement: the hub root key's key id (32 bytes), the account id (16 bytes), the provider's base URL (a length and the bytes), and an issued-at time by the node's clock. The provider id is the envelope's signer key id (storage section 6.2: signer key id at offset 6, 32 bytes), not a payload field. It is signed by the node's identity key with ML-DSA-65. A signed connection statement with the identity verifying key appended, in a form a person can paste, is the **connect code**. At 5388 bytes with a typical URL it does not fit a QR code (at most 2953 bytes).

Protocol changes needed: a new structure type and context string in the storage protocol. The HTTP binding's sections 6.3, 9 and 10 say `account_not_served` on leases only for accounts the provider ended (HTTP binding section 13, item 11); the node's check of a served-accounts set for uploads (HTTP binding section 10: "A provider MAY refuse uploads for accounts it does not store for") is not in the lease path. Build step 2 adds the served-account check to the lease path.

## Who may connect

The operator runs a command on the node:

```
ws-node --connect <hub root key id> <account id> <https base URL>
```

The hub root key id comes first because the statement signs it (see "The node's identity key"). The public address comes from the command because `bins/ws-node/src/config.rs` knows only the local listen address (`WS_NODE_ADDR`, default loopback); the hub root key id is not in the node's settings either (only `WS_NODE_HUB_GRANT_KEY`, the rotating grant key). A node can serve accounts of only one hub: its README says "one binary that serves the HTTP binding for one hub", and it takes one hub grant key. The hub root key id is an argument to the command, not a setting, for the connection statement's sake. Rejected: a `WS_NODE_HUB_ROOT_KEY_ID` setting (one more thing to set before the first connect, and the node already serves only one hub). The command records in the node's state that the node serves this account. It prints the connect code: the signed connection statement with the identity verifying key, in a form the person can paste.

The person opens the app, taps "Connect a storage node" in settings, and pastes the code. The app sends the code in the signed request `POST /media/nodes`.

The node refuses uploads and leases for an account it does not serve. The upload path checks `policy.serves` for the account (`crates/ws-storage/src/provider/upload.rs:201`); the lease path does not check it (`provider/lease.rs` checks the grant key and the account's ended state but not the served set). `UploadPolicy` holds a set fixed at start (`crates/ws-storage/src/policy.rs`: `served: Option<Arc<HashSet<AccountId>>>`), and `bins/ws-node/src/lib.rs` does not fill it (it builds `UploadPolicy::new()` without `serve_only`). The `--connect` command writes the account to a served-accounts table in the node's Postgres state. The claim (`ClaimMode::Bind`, `bins/ws-node/src/lib.rs:91`) is exclusive: nothing else writes the provider state while the node runs, but the served-accounts table is outside the claimed state and the `--connect` command writes it directly. The node reads the served-accounts table from its Postgres state on each upload and each lease call, so `--connect` needs no restart. `UploadPolicy` changes: the fixed `HashSet` is replaced with a query to the state store, or with an `Arc` that the node reloads on each call. The hosted provider keeps its fixed policy. Rejected: a set fixed at start (the hub's upload check at connect time would be refused until the operator restarts the node, and the connect flow would need a step people forget).

The hub verifies the statement:

1. The key id of the verifying key in the code equals the envelope's signer key id (the identity key's key id is the provider id, by directory section 9.1).
2. The signature holds.
3. The account in the statement is the caller's account.
4. The hub root key id in the statement is this hub's root key id.
5. The statement's `issued_at` is at most 300 seconds ahead of the hub's clock (the skew of storage section 13) and at most 60 minutes behind it. The hub keeps, per provider id, the `issued_at` of the last statement it accepted, and accepts only a strictly newer one: this refuses a replay after a disconnect and an older statement that would roll an address back.
6. The address rules of the fetcher below pass for the base URL in the statement.
7. `GET {base}/provider` answers with a description whose provider id equals the statement's, and that lists protocol version 1.
8. One upload check passes (see "Connect-time checks"), over HTTPS for the named account.

Only then does the hub record the connection.

One node per account in version 1. A node may serve several accounts, each by its own statement. The address in the provider entry of a provider id changes only through a newer statement signed by the same identity key, never because a second account names another address. A person who has no shell on the node (a hosted box) is out of version 1.

Rejected: an allowlist in the node's settings alone (the hub sees no proof); a one-time secret alone (proves control once, gives the node no say over which account).

## Fetcher rules for the hub

The hub fetches from an address a stranger chose. These rules apply to every HTTP request the hub makes to a node's address, at connect time and later.

1. **The address is `https`, a DNS name (no IP literal), port 443 only.** Rejected: any port, since the hub becomes a port scanner of strangers' hosts.
2. **Resolve, check, connect to the checked address.** The hub resolves the name once, refuses unless every answer is a global unicast address, connects to exactly the address it checked, and verifies the TLS certificate for the name. "Global" is defined by exclusion of every special-purpose range of the IANA IPv4 and IPv6 special-purpose address registries (RFC 6890 and its updates). Refused IPv4 ranges: `0.0.0.0/8` ("this network"), `10.0.0.0/8` (private), `100.64.0.0/10` (carrier-grade NAT), `127.0.0.0/8` (loopback), `169.254.0.0/16` (link-local), `172.16.0.0/12` (private), `192.0.0.0/24` (IETF protocol assignments), `192.0.2.0/24` (documentation), `192.88.99.0/24` (6to4 relay anycast, deprecated), `192.168.0.0/16` (private), `198.18.0.0/15` (benchmarking), `198.51.100.0/24` (documentation), `203.0.113.0/24` (documentation), `224.0.0.0/4` (multicast), `240.0.0.0/4` (reserved), `255.255.255.255/32` (broadcast). For IPv6 only `2000::/3` can be global, the one block IANA assigns global unicast addresses from, so an unassigned address is refused too. Refused IPv6 ranges: `::` (unspecified), `::1` (loopback), `64:ff9b::/96` (NAT64), `64:ff9b:1::/48` (NAT64), `100::/64` (discard-only), `2001::/23` (IETF protocol assignments, includes Teredo `2001::/32`), `2001:db8::/32` (documentation), `2002::/16` (6to4), `3fff::/20` (documentation), `5f00::/16` (segment routing), `fc00::/7` (unique local), `fe80::/10` (link-local), `fec0::/10` (site-local, deprecated), `ff00::/8` (multicast), and the IPv4-mapped (`::ffff:0:0/96`), IPv4-compatible (`::/96`, deprecated) and IPv4-translated (`::ffff:0:0:0/96`) forms, refused without condition. The list is checked against the registries when the fetcher is built (read, not verified against the registries themselves).
3. **No redirects.** HTTP binding section 8.3 already forbids redirects on downloads.
4. **`Accept-Encoding: identity`.** A compressed answer is refused.
5. **Times.** A connect timeout of 10 seconds, a timeout of 10 seconds for the response head (after the time the request body takes at the minimum rate: 70 seconds for the largest lease batch, 8659044 bytes), and a total deadline per request that follows from the expected size at a minimum rate. For a 64 MiB photo original at 1 Mbit/s: 64 * 1024 * 1024 * 8 / 1000000 = 537 seconds, so the total deadline is about 540 seconds. The 30 seconds without a received byte stay as a further limit. **Sizes.** A cap per kind of answer. The provider description without extensions is at most 52 bytes (1 version + 32 provider id + 1 version count + 8 versions + 8 max object size + 2 max lease batch); with the extension list of storage section 6.6 at its limit: 52 + 8225 = 8277 bytes. A lease batch answer of 16 acknowledgements with the largest extension list: 1 version + 2 result count + 16 * (1 tag + 2 length + 10309 acknowledgement) + 8225 extensions = 3 + 164992 + 8225 = 173220 bytes. An error body: 4 KiB. An object: the exact size its manifest entry signs, at most the limit for its role. The size limits of storage section 7.2 are per role: 4 GiB for originals, 1 GiB for renditions, 64 KiB for previews, 1 MiB for HLS playlists, 32 MiB for HLS segments. The scan's fetch stops at the scan's own limit (`ScanSize`, `crates/modules/media/src/hosted.rs`), which is at most the scanner's 64 MiB input limit.
6. **Bounded slots.** The hub's fetches from nodes get their own bounded slots, apart from the 2 slots (`SCAN_SLOTS`) that scan uploads on hosted storage and that wait on the in-process provider (`crates/modules/media/src/scan.rs`). A bound per node and per account, so slow nodes cannot stall publication for everyone else.

**Where it runs.** The hub's servers sit in a private network with the database and other services (`infra/servers.tf`: every pool server and the database join `hcloud_network.main`; `infra/firewalls.tf`: only port 443 on the hub role is open to the public). `infra/firewalls.tf` quotes Hetzner as not yet filtering the private network: "Can Firewalls secure traffic to my private Hetzner Cloud Networks? Not yet." The address rules keep the fetcher off private ranges. This is the only barrier unless the infrastructure adds one. The hub itself must reach the database over the private network, so an egress rule for the fetcher needs a host, a proxy or a user of its own rather than a block for the hub's host. As a step in `infra/`, the fetcher's egress should be restricted so that it cannot reach the private network. This is an open question.

**What the hub sends a node.** Grants and leases are signed statements for that provider and hold no secret; a grant names the content id, the account and the provider, and a lease names the content ids it keeps and how long (HTTP binding section 11). A hostile node can do nothing beyond what they grant: use a grant to accept the bytes it names, keep the objects its leases name. It cannot use a grant at another provider or for other bytes (storage section 10.2).

**Probing third parties.** Only a statement signed by the node's identity key makes the hub contact an address, so a stranger cannot point the hub at a host that never signed. After that, failed connection attempts are bounded: at most 3 per account per day, and the checks at connect time are reduced to what is needed (see "Connect-time checks").

## Publishing with a node

Walk of one photo post, bytes on the person's node:

1. **Grant.** The app asks the hub for an upload grant. The hub signs a grant that names the node's provider id (`crates/modules/media/src/routes.rs`, `POST /media/grants`; the grant answer carries the provider id and the base URL). Today the grant always names the hosted provider id. The change: the media module reads the account's connection record and, for a media type the node supports, names the node's provider id. The hub answers the node's address from the verified connection, so the app does not read the directory first.
2. **Upload.** The app uploads straight to the node's base URL with the grant in the `Whitespace-Grant` header (HTTP binding section 5; `packages/crypto/src/publish.ts`: the app reads the base URL from the grant answer, `grant.base_url`). The node verifies the grant against the hub's grant key from its configuration (`bins/ws-node/README.md`, `WS_NODE_HUB_GRANT_KEY`).
3. **Fetch and scan.** The hub fetches the object from the node over HTTP, following the fetcher rules, and verifies it against the content id and size. The location check is in `crates/modules/media/src/check.rs` (`fn locations`), called from `store.rs`. The object is fetched in `src/hosted.rs` (`fn fetch_object`) during `PUT /media/manifests/{manifest_id}` and checked against the manifest's entry. There is no separate "upload is done" call: the hub fetches when it receives the manifest registration. Today the fetch goes to the in-process hosted provider. The change: for a node's provider id, the fetch uses the fetcher over HTTP to the node's base URL.
4. **Manifest and lease.** The app signs the manifest with the node's provider id as the location of each object entry (storage section 7.3). Today the hub refuses a location other than the hosted provider with `unsupported_location` (`crates/modules/media/src/check.rs`, `fn locations`). The change: accept the account's node. The hub signs a lease and delivers it over `POST {base}/v1/leases` (HTTP binding section 6). Today the lease goes to the in-process provider (`crates/modules/media/src/store.rs`). The change: for a node, deliver over HTTP using the fetcher. A `POST {base}/v1/leases` carries up to 16 leases per batch (the description's `max_lease_batch`, HTTP binding section 3.2), each covering up to 2048 content ids per lease (storage section 10.4). The registration applies the lease only if every listed object is present (`Apply::IfAllPresent`, `crates/modules/media/src/store.rs:1002`). The HTTP binding has no such conditional operation: over HTTP a lease applies to every listed content id, present or not. What that leaves behind when objects are missing: holds on the present objects through the applied lease's deadline plus skew. A short initial lease limits this.
5. **Provider entry.** The hub's directory key signs the provider entry (directory section 9.2, structure type 51, context `whitespace/directory/v1/provider`). The entry carries the node's 1953-byte identity verifying key (directory section 9.1: `identity key`, `bytes[1953]`, encoded ML-DSA-65). The hub's only source for that key is the connect code, so the provider record stores it. The read trait in `ws-core` hands the directory the provider id, the key and the base URL, as `KeyRecords` hands it keys from the identity module. The viewer gets the post, verifies the manifest, looks up the node's provider id in the directory and finds the provider entry the hub signed. It reads the base URL from it. How long a client keeps using an old address after a change: the freshness deadline of a provider entry is its answered-at plus 86400 seconds plus 300 seconds (directory section 10.1), so at most 86700 seconds. The app's download code caches addresses in memory (`packages/crypto/src/download.ts`: `directoryAddresses` keeps a `Map` of lookups per returned function; each provider is asked once per function instance).
6. **Download.** The viewer fetches the object from the node and verifies it against the content id (storage section 5.3).
7. **Preview.** Before the viewer agreed (see "Viewers and privacy"), a picture from a node shows the display hints the hub already serves with the post: the blurhash and dominant colour (posts section 10.4; `crates/modules/media/README.md`, "What the scan yields"). The hub holds no stored preview today: the scan encodes a small preview and drops it (`crates/modules/media/README.md`, "Not here yet": "Previews from the scan. `derive` encodes one and the scanner drops it"). For media on a node the hub stores the small preview it derived at the scan, as an object on hosted storage, so a moderator can see the picture of a reported post when the node does not answer. The preview costs about 1 to 9 KiB per picture (a lossy WebP at quality 60, at most 128 pixels on its longer side: `crates/ws-imaging/README.md`, "Preview", which measured under 1 KiB for smooth images and 9 KiB for noise, against the protocol's 64 KiB cap of storage section 7.2 for role preview). It counts as the platform's cost. Whether viewers see the stored preview when a node is slow stays an open question ("Show the stored preview to viewers"). This is a build step before publication from a node is enabled.

**Stories.** Image stories are published and served on main (`crates/modules/stories/README.md`: "For an image story the manifest must already be published through the media module"). The same flow applies to them, with one more requirement: a story's manifest has an expiry time (stories section 7.3: "The manifest of an image story MUST have an expiry time"), so the lease keeps its objects until that time. The node's sweep deletes objects whose retain-until plus 300 seconds has passed. The conformance suite must check story expiry on a self-hosted node: upload an object, send a lease with a short retain-until, advance the provider clock past it, and verify that the node answers 404. This needs clock control, which the conformance suite's "later checks" require (`bins/ws-conformance/README.md`).

**What assumes the hosted provider today:**

| Place | Assumption | Change needed |
|---|---|---|
| `media/src/check.rs`, `fn locations` | Refuses any location but the hosted provider | Accept the account's node |
| `media/src/routes.rs`, grant route | Always names the hosted provider id | Name the node when the account has one and the type is supported |
| `media/src/routes.rs`, `fn get_manifest` | Filters locations to the hosted provider's id (`hosted.provider_id() == object.provider_id`) | Keep the locations of any provider id that has a live provider record, not only the current upload target |
| `media/src/hosted.rs`, `fn fetch_object` | Fetches from the in-process provider for scanning | Fetch over HTTP from the node using the fetcher |
| `media/src/hosted.rs`, `MIN_LEASE_TERM_SECS` | The minimum lease term of two days, used by the renewal margin | Leases at a node use the same two-day term |
| `media/src/store.rs`, lease delivery | Delivers to the in-process provider | Deliver over HTTP to the node |
| `media/src/store.rs`, renewal | Renews leases at the in-process provider | Renew at the node over HTTP |
| `media/src/store.rs`, `Apply::IfAllPresent` | Only the in-process provider applies a lease conditionally | Over HTTP a lease applies unconditionally |
| `media/src/store.rs`, erase and export | Account deletion erases the upload target; the provider record (no account id) goes by its own rule | Add the upload target to the deletion handler and the export; the provider record drops when no account targets it, no manifest names it, and the replay window has passed |
| `media/src/routes.rs`, `fn hosted` | Returns 503 `hosted_storage_off` when hosted storage is off | For a node, fetch over HTTP regardless of hosted storage state. The grant key and scanner must be split from `HostedMedia` (`media/src/hosted.rs`: the struct bundles `grant_key`, `scanner` and the hosted storage) so that a hub without hosted storage can still sign grants and scan uploads for nodes |
| `media/src/routes.rs`, grant route | Uses the in-process provider's upload usage to check limits | For a node, the upload limit has no call over HTTP; the grant counts only the hub's own limits (unexpired grants, byte limit from leases) |
| `crates/modules/directory/src/service.rs` | Hashes its static providers into a fingerprint and deletes other cached provider entries at start (`src/store.rs:1414`) | The directory step must keep connected nodes' entries, not delete them |
| `crates/modules/directory/src/service.rs` | Reads providers from a static map | Read connected nodes from the media module through a read trait in `ws-core` |
| `crates/modules/media/README.md`, delist list | The hub has one delist table for the hosted provider without sequence numbers (`media.delisted`, "Delisting") and no delist route | Build the per-provider, sequenced delist feed and its route |
| `bins/ws-node/README.md`, "Not here yet" | Lists the connect flow as not built | Remove the item |
| `crates/ws-storage`, lease path | No served-account check on the lease path (`provider/lease.rs`); `policy.rs` holds a set fixed at start; `bins/ws-node/src/lib.rs` does not fill it | Add the served-account check to the lease path; fill the set from the served-accounts table |

## Delisting and the law

The platform stays responsible for what the app shows (plan, "Storage providers", constraint 2). Three enforcements, with their times:

1. **The hub fetches and scans at publish time.** No object reaches a viewer through the app without the hub checking it first (storage section 8, the publish gate).
2. **Delist pages the node polls.** The node polls the hub at `GET {hub}/storage/v1/providers/{provider id}/delistings?after={cursor}` (HTTP binding section 7.1). The hub delivers pages signed by the hub grant key. Each page holds up to 1024 entries (HTTP binding section 7.1). The node applies each delisting and polls at least every five minutes (HTTP binding section 7.1: "A provider SHOULD ask at least every five minutes"). The node records the delistings and from that moment refuses uploads and reports the content id absent to every lease. The hub has no such per-provider feed today: the hub has one delist table for the hosted provider (`crates/modules/media/README.md`, "Delisting": `media.delisted` holds content ids and `provider_told`, with no sequence numbers and no route). The per-provider, sequenced delist feed and its route are a build step that comes before any publication from a node, and an addition to the table of what assumes the hosted provider. `ws-node` takes only a plain `http://` hub address today (its README: `WS_NODE_HUB_BASE` must be an `http://` URL, because delist pages are signed and a local proxy handles TLS). The node gains an HTTPS client for its poll, so an operator needs no extra proxy for it. Rejected: keeping the local proxy as a requirement, one more thing an operator must run.
3. **The app refuses delisted objects.** Wherever the hub serves a manifest, it names the delisted objects of it (HTTP binding section 7.2). A viewer's app does not display a delisted object, whatever the node serves. A viewer should re-check a post from the hub before it displays cached objects of it that it last checked more than 24 hours ago (HTTP binding section 7.2: "A viewer SHOULD fetch a post from the hub again before it displays cached objects of it that it last checked more than 24 hours ago").

What a node that is offline or hostile keeps serving: the bytes, to anyone who has the content id and asks the node directly, outside the app, without bound. It cannot make the app show them.

What a moderator sees of a reported post whose bytes are on an offline node: the preview the hub stored at scan time (see "Publishing with a node", step 8 of the build), the manifest and the post. The moderator can decide on the preview and the report. The hub delists the content ids at once; the node applies the delisting when it comes back online and polls.

**For legal review (no advice given):** erasure under the GDPR (Article 17) when bytes sit on a server the platform does not run; removal orders with a one-hour limit (Regulation (EU) 2021/784, cited in the plan under "Orders and suspicion of crimes", line 462) against a node that polls on its own schedule or is offline; what the terms must ask of a node's operator.

## A post's media cannot move in version 1

A post is immutable and names one manifest by its manifest id (posts section 5.1: "The post id is the content id of the envelope"; posts section 5.2: "A post never changes"). A manifest signed anew has another id, which no existing post names. So the tool "re-upload and sign a new manifest" does not work: it produces a new manifest id that no post names.

When a provider goes away for good, the posts whose bytes it held show their placeholder and no picture, for good, unless the person deletes and posts again.

What does work: the same node moving to a new address keeps its identity key and provider id and signs a new connection statement, so every old post finds it again. Moving between hosted storage and a node, or between two nodes with different keys: new posts go to the new provider, old posts stay where they are while the old provider lives. The hub keeps renewing their leases at the old provider's record as long as a live manifest names it.

A later version could let the hub suggest further locations beside a post. Storage section 7.3 says locations are hints and allows "one the hub suggests later, such as a proxy or a new provider after a creator moved their storage", with leases at the new provider. This is a later step and an open question, not part of this decision.

Before a person disconnects a node or cancels hosted storage, the app shows: "Posts whose media is on this provider will show their placeholder and no picture while it is gone. You can delete a post and post it again to move its media."

## Viewers and privacy

A node's operator sees the IP address of every viewer who loads media from it, the time, the content id and the user agent (HTTP binding section 11). Together with the leases, which name the manifest, the operator can tell which post each address looked at and when.

**The ask.** In version 1 the app loads no media from a node until the viewer agreed for that account. Until then a picture of such an account shows the display hints (blurhash and dominant colour) the hub serves with the post, with one control. In words: "This account keeps its media on its own server. Its operator can see your network address and what you load. Load from this server?" with the choices "Once" and "Always for this account". The choice is kept on the device only, never sent to the hub. This holds wherever the media appears: the feed, Explore, a profile, a shared link, a story, a notification.

No proxy in version 1 and no sentence that promises one. When the proxy is built it becomes the default and the question disappears for those who keep it.

| | Direct by default | Ask per account (chosen) | Proxy first |
|---|---|---|---|
| What the operator learns | Every viewer's address | Only the addresses of viewers who agreed | Nothing (the proxy's address) |
| What the viewer must do | Nothing | Agree once per account | Nothing |
| What the platform pays | Nothing | Nothing | The traffic of every node viewer |
| What must be built | Nothing extra | The ask screen, stored per account on device | A proxy process or route, with the fetcher rules |

Rejected: direct by default (a node operator sees every viewer's address without any notice, against criterion 4); proxy first (costs the platform the traffic of every node viewer from the start, and the proxy does not exist yet).

**Plan change.** The plan's sentence: "The app tells users this when they follow someone who self-hosts, and offers a setting to route such media through our proxy" (plan, "Storage providers", line 131). New wording: "When a viewer first sees a post whose media is on a self-hosted node, the app asks whether to load media from that account's server, and shows the operator's visibility. Version 1 has no proxy; it comes later as the default." This is an owner's choice because the plan's sentence changes.

**What the person who self-hosts loses.** Their pictures need a tap from each new viewer. This is the cost of version 1 for them.

## Viewers' requests to third parties

The path: a node's operator passes the connect checks with a name they control and later points the name's DNS at a victim, or at an address inside a viewer's own network. What the app can do natively about DNS resolution is not verified; in a browser the app cannot check what a name resolves to.

What bounds the harm:

- Only viewers who agreed for that account load at all (the ask above).
- A failed TLS handshake or a wrong object ends the attempt.
- A per-provider back-off in the app: after 3 failures, no request to that provider for 10 minutes.
- A viewer loads one object per image block of a post. A manifest holds 1 to 64 object entries (storage section 8: `object count`, `u16`, `1 to 64`). A post has 1 to 32 blocks (posts section 7: `block count`, `u8`, `1 to 32`), and posts section 10.3 says the viewer must not show an original the manifest holds that no image block names. So a viewer loads at most 32 objects per post. `downloadImage` (`packages/crypto/src/download.ts`) tries each location of one image in order, and each address of each location. One object has one location (the node's provider id), and one provider entry gives one or more addresses, usually one. The download makes one `GET` request per address (`download.ts:352`); on failure it moves to the next address, not back to the first. At most 2 downloads run at the same time per provider (`DOWNLOADS_PER_PROVIDER`, `apps/mobile/src/state/images.ts:43`) and 6 in all (`DOWNLOADS_AT_ONCE`, global across all providers). After 3 failures, 10 minutes of silence. With one base URL per node and one `GET` per address, at most `3 + (DOWNLOADS_PER_PROVIDER - 1) = 4` requests hit that provider before the back-off: 3 failures plus 1 concurrent in-flight slot. So in a 10-minute window a provider whose name now points at a victim receives at most 4 requests in the first seconds, then nothing.
- The hub re-resolves and re-checks each connected node's name daily and disconnects one that answers with a non-global address.

What remains open: a node that re-points its DNS after the daily check and before the next one has up to 24 hours of redirected traffic from consenting viewers. A shorter re-check interval reduces this, at a higher cost.

## Deletion and the lease term

Account deletion erases the account's upload target and its manifests (`docs/data-export-and-deletion.md`, "What deletion removes": "the account's registered manifests with their signed envelopes, the lists of their objects, their leases, and the account's upload grants"; the deletion test `bins/ws-api/tests/deletion.rs` checks that the database holds no rows naming the account). The provider record carries no account id; it goes when no account has it as an upload target and no live manifest names it and its last accepted `issued_at` is older than the replay window (see "Decision"). The account export lists the upload target.

After a deletion the hub stops renewing leases. An honest node deletes the bytes when the last lease ends plus the skew and its sweep. The lease term at a node is two days, the minimum the protocol and the code have: `MIN_LEASE_TERM_SECS` is `2 * 86_400` (`crates/modules/media/src/hosted.rs:309`), and the renewal margin of storage section 10.4 ("at least a day before") requires at least this.

The hub renews a lease when less than half the term remains plus a margin of 3600 seconds: `next_attempt = retain_until - term / 2 - 3600` (`crates/modules/media/src/store.rs:1670`). With a two-day (172800-second) term: the hub signs a lease with `retain_until` two days from now; the first renewal attempt fires at `retain_until - 86400 - 3600 = retain_until - 90000`, about 82800 seconds (23 hours) after issuance. So the hub renews roughly once a day per manifest.

What the daily renewals cost in calls: a `POST {base}/v1/leases` carries up to 16 leases per batch (the description's `max_lease_batch`, HTTP binding section 3.2); a lease covers one manifest (each lease lists the content ids of one manifest and keeps them until that manifest's term). A post with 64 objects needs one lease and one batch per day. An account with 100 posts on a node needs about 7 batches per day.

How long an honest node keeps a deleted account's bytes: the lease term (172800 seconds) plus the clock skew of 300 seconds (storage section 13) plus the cleanup time of one hour (storage section 10.4: "deletes the bytes within one hour of that point"), totalling 176700 seconds (about 2 days, 1 hour and 5 minutes). In practice, `ws-node`'s sweep interval is 300 seconds by default (`bins/ws-node/src/config.rs:76`, `WS_NODE_SWEEP_INTERVAL_SECS`, range 1 to 600), so the bytes go about 172800 + 300 + 300 = 173400 seconds after the last renewal (the term, the skew and up to one sweep), the upper bound for deletion right after a renewal.

How long a node may be offline before its media is lost for good: on restart the node runs `provider.recover()` then `decide_all()` (`crates/ws-storage/src/provider/recovery.rs:152`) before it starts serving (`bins/ws-node/src/lib.rs:109,141`), so expired objects are deleted before the hub can renew them. The worst case is an outage that starts just before a renewal fires: the remaining lifetime is then 90000 + 300 = 90300 seconds (about 25 hours), because the first renewal is scheduled at `retain_until - term / 2 - 3600` = 82800 seconds after issuance (`crates/modules/media/src/store.rs:1670`), leaving term / 2 + 3600 = 90000 seconds plus the skew. The best case is an outage right after a renewal: 172800 + 300 = 173100 seconds (about 2 days and 5 minutes). After about a day offline a node that restarts starts to delete media for good. This holds for any term: a longer term gives a longer grace period but also keeps a deleted account's bytes longer.

Nothing tells a remote node that an account ended today. `end_account` (`crates/ws-storage/src/state/postgres.rs:2612`, re-exported in `state/mod.rs:42`) is a local Postgres call for the hosted provider only. HTTP binding section 13, item 11 says: "Neither the storage protocol nor this binding has an operation for this; a provider the hub does not run is not told of a deletion." Storage section 10.4 says the same: "A provider the hub does not run learns nothing of a deletion in version 1 and keeps such objects until their leases end." Version 1 relies on the hub no longer renewing leases, so the bytes go when the leases run out.

Rejected: 24 hours (the renewal margin of storage section 10.4 says "at least a day before", so a 24-hour term breaks that margin and needs a protocol change; also, a day's outage loses everything). The 7-day default (a deleted account's bytes stay on a node for a week).

A node that is hostile or shared keeps the bytes without bound.

## Connect-time checks and the steps

At connect time the hub does only what proves the node works for this account:

1. Verify the connection statement (the identity key, the signature, the account, the hub, the age and replay check).
2. The address rules of the fetcher.
3. `GET {base}/provider`: the provider id equals the statement's, protocol version 1.
4. One upload under a grant for the account with a lease and a read back, over HTTPS. The conformance suite's own upload check does this (`bins/ws-conformance/src/check.rs`: `grant`, `upload`, `lease`). The hub runs that check, not the full suite. The suite today speaks plain HTTP only (`bins/ws-conformance/src/client.rs`) and uses a fixed account (`AccountId::from_bytes([1; 16])` in `check.rs`). Build step 6 changes both: the check needs HTTPS (the fetcher rules require it) and the caller's account.

The full suite is the operator's tool before connecting, not something the hub runs against a stranger's address on request. Rejected: the hub running all 27 checks on every attempt.

**Build steps.** Each is a few hundred lines, needs only the ones before it, and breaks nothing that works when it lands.

1. **The connection statement in the protocol crate with vectors.** Done. Structure type 6, context `whitespace/storage/v1/connection-statement`, in `crates/ws-protocol/src/connection.rs` with test vectors in `tests/vectors/connection-v1.json`. No route, no hub change.
2. **The node's identity key, `--connect`, the served-account check on uploads and leases.** First half done: the node generates an ML-DSA-65 key at first start, derives its provider id from it, and `WS_NODE_PROVIDER_ID` is removed. Open: the `--connect` command, which takes the hub root key id, the account id and the base URL, records the account in the served-accounts table and prints the connect code; the node's read of that table on each upload and each lease call; the served-account check in the lease path. Needs step 1 (the connection statement). No hub change.
3. **The viewer's ask-first loading.** The ask per account, stored on device. Must land before any publication from a node reaches viewers. Needs nothing before it.
4. **The fetcher with its rules.** Done. `crates/ws-fetch`: the address validation, DNS range check, TLS requirement, no-redirect rule, size and timeout limits, and per-node and total slot bounds. The fetcher tries resolved addresses in order inside one connect deadline; all pass the range rule before the first connection. Tests against each rule. No route. Needs nothing before it.
5. **`infra/` egress.** A rule that the fetcher's egress cannot reach the private network. Whether Hetzner's firewall can do this or a local rule is needed: not verified, an open question. Needs nothing before it.
6. **The HTTPS upload check for a named account.** The conformance suite's upload check (`bins/ws-conformance/src/check.rs`: `grant`, `upload`, `lease`) over HTTPS and for the caller's account, as a library the hub can call. The suite today speaks plain HTTP only (`bins/ws-conformance/src/client.rs`) and uses a fixed account (`AccountId::from_bytes([1; 16])` in `check.rs`): both change here. Needs step 4 (the fetcher).
7. **The hub's per-provider delist feed and the node's HTTPS poll.** The per-provider, sequenced delist list in `media` with the route `GET {hub}/storage/v1/providers/{provider id}/delistings?after={cursor}`. The node gains an HTTPS client for its poll. Needs step 2 (the node's provider id) but no other step.
8. **The preview store.** For media on a node, the hub keeps the small preview `derive` encodes, as an object on hosted storage. Needs the scan that already runs; the change is to store instead of drop the preview. This is before publication from a node.
9. **The connection record with connect and disconnect routes, the provider record.** `POST /media/nodes` and `DELETE /media/nodes`, the provider record and the upload target in `media`, connect-time checks 1 to 4 (the statement, the address rules, the provider description, the upload check over HTTPS for the named account), deletion of the upload target and export. Rate limit class for the new routes. Needs steps 1 (the statement), 4 (the fetcher), 5 (`infra/` egress) and 6 (the upload check).
10. **The directory's read of connected nodes.** The directory module reads connected nodes from the media module through a read trait in `ws-core` (as it reads keys from the identity module through `KeyRecords`), not a one-time write. The directory serves a provider entry for every live provider record; a disconnect alone changes no entry while manifests still name the provider. `ManifestRecords` is implemented by media and read by posts and stories; `ManifestUsers` is implemented by posts and stories and read by media; the direction here matches `ManifestRecords`. The directory's start keeps connected nodes' entries instead of deleting them: `crates/modules/directory/src/store.rs:1414` deletes entries of providers not in the static set, and must exclude providers known from the trait. Needs step 9.
11. **Grants for the node, the location check, the fetch for the scan, leases and renewals over HTTP.** In one step or behind one switch so publishing never half-works: the grant route names the node; the location check accepts the node; the fetch goes over HTTP using the fetcher; lease delivery and renewal go over HTTP. Needs steps 3 (viewer ask, so no publication from a node reaches viewers without the ask), 4 (fetcher), 5 (`infra/` egress), 7 (delist feed, so the node has a list to poll), 8 (preview store), 9 (connection record), 10 (directory entry).
12. **The app's connect screen.** The settings screen where the person enters the code, the progress, the error messages. Shows the full `ws-node --connect` command with the hub root key id and account id filled in. Needs step 9 (the route).
13. **The footprint's node section.** The footprint screen shows bytes stored on the node (from leases), objects and when the node last answered.
14. **The conformance checks that need the provider's clock (story expiry).** Clock-controlled checks in `ws-conformance` that upload, lease with a short retain-until, advance the clock and verify deletion.
15. **The proxy.** A route or process that fetches on the viewer's behalf with the fetcher rules, caching nothing that links a viewer to an object. When it ships, it becomes the default and the ask disappears for those who keep it.

## The connect flow and the footprint screen

**Connect flow in the app:**

1. The person taps "Connect a storage node" in settings.
2. "Enter the code from your node. Run `ws-node --connect <hub root key id> <account id> <https base URL>` on the node to get it." The screen shows the full command with the hub root key id and the account id filled in, so the person adds only the address. One field for the code (pasted). Rejected: entering only the base URL without a signed code (nothing would prove that the node's operator agrees to serve this account).
3. The app sends the signed request to the hub. The hub runs the checks. Progress: "Checking address", "Verifying provider", "Running upload check".
4. On success: "Connected. New uploads go to your node."
5. On failure, one message per step:
   - "The connection code has expired. Run the command again."
   - "The address is not reachable" or "The address must be HTTPS with a public name on port 443."
   - "The provider id does not match the node at this address."
   - "The node does not trust this hub's grant key. Add it to WS_NODE_HUB_GRANT_KEY and restart the node."
   - "The upload check failed. Run `ws-conformance` against your node first."
   - "You already have a connected node. Disconnect it first."
   The person fixes and retries.

The registration request ends at the request timeout (`WS_API_REQUEST_TIMEOUT_SECS`, 30 seconds by default) while the scan task goes on to the fetcher's deadlines (`crates/modules/media/README.md`, "Scanning": "A request that ends there gives up only that wait: what it waits for is its account's own earlier scan, which goes on").

**Footprint screen.** The plan names it under "Cost transparency" (line 257): "A personal 'Your footprint' screen: storage used, data served, and the estimated monthly cost of the account. It shows what connecting a storage provider would take off the platform's bill." For hosted storage the numbers come from the usage route. For a node: the hub knows bytes stored (from leases) and objects (from manifests), but not bytes served, since the node serves viewers directly. The screen shows: bytes stored on the node (the sum of the sizes of objects with live leases at the node), objects, and when the node last answered a lease. No saving is shown until the cost estimate exists (`crates/modules/costs/README.md` names no cost estimate yet; the plan says "the estimated monthly cost" but prices are not set). Rejected: showing a saving estimate before the cost page has a number.

**What the cost page shows.** The plan asks for "the share of media served from self-hosted nodes" on the public cost page (line 256). The hub does not know bytes served from a node, since the viewer fetches directly. The page shows the number of accounts with a connected node, not served bytes. This is an owner's choice because the plan's sentence changes. Rejected: the served-bytes figure the plan names (cannot be measured).

## Abuse and limits

- One node per account in version 1. A later version may allow more.
- A person may change their node at most once per hour. Rejected: no limit on changes (a person could cycle addresses and exhaust the fetcher's slots).
- The hub's fetches to a node follow the slot bounds of the fetcher rules (a bound per node and per account).
- The hub's lease deliveries to a node follow the same backoff as for the hosted provider.
- A node that answers slowly: the 30-second idle timeout and the total deadline of the fetcher rules. The registration request ends at the request timeout while the scan task goes on to the fetcher's deadlines.
- A node that serves different bytes to different viewers: the content id prevents wrong bytes (storage section 5.3). What it does not prevent: a node that serves correct bytes slowly, or not at all, to some viewers. The viewer sees the display hints (blurhash and dominant colour) until the bytes arrive.
- Failed connection attempts: at most 3 per account per day. Rejected: no limit on attempts (the hub becomes a probe tool).
- The daily re-check of the connected node's name: the hub re-resolves and verifies it, so a DNS change to a non-global address is caught within 24 hours. Rejected: checking only at connect time (a DNS change after that goes unnoticed).

## Metering and money

Self-hosting changes the costs:

- **Storage** is the person's own. The hub does not charge stored bytes at the node. The costs module's `stored_byte_seconds` come from the hosted provider's holds (`crates/modules/media/README.md`, "Settings": `WS_STORAGE_METER_INTERVAL_SECS`). Objects on a node have no such holds.
- **The hub still pays for:** the fetch and scan at publish time, lease delivery, the delist feed, the preview it stores, and proxy traffic once the proxy exists. These count as platform costs.
- **Commission.** The plan says commission is "at cost" (plan, "Commission at cost", line 260). A person who self-hosts takes storage off the platform's bill. The commission calculation in phase 7 accounts for lower costs.

## Changes needed in the plan and the protocols

- **Plan, "Storage providers".** Add: how the connect flow works. Change the sentence about the proxy notice (see "Viewers and privacy"). Change the cost page sentence (see "The connect flow and the footprint screen").
- **Storage protocol, section 6.5.** A new structure type and context string for the connection statement.
- **Storage protocol, section 10.4 and HTTP binding, sections 6.3, 9 and 10.** Add `account_not_served` on leases for an account the provider does not serve (not only for ended accounts as today). Section 6.3 defines the refusal code in a lease batch answer; section 10.4 defines the provider's check.
- **HTTP binding, section 13.** Add what a hub does when it works with a node: the hub fetches over HTTP, delivers leases over HTTP, and serves a per-provider delist feed.
- **Directory protocol, section 9.** No format change. The hub writes provider entries for nodes; the protocol already defines the entry.

## Open questions for the owner

1. **Ask per account or direct by default?** This decision asks per account. Direct by default is simpler but exposes every viewer's address. The choice belongs to the owner.
2. **Photos only in version 1, or also video?** The hub scans only JPEG, PNG and WebP today (`crates/modules/media/src/scan.rs`). Video needs `media_type_not_supported` to change. This decision covers photos only.
3. **What the terms say about a node operator's duty.** For legal review: apply delist pages, delete after leases end, cooperate with removal orders.
4. **A deletion signal to a node.** Neither the storage protocol nor the HTTP binding has an operation to tell a remote node an account ended. Version 1 relies on the hub no longer renewing leases. Whether a later version adds a hub-signed account-ending statement that the node polls (as it polls delist pages) or receives at a new endpoint.
5. **The connection statement's type code.** Code 6, the lowest unassigned code in the storage range 6 to 15. Rejected: a code from the directory protocol's range, since the statement is about storage.
6. **The public cost page sentence.** The plan says "the share of media served from self-hosted nodes", which cannot be measured. This decision proposes the number of accounts with a connected node. Rejected: the served-bytes figure the plan names.
7. **`infra/` egress for the fetcher.** Whether Hetzner's firewall can restrict egress on the private interface, and if not, what replaces it.
8. **Show the stored preview to viewers.** Whether to show the hub's stored preview to viewers when the node is slow, separately from using it for moderation.
9. **The 60-minute bound on the connection statement's age.** Enough for the operator to hand the code to the person, short enough that a leaked code expires.
10. **The preview on hosted storage.** Whether the hub stores a preview for media on hosted storage too, as it does for a node. Rejected for now: the hub already holds the bytes on hosted storage. A later change.
11. **The lease term at a node.** Two days is the minimum the protocol and the code have. A longer term, for example seven days, gives about six days of outage survival at worst (the term minus term / 2 minus 3600 plus 300 seconds), but a deleted account's bytes stay on the node for a week. The two-day term means about 25 hours at worst.
12. **Where previews live when hosted storage is off.** The grant key and scanner must be split from `HostedMedia` so that a hub without hosted storage can serve nodes. With hosted storage off, the stored preview has no place yet.
13. **How a phone gets the code from a node without pasting.** The connect code is about 7200 characters in base64url, too large for a QR code (at most 2953 bytes). Pasting from a terminal works when the person has access to the node's shell and the phone's clipboard. For a phone that cannot paste from the node: the node could serve the code at a local web page the person opens in a browser, or the node could push the code to the hub and the app could pull it after the person enters a short pairing token.
