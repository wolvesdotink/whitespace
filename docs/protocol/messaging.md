# Whitespace messaging protocol, version 1

Status: draft, 2026-12-22. `crates/ws-mls` generates MLS keys, certifies them with device keys, carries the certificate in the leaf extension, and verifies credentials. `crates/modules/messaging` stores key packages on the hub, with publishing, fetching, deletion, the last-resort package and the seven checks of section 6.1. It has no delivery and no persistent MLS state.

This document defines how devices exchange end-to-end encrypted messages through the hub: the MLS groups that carry conversations, the keys and credentials that bind MLS to the identity protocol, the delivery of ciphertext, the plaintext format inside application messages, encrypted attachments, backups and reporting abuse. It is written so that anyone can build a client or a hub from this text alone, under any licence, without our code.

It does not cover the HTTP API that moves ciphertext between the app and the hub. The identity protocol, `docs/protocol/identity.md`, defines accounts, device keys and signed requests. The storage protocol, `docs/protocol/storage.md`, defines content addressing, manifests and grants. The key directory protocol, `docs/protocol/directory.md`, defines the signed answers a verifier uses to learn which keys belong to whom. Decision 0002, `docs/decisions/0002-mls.md`, records how OpenMLS runs the required suite end to end.

## Contents

1. Conventions
2. Overview
3. Roles and what each learns
4. Threats
5. Identity in MLS
6. Key packages
7. Conversations
8. Delivery
9. Messages
10. Attachments
11. Backups
12. Reporting abuse
13. Limits and abuse
14. Versioning and extension
15. Error codes
16. Test vectors to produce
17. Open questions
18. Changes this needs in other protocols
19. The order of building

## 1. Conventions

The conventions of storage section 1 apply: the key words MUST, MUST NOT, SHOULD, SHOULD NOT and MAY, unsigned big-endian integers, `bytes[n]`, lowercase hex, BLAKE3 with 256-bit output, and ML-DSA in pure mode with a context string.

Also:

- MLS means the Messaging Layer Security protocol, RFC 9420.
- The suite means `MLS_256_MLKEM1024_AES256GCM_SHA384_MLDSA87`, code point `0x0022` from draft-ietf-mls-pq-ciphersuites-08 (decision 0002, answer 1).
- A device is one installation of the app, signed in to one account, with its own device key (identity section 6).
- A member is one account in a conversation. A member may have several devices, each with its own leaf in the MLS group.

## 2. Overview

A conversation is an MLS group. Every device of every member holds a leaf in the group. The hub is not a member: it stores and forwards ciphertext, and it never holds group secrets or plaintext.

1. Each device generates an MLS signing key (ML-DSA-87), certifies it with its device key, publishes key packages to the hub and keeps them available for others to fetch.
2. To start a conversation, a device creates an MLS group and adds the other account's devices by fetching one key package per device.
3. Messages are MLS application messages, sent as `PrivateMessage`. The plaintext inside them follows a format this document defines: text, a reply to a story, an attachment reference, a deletion, or an extension.
4. Commits and proposals that change the group are sent as `PublicMessage`. The hub enforces one commit per epoch.
5. Attachments are encrypted on the device with a random key, stored through the storage protocol as ordinary content-addressed objects, and referenced in the plaintext by their content id and key.
6. The hub queues ciphertext per device and delivers it when the device connects.

## 3. Roles and what each learns

### Account holder

A person with an account. Through their devices, they hold MLS group state, encryption keys and plaintext. They choose whom to message and what to say.

### Device

One installation of the app, signed in to one account. It holds its own MLS signing key, the MLS group state of every conversation its account belongs to, and the plaintext of messages it has sent and received. A device is trusted to act for the account while its MLS key certificate and its device key certificate are both valid and not revoked.

What one device of an account learns about the account's other devices: it sees their MLS signing keys in the group's leaf nodes. It knows they belong to the same account because the credential of each leaf names the account (section 5). It does not learn which physical device each leaf is, beyond what the hub's key package directory reveals (section 6).

### Hub

The hub is the MLS delivery service and the directory of key packages. It is not a member of any group. It issues nothing in MLS: no proposals, no commits, no application messages.

What the hub knows:

- Which accounts belong to a conversation, and how many devices each has in the group.
- The sizes and times of every ciphertext, commit and welcome it delivers.
- Which device sent each message, commit or proposal, from the sender's authentication in the delivery request (identity section 10).
- Key packages: one MLS signing key per device, the account it belongs to, and the device key that certified it (section 6).
- The ratchet tree of each group, which lists the MLS signing keys and credentials of every leaf (section 8.6). Because handshake messages are `PublicMessage` (section 8), the hub can verify a commit's epoch and sender against the tree it holds. This tells the hub nothing beyond the membership and sender identity it already knows from signed delivery requests.
- Which conversation an encrypted attachment belongs to and its size, because the uploading device names the group in its grant request (section 10).

What the hub never holds:

- Plaintext of any message.
- Group secrets: the epoch secret, the application secret, the encryption keys that protect application messages.
- The content of attachments (the hub stores ciphertext blobs whose keys it does not have).

The plan's sentence is the bound: "The server stores and forwards ciphertext. It knows who belongs to a conversation, and not what they say."

### Metadata the hub sees and what could reduce it

The hub knows group membership because it routes ciphertext. Hiding membership would need a scheme in which the hub cannot tell which group a message belongs to, such as a PIR-based delivery service. That is a research topic and outside this version.

The hub knows which device sent each ciphertext because delivery uses signed requests (identity section 10). An anonymous submission channel would remove that link, but MLS application messages are `PrivateMessage`, whose sender data is encrypted (RFC 9420, section 6.3.2, "Sender data encryption"): the hub cannot read the sender's leaf index from the ciphertext. It knows the sender from the signed delivery request instead. Removing both needs padding and a mixnet or similar relay, with costs in latency and complexity that this version does not take on.

Decision: this version accepts the metadata the hub sees. The plan's bound holds: the hub knows membership and not content. Reducing metadata is future work, with its own protocol version.

### Storage provider

A storage provider that holds an encrypted attachment learns its size, its content id and the IP addresses of uploaders and downloaders. It cannot read the attachment, because the decryption key travels only inside the MLS group. It cannot tell which conversation an attachment belongs to without the hub's records.

## 4. Threats

### A network attacker

The protocol makes no security property depend on TLS. An attacker who can read and change all traffic cannot:

- read any message. MLS application messages are encrypted under keys derived from secrets that never travel on the wire.
- forge a message, a commit or a proposal. Each is authenticated by the sender's MLS signing key within the group.
- add a device to a group without a valid key package signed by an MLS key that a valid device key certified for a real account.
- replay a delivered ciphertext. MLS uses single-use keys derived from a per-sender ratchet within each epoch (RFC 9420, section 9.1, "Encryption keys"), so each key is used once and then deleted. The hub accepts each delivery request once (identity section 11).

It can:

- block, delay or drop any ciphertext, commit or welcome, and so disrupt conversations.
- see the sizes and timing of every ciphertext the hub delivers, and which accounts and devices are involved, from the signed delivery requests.
- record ciphertext now and try to read it later if a device's MLS keys leak. MLS provides forward secrecy through key updates within an epoch and through new epochs, so old keys are deleted and old ciphertext cannot be read with new keys.

### A stolen device

An attacker who holds a device and its MLS key can:

- read all messages in the groups the device belongs to, until the device is removed.
- send messages as the account in those groups.
- read attachments whose keys have been delivered to the device.

It cannot:

- read messages sent after the device is removed from the group, because MLS derives new keys after a remove commit.
- add itself to a group it was not in. That needs a key package, and the hub refuses key packages for a revoked device key (section 6).
- certify a new MLS key. That needs the device key, and if the device key was revoked through the identity protocol, no new MLS key certificate is accepted.
- read past messages that the device already deleted from its local state.

The owner revokes the stolen device's key through the identity protocol. The hub refuses every request the revoked device signs from then on and tells each member device of every group the device belongs to that the device was revoked, with the directory's signed key standing answer (directory section 7). A member device that has verified that record MUST refuse application messages, proposals and commits from that leaf from then on. The first member device that is online commits the Remove proposal for the revoked device's leaves. Section 5.5 defines this.

### A malicious hub

It cannot:

- read any message or attachment. It holds only ciphertext and never the group secrets.
- forge a message or a commit. Each is signed by an MLS key the hub does not hold.
- silently add a device of its own to a group. Every add commit carries a key package whose MLS key certificate chains to a device key that chains to an account's root key. Members verify this chain on every add (section 5.3). A hub that fabricates a key package fails this check, unless a first-time verifier has not yet pinned the account's root key (directory section 8.4): in that case, the hub can show the verifier a root key of its own. A later comparison of the pinned root key detects this (directory section 8.3). A verifier that has pinned the real root key refuses the fabricated chain.

It can:

