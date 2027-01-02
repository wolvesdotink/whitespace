# 0005: Connecting a storage node to an account

Status: proposed, 2026-12-22. Applies to `crates/modules/media`, `bins/ws-node`, `bins/ws-conformance`, the protocol documents and `infra/`. Built so far: the connection statement (storage section 6.7), the node's identity key, `ws-node --connect` with the accounts a node serves, the fetcher (`crates/ws-fetch`) and its process on the hub's server, the node's HTTPS client and its reads of the hub's keys, the upload check (`check_node` in `crates/ws-fetch`), the delist list of each provider with its route, the connection record with `/media/nodes` and the daily check (`crates/modules/media/README.md`, "Storage nodes"), the provider entries of connected nodes (`crates/modules/directory/README.md`), the store of previews (`crates/modules/media/README.md`, "Previews of images on nodes"), publishing with a node (the same README, "A post on a node"), which an operator turns on with `WS_API_STORAGE_NODES`, the viewer's ask with the back-off (`apps/mobile/README.md`, "Media on somebody's own computer"), and the connect screen with the node on the footprint screen, both hidden unless the build of the app opens them.

## Decision

A person connects one `ws-node` to their account. The node's operator runs a command that names the account and the hub and prints a signed connection statement. The person pastes it into the app, which sends it to the hub. The hub verifies the statement and the address, runs one upload check, and records the connection. Version 1 allows one node per account, and direct loading only after the viewer agreed. Where the operator turns the relay on, photos come through Whitespace without a question (see "The relay"). The media module owns the connection record, the directory module reads connected nodes through a `ws-core` trait to sign their provider entries, and no module depends on another.

**The provider record.** One per provider id: the node's verifying key, its base URL, the last accepted `issued_at`, and whether the node is suspended (see "Abuse and limits"). It holds no account id. It lives while an account has this provider as its upload target, or a live manifest names it, or the last accepted `issued_at` is younger than the replay window (3600 plus 300 seconds). Every step that relies on the record (a connect, a registration that names the node, the drop itself) takes the record's row lock first, so a record is never dropped under a manifest that is being registered. The provider's delist list is not part of the record and stays for good: a node that connects again later asks with its saved cursor, which must still exist (HTTP binding section 7.1).

**The upload target.** Each account has at most one: a provider id, where new uploads go, or none, which means hosted storage. `DELETE /media/nodes` ends the target only; a repeat changes nothing and gets the same answer. Old posts keep loading from the node while it serves them, and the hub renews their leases while a live manifest names it.

Rejected: no signature, with checks over HTTP only. That proves nothing about who controls the node and lets any account connect anyone's node.

## The node's identity key

The node generates an ML-DSA-65 key at its first start and keeps it with its state; its provider id is the key id of that key (`bins/ws-node/README.md`, "The identity key"). Storage section 6.7 defines the connection statement, its checks and the **connect code**: the signed statement with the verifying key appended, in base64url. At about 7200 characters it is pasted, not scanned: a QR code holds at most 2953 bytes.

## Who may connect

The operator runs:

```
ws-node --connect <hub root key id> <account id> <https base URL>
```

The node knows neither its public address nor the hub's root key id, so the command takes both. Rejected: a setting for the root key id, one more thing to set before the first connect. The command records in the node's state that the node serves this account, and prints the connect code. A node serves accounts of one hub: it trusts one hub.

The person pastes the code in the app, which sends it in the signed request `POST /media/nodes`. A person without a shell on the node is out of version 1. A node may serve several accounts, each by its own statement.

**The node serves only the accounts it recorded.** The `--connect` command writes to a served-accounts table in the node's database, outside the state the running node claims, and the node reads it on each upload and each lease, so no restart is needed. Rejected: a set fixed at start, which would refuse the hub's upload check until the operator restarts the node. `--disconnect <account id>` takes the account off it (question 5).

**The hub's checks**, in order:

1. The statement, by storage section 6.7: key, signature, account, hub, age, and an `issued_at` newer than the last one accepted.
2. The address rules of the fetcher.
3. `GET {base}/provider` answers with the provider id of the statement and protocol version 1.
4. One upload check (see "Connect-time checks").

**What the hub does when it connects.** It holds no lock while it talks to the node. In one transaction, under the locks of the account and of the provider record, it then checks again that the account exists, that its target is still what it was at the start, and that `issued_at` is newer than the record's. Only then does it write the record and the target.

- **A repeat after a lost answer.** A statement whose `issued_at` and base URL equal the record's, from the account whose target this provider already is, answers as the first did and runs no check. Without this rule the repeat would fail as `expired`, although the node is connected.
- **Two at once.** One connect attempt runs per account; a second is refused with `Retry-After` until the first ends or its deadline passes.
- **A new address.** A newer statement of the node that is already the target runs the same checks and then changes the address for every account on that node: the same key signed it. A statement of another node is refused until the person disconnects.
- **Two accounts on one node.** The `issued_at` rule is per node, so the older of two codes is refused once the newer one was used (question 6).