- refuse to deliver ciphertext, effectively blocking a conversation.
- delay or reorder messages within the delivery queue.
- withhold the directory record that tells members a device was revoked, so a removed device stays in the group longer. The hub holds the directory key and can sign fresh answers that hide a revocation without end. The 86400-second bound of the directory protocol's freshness rules (directory sections 10 and 11.3) holds only against a network attacker who replays an honest hub's older answer, not against a hub that signs new answers.
- withhold a welcome, so a new device cannot join a conversation.
- serve a stale ratchet tree to a joiner. The joiner verifies the tree against the group's tree hash in the welcome (RFC 9420, section 7.8, "Tree hashes"), so a stale or altered tree fails verification.
- learn the membership and traffic patterns of every conversation.
- drain key packages of an account by fetching them without using them. Rate limits on key package requests bound this (section 6.4).

Members MUST check that the group state advances as they expect: a commit they issued should produce the next epoch, and a member they asked to remove should disappear. If the hub suppresses a commit, the member re-issues it.

### Forward secrecy and post-compromise security

RFC 9420, section 16.6, "Forward secrecy and post-compromise security", defines these properties for MLS. Both hold only when devices update their keys and when compromised devices are promptly removed. This document does not mandate an update interval; a later version may set one.

## 5. Identity in MLS

### 5.1 The MLS signing key

Each device generates a separate ML-DSA-87 signing key for MLS. This key is distinct from the device's ML-DSA-65 device key (identity section 6). Three reasons, from decision 0002, answer 7:

- The plan gives devices ML-DSA-65 keys, and the suite requires ML-DSA-87.
- The MLS key sits in every leaf of every group, visible to all members and the hub, which links a device across groups. A separate key lets a future version rotate MLS keys without touching the device key.
- MLS rotates leaf keys through update commits, while the device key is bound to the account certificate and does not rotate within MLS.

The MLS signing key signs with the empty FIPS 204 context string, as the draft requires (decision 0002, answer 7). Every non-MLS purpose in `ws-crypto` MUST use a nonempty context, so that a signature for MLS cannot verify for another purpose and the reverse.

### 5.2 The MLS key certificate

The device key certifies the MLS signing key. This is a new envelope structure.

| Type code | Structure | Signer | Parameter set | Context string (ASCII) |
|---|---|---|---|---|
| 19 | MLS key certificate | device key | ML-DSA-65 | `whitespace/identity/v1/messaging-key-certificate` |

Type code 19 and the context string are assigned in identity section 7.3. The payload:

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| account | `bytes[16]` | the account id |
| mls key | `bytes[2593]` | the ML-DSA-87 verifying key: tag byte `0x41` followed by the 2592-byte FIPS 204 public key |
| issued at | `u64` | seconds since the Unix epoch, device clock |
| extensions | extension list | storage section 6.6 |

Parsing:

1. Version other than 1: `unknown_version`.
2. Fewer than 2593 bytes left for the MLS key: `malformed`.
3. First byte of the MLS key other than `0x41`: `unsupported_algorithm`.
4. The issued at field, then the extension list, then no trailing bytes.

Verifying an MLS key certificate. The verifier knows the account it expects and has that account's root key pinned (directory section 8.2). It MUST:

1. Verify the envelope by storage section 6.2 as structure type 19, with the device key. A key or signature that is not ML-DSA-65 gives `unsupported_algorithm`, another signer `wrong_signer`, a failed signature `bad_signature`.
2. Parse the payload as above.
3. Account differs from the expected account: `wrong_account`.
4. Issued at more than 300 seconds after the verifier's current time: `not_yet_valid`.
5. The device key that signed the certificate is not revoked. Use the directory's key standing, as fresh as the directory protocol defines (directory sections 8.2, 10 and 11.3).

The chain is: root key certifies device key (identity section 8), device key certifies MLS key (this section). A verifier that trusts the root key for the account can trust the MLS key for it.

An MLS key certificate does not expire, as device certificates do not (identity section 8). It stops counting when the device key that signed it is revoked. A certificate whose issued at lies more than 300 seconds in the future gives `not_yet_valid`, which is what the checks of section 5.2 refuse.

### 5.3 The MLS credential and the leaf extension

Each device's MLS leaf carries a basic credential whose identity is the account id (16 bytes). The credential is paired with the MLS signing key.

The MLS key certificate travels in a leaf node extension of type `0xF001` (a code point of the MLS private-use range), registered in the capabilities (section 5.4). Every leaf in a key package, an Add, an Update, a commit's path and the ratchet tree carries the certificate in this extension.

When a member processes any leaf it accepts, on an add commit, an update commit, a welcome's ratchet tree or any commit that changes a leaf, it MUST verify the leaf's credential and certificate:

1. The credential is a basic credential. Any other type: refuse.
2. The identity is 16 bytes. Otherwise: refuse.
3. The leaf carries the MLS key certificate extension. If missing: refuse.
4. The account named in the certificate matches the identity in the credential. Otherwise: `wrong_account`.
5. The MLS key in the certificate matches the MLS signing key the leaf carries. Otherwise: refuse.
6. The certificate's signer is the device key of a device of that account, as the directory's key standing answer shows, with standings as fresh as the directory protocol defines (directory sections 8.2, 10 and 11.3). The device key is not revoked.
7. The certificate verifies as section 5.2 says, with the pinned root key.

A member also refuses a commit whose update path gives the committer's leaf another account, and a tree or a commit with a leaf or parent node whose encryption key is not an ML-KEM-1024 key. The first would hand a place in the group to an account nobody added. The second would stop other members from changing the group, because their next commit encrypts to that key. The hub makes both checks too (section 8.7).

The first-contact gap: a verifier that has not yet pinned an account's root key takes the root key the hub gives it (directory section 8.4). A hostile hub can show a first-time verifier a root key of its own and so make a fabricated certificate verify. A later comparison of the pinned root key, by the account's own devices checking the hub's root key statement (directory section 8.3), detects the difference. Key transparency (directory section 8.5) would close this gap.

### 5.4 The post-quantum guard

Every device MUST run `ensure_post_quantum` (decision 0002) on the group after every merged commit. The check ensures:

- The group suite is `0x0022` and purely post-quantum.
- No external senders.
- Every member's signature key is ML-DSA-87.
- Every member's credential is basic.
- Every member advertises only post-quantum suites.
- Every member's capabilities list extension type `0xF001`.

A member that fails the guard MUST leave the group and warn the user.

### 5.5 Revoked devices and deleted accounts

When the hub records a device key revocation (identity section 9), every MLS key certificate that device key signed stops being valid. The hub issues nothing in MLS. It enforces revocations through these steps:

1. The hub refuses every request the revoked device signs, from the moment it records the revocation (identity section 9.4).
2. The hub tells each member device of every group the revoked device belongs to that the device was revoked, sending the directory's signed key standing answer that carries the revocation (directory section 7).
3. A member device that has verified the revocation record MUST refuse application messages, proposals and commits from that leaf from then on.
4. The first member device that is online and holds group state commits a Remove proposal for the revoked device's leaves.

Before a member device has received and verified the revocation record, it still accepts messages from that leaf, because MLS authenticates them and the member has no reason to refuse. Until a member commits the Remove, the revoked device still holds the epoch's secrets and can read any ciphertext it obtains for that epoch. A hostile hub that withholds the revocation record delays the remove. The hub holds the directory key and can sign fresh answers that hide a revocation without end (section 4). The 86400-second freshness bound of the directory protocol holds only against a network attacker who replays an honest hub's older answer, not against a hub that signs new answers.

Decision: the hub issues nothing in MLS. With no external senders (the post-quantum guard forbids them, and `ensure_post_quantum` in `crates/ws-mls/src/lib.rs` refuses external senders), only a member can sign a Remove proposal (RFC 9420, section 12.1.3, "Remove"). Issuing a commit would require the hub to hold MLS group state and signing keys. Rejected alternative: the hub as an external sender. It would need an ML-DSA-87 key in the group context, and `ensure_post_quantum` refuses external senders because their credentials are not checked by OpenMLS (decision 0002).

When the hub deletes an account (identity section 9.5), it tells each member device of every group the account belongs to that the account was deleted. The notice is unsigned: the directory serves "no such key" for a deleted account's keys (identity section 9.5, directory section 7.1), which is not a signed answer. A hostile hub can forge this notice and cause members to remove an account's devices from every group, but that is no more than the denial of service the hub has anyway (it can drop all messages). Member devices commit Remove proposals for each of that account's leaves. The hub deletes the account's key packages, queued ciphertext and group memberships.

## 6. Key packages

A key package is what another device fetches to add a device to a group (RFC 9420, section 10, "Key packages"). The hub stores key packages and serves them on request.

### 6.1 Publishing

A device publishes key packages to the hub in a signed request (identity section 10). Each key package is an MLS KeyPackage for the suite, generated by the device's MLS signing key, with the capabilities of `ws_mls::capabilities` (decision 0002): only the suite `0x0022`, basic credentials and the MLS key certificate extension type.

The certificate travels inside the key package's leaf node as the extension of section 5.3.

The hub MUST verify each key package:

1. The key package is well-formed MLS for the suite.
2. The credential is a basic credential and holds the publishing account's id.
3. The capabilities are exactly those of `ws_mls::capabilities`.
4. The MLS signing key in the key package's leaf matches the MLS key in the certificate carried by the leaf extension.
5. The certificate's signer is the device that signed the delivery request (the device key ids match).
6. The certificate verifies as section 5.2 says, with the device key the directory lists for the account the request names.
7. The device key that signed the certificate is not revoked.