Rejected: an allowlist in the node's settings alone (the hub sees no proof); a one-time secret alone (the node has no say over which account).

## Fetcher rules for the hub

These hold for every request the hub makes to a node's address, at connect time and later. `crates/ws-fetch` implements them; its README has the details. The check of an organisation's website uses it too, with a cap and slots of its own.

1. **The address is `https`, a DNS name, port 443.** Rejected: any port, which makes the hub a port scanner of strangers' hosts.
2. **Resolve once, check, connect to a checked address.** The hub refuses unless every answer is global, and verifies the TLS certificate for the name. It refuses every range the IANA special-purpose registries mark as not globally reachable, as well as multicast, 6to4, NAT64 and the forms that embed an IPv4 address. For IPv6 only `2000::/3` can be global, so an unassigned address is refused too. The table in `crates/ws-fetch/src/lib.rs` was checked against both registries on 2026-12-22.
3. **No redirects.**
4. **`Accept-Encoding: identity`.** A compressed answer is refused.
5. **Times and sizes.** 10 seconds to connect; 10 for the response head, after the time the request body takes at 1 Mbit/s (70 for the largest lease batch, 8,659,044 bytes); 30 without a byte; and a total deadline from the expected size at 1 Mbit/s: 557 seconds for a 64 MiB original. An upload of the hub to a node has the hour of its grant at most, and ends after 30 seconds in which the node takes nothing, or three minutes after the last bytes without an answer. Each kind of answer has a cap: 8277 bytes for the provider description, 173,220 for a lease batch answer, 4 KiB for an error body, and for an object the size its manifest entry signs, at most the scanner's 64 MiB.
6. **Bounded slots**, in total and per node, apart from the two scan slots (`SCAN_SLOTS`). A task fetches first and takes a scan slot only with the whole object in hand, so a slow node never holds one. The objects in memory, fetched or waiting for a scan slot, take 512 MiB at most: a fetch waits for room before it starts. Rejected: the fetch slots times 64 MiB, which reserves for a photo of 3 MiB what the largest takes. Slow nodes cannot hold up hosted storage. One registration runs per account at a time and fetches one object after the other, so an account holds one slot and the room of one object. Accounts that work together can still hold everything for up to 557 seconds each, which delays publication for people with a node: eight with an object of 64 MiB each on slow nodes hold all the room, long before the slots are gone.

**Where it runs.** The hub shares a private network with the database, and Hetzner's firewalls do not filter that network (`infra/firewalls.tf`). The hub itself must reach the database, so the fetches run outside it: `ws-fetch`, a process for each fetch under a user of its own, which the server's firewall keeps off the private network, the metadata address and the server itself, except its public port 443. Rule 2 is the first barrier and this the second. It holds where `deploy/setup.sh` set the server up; a hub run in another way fetches itself, with rule 2 alone, unless `WS_FETCH_SOCKET` names such a process.

**What a hostile node gets.** Grants and leases for itself, which hold no secret. It learns the content ids of an account's uploads before publication.

**Probing third parties.** Anyone can generate an identity key and sign a statement that names a stranger's host, so the signature alone does not stop a probe. What bounds it: 3 failed attempts per account per day, TLS on port 443, and one `GET /provider`. Nothing more is sent unless that answer names the statement's provider id. A host without a certificate for the name sees only a handshake.

## Publishing with a node

One photo post, bytes on the person's node. A video or a file of sound takes the way of "Videos and sound" below:

1. **Grant.** `POST /media/grants` names the account's upload target and answers with its address from the provider record.
2. **Upload.** The app uploads to the node with the grant.
3. **Registration.** The app signs the manifest with the node's provider id as location and sends `PUT /media/manifests/{manifest_id}`. The hub accepts only the account's current target as location, so after a disconnect the app uploads again.
4. **Fetch and scan.** The hub fetches each object through the fetcher and verifies it against content id and size. This runs in a task that outlives the request, as scans do today; the app's retry finds the verdict. A verdict kept from an earlier scan of the same bytes counts for an object on a node only if the hub also holds the preview of step 7; otherwise it fetches and scans again.
5. **Lease.** The hub delivers leases over `POST {base}/v1/leases`, in a task too: a node may take 60 seconds to answer (HTTP binding section 6.4), longer than the request timeout. Over HTTP a lease applies to every listed object, present or not. So the hub first sends a lease of one hour; when every object is acknowledged present it sends the full lease, and publishes on that acknowledgement. The first goes in the task and the full one in the request, for at most 20 seconds, so that nothing is registered once the app gave up waiting. Rejected: both in the task. A registration that fails before the full lease leaves holds of at most an hour, beside the six-hour upload hold; one that fails after it, as when the person disconnects in that moment, leaves them at the person's own node for one term.
6. **Provider entry.** The directory signs an entry with the node's key and address (directory section 9), read from the provider record through a trait, as `KeyRecords` works for keys. A client may use an old address for up to 86,700 seconds after a change (directory section 10.1).
7. **Preview.** The hub stores the small preview the scan already encodes and drops today, on hosted storage and at the platform's cost: 1 to 9 KiB, at most 64 KiB. A moderator can then see a reported picture while the node is silent. The preview goes with the last live manifest that names its original, and with the account. A moderator's open case keeps it, as it keeps a photo on hosted storage. A delisting ends it for everybody, also as it ends such a photo.
8. **Download.** The viewer who agreed fetches from the node and verifies the content id. Everyone else sees the hub's preview, and until it is there the blurhash and dominant colour.

A node can lie in every answer it gives. It can say it stores what it dropped, and the viewer sees the placeholder. It cannot show other bytes than those the hub scanned.

**Stories.** The same flow holds; the lease ends at the story's expiry time. The conformance suite checks story expiry on a self-hosted node, whose clock its operator sets for the run (`bins/ws-conformance/README.md`, "What ends with time").

**What assumed the hosted provider:**

| Place | Change |
|---|---|
| `media/src/check.rs`, `fn locations` | Done: the account's target. A manifest for a node must name it; one for hosted storage may name none, as before |
| `media/src/routes.rs`, grant route | Done: names the target, and counts only the hub's own limits, since a node's usage has no call |
| `media/src/routes.rs`, `fn get_manifest` | Done: the location of every provider with a live record that is not suspended |
| `media/src/routes.rs`, `fn hosted`, and `HostedMedia` | Open: split the grant key and the scanner from hosted storage, so that a hub without it can serve nodes. The preview needs a place then (question 8) |
| `media/src/hosted.rs`, `fn fetch_object`, and the size question before it | Done: through `ws-fetch`, which has `GET` and `POST` only |
| `media/src/store.rs`, lease delivery and renewal | Done: over HTTP, in the two steps above |
| `media/src/store.rs`, erase and export | Include the upload target and the attempt counters, which step 9 did. Erase ends the previews; the export leaves them out, as it does every copy the hub makes of an original |

## Videos and sound

Only the hub can check a video, and only it cuts one into the pieces that a player streams (decision 0004). So the bytes pass through it:

1. **Upload.** The grant names hosted storage for the upload and the node as the place for the manifest. The app uploads to Whitespace, and the hub checks and cuts the file as it does for everybody.
2. **Registration.** The hub sends the original and the pieces to the node in a stream, leases them there and publishes once the node acknowledged all of them. If the node does not take them, the post is not published and the app says why.
3. **The copy at Whitespace** ends by itself after six hours at most, and at once when the person gives up the post, disconnects or deletes the account. What the hub makes of the file ends with it at the latest, except what moderators keep (point 5). It never becomes the lasting place.
4. **Smaller versions** are made from that copy and go to the node too, and leave Whitespace then, except what moderators keep (point 5). A queue longer than the six hours, or a node that is silent then, leaves the video as it was posted. The platform pays the conversion and what it sends to the node.

**To be confirmed by the owner: up to six hours at the hub.** The app says so beside the file before anything is sent, and on the connect screen. Alternative: the app uploads to the node, and the hub fetches the file from there. That keeps the original away from hosted storage, but the hub needs ranged reads of up to 1 GiB from a stranger's computer, a place of its own to work in, and the same way back for every piece, over a line that is often slow in both directions.

5. **What moderators can play.** The hub keeps one version of every video on a node: the smallest, about 4 MB a minute, and until there is one, what plays of the posted file. Of a sound it keeps what plays of the posted file. Nothing is published on a node without it. It is served to nobody: the route `GET /moderation/cases/{case_id}/images/{content_id}` gives its pieces to a moderator while a case names the post, the staff log has the read, and the staff app says that it is a smaller version. It goes when a photo's preview would: with the last live manifest that names the video, or with the account, and an open case keeps it. The platform bears the storage.

**To be confirmed by the owner: that version at the hub.** Without it a moderator who opens a reported video asks the computer of somebody who may be the one reported, and learns nothing while it is off. Alternatives: the poster alone, with which nobody can judge a video or a sound; the posted file, up to 1 GiB for each video of people who chose not to keep it at Whitespace; and a request to the node through the hub, which tells whoever runs it that a case exists and lets them delete the file first.

## Delisting and the law

The platform stays responsible for what the app shows (plan, "Storage providers", constraint 2). Three things enforce it:

1. **The hub scans every object before publication.**
2. **The node polls signed delist pages** (HTTP binding section 7.1), at least every five minutes. `ws-node` polls over HTTPS, and the hub serves a list to each provider that has one (`crates/modules/media/README.md`, "The list of each provider"). Step 9 opens a node's list with its provider record, before the first grant.
3. **The app refuses delisted objects**, whatever the node serves. The hub names them with every manifest, and the app asks again before it shows an object it checked more than 24 hours ago (HTTP binding section 7.2).

A node that is offline or hostile can serve the bytes without bound to anyone who asks it directly with the content id. It cannot make the app show them.

**For legal review (no advice given):** erasure under Article 17 GDPR when the bytes sit on a server the platform does not run; removal orders with a one-hour limit (Regulation (EU) 2021/784) against a node that polls on its own schedule; what the terms must ask of an operator.

## A post's media cannot move in version 1

A post names one manifest by its id and never changes (posts section 5), and a manifest signed anew has another id. So when a provider goes away for good, its posts show their placeholder until the person deletes them and posts again. The same node at a new address keeps its key, signs a new statement, and every old post finds it. Storage section 7.3 allows a later version in which the hub suggests further locations.

Before a person disconnects a node, the app says that new photos then go to Whitespace, that the photos on the computer stay there and show while it is on and keeps them, that those posts show a small preview otherwise, and that deleting a post and posting it again moves a photo (`computer.disconnectAsk`). Cancelling hosted storage will need the same words.

## Viewers and privacy

A node's operator sees the network address of everyone who loads media from it, the time and the content id, and the leases tell it which manifest each belongs to.

**The ask.** The app loads no media from a node until the viewer agreed. Until then a picture shows the hub's preview, the sentence "The account that published this photo keeps it on a computer it chose, not at Whitespace." and one button, "Show photo". The button opens the question below the picture: what whoever runs that computer then sees, that nothing loads from there after a no, and where a yes is taken back. A video or a recording shows no picture, and its play button opens the same question in place of its controls. "Not now" stores nothing and leaves the button. A yes counts for every photo, video and recording of this account at this node until the app is closed or reloaded, or with "Always load from there for this account" until the viewer takes it back on the account screen. An answer stays on the device and goes with a sign-out; a visitor without an account gets no "always". "Always" holds for this account at this provider id: when the account moves to another node, another operator would see the address, so the app asks again. This holds wherever media appears: feed, Explore, profile, shared link, story, notification.

| | Direct by default | Ask per account (chosen) | Proxy first |
|---|---|---|---|
| What the operator learns | Every viewer's address | The addresses of viewers who agreed | The proxy's address |
| What the platform pays | Nothing | Nothing | The traffic of every node viewer |
| What must be built | Nothing | The ask | A proxy with the fetcher rules |

Rejected: direct by default (no notice to the viewer); proxy first (its cost from the start). Rejected for the ask: a dialog, or a question that opens by itself, which a feed of twenty such pictures would repeat; and a yes for one picture, which asks again at the next. The cost of the ask falls on the person who self-hosts: each new viewer must answer once. Where the operator turns the relay on, it is the default and the ask is the way around it (see "The relay").

**Plan change.** "The app tells users this when they follow someone who self-hosts, and offers a setting to route such media through our proxy" becomes: "When a viewer first sees a post whose media is on a self-hosted node, the app asks whether to load media from that account's server, and says what the operator sees. Version 1 has no proxy; it comes later as the default." With the relay it becomes: "The app loads media from a self-hosted node through Whitespace, so its operator does not see who looks. A person can choose for each account to load directly, and the app first says what the operator then sees."

## The relay

Step 15. A photo on a node, and what a player streams of a video or a sound there, reaches the viewer through the hub. The node's operator sees the hub's address and never the viewer's. A switch of the operator turns it on, `WS_API_MEDIA_RELAY`, off by default as nodes are. While it is off, everything above holds unchanged.

**The way of a photo.** `GET /media/relay/{post_or_story_id}/v1/objects/{object_id}` names a post or a story and one image of it. The hub

1. asks the module that published the content whether this reader reads it, and the account's setting for signed-in readers;
2. finds the manifest the content names, and in it the image, its size and its node. A delisted image, one the node lost and one at a suspended node are not served;
3. gives its database connection back, and fetches the photo through the fetcher, in the fetch process, with every rule of "Fetcher rules for the hub";
4. checks size and content id, and only then answers with the bytes.

The path after the post or the story is that of a storage provider, so for the app the relay is one more address of the node. It checks the bytes as always.

**A video or a sound** comes the same way, one piece after the other: the app reads the playlists that the hub made and asks for each segment of about six seconds, at most 32 MiB, under the same path. The original is not relayed, since no player loads it. A player starts with the smallest version, 360 lines, which needs a line of about 0.75 Mbit/s from the node.