The hub stores the key package, indexed by the account, and marks it as belonging to the device that published it.

### 6.2 Fetching

A device that wants to add an account to a group fetches one key package per device of that account from the hub, in a signed request. The hub serves one key package per device and marks each served package as consumed. A consumed package is not served again.

What a requester learns: the number of devices the account has, one MLS signing key per device, and the account the key belongs to. The certificate's envelope names its signer, so the requester learns the device key ids. The number of devices is new information the requester gains, but it already learns the same from the group tree once the account joins.

### 6.3 The last-resort package

Each device MUST keep one last-resort key package at the hub at all times. The device marks one key package as last-resort when it uploads it, in a field of the upload request itself; nothing about it is inside the key package, so the hub's check 3 of section 6.1 holds as written (RFC 9420, section 16.8, "KeyPackage reuse"). The hub hands the last-resort package out only when every regular package for the device is gone, and does not delete it on use. The device keeps its private key for the last-resort package until it uploads a new one. The last-resort package avoids the case where a device cannot be added because all its packages were used. It weakens forward secrecy for the add: the init key does not change between uses. The device SHOULD publish fresh regular packages before the last-resort is needed.

The lifetime field of the leaf node (RFC 9420, section 7.2, "Leaf node contents") carries the package's validity period, for both regular and last-resort packages. A regular key package has a lifetime of 7 days from publication. The last-resort package has a lifetime of one year and SHOULD be replaced monthly.

Decision: each device keeps at least 10 regular key packages at the hub and one last-resort package. 10 is enough for a device to be added to 10 conversations before it needs to publish more. The app publishes fresh packages whenever the hub reports that fewer than 5 remain.

Rejected alternative: 100 packages. Key packages for the suite with the MLS key certificate extension are about 21 KB each (section 7.5). 100 packages is 2.1 MB of storage per device, and most accounts will not join 100 groups between app starts.

### 6.4 Rate limits and package draining

An account that fetches key packages of another account is rate-limited by the hub (section 13). The limit bounds how fast one account can drain another's packages. The hub SHOULD also limit how many key packages one account can fetch for the same target device in a time window.

Decision: the hub allows at most 50 key package fetches per source account per hour, and at most 2 fetches for the same target device per source account per day. With 10 regular packages per device and 10 devices, an account holds 100 packages. At 2 per device per day, one hostile account empties a device in 5 days, and even fewer sources exhaust the packages quickly. The per-pair limit is tight enough that draining needs many accounts.

Rejected alternative: no rate limit. A hostile account could drain every package of a target, forcing the target onto its last-resort package and weakening forward secrecy.

### 6.5 Lifetime

A regular key package is valid for 7 days from publication. After that the hub deletes it. The device publishes fresh packages on each app start and whenever the hub reports a low count. The last-resort package has a lifetime of one year but SHOULD be replaced monthly by the device to limit the window of a compromised init key.

## 7. Conversations

### 7.1 Direct chats and groups

Both direct chats (two accounts) and groups (three or more accounts) are MLS groups. A direct chat is an MLS group with two members, each with one or more devices. The protocol treats them the same, with one difference: a direct chat does not allow adding a third account (section 7.5).

Decision: a direct chat is a two-member MLS group, not a special protocol. This keeps one code path for encryption, delivery and state. Rejected alternative: a separate ratchet for direct chats. It would duplicate the protocol for no gain, since MLS handles two members as a case of its general design.

### 7.2 Who may create a conversation

Any account may create a direct chat or a group, subject to the block and message request rules below.

The hub enforces blocks in both directions, at the key package fetch, at the creation of a conversation and at every Add proposal it sees in a `PublicMessage` commit: an account MUST NOT be added to a group that holds an account it blocks or that blocks it.

One neutral code, `not_reachable`, covers every refusal of this kind: a block in either direction and a message request that the target's setting refuses. A `not_reachable` answer carries a detail that says which account could not be reached and nothing about why. What the adder can infer: an adder who fetched B's key package and is then refused with `not_reachable` when adding B to a group can infer a block between B and a member. In an existing direct chat, `not_reachable` for a message shows a block, since the message request setting gates only creation. This is the cost of blocks the hub enforces, and this document accepts it. The neutral code matches the social module, which answers `follow_not_allowed` for a blocked follow and says nothing about who blocked whom (`crates/modules/social/README.md`).

The social module exposes blocks through `PUT` and `DELETE /social/blocks/{account}` and will expose a trait in ws-core through which other modules ask about a block (social README, "Not here yet"). The messaging module uses that trait for the hub's checks.

A joining device that processes a welcome into a group that holds an account the device's person blocks (which happens only when the block came after the Add was accepted, or with a hostile hub) MUST join and then leave. The group and the hub see a leave and no reason. Blocks live on the hub (`PUT /social/blocks/{account}`), so the hub knows the block; the cost is that the hub can tell a leave was caused by a block.

A block made after a conversation exists:

- In a direct chat, the hub refuses further messages in both directions with `not_reachable`, and the history stays on both devices. The hub does not remove either account from the group.
- In a group, both accounts stay members. The blocker's app hides the other's messages locally. Neither the hub nor the group learns of the block.

Decision: this is the smallest rule. It limits the effect of a mid-conversation block to what the blocker's device can do alone. Rejected alternative: removing one account from the group when the other blocks it. That changes the group for every member, tells the group that a block happened, and raises the question of which account to remove.

Decision: message requests from strangers. A person can set who may start a conversation with them: anyone, accounts they follow, or nobody (which allows only conversations started by the person). The default is anyone. The hub checks this setting alongside blocks when serving key packages and when processing an Add. A group invitation from a stranger is treated the same way. This version has no request and accept flow: a refused request simply fails. A flow in which the target can accept or decline a conversation is an open question (section 17).

Rejected alternative: no setting, anyone can message anyone. This would make the platform usable for harassment through direct messages.

### 7.3 Creating a conversation

1. The creating device generates a fresh MLS group with the suite and its own leaf.
2. It fetches key packages for every device of every account to add.
3. It issues a single commit that adds all devices.
4. It sends the commit and welcomes to the hub in one request as `PublicMessage`. The hub verifies the sender (section 8.7), checks blocks and the group size, and stores the commit for the creating device and each welcome for its new device, both or neither. Creating the group uploads the creator's leaf, from which the hub makes the tree of epoch 0.
5. Each added device fetches and verifies the tree of the welcome's epoch (section 8.6) before it acknowledges the welcome, then processes the welcome, verifies every credential and certificate in the tree (section 5.3), runs the post-quantum guard (section 5.4), checks blocks (section 7.2) and stores the group.

The group id is chosen by the creating device. It MUST be 32 bytes from a secure random source, so that group ids do not collide and do not reveal the creator.

### 7.4 Adding a member

A device of an existing member fetches key packages for the new account's devices and issues an add commit as `PublicMessage`. Every member processes the commit, verifies the new leaves' credentials and certificates, and runs the guard. The hub delivers the welcome to the new devices.

A device MUST NOT add a device whose MLS key certificate does not verify (section 5.2). The hub checks the Add proposals in the `PublicMessage` commit and rejects the commit if any add violates a block or message request rule (section 7.2).

### 7.5 Groups and size limits

Decision: the maximum group size is 100 leaves (devices), whatever the number of accounts. `crates/ws-mls/tests/sizes.rs` measured sizes at 100 leaves, each from a separate client with one device. 100 accounts of 10 devices each would be 1000 leaves and a ratchet tree of about 15 MB, which exceeds the welcome and delivery limits. Measurements at that scale are needed before the limit rises. The hub refuses a commit that would take a group past 100 leaves. At most 32 Adds in one commit, so the commit stays within the 1 MiB limit. Each key package carries the MLS key certificate (5,971 bytes: a storage envelope with the 2,619-byte payload and a 3,310-byte ML-DSA-65 signature) in the leaf extension, bringing the key package to about 21 KB (21,023 bytes measured in `crates/ws-mls/tests/sizes.rs`). The sum: 32 key packages at 21 KB occupy about 672 KB; the UpdatePath for a tree of up to 100 leaves (depth 7) with ML-KEM-1024 ciphertexts for existing members adds at most about 180 KB; the total is at most about 852 KB, within the 1 MiB commit limit.

A direct chat (section 7.1) is a group that was created with two members and has never had a third. The hub marks it as a direct chat and refuses any add commit that would bring it above two accounts. This is a hub rule, not an MLS rule.

The limit in accounts for a group is an open question for the owner (section 17).

### 7.6 Removing a member

A device of a member issues a remove commit for one or more leaves, as `PublicMessage`. After the commit, the removed leaves' devices can no longer decrypt new messages.

Removing an account means removing all its leaves. A device that removes an account SHOULD remove every leaf of that account in one commit.

After a device key revocation, section 5.5 applies: the hub tells members, they refuse the leaf's messages, and the first member online commits the Remove.