| Question | Chosen | Rejected |
|---|---|---|
| Pass the bytes on as they come, or whole | Whole, checked, then sent. The hub sends nothing it has not scanned, so a node cannot use the relay to pass on anything else. The app draws a photo only once it is whole and checked, so nobody sees a difference but the wait | Passing on as they come: the first byte is sooner, but a node could send strangers any bytes from the hub's address, up to the last one, which fails the check |
| Which process | The hub asks, `ws-fetch` connects, as for a scan. No new process and no new way out | A relay process with a public address of its own: it needs the hub's answer on who may read, over a new interface |
| What a request names | The post or story, so that its own rules decide each time | The photo alone, as hosted storage does: whoever once saw the content id would read on after the post closed. A ticket the hub adds to every post: no signature for private projects, but a new secret, and a field in every read of posts and stories |
| Who asks | Public content: unsigned, with the reading pass, so the hub does not learn who looks. A post or story in a private project: the same path under `/media/relay-for-members`, signed, and the hub asks for the membership. The app asks unsigned first | Signed always: tells the hub who looks at what. Private projects without the relay: the members' addresses are worth as much |
| One slow node | 20 seconds for a photo, inside the request timeout. 64 fetches at once and 4 from one node, in slots of their own, so publication, leases and the daily check never wait for a viewer, and a few slow nodes do not hold up the others | The deadline by size of a scan, 557 seconds: it holds a slot and the viewer that long |
| Many viewers at once | The hub asks for each of them whether they read the post or the story. Those who may and ask while a photo is on its way get the same copy, so a home connection sends it once | A cache: it is a store, and a removed photo would have to leave it |
| Memory | 256 MiB of its own for photos that are fetched or on their way to a viewer. A viewer who takes nothing for 30 seconds, or less than 64 KiB a second in all, is left. When it is full the hub answers 503 with `Retry-After` | The room of the scans: viewers would stop publications |
| Videos beside photos | Slots and memory of their own for the pieces of videos and sounds, as many as for photos. A few people who watch videos then never keep the photos of a feed waiting | One limit for both: 32 viewers of large pieces fill it |
| What is kept | Nothing of the photo. No log line names it, and no table says who loaded what | |
| What a browser or a proxy on the way may keep | Nothing: `Cache-Control: no-store` on every answer, public or signed, as hosted storage sends it. The app keeps its own copies by the rules for all media | A year for the public photos, whose bytes never change: a copy would go on after a removal, and the hub cannot call it back. For the signed ones a shared copy would reach people outside the project |
| What the relay does not serve | One answer, `not_found`, whether the post, the story or the photo does not exist, does not belong together, or is not for this reader. The photo is looked up only in the manifest of the content the path names, by one query with and without a match, and the node is not asked | A reason: it tells strangers what exists |
| Whose traffic | The author's, as `served_bytes`, like that of hosted storage. The hub adds up the bytes of each author in memory and writes those of all authors together every half minute, as it does with views, without the photo | One event for each photo: the outbox would say when each was looked at |
| Rate limit | A class of its own, `media_relay`, for each client, and for each account where the request is signed | `post_read`: photos would use up the budget for reading |

**What a viewer meets.** A photo loads without a question and without a sentence. The photo opened alone says how it loads and offers the other way, for this account at this node, as before: through Whitespace, whoever runs the computer does not see your address; directly, it is quicker and they do. A yes given before stays a yes, and those photos load directly. The author's own app always loads directly. When the relay cannot bring a photo, the hub's preview stays with "Try again" and the offer to load directly, and the app does not go to the node by itself. A video or a sound plays without a question too. If the relay cannot bring a piece, the player stops, says so and offers to load directly. After "Not now" it waits, a story too, and the next press on play goes on from the same place through the relay. What the hub refuses is offered nowhere else: a photo or a video that was deleted meanwhile is gone, and one whose account now shows it only to people who are signed in says so. Rejected: the offer in the menu of a post, which a visitor does not have and which every list of posts would have to fill.

**What it cannot do.** The operator still sees that somebody looks, when and at what, and with few viewers may guess who. A photo or a piece of a video that takes longer than 20 seconds does not come: 4 MiB need about 1.7 Mbit/s from the node. A video that has no smaller version may need more than the line has, and then stops. Somebody who opens many slow downloads can fill the relay's memory for photos, or that for videos and sounds. Then these wait where they lie on nodes, and nothing else of the hub does.

**For the owner to confirm:**

- **The relay as the default, without a question.** The viewer is told that a photo lies elsewhere only where they open it alone, and that a photo, a video or a sound does only where it does not load.
- **The cost.** The hub pays for each view, as for a hosted photo. The 20 TB a month that a server includes are about 6.7 million views of a photo of 3 MB, shared with everything else it sends. A minute of video is about 4 MB in the smallest version and 16 MB in the largest smaller one, so the same traffic is about 5 million or 1.2 million minutes. The author's footprint shows the traffic, and nobody is charged for it.
- **Files of private nodes pass through our computers,** in memory and readable by the hub. It has read each of them once already, to scan it.
- **For legal review:** whether passing a file on, instead of naming its address, changes the platform's duties for it. A removal ends the relay at once, apart from a photo or a piece already on its way, which no node guarantees.