### 7.7 A person's new device joining their conversations

When a person signs in on a new device:

1. The new device generates its MLS signing key, certifies it, and publishes key packages (sections 5.1, 5.2, 6.1).
2. A device of any member of the conversation fetches a key package for the new device and issues an add commit. That device MUST first verify the new device's MLS key certificate against the account's pinned root key (section 5.3).
3. The hub delivers the welcome for each group to the new device.
4. The new device processes each welcome, verifies credentials and the guard, and receives the group state.

A device that was away longer than the 30-day retention (section 8.5) cannot reach the current epoch, because intermediate commits were lost. It follows the same path: a device of any member adds it again. A welcome that expired (section 8.5) is gone: the device is added again by this section, and the commit that adds it removes its old leaf.

The new device cannot read messages sent before it joined. MLS forward secrecy means the keys of earlier epochs are not available to the new device. The hub tells the members that the device waits to be added.

Decision: any member's device may add the new or returning device, after verifying its certificate against the account's pinned root key. Rejected alternative: only the same account's existing devices add the new device. That locks out a person whose only device was lost or away too long: they sign in on a new device but have no existing device to issue the add. External commits would let the device add itself, but they need published `GroupInfo` and an authorisation rule, and the post-quantum guard forbids external senders. The trade-off is that any member can trigger the add, which the hub accepts if the certificate verifies.

### 7.8 Leaving

A device that leaves a conversation sends a Remove proposal for its own leaf as `PublicMessage`. MLS does not let a member commit a Remove of its own leaf, so this is the one proposal sent on its own. The hub stores the proposal for its epoch and delivers it to all members. The next commit of any member MUST include the proposal. A leave whose epoch passed without it being committed is sent again by the leaving device. If the last device of an account leaves, the account is no longer a member.

## 8. Delivery

### 8.1 Handshake and application messages

Handshake messages (proposals and commits) are `PublicMessage`. Application messages are `PrivateMessage`. The hub already knows the membership from signed delivery requests and the ratchet tree, and `PublicMessage` for handshakes lets it verify a commit's epoch and sender against the tree and enforce the one-commit-per-epoch rule. What the hub learns from public handshakes beyond what it already knows from signed requests and membership: nothing the plan's sentence does not already grant. The membership, the sender identity and the sizes are what it knows; the plaintext of application messages is what it never holds.

Proposals travel inside commits, except the leave proposal of section 7.8. A commit that adds devices arrives in one request with its welcome or welcomes; the hub stores the commit for the existing members and each welcome for its new device, both or neither.

### 8.2 One commit per epoch

The hub enforces that exactly one commit is accepted per epoch of a group.

When the hub receives a commit (a `PublicMessage`):

1. It checks that the sender is a member of the group, from the ratchet tree it holds.
2. It checks that the commit's epoch matches the group's current epoch.
3. In one atomic step, it records the commit as the transition to the next epoch and updates the ratchet tree.

If two commits arrive for the same epoch, the hub accepts the first and refuses the second with `epoch_conflict`. The losing device MUST:

1. Process the commits waiting in its queue to reach the new epoch.
2. Re-create its own commit on the new epoch if the operation is still needed.
3. Send again.

Decision: the hub is the arbiter of commit ordering. Rejected alternative: a consensus protocol among members. It adds latency and complexity for no gain when a single hub serves the group.

### 8.3 Message delivery

The hub maintains a queue per device. When it receives a ciphertext (an MLS application message, a commit or a welcome), it places a copy in the queue of each recipient device.

A device fetches its queue with a signed request. The hub delivers messages in the order it received them. A client acknowledges on receipt, not when the person reads the message. The hub removes each acknowledged message from the queue. The hub logs no time of a fetch or an acknowledgement. Welcomes wait in the same queue as other messages.

A device whose queue is full does not block the group: the hub drops further messages for that device, remembers that the device fell behind, and tells it so at its next fetch (`fell_behind`). The device comes back through section 7.7, where the commit that adds it again removes its old leaf. No sender gets a refusal for another device's queue.

### 8.4 Stale epoch for an application message

The hub checks the epoch of each ciphertext it receives. For an application message whose epoch is older than the group's current epoch, the hub refuses it with `stale_epoch`. The sender MUST process the commits waiting in its queue, encrypt the message again under the current epoch, and send again. `stale_epoch` is distinct from `epoch_conflict`, which is for a commit whose epoch has already been advanced past.

### 8.5 Retention

The hub keeps undelivered ciphertext for 30 days. After 30 days, the hub deletes the ciphertext from the device's queue. A device that was offline for more than 30 days loses messages sent during the gap. Section 7.7 says how such a device rejoins.

Decision: 30 days. This balances storage cost against the common case of a device offline for a holiday. Rejected alternative: 7 days, which would lose messages for anyone who leaves a secondary device at home for a week. The hub's rate limit on queue size per device (section 13) bounds the storage.

### 8.6 The ratchet tree

Decision: the hub serves the ratchet tree instead of including it in the welcome (decision 0002, item 5). The welcome carries only the group info and the path secrets, and the joiner fetches the ratchet tree from the hub separately.

The hub keeps the public tree itself and advances it from the `PublicMessage` commits it accepts. Creating a group uploads the creator's leaf, from which the hub makes the tree of epoch 0. The hub keeps the tree of each epoch for as long as a welcome of that epoch is not acknowledged and not expired (section 8.5). A joiner fetches and verifies the tree of the welcome's epoch before it acknowledges the welcome; the joiner checks the tree hash against the tree hash in the group info from the welcome (RFC 9420, section 7.8, "Tree hashes"). A tree that does not match the hash is refused with `tree_hash_mismatch`.

At 100 leaves, the ratchet tree with the MLS key certificate extension is 1,493,535 bytes, about 1.5 MB (measured in decision 0002, answer 6). The hub serves the tree with a limit of 2 MiB, which holds a full tree at the 100-leaf limit.

Rejected alternative: tree in the welcome. Simpler, but prohibitively large for groups above 20 leaves on mobile networks.

### 8.7 What the hub checks on a message

The hub does not decrypt messages. For each ciphertext it receives, it checks:

1. The sender's device key is a certified, non-revoked key of the account, through a signed delivery request (identity section 10).
2. The sender's device is a member of the group, by checking the ratchet tree.
3. For a commit or proposal (`PublicMessage`): the hub checks that the sender leaf is the leaf of the device that signed the request, and checks the `PublicMessage` signature with that leaf's key from the hub's tree. The hub also checks that the commit applies to its tree; it cannot check the membership tag or the confirmation tag, because both are derived from secrets the hub does not hold. It refuses a commit that breaks the last paragraph of the checks in section 5.3: another account in the committer's leaf, or an encryption key that is not an ML-KEM-1024 key. A message that fails is refused and the epoch does not advance.
4. For a commit or proposal: the epoch matches the group's current epoch. For an application message (`PrivateMessage`): the epoch in the unencrypted framing matches the current epoch. The hub refuses a past epoch with `stale_epoch` for an application message, `epoch_conflict` for a commit, and a future epoch with `future_epoch`.
5. For an application message: the `authenticated_data` field is exactly 32 bytes (the franking commitment, section 12.2). Otherwise the hub refuses the message.
6. The ciphertext size is within the limit (section 13).

For a `PrivateMessage`, the sender's leaf index is in the encrypted sender data (RFC 9420, section 6.3.2, "Sender data encryption"), so the hub cannot read it; it knows the sender from the signed delivery request. The hub does not check the MLS signature of a `PrivateMessage` (which requires group secrets) or the franking commitment (which requires the opening key).

### 8.8 Forks

A fork occurs when the hub shows two members different commits for one epoch. Members that accepted different commits can no longer read each other's messages, because their epoch secrets diverge. This version has no check that proves a fork to a third party. A later version may compare `epoch_authenticator` (RFC 9420, section 8.7, "Epoch authenticators") out of band as a means to detect it. Fork detection is an open question (section 17).

## 9. Messages

### 9.1 The plaintext format

The MLS application data for every message is `plaintext || opening_key`, where `opening_key` is the last 32 bytes. The plaintext is:

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| message id | `bytes[16]` | 16 random bytes the sender draws |
| type | `u8` | the message type |
| body length | `u32` | the length of the body in bytes |
| body | `bytes[body length]` | depends on the type |
| extensions | extension list | storage section 6.6 |

The opening key is the 32-byte key used for the franking commitment (section 12.2). It sits after the extensions, as the last 32 bytes of the application data, for every version of the plaintext. The commitment covers the plaintext without the opening key. The body length lets a receiver that does not know the type skip the body and find the extensions, to look for a critical one, as the block layout of posts section 8.1 does.

Message types:

| Code | Type | Body |
|---|---|---|
| 1 | text | a text message |
| 2 | story reply | a reply to a story |
| 3 | attachment | an attachment reference |
| 128 | deletion | a request to delete a message |

Code 0 is invalid. Other codes are unknown in version 1. A device that receives an unknown type MUST keep the message and show a fallback ("this message is not supported by your version"), so that a conversation does not lose messages when one device is older.