## Viewers' requests to third parties

An operator can point the node's name at a victim, or at an address inside a viewer's own network. The operator also runs the name's DNS and can answer the hub and viewers differently, so no check by the hub prevents this. What bounds the harm:

- Only viewers who agreed load at all.
- The certificate must match the name, so a victim sees connections and failed handshakes, never a request.
- After 3 failures the app sends nothing to that provider for 10 minutes. With at most 2 downloads at a time per provider, one viewer makes at most 4 attempts before that. The pictures that got no answer then say that the computer does not answer, and load by themselves after the pause. A reload of the app forgets the pause.

The hub's daily check (see "Abuse and limits") finds only a name that gives the hub a bad address too. Viewers then stop within the 86,700 seconds an entry they hold stays fresh.

## Deletion and the lease term

Account deletion erases the upload target, the attempt counters, the previews and the manifests. A connect that is still running finds the account gone in its last transaction and writes nothing. The provider record goes by its own rule.

Nothing tells a remote node that an account ended (storage section 10.4). The hub stops renewing, and an honest node deletes the bytes when the lease ends. **The lease term at a node is seven days**, as in the hub's own storage (`DEFAULT_LEASE_TERM_SECS`), and the hub renews a node's lease at half the term. So the bytes are gone between three and a half and seven days after the deletion, plus at most 65 minutes. A deleted post's bytes follow the same rule. The connect screen says so. A hostile node keeps them without bound.

**What an outage costs.** The hub tries a failed renewal again at most an hour later. A node deletes what ended before it serves again, for good. So a node loses media once it was off for three and a half days if it went off just before a renewal, and for seven if just after. A machine at home survives a weekend. Nodes are renewed in a pass of their own, at several at once, and the pass leaves a node that does not answer after one attempt, so silent nodes hold up neither the others nor hosted storage.

The owner chose seven days. Rejected: two days, the minimum the code has (`MIN_LEASE_TERM_SECS`), with which a deleted account's bytes go sooner and a node that is off for a weekend loses everything. Rejected: 24 hours, which breaks the renewal margin of storage section 10.4.

## Connect-time checks and the steps

The hub runs one upload check, not the conformance suite: a grant for the account, an upload of a small random object, a lease of one hour, a read back, all over HTTPS. The object goes with the upload hold after six hours. The whole connect attempt has one deadline of 20 seconds, inside the request timeout, so the person gets the answer. The full suite is the operator's tool before connecting, against a node with a database and a directory of its own (`bins/ws-conformance/README.md`). Rejected: the hub running the suite against a stranger's address on request.

**Build steps.** Each is a few hundred lines and breaks nothing that works when it lands.

1. **The connection statement.** Done.
2. **The node's identity key.** Done. **`--connect` and the served accounts.** Done.
3. **The viewer's ask and the back-off.** Done, also for the web's player of videos and recordings. A post with a photo at a node cannot exist before step 11, so nobody meets the ask until then. The staff app never asks a node: it shows a moderator the preview of step 8.
4. **The fetcher.** Done.
5. **Egress of the fetcher** (question 4). Done, in `deploy/` and not in `infra/`, whose firewalls do not see the private network: `crates/ws-fetch/README.md`, "The fetch process".
6. **The upload check as a library** over HTTPS and for a named account. Done: `check_node` in `crates/ws-fetch`. `ws-conformance` signs the same grant and lease and sends them over plain HTTP for a fixed account.
7. **The delist feed per provider.** Done. A node gets its list when it connects.
8. **The preview store.** Done, for media on nodes alone: `previews::store` in `crates/modules/media` keeps one through the interface of hosted storage, which serves it to nobody. Step 11 calls it after the scan. `GET /moderation/cases/{case_id}/previews/{content_id}` gives it to a moderator while a case names the photo, and the staff app says beside it that it is a preview, or why there is none. Rejected: the hub fetching the photo from the node when a moderator opens it, which tells whoever runs the node when a case is read. For videos and sounds see "Videos and sound", point 5.
9. **The connection record.** Done: `POST`, `GET` and `DELETE /media/nodes`, the daily check, deletion and export. The node's delist list opens in the transaction that writes the record, and every grant the hub signs, also for what it derives itself, is recorded there. The record keeps `suspended`, which the directory reads.
10. **The directory's read of connected nodes.** Done: `GET /directory/providers/{provider_id}` answers for a connected node too, by the record at that moment, and with the 404 of an unknown provider for a suspended one. It names no account, and nobody can ask it for the node of an account: a viewer learns the provider id from the manifest of a post they may read. For step 3 this gives the provider id and the address. The app asks before its first request to that address, and keys "Always" by the account and the provider id.
11. **Grants, location check, fetch, leases and renewals at half the term for the node**, behind one switch so that publishing never half works. Done, with the switch off: `Nodes::with_uploads` in `crates/modules/media`, which `ws-api` calls with `WS_API_STORAGE_NODES=on`. Videos and sound follow "Videos and sound". Before an operator turns it on (`docs/deploy.md`, "Photos on people's own computers", gives the order):
    - The hub's switch goes on before the app's, `EXPO_PUBLIC_OWN_COMPUTER`. A hub that is off refuses a new node, so no order sends a photo where its author does not expect it.
    - The staff app must show the preview of a reported picture on a node. Done.
    - One run must have published, renewed and deleted a post through a real `ws-node`. Done: `pnpm --filter @whitespace/crypto test:node`, in CI.
    - The app needs words for a node that is silent, full or slow at the upload. Done (`compose.wait.node*`). A node that is full and one with too many uploads give the same code, so the app says that it may be full.
    - The connect screen must say, in English and German, that a video or a recording waits at Whitespace first, and that nothing with files can be posted while the node does not answer. Done (`computer.aboutRecordings`, `computer.aboutOff`).