The message id is unique within the conversation. A receiver that receives a message whose id it already holds from another sender MUST keep the new message and treat the two as distinct (the second sender drew the same random bytes by chance or by malice). A reply or a deletion names a message by its id, and a receiver resolves it to the message it holds for that id from the sender the reply or deletion names. If the receiver holds two messages with the same id from the same sender (which cannot happen with 16 random bytes absent a bug), it uses the earlier one.

### 9.2 Receiver checks

A receiver MUST check each received application data in this order, and shows nothing of a message, not even a fallback, before the step that says so:

1. Check that the sender account and device key id the hub delivered with the message match the MLS leaf that sent the message: the account in the leaf's credential and the signer of the leaf's MLS key certificate. A mismatch: refuse the message (section 12.2). This check reads nothing of the application data, so it holds for every version and type.
2. Split off the last 32 bytes as the opening key. Fewer than 33 bytes total: `malformed`.
3. Compute `BLAKE3_keyed(opening_key, plaintext_without_opening_key)` and compare with the commitment in `authenticated_data`. If they differ: `commitment_mismatch`.
4. Parse the version. Version other than 1: `unknown_version`. Show a fallback that a message arrived that this version cannot show. Stop.
5. Parse the message id (16 bytes).
6. Parse the type. Code 0: `malformed`. An unknown code is no error: the receiver goes on, and after step 9 passes it keeps the message and shows a fallback.
7. Parse the body length. Fewer than body length bytes remaining: `malformed`.
8. Parse the body by its type (sections 9.3 to 9.6). If the type is unknown, skip body length bytes.
9. Parse the extension list. Unknown critical extension: `unknown_critical_extension`. Trailing bytes before the opening key after the extension list: `malformed`.
10. Check the body by type. For each known type the body length MUST equal exactly the sum of the type's fields; trailing bytes in the body: `malformed`.
   - Type 1 (text): text length 0: `malformed`. Reply flag other than 0 or 1: `malformed`. Reply flag 1 with fewer than 32 bytes for reply target and reply target sender: `malformed`. Valid UTF-8 by the format rule of posts section 9.1. Text or caption over 10000 bytes or over 2000 grapheme clusters: the receiver MUST keep the message and truncate the display, not refuse it.
   - Type 2 (story reply): story id algorithm byte other than `0x01`: `unsupported_algorithm`. Text length 0: `malformed`. Valid UTF-8 by the format rule of posts section 9.1. Same text limits.
   - Type 3 (attachment): content id algorithm byte other than `0x01`: `unsupported_algorithm`. Location count 0: `malformed`; above 4: `over_limit`. A provider id listed twice: `malformed`. Media type 0: `malformed`. Caption: valid UTF-8 by the format rule of posts section 9.1. Same text limits.
   - Type 128 (deletion): the body length MUST be exactly 32 bytes.

### 9.3 Text message (type 1)

| Field | Type | Rule |
|---|---|---|
| text length | `u16` | 1 to 65535 |
| text | `bytes[text length]` | UTF-8, by the format rule of posts section 9.1 |
| reply flag | `u8` | 0 or 1 |
| reply target | `bytes[16]`, present when reply flag is 1 | the message id of the message this replies to |
| reply target sender | `bytes[16]`, present when reply flag is 1 | the account id of the sender of the reply target |

A composer keeps the same rules as posts section 9.1: valid UTF-8, NFC, the same limits on grapheme clusters and line breaks. A receiver checks the format rule (the fixed list of refused code points) and shows the text. It does not check the publish rule (NFC, clusters), because the hub cannot check a text it cannot read. A text over the limits of section 13.2 is truncated in the display, not refused.

### 9.4 Story reply (type 2)

The plan says a reply to a story is a direct message (plan, "Stories", "Replies and likes"). A story reply is:

| Field | Type | Rule |
|---|---|---|
| story id | `bytes[33]` | the content id of the story envelope (stories section 5) |
| text length | `u16` | 1 to 65535 |
| text | `bytes[text length]` | UTF-8, by the format rule of posts section 9.1 |

The story id names the story the reply answers. The app shows the reply in the conversation with the story creator. The comment review does not run on story replies, because the hub cannot read them (plan, "Stories", "Replies and likes").

Decision: a story reply is allowed only in a direct chat with the story's author. A story reply in a group of three or more is refused by the sender's app. The hub cannot enforce this, since it cannot read the plaintext. A receiver that sees a story reply in a group SHOULD show it as a text message.

### 9.5 Attachment reference (type 3)

| Field | Type | Rule |
|---|---|---|
| content id | `bytes[33]` | algorithm byte `0x01` followed by BLAKE3 hash (storage section 5) |
| key | `bytes[32]` | the XChaCha20-Poly1305 key that decrypts the blob |
| size | `u64` | the size of the plaintext, before encryption; the download is `size + 40` bytes (24-byte nonce + ciphertext + 16-byte tag) |
| media type | `u16` | storage section 7.1 |
| location count | `u8` | 1 to 4 |
| locations | location count locations | storage section 7.3, same encoding |
| text length | `u16` | 0 to 65535 |
| text | `bytes[text length]` | an optional caption, UTF-8, by the format rule of posts section 9.1 |

The key is inside the encrypted MLS application message, so only group members can decrypt the attachment. Section 10 defines how the blob is created and stored. The nonce is not carried separately: `SymmetricKey::seal` writes it in front of the sealed bytes, and the receiver reads it from there. The locations list the providers where the blob can be fetched, as a media manifest's entries list their locations (storage section 7.3), so a receiver on a self-hosted node can find the bytes.

### 9.6 Deletion (type 128)

**Delete for oneself.** A device marks a message as deleted in its local state. The hub is not involved. Other devices of the same account do not learn of the deletion unless a sync mechanism carries it (section 17, question 9).

**Delete for everyone.** A device sends a message of type 128 naming the message to delete. The hub cannot check who sent the original, since the deletion is in a `PrivateMessage`. A receiver MUST accept a deletion only from a device of the account that sent the message it names. A deletion that names another sender's message is ignored.

| Field | Type | Rule |
|---|---|---|
| message id | `bytes[16]` | the id of the message to delete |
| sender account | `bytes[16]` | the account id of the message's sender |

Every recipient device that holds the message and has verified the sender marks it as deleted and stops showing it.

What "delete for everyone" can and cannot promise:

- It can remove the message from every device that processes the deletion in time.
- It cannot remove it from a device that has already displayed and cached the message and does not process further messages (for example, a device that went offline).
- It cannot remove it from a device that made a copy outside the app.
- The hub does not learn which message was deleted, since the deletion is encrypted.

## 10. Attachments

### 10.1 Encryption

The sending device encrypts an attachment before uploading it:

1. Generate a random 32-byte XChaCha20-Poly1305 key with `ws_crypto::SymmetricKey::generate`.
2. Seal the plaintext with `SymmetricKey::seal`, passing the associated data `"whitespace/messaging/v1/attachment"` (ASCII). The seal draws a random 24-byte nonce and prepends it to the ciphertext. The sealed blob is nonce (24 bytes) + ciphertext + tag (16 bytes).
3. Compute the content id: algorithm byte `0x01` followed by the BLAKE3 hash of the sealed blob (storage section 5).
4. Upload the sealed blob through the storage protocol as an ordinary content-addressed object, using an upload grant the hub signs. The uploading device's request for the grant names the group id, and the hub checks that the device is a member of that group.
5. Send a message of type 3 (attachment reference) with the content id, the key and the plaintext size.

The associated data `"whitespace/messaging/v1/attachment"` binds the seal to this protocol. It is a fixed context string, not a per-message value. `SymmetricKey::seal` (in `crates/ws-crypto/src/aead.rs`) takes `associated_data` as a parameter and authenticates it without encrypting it; `open` requires the same associated data. A fresh random key per attachment means the nonce (drawn once per key) is never reused.

The key and the plaintext size travel only inside the MLS-encrypted application message.

### 10.2 The grant

An attachment needs an upload grant from the hub (storage section 10). The grant names the content id, size and a media type. For an encrypted attachment, the media type is `application/octet-stream`, which is not in the media type table of storage section 7.1. It gets its own code:

Decision: media type code 32 for `application/octet-stream`, used for encrypted messaging attachments. The hub recognises this code in a grant for a messaging upload. A viewer never decodes a type-32 object as media: it decrypts it first, and the plaintext's media type is in the attachment reference.

The hub signs the grant as it does for any upload. The difference: the hub cannot scan the blob, because it is encrypted. See section 10.3.

No manifest is needed for a messaging attachment. The blob lives on a storage provider under its content id, and the attachment reference inside the conversation carries everything a recipient needs. The hub tracks the blob's lifetime through leases (section 10.4).

### 10.3 Scanning

The hub scans public media at publication (storage section 8, the publish gate). For encrypted messaging attachments, the hub cannot scan, because it cannot decrypt the blob.

Decision: the hub does not scan messaging attachments. The only content moderation path for messages is reporting (section 12). This is the same position as every other end-to-end encrypted messenger.