12. **The app's connect screen.** Done, hidden until a build opens it (`/photo-computer`).
13. **The node on the footprint screen.** Done for what the hub knows today, hidden like step 12.
14. **Conformance checks that need the provider's clock.** Done: the end of an upload nobody leased, of a story, and that a lease brings back nothing that ended. The suite asks the operator's own program to set the clock, and `ws-node` has no setting for it. A grant that is over needs no clock: the suite signs an old one.
15. **The relay.** See "The relay". Done, with the switch `WS_API_MEDIA_RELAY` off. The app asks the relay for each photo on a node, and for each piece of a video or a sound there, and falls back to the ask where the hub answers `relay_off`.
16. **The node reads the hub's key certificates.** Done. A certificate names its signer only by the key id, so the node needs the hub root key itself, 2,593 bytes. The hub serves that key on `GET /directory/hub-root-key`; the node takes it only if its key id is the one its operator gave to `--connect`, stores it, and checks the certificates of `GET /directory/hub-keys` with it (`bins/ws-node/README.md`, "The hub's keys"). A rotation of the hub grant key asks nothing of an operator. Rejected: a setting for the root key, a text of about 3,500 characters to copy by hand; and a setting for the grant key, with which a node whose operator did nothing after a rotation would refuse every lease and lose all its media within seven days.

## The connect flow and the footprint screen

1. The account screen leads to "Your files on a computer you choose". The screen says what goes there, what the platform still does, what happens when the computer is off, that viewers get the photos through Whitespace or are asked first, and that the address of the computer is public (`GET /directory/providers/{id}` needs no signature). It gives the hub's address, the full command with the hub root key id and the account id filled in, and both ids alone, each with a button to copy it, and one field for the code.
2. The app finds the code in what was pasted, since a terminal shows the code and the sentence of `ws-node` together, sends the code alone, and shows the address and the start of the provider id before anything is sent. It refuses a code that is not whole, or that names another account or another hub, by itself. Rejected: sending the code at once. A code can name a computer the person did not mean, and they would learn where their new photos go only once it is connected.
3. While the hub checks, one sentence says so. Rejected: "Checking address", "Verifying provider" and "Running upload check" in turn, since the hub gives one answer at the end.
4. On success the screen shows the address, the start of the key id, the day of the connection and when the node last answered. A disconnect asks first and says what happens to photos that are there.
5. On failure, one sentence for each code of `POST /media/nodes` says what to do next (`NODE_MESSAGES` in `apps/mobile/src/session/problems.ts`).

Rejected: entering only the base URL (nothing would prove that the operator agrees).

**Footprint screen.** For a node it shows when the node last answered, and says that the numbers of the page leave out what is there. The bytes and objects under live leases follow when a route gives them. The hub cannot know the bytes a node serves. Once the way to a node is open, the estimate of what the account costs says how much of it a node would take off the platform's bill, at most: a video costs the platform its way there and its smaller versions.

**Cost page.** The plan asks for "the share of media served from self-hosted nodes", which nobody can measure. The page shows the share of accounts with a connected node, counted as each month closes, and hides it while fewer than five accounts, but not none, are the share or the rest.

**What the routes do not give yet.** The app goes on without each of these.

- Whether the hub suspended the node, and why. `GET /media/nodes` leaves it out, so a suspended node reads as one that did not answer.
- A check on request. A new code of the same node runs one, and the screen says so. Only a failed check counts towards the three attempts of a day.
- The bytes and objects under live leases at the node, for the footprint screen.