What this means for delisting: the hub can delist any content id (storage section 16). If a reported message contains an attachment, the reporter's forwarded message carries the decryption key, so a moderator can decrypt and view it. If the moderator decides the content is illegal, the hub delists the content id, which makes the blob unavailable from providers that follow the hub's delist feed. However, the same blob encrypted with a different key would have a different content id, so delisting does not catch re-uploads with new keys. Delisting by content id needs no change to the storage protocol, since storage section 16 already delists any content id. What needs a change is the moderation protocol (section 18, item 5), whose `delist_media` is tied to a post's manifest.

### 10.4 Lifetime and deletion

The hub signs leases for a messaging attachment's blob, as it does for any object (storage section 10.4). The lease is held for the uploading device's account: the hub knows the account from the signed grant request.

Decision: attachment leases last 90 days and are renewed while the conversation has members. This is a decision of this protocol, not a default of the storage protocol (the storage protocol defines the lease mechanism but not a default period for messaging attachments). A blob that no conversation references is not renewed and expires.

Rejected alternative: permanent storage of attachments. It would grow without bound and conflict with the plan's storage footprint accounting.

When a conversation ends (all members leave or the group is dissolved), the hub stops renewing the leases of its attachments. The blobs expire from providers when their leases end.

When an account is deleted, the hub removes the account from its conversations. The lease is held for the uploader's account and ends with it, as every stored byte of a deleted account does (identity section 9.5). A deleted account's attachments are gone from the provider once the lease expires. What a receiver saved on its device stays on the device.

## 11. Backups

### 11.1 What is backed up

A backup is encrypted with a key derived from the recovery phrase (plan, "Messaging"). MLS group state cannot be restored without breaking forward secrecy: restoring a device to an older epoch would give it keys it already deleted. A restored device therefore cannot read messages sent after the backup and before the restore.

What this version backs up:

- The list of conversations the account belongs to, with their group id and current epoch.
- Message history: the plaintext of messages the device has received and sent, with timestamps, sender account, message type and message id.
- Attachment references, without the blobs. The blobs live on storage providers and are available as long as their leases hold. The backup carries the decryption keys, so a restored device can re-fetch and decrypt them.

What it does not back up:

- MLS group state (epoch secrets, ratchet trees, key schedules). These are not restorable without breaking forward secrecy.
- MLS signing keys. A restored device generates new keys and rejoins its groups.

### 11.2 Backup encryption

The key is derived from the recovery phrase using BLAKE3 key derivation:

```
backup_key = derive_key("whitespace/messaging/v1/backup-key", [recovery_phrase_seed])
```

where `recovery_phrase_seed` is the 32-byte seed that the recovery phrase encodes (identity section 18, question 3). `derive_key` is `ws_crypto::derive_key`, which is BLAKE3 in its key derivation mode. The context string shares the caveat of open question 1 (section 17): if the recovery phrase changes, this derivation must change with it.

The backup is sealed with `SymmetricKey::seal` (XChaCha20-Poly1305), passing the associated data `"whitespace/messaging/v1/backup"` (ASCII). The seal draws a random nonce per backup. A backup is a single sealed blob.

The backup's binary layout is to be defined before its build step (section 19, step 11).

Decision: BLAKE3 key derivation with XChaCha20-Poly1305, the primitives `ws-crypto` already has. No new cryptographic construction. Rejected alternative: Argon2id on the recovery phrase. Argon2id is for passwords. The recovery phrase encodes a 32-byte seed with full entropy, so key stretching is unnecessary. BLAKE3 key derivation is the standard way to derive a key from a high-entropy secret.

Mark for the external crypto review: the backup key derivation and the choice of BLAKE3 over HKDF-SHA384 (which the MLS suite uses internally).

### 11.3 What a restored device can read

A device restored from a backup can read the message history the backup contains. It cannot read messages sent between the backup and the restore, because it does not hold the MLS keys for those epochs.

After restoring, the device:

1. Generates a new MLS signing key and certifies it (sections 5.1, 5.2).
2. Publishes key packages (section 6).
3. Waits for a device of any member of its conversations to add it again (section 7.7).
4. From the new epoch on, it can send and receive messages.

Attachment blobs whose leases have not expired can be re-fetched and decrypted with the keys from the backup. Blobs whose leases expired are gone, and the app tells the user.

## 12. Reporting abuse

The plan says: "The reporter's app sends the reported messages to moderation. Nothing else is readable by us." This section defines that path.

### 12.1 What MLS gives and does not give

MLS signs every message's framed content with the sender's leaf signing key (RFC 9420, section 6, "Message framing"). A member can verify that a message came from a specific leaf in the group. However, an application message is a `PrivateMessage`, and the signature is inside the encrypted payload: the hub cannot verify it on receipt. A decrypted signature can in principle be verified outside the group by whoever trusts the group context, but that would take deniability toward third parties away. The hub and a moderator are not members of the group and do not hold group secrets, so they cannot verify the MLS signature directly. This is why the protocol uses symmetric franking instead.

### 12.2 Franking

Decision: this version uses a commitment-based franking scheme, following the constructions of Grubbs, Lu, Ristenpart (CRYPTO 2017) and Dodis, Grubbs, Ristenpart, Woodage (CRYPTO 2018). The sender commits to the plaintext with a secret opening key. The hub tags the commitment with the sender identity it knows from the signed request. A report reveals the plaintext and the opening key; the moderator checks the hub's tag and then the commitment.

**The sender's commitment.** For every application message, the sending device:

1. Draws a fresh 32-byte opening key from a secure random source.
2. Computes the commitment: `BLAKE3_keyed(opening_key, plaintext)`, 32 bytes, where `BLAKE3_keyed` is BLAKE3 in keyed mode (the 32-byte opening key as the BLAKE3 key) over the plaintext bytes (the plaintext of section 9.1, without the opening key).
3. Places the 32-byte commitment in the MLS `authenticated_data` field (RFC 9420, section 6, "Message framing"). The `authenticated_data` travels unencrypted with the ciphertext but is authenticated by MLS.
4. Places the opening key after the plaintext, as the last 32 bytes of the application data (section 9.1). It is visible only to group members after decryption.

**Receiver verification.** A receiver that decrypts an application message MUST, as steps 2 and 3 of section 9.2:

1. Split off the last 32 bytes of the application data as the opening key.
2. Compute `BLAKE3_keyed(opening_key, plaintext_without_opening_key)`.
3. Compare the result with the 32-byte commitment in `authenticated_data`. If they differ: `commitment_mismatch`. A sender that sends random bytes as the commitment causes every receiver to refuse the message, so the message is never shown and cannot be reported.

A receiver MUST also check that the sender account and sender device key id the hub delivered match the account in the credential of the MLS leaf that sent the message and the signer of that leaf's MLS key certificate. A mismatch means a person signed under one leaf but submitted under another device: the message would show as from the first while the tag covers the second. A receiver MUST refuse such a message before showing it.

**The hub's tag.** When the hub receives an application message, it checks that `authenticated_data` is exactly 32 bytes (the commitment). It then computes a tag. The hub holds a franking key: a 32-byte key used only for franking, distinct from the hub media key and from every other key. The tag is:

```
tag = BLAKE3_keyed(franking_key, sender_account || sender_device_key_id || group_id || epoch || received_at || commitment)
```

where `sender_account` is the 16-byte account id, `sender_device_key_id` is the 32-byte key id, `group_id` is the 32-byte group id, `epoch` is the 8-byte big-endian epoch number, `received_at` is the 8-byte big-endian time (seconds since the Unix epoch) when the hub received the message, and `commitment` is the 32 bytes from `authenticated_data`. The hub keeps `(ciphertext, sender_account, sender_device_key_id, received_at, tag)` in the delivery queue until the message is acknowledged or expires, and keeps nothing of it after. It delivers all four fields (sender account, sender device key id, received at, tag) alongside the ciphertext to each recipient.

**What each party learns.** The hub learns the commitment (32 opaque bytes) and nothing else about the plaintext. A receiver learns the plaintext, the opening key, the hub's tag, and the tagged fields. A moderator who receives a report learns the same.

**What a hostile sender can do.** A sender that places a valid commitment can be reported. A sender that places random bytes as the commitment causes every receiver to refuse the message, so the message is never shown and cannot be reported. A sender cannot send a message that is shown to recipients but that cannot be reported.

**What a hostile receiver can do.** A receiver knows the opening key and the plaintext but cannot forge a tag for a different sender, because it does not hold the hub's franking key. A receiver cannot change the sender identity in a report: the tag binds the sender account and device that the hub saw submit the message.

**What a hostile hub can do.** The hub sees the commitment in `authenticated_data` but not the opening key (which is encrypted). It cannot test guesses of a short plaintext without the opening key, because the commitment is a keyed hash under a fresh random key. It cannot link equal plaintexts across conversations, because each message uses a fresh opening key. It can forge a tag for any sender identity of its choice, since it holds the franking key. This is acceptable: the hub could already fabricate delivery records. The franking key signs nothing else.

Mark for the external crypto review: the franking construction. The binding property (one commitment opens to one plaintext, also when the sender picks the key) relies on keyed BLAKE3 resisting collisions and second preimages under keys the adversary chooses, which is more than its use as a MAC. This assumption must be examined by the external crypto review.