## Abuse and limits

- One node per account. A person changes nodes at most once per hour. Rejected: no limit, which lets one account exhaust the fetch slots.
- At most 3 failed connect attempts per account per day. The hub counts an attempt when it starts, before it contacts anyone, and takes the count back on success, so attempts at the same time or cut off by a restart count too. Rejected: no limit, which makes the hub a probe tool.
- Lease deliveries back off as they do for the hosted provider.
- **Daily check.** The hub resolves each connected node's name again. It also asks for the provider description, so the owner sees when the node last answered; a node that does not answer stays connected. When the name gives an address that is not global, it suspends the node: it makes no request to it, signs no grant for it, and the directory serves no entry for it, until a later check passes. Ending the upload target alone would not help, since old posts would still send viewers there. Rejected: a check at connect time only.
- A node can serve some viewers slowly or not at all. The viewer sees the placeholder.

## Metering and money

Storage at a node is the person's own, and the hub charges nothing for it. The hub still pays for the fetch and the scan, leases, the delist feed, the preview, and the relay's traffic, which counts for the author (see "The relay"). Commission at cost (plan, "Commission at cost") accounts for the lower costs in phase 7.

## Changes needed in the plan and the protocols

- **Plan.** The sentences on the proxy ("Viewers and privacy") and on the cost page (above), and how the connect flow works.
- **Storage protocol section 6.7.** The repeat rule of "Who may connect", and question 6 if the owner takes the recommendation.
- **HTTP binding section 13.** What the hub does with a node.

## Open questions for the owner

1. **Ask per account, or load directly?** This decision asks, and step 3 is built so. To confirm: a yes without "always" lasts until the app is closed or reloaded.
2. **What the terms say about an operator's duty**, for legal review: apply delist pages, delete when leases end, cooperate with removal orders.
3. **A deletion signal to a node.** A later version could add a hub-signed statement that an account ended, polled like delist pages.
4. **Egress of the fetcher.** Hetzner's firewall cannot do it. Recommended, and built for the owner to confirm: a system user of its own for a small fetch process, with a local rule that refuses the private network. Alternative: a proxy on a host outside that network, which costs a server.
5. **How an operator stops serving an account.** Built until the owner decides, as recommended: `ws-node --disconnect <account id>`, after which the node refuses its uploads and leases, and the bytes go when their leases end. The person reads it at the next photo (`problem.nodeRefused`). A person who posts nothing reads it on the pages of the computer and of the footprint, with the day the last photo ends, once the hub renews a lease there: at the latest three and a half days later. The first photo ends about three and a half days after the person can first read it, if the computer was on when its lease was due; the last ends about seven days after the command. An operator who changes their mind within three days loses none: the hub tries a refused renewal again within about 70 minutes. Alternative: the operator ends it at once, which deletes the person's media without notice.
6. **The older of two codes on one node.** Recommended: accept a statement when it is newer than the last one of this account at this node, and take its address only when it is newer than the record's. The account's row keeps that time, also after a disconnect, and goes with the account. Storage section 6.7 and the parameter `last_accepted` of `Signed<ConnectionStatement>::verify` then change their meaning. Alternative: keep the rule, and the person runs the command again.
7. **The lease term at a node.** Answered: seven days, see "Deletion and the lease term".
8. **The stored preview.** Built for the owner to confirm, as the plan promises: whoever reads the post sees it while the node is slow, silent or not asked yet. The app asks the hub for it after a second without the photo, for a post or a story that the reader may read at that moment, and never for a private message, which has none. The hub stores one only for media on nodes. Alternative: moderators alone see it, and readers the blur. Without hosted storage it has no place yet.
9. **A code for a phone that cannot paste from the node.** The node could show it on a local web page, or push it to the hub under a short pairing word.
10. **Photos only in version 1, or also video?** Answered: also videos and sound, see "Videos and sound", where one part waits for the owner. Videos in private messages are no part of this.
11. **The 60 minutes a connection code is good for.** Long enough to hand it over, short enough that a leaked one expires. Built so.
12. **The cost page.** Built so: the share of accounts with a node in place of the plan's share of media served, which nobody can measure. Alternative: their number, which on a small hub shows each one that comes.
13. **What the screen calls a node.** Recommended, and built so: "a computer you choose", since a node may belong to somebody else and serve several accounts. Alternative: "your own computer", which tells a viewer that the author runs it.
14. **Two switches or one.** Recommended, and built so: a switch in the build of the app beside the hub's, the hub's first. Alternative: the hub tells the app, a route more for a state that changes once.
15. **Whom the ask names.** Recommended, and built so: "the account that published this", since a person or an organisation can have a node. Alternative: "this person" or "this organisation", which the app learns only from a further request to the hub, so the question would wait for it or change while somebody reads it.