### 12.3 What the report discloses

A report of a message discloses:

- The plaintext of the reported message(s), including attachment decryption keys if any.
- The opening key of each reported message.
- The hub's tag for each reported message.
- The tagged fields: sender account, sender device key id, group id, epoch, received at time.

It does not disclose:

- Other messages in the conversation.
- The group's secrets or other members' keys.
- Other members' identities, unless they appear in the reported message text.

The reporter chooses which messages to include. Reports of messages are a change the moderation protocol needs (section 18).

### 12.4 Moderation checks

The moderator (a person, as the moderation protocol says) verifies a reported message:

1. Recomputes the commitment from the opening key and the plaintext in the report: `BLAKE3_keyed(opening_key, plaintext)`. The report carries no commitment of its own.
2. Recomputes the hub's tag from the franking key, the tagged fields and that commitment. If it does not match the tag in the report, the report is invalid: the plaintext is not the one the sender committed to, or a tagged field was changed.
3. The plaintext matches what the hub delivered to every member of the group at that epoch. The sender is the account and device the hub recorded.

### 12.5 What the reported person is told

As the moderation protocol (`docs/protocol/moderation.md`) says:

- The reported person receives a statement of reasons if the moderator decides to remove content or restrict the account.
- The statement says what was decided, the facts, the ground and how to contest it.
- The statement does not say who reported, as moderation section 6 specifies.
- The reported person does not learn the identity of the reporter from the protocol.

For a message, "removing content" means the hub can delist attachments by content id and can suspend or close the reported account. The hub cannot delete the message from other members' devices, since it cannot decrypt or identify specific messages in their queues.

## 13. Limits and abuse

### 13.1 Rate limits

| Action | Limit |
|---|---|
| Sending messages (application messages) | 60 per minute per account per group, 300 per minute per account across all groups |
| Sending commits | 10 per minute per account per group |
| Publishing key packages | 100 per hour per device |
| Fetching key packages | 50 per hour per account; 2 per day per source account per target device |
| Queue fetch (pulling messages) | 120 per minute per device |
| Creating groups | 10 per hour per account |

These are the hub's limits. They are enforced per signed request, so the hub ties each to the account or device.

### 13.2 Size limits

| Item | Limit |
|---|---|
| MLS application message ciphertext | 256 KiB |
| MLS commit | 1 MiB (at most 32 Adds; 32 key packages of about 21 KB each occupy about 672 KB, section 7.5) |
| MLS welcome | 256 KiB (the tree is served separately, section 8.6) |
| Ratchet tree fetch | 2 MiB (holds a full tree at 100 leaves with certificates, section 8.6) |
| Plaintext text message | 10000 bytes of UTF-8, 2000 grapheme clusters |
| Attachment blob (encrypted) | 100 MiB |
| Queue per device | 10000 messages, or 100 MiB of ciphertext, whichever is reached first |

### 13.3 What a hostile member can do to a group

**Commit floods.** A member that sends many commits forces other members to process them. The hub's rate limit on commits (10 per minute per account per group) bounds this. A member that exceeds the limit has commits refused.

**Forks.** The hub's one-commit-per-epoch rule (section 8.2) prevents forks: the second commit is refused. See section 8.8 for forks the hub causes.

**Huge trees.** A hostile member that adds many devices (each with its own leaf) grows the tree. The hub enforces the group size limit of 100 leaves (section 7.5). The number of devices per account is bounded by the hub at 10 (section 13.4), so the theoretical maximum of 10 accounts of 10 devices each is 100 leaves.

**Spam messages.** A member that sends many messages fills other members' queues. The rate limit on messages (60 per minute per group) bounds this. Members can also leave the group.

### 13.4 Devices per account

Decision: the hub allows at most 10 devices per account for messaging. Each device has its own leaf in every group, so more devices mean larger trees and more ciphertext copies. 10 covers a phone, a tablet, a computer and several older devices that have not signed out. The hub refuses key package publications from an 11th device.

Rejected alternative: unlimited devices. A hostile account could add hundreds of devices to inflate tree sizes and multiply delivery costs.

### 13.5 What a hostile hub can do and how members detect it

| Attack | Detection |
|---|---|
| Drop a message | The recipient never receives it. No detection by the protocol alone. The sender can ask the recipient out of band. |
| Delay a message | The recipient sees a late timestamp. No detection from the timestamp alone, since clocks differ. |
| Reorder messages | A sender's generation counter within an epoch shows reordering and gaps, except a dropped last message of the epoch. Across epochs, epoch numbers make reordering detectable. |
| Hide a member's removal | The removed member stays in the tree. The hub holds the directory key and can sign fresh answers that hide the revocation without end (section 5.5). A member that issued a remove and does not see the epoch advance SHOULD re-issue it. |
| Add a device of its own | The added device's MLS key certificate must chain to a valid device key and account. Members verify this on every add (section 5.3). A hub that fabricates the chain is detected by any verifier that has pinned the account's root key (directory section 8.2). A first-time verifier that has not pinned the root key does not detect it (section 5.3). |

## 14. Versioning and extension

The plaintext format has its own version byte (section 9.1). Unknown message types are kept and shown as a fallback. Unknown extensions of the plaintext are kept and ignored if optional, and refuse the message if critical.

The MLS layer follows RFC 9420's own versioning and negotiation. The suite is fixed for all groups.

A change of the suite requires a ReInit proposal (RFC 9420, section 12.1.5) to start a new group with the new suite. Decision 0002, answer 8, discusses this path. This version builds only the one suite.

| Change | How |
|---|---|
| A new message type (reactions, locations) | A new type code. Old devices show the fallback. |
| A new field in an existing message type | An extension, critical if old devices must not ignore it. |
| A new suite | ReInit to a new group. All members must support both suites during the transition. |
| Metadata reduction | A new protocol version with its own delivery paths. |

## 15. Error codes

| Code | Meaning |
|---|---|
| `malformed` | The bytes break the format: truncated, trailing bytes, an invalid type or value |
| `over_limit` | A length, count or size above its limit |
| `unknown_version` | A plaintext version or a certificate version the implementation does not know. For the plaintext, the receiver shows a fallback that a message arrived that this version cannot show |
| `unknown_critical_extension` | A critical extension of unknown type |
| `unsupported_algorithm` | An MLS key certificate whose MLS key is not ML-DSA-87, or a key package for a suite other than `0x0022` |
| `wrong_structure_type` | An MLS key certificate envelope of another type |
| `wrong_signer` | An MLS key certificate signed by a key that is not a device key of the expected account, or a revoked device key |
| `bad_signature` | A signature that does not verify |
| `wrong_account` | An MLS key certificate or credential that names another account |
| `not_yet_valid` | A certificate time more than 300 seconds in the future |
| `not_reachable` | The target account cannot be reached: a block in either direction, a message request setting or another hub rule that this version does not name |
| `epoch_conflict` | A commit for an epoch the hub has already advanced past |
| `stale_epoch` | An application message for an epoch older than the group's current epoch |
| `future_epoch` | A message for an epoch the group has not reached |
| `group_full` | A commit that would take the group past 100 leaves |
| `not_a_member` | The sender is not a member of the group |
| `fell_behind` | The device's delivery queue was full; the hub dropped messages for it and the device must rejoin through section 7.7 |
| `direct_chat_full` | An add commit that would bring a direct chat above two accounts |
| `too_many_devices` | An 11th device tried to publish key packages |
| `rate_limited` | The request exceeds a rate limit of section 13 |
| `tree_hash_mismatch` | A ratchet tree whose hash does not match the welcome's group info |
| `commitment_mismatch` | A message whose franking commitment does not open |
| `post_quantum_guard` | The post-quantum guard of section 5.4 failed |

## 16. Test vectors to produce

`messaging-v1.json` holds the test vectors for the MLS key certificate (item 1 below). The rest do not exist yet. The following vectors are needed before version 1 is frozen:

1. MLS key certificate: signing, parsing and verification, with the same structure as the identity vectors. Good and bad cases: wrong algorithm, wrong account, revoked device key, certificate whose issued at lies in the future (`not_yet_valid`).
2. Plaintext format: encoding and decoding of each message type, including unknown types and extensions. A message with body length that lets the receiver skip the body and find the extensions.
3. Attachment encryption: encrypt with known key and associated data `"whitespace/messaging/v1/attachment"`, compute content id, decrypt. The test vector stores the sealed ciphertext (nonce + ciphertext + tag), since `SymmetricKey::seal` takes no nonce outside tests (the style of identity section 17 for a stored ciphertext).
4. Franking: compute commitment with a known opening key, verify commitment, mismatched commitment, the hub's tag with a known franking key.
5. Backup key derivation: derive from a known recovery phrase seed, seal with associated data `"whitespace/messaging/v1/backup"` and open. The test vector stores the sealed ciphertext, as vector 3.
6. The MLS-level group tests from `crates/ws-mls/tests/` extended with credential verification, the leaf extension, and the post-quantum guard across the full flow.

The test vectors for the MLS key certificate go in `crates/ws-protocol/tests/vectors/messaging-v1.json`, alongside the identity and storage vectors. The command to regenerate will be:

```sh
WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test messaging_vectors
```

## 17. Open questions

These are undecided. Each lists the constraints this document puts on the answer.

1. **The recovery phrase and the MLS backup.** Section 11 derives the backup key from the recovery phrase's seed. Identity section 18 (question 3) has not settled how the recovery phrase works or how the root key reaches a second device. The backup key derivation must change if the recovery phrase changes. Recommendation: the recovery phrase encodes a 32-byte seed from which the root key and the backup key are both derived, under different BLAKE3 contexts.

2. **MLS key rotation interval.** This version does not mandate how often a device updates its MLS leaf key. More frequent updates improve forward secrecy. Recommendation: the app updates the leaf key at least every 24 hours when it is active, and on each app start after a gap of more than 1 hour.

3. **Reactions.** The plan does not ask for reactions in messages. If they come, they are a new message type (section 14). Recommendation: add them in a later version, as type 4.

4. **Read receipts.** Not in the plan. If they come, they are a control message type. The hub must not learn read state (plan, principle 3). Recommendation: leave out. Any read receipt would be a message inside the MLS group, invisible to the hub, but it would let other members track when a person reads messages, which is a behavioural signal.

5. **Group administration.** This version has no roles within a group: any member can add or remove any other member. Roles (admin, member) are future work. Recommendation: add group roles in a later version, carried in a group context extension.

6. **Typing indicators.** Not in the plan. Same as read receipts: they would be encrypted control messages, invisible to the hub, but they reveal behaviour.

7. **Delivery receipts from the hub.** Whether the hub tells a sender that a message was delivered to a device's queue, or that a device fetched it. The hub knows this, and it does not reveal plaintext. Recommendation: the hub tells the sender that a message was placed in each recipient's queue (a delivery receipt at the hub level, not a read receipt). This helps the sender know whether the hub accepted the message.

8. **External crypto review scope.** Mark items for the external crypto review: the MLS key certificate chain, the franking scheme, the backup key derivation, the attachment encryption, and whether the empty MLS signing context is safe alongside nonempty contexts in `ws-crypto`. Recommendation: include all five in the review scheduled by the plan (phase 8).

9. **Multi-device sync of local state.** When a person deletes a message on one device, the other devices do not learn of it (section 9.6). Syncing local state across devices without the hub is an open design question. Recommendation: carry local deletions and read state as encrypted control messages inside the MLS group, addressed to the account's own devices.

10. **Message retention policy.** Whether an account can set a timer that deletes messages from all devices after a period. This is a feature question. Recommendation: leave for a later version. The protocol supports it as a control message type.

11. **The group limit in accounts.** Section 7.5 limits groups to 100 leaves (devices). The limit in distinct accounts for a group is not set. 100 accounts of 1 device each is 100 leaves and works. 10 accounts of 10 devices each is also 100 leaves and works. What to measure and limit for groups above 100 leaves is open. Recommendation: measure welcome and commit sizes at 200, 500 and 1000 leaves before raising the limit.

12. **A message request and accept flow.** Section 7.2 refuses a message from a stranger outright when the target's setting refuses it. A flow in which the target can preview and accept or decline would be friendlier. Recommendation: add in a later version. It needs a new message type for the request and a hub-side queue for pending requests.

13. **Fork detection.** Section 8.8 says this version has no check that proves a fork. `epoch_authenticator` (RFC 9420, section 8.7, "Epoch authenticators") compared out of band is one means. Recommendation: define a comparison step in a later version, once the delivery is stable.

## 18. Changes this needs in other protocols

These are changes in other protocol documents that this document assumes but does not make. Each is a task for a separate change.

1. **Identity protocol, section 6.** Done. The identity protocol references this document's section 5.2 for the MLS key certificate definition. The structure types table in identity section 7.3 lists code 19.

2. **Identity protocol, `ws-crypto`.** Done. `SigningContext::new` refuses the empty context. `SigningContext::mls()` produces it exclusively for MLS signing.

3. **Storage protocol, section 7.1.** Media type code 32 for `application/octet-stream` is not in the current table. The storage protocol must add it, or define a range for protocol extensions.

4. **Storage protocol, section 10.4.** A lease's reference field is `bytes[33]` with an algorithm byte, defined as the manifest id (a content id) of the manifest the lease serves. A messaging attachment has no manifest. The storage protocol must allow a lease reference that is not a manifest id, or this protocol defines its own lease reference format. The lease for a messaging attachment references the group id.

5. **Moderation protocol, section 5.** The moderation protocol (`docs/protocol/moderation.md`) reports one post or one comment, and `delist_media` in section 5 is tied to a post's manifest. Reports of messages are a new kind of report it must support: the reporter sends the plaintext, the opening key, the hub's tag and the tagged fields instead of a post id or comment id. The moderator computes the commitment and then checks the tag over it (section 12.4). Delisting of an encrypted attachment by content id requires that `delist_media` work without a manifest, which is a change to the moderation protocol. The moderation protocol must define what the reported person is told: the same statement of reasons as for a post, without revealing the reporter.

6. **Identity protocol, section 7.3.** Done. The table lists code 19 with its signer, parameter set and context string.

7. **`crates/ws-crypto`: keyed BLAKE3.** The franking commitment (section 12.2) uses BLAKE3 in keyed mode. `crates/ws-crypto` has no keyed BLAKE3 today. It must be added before the franking step (section 19, step 6).

## 19. The order of building

Each step is small enough for one change and states what it needs from the ones before it.

1. **The MLS key and its certificate.** Done. The MLS key certificate (type 19) is in `crates/ws-protocol`, with parsing, verification and test vectors. `ws-crypto::SigningContext::new` refuses the empty context, and `SigningContext::mls()` gives it.

2. **MLS key certificate in `ws-mls`.** Done. `new_mls_identity` generates an MLS signing key and certifies it with a device key. The certificate travels in a leaf node extension of type `0xF001`. `verify_leaf` checks the credential and certificate on one leaf; `verify_all_leaves` checks every leaf of a group; `verify_staged_commit_leaves` checks a commit before the merge, also one the device made itself: the committer and the sender of each proposal are members, each proposal is an Add or a Remove, each added leaf and the leaf in the committer's update path pass `verify_leaf` and the guard, and the committer's leaf stays with its account. `verify_leaf` also refuses a leaf encryption key that is not an ML-KEM-1024 key, since no member could commit to it. `ensure_post_quantum` refuses a member whose capabilities lack `0xF001`. Needs: step 1.

3. **Key packages in the hub.** Done, apart from two limits named below. `crates/modules/messaging` has the routes to publish, fetch, count and delete key packages. `ws_mls::verify_key_package` runs the seven checks of section 6.1. The hub hands out one package per device that is not revoked, a regular one once and the last-resort package when no regular one is left. A block in either direction answers as nothing there. A package past its lifetime is not handed out; its row goes at the account's next publish or with the account, not on the day it expires as section 6.5 asks. The rate limits are 100 publish or delete requests per hour and 50 fetches per hour, both per account. Not built: the limit of 2 fetches per source account per target device per day (section 6.4), so one account can use up the regular packages of another account's devices and leave them with the last-resort package; and the message request setting (section 7.2). Needs: step 2.

4. **Persistent, encrypted MLS state on the device.** `openmls_sqlite_storage` or a custom `StorageProvider`, encrypted at rest (decision 0002, item 4). This is the first step of the app's messaging work. Needs: step 2.

5. **Delivery, commit ordering and the hub-served tree.** Per-device queues in the hub, acknowledgement, the 30-day retention, the one-commit-per-epoch rule, `PublicMessage` for handshakes, `PrivateMessage` for application messages, the hub-served ratchet tree and its per-epoch retention for welcomes. Needs: step 3.

6. **A conversation of two.** Create a group, add one other account's devices, send and receive one application message. The plaintext format, the franking commitment and the hub's tag. Add keyed BLAKE3 to `crates/ws-crypto` for the commitment. No attachments, no groups larger than two. Needs: steps 4 and 5.

7. **The app's messaging core.** The conversation list, the message composer, the message view, sending and receiving text messages in the app through `ws-ffi`. Needs: step 6.

8. **Groups.** Groups of three or more, up to 100 leaves. Adding and removing members, the group size limit. Needs: step 6.

9. **Attachments.** Encrypted attachment upload and download, the attachment reference message type, media type code 32, leases for attachment blobs. Depends on: step 8 (or step 6 for direct chats only), and the storage protocol's change for lease references (section 18, item 4).

10. **Story replies.** The story reply message type. Opening a direct chat from a story. Needs: step 7.

11. **Backups.** The backup format, encryption with the recovery phrase, restore flow. Needs: step 7 and the recovery phrase (identity protocol, open question 3).

12. **Reports.** The reporting flow, franking verification, the moderation endpoint for messages. Depends on: step 6, the moderation module, and the moderation protocol's change for message reports (section 18, item 5).

13. **Multi-device join.** A new device joining all conversations of its account. Needs: step 8.

14. **Hardening.** Rate limit tuning, fuzz targets for MLS message parsers, the external crypto review. Needs: all previous steps.
