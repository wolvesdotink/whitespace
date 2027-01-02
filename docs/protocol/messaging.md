# Whitespace messaging protocol, version 1

Status: draft, 2026-12-22. `crates/ws-mls` generates MLS keys, certifies them with device keys, carries the certificate in the leaf extension, verifies credentials, and keeps a device's MLS state sealed at rest. `crates/modules/messaging` stores key packages on the hub, with publishing, fetching, deletion, the last-resort package and the seven checks of section 6.1. `ws_mls::HubGroup` decides what the hub accepts for a group, and the module takes new groups, commits and application messages, puts them into the queue of each device and serves the tree for a welcome. It tags each application message for a later report (section 12.2). `ws_mls::Messenger` runs a device's direct chats and groups, also when their devices change (section 19, steps 6 and 8). `packages/crypto` runs it against the hub for the app, whose screens are behind a constant (steps 7 and 8).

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

- Which accounts belong to a conversation, and which devices each has in the group, from the ratchet tree it keeps (section 8.6). Which account founded a group, and which left a conversation (sections 7.1 and 7.4).
- The sizes and times of every ciphertext, commit and welcome it delivers, and which device sent each, from the signed delivery request (identity section 10).
- Key packages: one MLS signing key per device, the account it belongs to, and the device key that certified it (section 6).
- Which conversation an encrypted attachment belongs to and its size, because the uploading device names the group in its grant request (section 10).
- Which device is lost in a group, which group replaces which, who started it, and which account it leaves out (sections 7.7 and 8.10).

What the hub never holds:

- Plaintext of any message.
- Group secrets: the epoch secret, the application secret, the encryption keys that protect application messages.
- The content of attachments (the hub stores ciphertext blobs whose keys it does not have).

The plan's sentence is the bound: "The server stores and forwards ciphertext. It knows who belongs to a conversation, and not what they say."

### Metadata the hub sees

Decision: this version accepts the metadata above. The sender's leaf index is encrypted inside a `PrivateMessage` (RFC 9420, section 6.3.2), but the hub knows the sender from the signed delivery request, and the members because it routes to them. Hiding either needs private retrieval, padding or a mix network, with costs in latency and complexity. That is future work, with its own protocol version.

### Storage provider

A storage provider that holds an encrypted attachment learns its size, its content id and the IP addresses of uploaders and downloaders. It cannot read the attachment, because the decryption key travels only inside the MLS group. It cannot tell which conversation an attachment belongs to without the hub's records.

## 4. Threats

### A network attacker

The protocol makes no security property depend on TLS. An attacker who can read and change all traffic cannot:

- read any message. MLS application messages are encrypted under keys derived from secrets that never travel on the wire.
- forge a message, a commit or a proposal. Each is authenticated by the sender's MLS signing key within the group.
- add a device to a group without a valid key package signed by an MLS key that a valid device key certified for a real account.
- replay a delivered ciphertext. MLS uses each message key once and then deletes it (RFC 9420, section 9.1), and the hub accepts each delivery request once (identity section 11).

It can:

- block, delay or drop any ciphertext, commit or welcome, and so disrupt conversations.
- see the sizes and timing of every ciphertext the hub delivers, and which accounts and devices are involved, from the signed delivery requests.
- record ciphertext now and try to read it later if a device's MLS keys leak. A device deletes each message key after use and the secrets of old epochs, so a key that leaks later does not open messages read before.

### A stolen device

An attacker who holds a device and its keys can, until the owner revokes the device key and a member removes its leaves:

- read and send messages in every group the device belongs to, and open attachments whose keys it received.
- certify new MLS keys, publish key packages and join new conversations as the account.
- add accounts of its own to the groups that the account founded, and take people out of them (section 7.4). Added accounts stay after the device is removed, visible as members, until the founder removes them.
- leave every conversation of the account, also the groups that it founded. Nobody brings the account back into them (section 7.4).
- start a replacement of any group of the account and leave one member out of it. The others read who is missing before they go on there (section 8.10).

It cannot, once a commit has removed the device:

- read later messages, because the commit derives new secrets it does not get.
- come back, because the hub refuses every request of a revoked device key and every certificate it signed.

It never reads messages the device already deleted from its local state. Section 5.5 defines the removal.

### A malicious hub

It cannot:

- read any message or attachment. It holds only ciphertext and never the group secrets.
- forge a message or a commit. Each is signed by an MLS key the hub does not hold.
- silently add a device of its own to a group. Every add commit carries a key package whose MLS key certificate chains to a device key that chains to an account's root key. Members verify this chain on every add (section 5.3). A hub that fabricates a key package fails this check, unless a first-time verifier has not yet pinned the account's root key (directory section 8.4): in that case, the hub can show the verifier a root key of its own. A later comparison of the pinned root key detects this (directory section 8.3). A verifier that has pinned the real root key refuses the fabricated chain.

It can:

- refuse to deliver ciphertext, effectively blocking a conversation.
- delay or reorder messages within the delivery queue.
- hide a revocation without end, so a revoked device stays in the group: the hub holds the directory key and can sign fresh answers that leave the revocation out. The freshness bound of the directory protocol (directory section 10) stops only a network attacker who replays an older answer.
- withhold a welcome, so a new device cannot join a conversation.
- show two members different commits for one epoch, which splits the group (section 8.8).
- say that a device waits to be added. Section 7.7 limits what members do on its word.
- let any member bring people into a group and take them out, name another account as the founder, and take a commit that brings back an account that left. Who may change a group is a rule of the hub alone (section 7.1). The devices show who came and went, and a device refuses a welcome into a conversation that its own account left.
- say that a group replaces another one, or that a replacement leaves somebody out. A device compares both with its own state of the old group (section 8.10).
- learn the membership and traffic patterns of every conversation.
- drain key packages of an account by fetching them without using them. Rate limits on key package requests bound this (section 6.4).

A member that issued a commit MUST check that the group reaches the next epoch, and sends the commit again if it does not (section 8.2).

What members can detect: a sender's generation counter within an epoch shows reordered and missing messages, except the last ones of the epoch (RFC 9420, section 16.9). A dropped last message, a delayed message and a hidden revocation show nothing.

### Forward secrecy and post-compromise security

RFC 9420, section 16.6, defines these properties for MLS. Both hold only when devices delete old keys, update their leaf keys and are removed when compromised. How often a device updates is open (section 17, question 2).

## 5. Identity in MLS

### 5.1 The MLS signing key

Each device generates a separate ML-DSA-87 signing key for MLS. This key is distinct from the device's ML-DSA-65 device key (identity section 6). Decision 0002, answer 7, gives the reasons: the suite requires ML-DSA-87 while device keys are ML-DSA-65, and an MLS key of its own can change without touching the device key.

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

An MLS key certificate does not expire, as device certificates do not (identity section 8). It stops counting when the device key that signed it is revoked.

### 5.3 The MLS credential and the leaf extension

Each device's MLS leaf carries a basic credential whose identity is the account id (16 bytes). The credential is paired with the MLS signing key.

The MLS key certificate travels in a leaf node extension of type `0xF001` (a code point of the MLS private-use range), registered in the capabilities (section 5.4). Every leaf in a key package, an Add, a commit's path and the ratchet tree carries the certificate in this extension.

The hub MUST verify the credential and certificate of every leaf before it accepts it, in a key package, an Add, a commit's path and the tree of epoch 0. A device MUST verify them for every leaf that a commit brings in and for every leaf of the tree it joins:

1. The credential is a basic credential. Any other type: refuse.
2. The identity is 16 bytes. Otherwise: refuse.
3. The leaf carries the MLS key certificate extension. If missing: refuse.
4. The account named in the certificate matches the identity in the credential. Otherwise: `wrong_account`.
5. The MLS key in the certificate matches the MLS signing key the leaf carries. Otherwise: refuse.
6. The certificate's signer is the device key of a device of that account, as the directory's key standing answer shows, with standings as fresh as the directory protocol defines (directory sections 8.2, 10 and 11.3). The device key is not revoked.
7. The certificate verifies as section 5.2 says, with the pinned root key.

**A leaf whose device key is revoked or no longer listed.** Checks 6 and 7 can fail for a leaf that was right when the hub accepted it: its device was revoked since, or its account was deleted and the directory no longer lists the key. Refusing the commit or the tree for that would put the refusing device out of a group that everyone else is still in. So:

- If the directory shows the revocation, the rest of the checks pass, and the hub received the commit before the revocation time R (identity section 9.4), the member accepts the commit and marks the leaf. Both times are whole seconds. If they are equal, the queue decides: the member accepts the commit unless the notice of the revocation (section 5.5) came before it.
- If the directory lists no such key, the member accepts the commit if checks 1 to 5 pass, and marks the leaf. It cannot tell a deleted account from a fabricated one, and need not: either way the leaf goes.
- A joiner marks a leaf that is already in the tree when its key is revoked or not listed and checks 1 to 5 pass, for a revoked key also the certificate's signature, and joins. It does not compare R: a tree carries no time per leaf, and a member can have been revoked before the group heard of it.
- These exceptions hold for a commit received and a tree joined, never for a key package. A device that adds someone (sections 7.3, 7.4 and 7.7) requires all seven checks.
- Any other failure: the device refuses the commit or the welcome (section 8.9).

A device sends no application message in a group with a marked leaf. It commits the Remove of that leaf first, or processes another member's. It refuses every application message from a marked leaf, except one from a revoked device that the hub received before R, with the same rule for the same second.

A member also refuses a commit whose update path gives the committer's leaf another account, and a tree or a commit with a leaf or parent node whose encryption key is not an ML-KEM-1024 key. The first would hand a place in the group to an account nobody added. The second would stop other members from changing the group, because their next commit encrypts to that key. The hub makes both checks too (section 8.7), and the exceptions above do not touch them.

**One leaf per device.** A device has at most one leaf in a group: no two leaves of a tree carry certificates that the same device key signed. RFC 9420 asks only that the signature keys and the encryption keys differ (section 7.3), and a device that lost its state certifies a new MLS key. So a commit that adds a device again also removes its old leaf (section 7.7). The hub refuses a commit that leads to another tree (`malformed`), and a member refuses such a commit and such a tree. A device also makes no such commit, whatever key packages the hub gives it, or the others would blame its account (section 8.9). With two leaves, whoever has the keys of the old one could still read, and a commit that removes one of them would show the device as gone.

**The first-contact gap.** A verifier that has not yet pinned an account's root key takes the root key the hub gives it. A hostile hub can give one of its own and so make a fabricated certificate verify, until a comparison of root keys detects it (directory sections 8.3 and 8.4). Key transparency (directory section 8.5) would close this gap.

### 5.4 The post-quantum guard

Every device MUST run `ensure_post_quantum` (decision 0002) on the group after every merged commit. The check ensures:

- The group suite is `0x0022` and purely post-quantum.
- No external senders.
- Every member's signature key is ML-DSA-87.
- Every member's credential is basic.
- Every member advertises only post-quantum suites.
- Every member's capabilities list extension type `0xF001`.

The hub refuses every commit that could make the guard fail (section 8.7), so a failure shows a hostile or broken hub. A member whose guard fails MUST stop sending in the group and warn the user.

### 5.5 Revoked devices and deleted accounts

When the hub records a device key revocation at time R (identity section 9.4):

1. The hub refuses every request the revoked device signs, and refuses every new leaf whose certificate that key signed.
2. The hub puts a notice into the queue of each member device of every group that holds a leaf of the device, and ends the queue of the device. The notice names the device key and is not signed.
3. A member device that gets the notice asks the directory for the signed key standing answer of the account (directory section 7), and marks the leaf (section 5.3) only after it verified that the answer carries the revocation. It still processes commits and messages of the leaf that the hub received before R, since the other members do.
4. Every member device that is online and holds a marked leaf commits its Remove. The hub accepts the first such commit (section 8.2), and the others drop theirs.

Until a member device has verified the revocation, it accepts messages from that leaf. Until a commit removes the leaf, the revoked device holds the epoch's secrets and can read any ciphertext it obtains for that epoch, which is why a member that knows of the revocation removes the leaf before it sends.

Decision: the notice is plain, and the member fetches the signed answer itself. A forged notice costs it one read of the directory. Rejected alternative: the signed answer in the queue. The process that delivers events holds no directory key, and a second process with that key would double what an attacker can reach.

Decision: the hub issues nothing in MLS. Only a member can sign a Remove. Rejected alternative: the hub as an external sender. It would need an ML-DSA-87 key in the group context, and `ensure_post_quantum` refuses external senders because OpenMLS does not check their credentials (decision 0002).

When the hub deletes an account (identity section 9.5), it tells each member device of every group that holds a leaf of the account, also when the hub told it of the revocation of that leaf before: the directory serves no answer for a deleted account, so a member that did not ask in time cannot verify the revocation any more. The notice names the account, and no signed answer can stand behind it. A hostile hub can forge it and so cause a removal, which is no more than the denial of service it has anyway. Member devices mark the account's leaves and remove them as above. The hub deletes the account's key packages, queues and pending welcomes at once. The account id stays in two places for a time (identity section 9.5): in each group's tree until a member commits the Remove, and in what waits in other devices' queues, each entry for 30 days at most. Such an entry is the notice, a commit that adds the account, a commit or a message it sent, or a welcome with the tree of an epoch in which the account still had a leaf. A group in which no device is left that could commit goes at once, with its tree. If the devices that are left never commit again, the tree stays.

A device to which the hub dropped such a notice after 30 days has fallen behind in the group, as with any other entry (section 8.5).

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
6. The certificate verifies as section 5.2 says, with the device key the hub recorded for the account, which is not revoked.
7. The lifetime is current and no longer than section 6.3 allows, and the hub never stored the same key package before.

The hub stores the key package, indexed by the account, and marks it as belonging to the device that published it.

### 6.2 Fetching

A device that wants to add an account to a group asks the hub for one key package per device of that account, in one signed request that names the group. The hub reserves each regular package it serves for that account and that group and serves it to nobody else; a last-resort package it may serve again (section 6.3). The same account asking again for the same group and device gets the same package, until an accepted commit used it or it expires. So a lost answer costs no package, and a device whose commit lost a race (section 8.2) uses the packages it holds again.

What a requester learns: how many devices the account has, their MLS signing keys and their device key ids. The group tree shows the same once the account joins.

### 6.3 Lifetime and the last-resort package

The lifetime field of the leaf node (RFC 9420, section 7.2) carries the validity period of a package:

| Package | Lifetime | Replaced |
|---|---|---|
| regular | 7 days from publication; the hub deletes it after that | every five days while the app is in use, and when the hub reports fewer than 5 left |
| last-resort | one year | monthly |

A package can be used on its last day, and the welcome can wait 30 days in the queue (section 8.5). So a device MUST keep the private keys of a package until it processed a welcome for it, or until 31 days after the package expired or was replaced.

The lifetime binds only the moment the package is used: the adding device and the hub check it. A device that processes a commit, or joins through a welcome, MUST NOT refuse a leaf because its lifetime has passed. A leaf keeps its package's lifetime until its device commits, so with that check every group with a quiet member would refuse new members after 7 days, and a device that was offline for 8 days would refuse the commits it missed. RFC 9420, section 7.3, only recommends the check for received leaves. OpenMLS makes it by default and offers `LeafNodeLifetimePolicy::Skip`.

Each device MUST keep one last-resort package at the hub. It marks it in a field of the upload request, and nothing in the package says so, so check 3 of section 6.1 holds as written. The hub hands it out only when no regular package of the device is left, and does not delete it on use (RFC 9420, section 16.8). It weakens forward secrecy for the add, because the init key does not change between uses. OpenMLS deletes the private keys of a package without its own last-resort marker when it processes a welcome, so the device's storage keeps those of the last-resort package itself.

Decision: each device keeps at least 10 regular packages at the hub and one last-resort package. Rejected alternative: 100 packages. At about 21 KB each (section 7.5) that is 2.1 MB per device, and most accounts will not join 100 groups between two days of use. Also rejected: new ones on each app start, because the web app starts with every tab, and once a day, which leaves the private keys of 380 packages on the device. It keeps those of at most 100 and publishes no regular one beyond that.

### 6.4 Rate limits and package draining

Decision: the hub allows 50 requests for key packages per account per hour, each for all devices of one account, and at most 2 packages of the same target device per source account per day. A day is one of the hub clock, so one hostile account takes at most 16 packages of a device in the 7 days a package lives, which touch 8 days, while the device publishes new ones as they run low. An account's own devices do not count, because each conversation it starts needs a package of each of them (section 7.3). All devices of the source account share the two, so on one day a person can add the same other person to two conversations, and the third waits until the day ends. Rejected alternative: no rate limit. A hostile account could drain every package of a target and force it onto its last-resort package. How the second limit treats a device that joins or returns to many groups is open (section 17, question 13).

## 7. Conversations

### 7.1 Direct chats and groups

Decision: a direct chat (two accounts) is an MLS group like any other, with two differences: nobody can add a third account (section 7.5), and it has no founder. Rejected alternative: a separate ratchet for direct chats. It would duplicate the protocol for no gain, since MLS handles two members as a case of its general design.

Which of the two a conversation is stands from its creation on: one created with two accounts is a direct chat, any other a group. A group stays one when it shrinks to two accounts. The tree does not show the difference, so the hub tells a joining device with the welcome, and tells it for a group which account founded it. The device takes the hub's word. A hub that calls a direct chat a group gains nothing without a member who adds a third account, and every device shows who comes.

**The founder.** The account that creates a group is its founder. The hub keeps the founder with the group until that account is deleted. What the founder alone may do stands in sections 7.4 and 7.6. It is a hub rule: a member's device refuses no commit for it, because a commit that the hub took is the group's next epoch.

Decision: one founder and no other roles. For the owner to confirm. Rejected alternative: any member adds and removes any other. One hostile member then throws the others out or brings in strangers. Rejected for now: roles that members hand out (section 17, question 4). The cost: once the founder has left or deleted the account, nobody new comes in and nobody is thrown out, and the members start another group for that.

### 7.2 Who may create a conversation

Any account may create a direct chat or a group, subject to the block and message request rules below.

The hub enforces blocks in both directions, at the key package fetch, at the creation of a conversation and at every Add in a commit: an account MUST NOT be added to a group that holds an account it blocks or that blocks it. The check, and the message request setting below, apply only when the Add brings an account that has no leaf in the group and may not come back by section 7.7. A new device of a member joins whatever blocks were made since, or a block in a large group would lock its members' new devices out and tell the adder why.

One neutral code, `not_reachable`, covers every refusal of this kind: a block in either direction and a message request that the target's setting refuses. A `not_reachable` answer names in `accounts` which accounts could not be reached, 32 hex digits each, and says nothing about why. Of two accounts with a block between them it names one, since both would say between whom the block is. What the adder can infer: an adder who fetched B's key package and is then refused with `not_reachable` when adding B to a group can infer a block between B and a member. In an existing direct chat, `not_reachable` for a message shows a block or that the hub closed the account, since the message request setting gates only creation. Who sees the other's page can tell the two apart. That the hub deleted the account the members learn from a notice (section 5.5). This is the cost of blocks the hub enforces, and this document accepts it.

The messaging module asks the social module about blocks through `BlockCheck` in ws-core.

In a group that is no direct chat, a device that processes a welcome into a group its account was not in, and finds an account there that its person blocks, MUST join and then leave (section 7.8). The tree does not tell whether the account was in it before, so the hub says so with the welcome, and no longer once another device of the account has acknowledged its own: a block made since then changes nothing for a member. This happens when the block came after the hub accepted the Add. The group sees a leave and no reason. In a direct chat it stays, as after a block made later: the hub takes no message in either direction, and the conversation works again after an unblock.

Decision: a device stays in a direct chat across a block. Rejected alternative: it leaves there too. That ends the conversation for good and tells the other person, and it does not protect from a hostile hub, since a device knows its blocks from the hub alone.

A block made after a conversation exists:

- In a direct chat, the hub refuses further application messages in both directions with `not_reachable`, as it does to an account that it closed, and still accepts commits, so that a revoked device can be removed. The history stays on both devices, and both accounts stay in the group.
- In a group, both accounts stay members. The blocker's app says that the other wrote, and does not keep what, also for the time after an unblock. A name that a blocked founder gives the group is hidden in the same way, and the old one stays, or the founder could go on writing to the blocker in the name. The group does not learn of the block.

Decision: this is the smallest rule. It limits the effect of a mid-conversation block to what the blocker's device can do alone. Rejected alternative: removing one account from the group when the other blocks it. That changes the group for every member, tells the group that a block happened, and raises the question of which account to remove.

Decision: message requests from strangers. A person can set who may start a conversation with them: anyone, accounts they follow, or nobody (which allows only conversations started by the person). The default is anyone. The hub checks this setting alongside blocks when serving key packages and when processing an Add. A group invitation from a stranger is treated the same way. A refused request simply fails; a flow in which the target accepts or declines is open (section 17, question 9). Rejected alternative: no setting, which would make the platform usable for harassment through direct messages.

### 7.3 Creating a conversation

1. The creating device generates a fresh MLS group with the suite and its own leaf.
2. It fetches key packages for every device of every account to add, and for the other devices of its own account.
3. It issues a commit that adds them, and more commits after it when there are more than 32 devices (section 7.5).
4. It sends the group's epoch 0 (section 8.6), the first commit and its welcome to the hub in one request. The hub makes the checks of section 8.7, and records all of it or nothing.
5. Each added device fetches and verifies the tree of the welcome's epoch (section 8.6) before it acknowledges the welcome, then processes the welcome, verifies every credential and certificate in the tree (section 5.3), runs the post-quantum guard (section 5.4), checks blocks (section 7.2) and stores the group.

The group id is chosen by the creating device. It MUST be 32 bytes from a secure random source, so that group ids do not collide and do not reveal the creator. The id of a replacement is the one exception (section 8.10). The hub refuses a group id it knows with `epoch_conflict`, so a creation sent twice makes one group. A creation can name a group that the new one replaces (section 8.10).

### 7.4 Adding a member

Only the founder adds an account to a group. The thread of a collaboration has no founder and another rule (section 7.9). The hub refuses a commit of anybody else that adds an account without a leaf there with `not_founder`, unless the account may come back by section 7.7. A new device of an account that has a leaf is no new account: any member's device adds it.

Nobody adds an account that left by itself (section 7.8), in a direct chat either. The hub keeps that it left, with the group, and answers `account_left`. Decision, for the owner to confirm: whoever leaves stays away for good, and meets the others in a new group. Rejected alternative: the founder can add the account again, which makes a person leave again and again. If the conversation went on in another group, a leave counts there too, unless the person says that it is for one group alone (section 8.10).

Decision: the hub keeps the accounts that left or lost their last device in a table beside the group. It saw both. Rejected alternative: the members' devices keep it. A device that joins later has not seen it.

A new member reads nothing from before: its device has the key of no earlier epoch.

A device of the founder fetches key packages for the new account's devices, checks each leaf (section 5.3) and issues a commit that adds them. The hub makes the checks of section 8.7, and delivers the commit to the members and the welcome to the new devices. Every member checks the new leaves and runs the guard.

### 7.5 Groups and size limits

Decision: the maximum group size is 100 leaves (devices), whatever the number of accounts, and the hub refuses a commit that would take a group past it. `crates/ws-mls/tests/sizes.rs` measured sizes at 100 leaves. 100 accounts of 10 devices each would be 1000 leaves and a ratchet tree of about 15 MB, which exceeds the limits of section 13.2. Measurements at that scale are needed before the limit rises.

At most 32 Adds in one commit, so that it stays within 1 MiB. A key package is 21,023 bytes, of which the MLS key certificate takes 5,971, so 32 take about 673 KB. The path of the commit adds at most about 190 KB: a commit that removes one of 100 members, which carries a path and no key package, is 189,389 bytes. The total is about 862 KB.

A direct chat is a group created with two accounts. The hub records the two and refuses, with `direct_chat_full`, an Add of any third account, also after one of the two has left. This is a hub rule, not an MLS rule.

The limit in accounts for a group is an open question for the owner (section 17).

### 7.6 Removing a member

A device issues a commit that removes one or more leaves. The removed devices cannot decrypt what is sent after it, and keep what they hold. A device that removes an account removes every leaf of it in one commit.

Only the founder removes a device of another account that could stay. In the thread of a collaboration nobody does (section 7.9). The hub refuses such a commit of anybody else with `not_founder`, in a direct chat from both. Any member's device removes:

- a device whose key is revoked, and the devices of a deleted account (section 5.5), or of one that the hub closed;
- the devices of an account that asked to leave (section 7.8);
- a device that fell behind, in the commit that adds it again (section 7.7);
- another device of its own account.

So a group goes on after its founder left. An account that the founder removed can be added again.

The hub does not check that a device which a commit removes and adds again fell behind. So a hostile member can cut any device off, with a commit that adds it again and brings a broken welcome. That device says that it is lost, and another member adds it again (section 7.7).

The founder cannot take out an account whose devices are all revoked, only once it is back with another one. The hub sees the same commit as for the devices alone, after which any member brings the account back (section 7.7). The founder's device says so and sends nothing. For an account that the hub closed the device cannot tell, and the account can come back with a new device once the hub opens it again. Rejected for now: a field beside the commit that says what the founder means. The members' devices, which offer the account's next device to the group, would each have to learn of it too.

### 7.7 A person's new device joining their conversations

A new device generates and certifies its MLS key and publishes key packages (sections 5 and 6). A member's device finds it when it compares the group with the directory, at its start and once an hour. A device of any member then fetches a key package for it, checks the leaf (section 5.3) and commits the Add, and the hub delivers the welcome. The new device cannot read messages sent before it joined.

A device that fell behind (section 8.3), or that was away longer than the hub keeps ciphertext (section 8.5), comes back the same way. So does one that is lost: it refused a commit (section 8.9), or a welcome that added it. The commit that adds it also removes its old leaf.

The directory lists such a device as before, and it has a leaf, so no comparison finds it. So the device asks for it, with `POST /messaging/groups/{group}/lost` and no body: one that is lost once it acknowledged what it refused, and one that fell behind once it reads that in its queue. The hub drops what waits for the device in this group and treats it as one that fell behind, until a commit adds it again. It answers 204, also when sent again meanwhile. It changes nothing and answers 204 while a welcome into the group lies in the queue of the device, or a late repeat would cost the way back. It answers `not_a_member` to a device without a leaf there, and `rate_limited` if the device asked before on the same day of the hub clock and was added since.

With each fetch of a queue the hub names the devices that asked, in the groups in which the fetching device can still commit, at most 100 and chosen at random if there are more:

```json
"waiting": [{"group_id": "77c2...e1", "account": "6a1d...0f", "device_key_id": "c3b0...9d"}]
```

A name goes once a commit adds the device again or removes it. A member's device SHOULD wait a random time of up to a minute, look once more and then add it, so that not all of them fetch a key package at the same moment.

Decision: a device that fell behind waits only once it asks. Rejected alternative: from the moment it falls behind. A device that nobody uses any more would be added again every 30 days, for as long as it has a key package, and get what is said since.

Decision: `waiting` is read from the memberships at each fetch. Rejected alternative: a notice in each queue. A device lost in a group of 100 would write 99 of them, and each would stay after the device is back.

The hub's word that a device waits is not signed. A member device acts on it only if, by its own group state, the account has a leaf in the group, or lost its last one by a Remove under section 5.5. In a replacement group it also does so for an account that was in its last good state of the old group, unless that account left, is the one left out, or in a thread is off the list (section 8.10). Only the device that started the replacement and those that its first commit added do this. A device that comes in later cannot tell who is still missing from whom the founder took out before. The second case is a person whose only device was lost. The hub keeps that an account of a group lost its last device so, and takes the new one from any member. Without this rule, a hostile hub could bring back an account that left or that a member removed. In any other case a person has to add the account.

Decision: any member's device may add the new or returning device. Rejected alternative: only the account's own devices add it. That locks out a person whose only device was lost or away too long. External commits would let the device add itself, but they need a published `GroupInfo` with a key for external joins, and an authorisation rule of their own.

If no device of a group can commit any more, for example because both devices of a direct chat fell behind, nobody can add anyone. A person then starts a replacement group (section 8.10).

### 7.8 Leaving

MLS does not let a member commit a Remove of its own leaf (RFC 9420, section 12.2). So a device leaves by a proposal: one signed request with a Remove for each leaf of its account, as `PublicMessage`. This is the only proposal the hub accepts outside a commit, and only for leaves of the sender's own account. If other groups belong to the same conversation, the request says whether the leave is for them too (section 8.10). From then on:

1. The hub delivers the proposals to the other members, keeps that the account left (section 7.4), and refuses application messages, commits and proposals from the leaving account with `not_a_member`. It queues no more application messages for it.
2. The hub refuses a commit that does not remove the leaving leaves, with `epoch_conflict`. The committer finds the proposals in its queue and commits again.
3. Every member device that is online commits the proposals at once, as in section 5.5, so that a leave does not wait for the next change of the group.
4. The leaving device deletes its group state when the commit arrives, or after 30 days.
5. If no device is left in the group that could commit, because every other account left too, lost its devices (section 5.5) or goes on in a replacement (section 8.10), the hub deletes the group. A device that fell behind or is lost still counts, since somebody may add it again.

A leave whose proposals name an epoch that has passed is refused with `epoch_conflict` and sent again.

### 7.9 The thread of a collaboration

The two sides of an accepted request to work together ([decision 0011](../decisions/0011-collaborations.md), section 3) have one thread. It is a group by all the rules of this document but one: it has no founder. The hub keeps a list of who belongs to it: a side that is a person, and of an organisation its owners, its admins and the members they added. Whoever hides being a member of the organisation stands on the list only once they said so themselves, since the list tells the other side who they are. It is sorted by account, so its order tells nothing. The list can change with every role, so the hub asks for it anew at each creation, commit and message.

**One group.** The device of whoever opens the thread first creates the group and names the request in the creation. The hub stores the request with the group and takes one group for each, and after it only a replacement of that group (section 8.10). It then names the last replacement as the thread. Of two that create at once the second gets `thread_exists` before anybody got a welcome, drops its group and waits for the welcome of the other. The refused device keeps an empty group in its own store, which nobody else sees and the app does not show. A creation adds a device of at least one other account, or the hub refuses it with `malformed`: a group of one person would keep the others from a group of their own.

Decision: the request stands in the creation. Rejected alternative: a second request that tells the group's id afterwards. A device that stops between the two leaves a group whose people take it for the thread and a hub that knows of none.

**Who comes in.** Any member's device adds an account that is on the list, and the hub refuses every other with `not_reachable`. A member's device compares the list with the group when it starts, once an hour and when a person opens the thread, and adds who is missing. The hub hands out two key packages of a device a day (section 6.4), and a commit adds 32 devices at most. So somebody new is in within a day, once a device of a member is online. An account that left (section 7.8) does not come back; the hub says with the list who left.

**Who goes.** Whoever is off the list gets no later message, whatever the hub's other modules told or did not tell: the hub asks the list for each message, and refuses theirs with `not_a_member`. The hub then does what it does for a deleted account (section 5.5): it ends their queues for this group and puts the same notice into the queues of the others, whose devices remove the leaves. Somebody who stops belonging at the moment they are brought in can stay a member until the hourly check, and gets no message in that time. Their own devices get the notice too, so that the app can say that they are not in the thread any more. They keep what they hold. Until a member's commit they hold the epoch's secrets, as a deleted account does. Nobody removes a device of an account on the list (`not_founder`), apart from the cases of section 7.6 that need no founder.

Decision: the notice is the one of a deleted account. Rejected alternative: a kind of its own. Every device would do the same with it, and an app that does not know the kind would keep the leaf.

**A closed thread.** While a block stands between the two sides, a moderator has closed one of them or a decision withholds the request, the hub refuses messages and a new group with `thread_closed`, for everybody and without a reason. A block and a decision remove nobody. A closed account comes off the list like a deleted one, and back on it when the decision is reversed. Commits go on as in a direct chat behind a block (section 7.2), and the thread works again once the reason ends.

**One person left.** If everybody else goes, the device that stays keeps the group open and goes on comparing it with the list. The hub knows one group for the request, so a device that ended it there would end the thread for good. What the person writes meanwhile waits on the device. If an entry for the last device that is left waits 30 days in its queue, the device has fallen behind (section 8.5). Nobody is there to add it again (section 7.7). Anybody on the list then starts a replacement (section 8.10).

Decision, for the owner to confirm: a block or a removal of the request silences the thread. Rejected alternatives: the group ends, which cannot be undone when a block is lifted or a decision reversed, and tells of the block at once; people go on writing, which a block between the two is there to end.

**Blocks between two people.** Only a block between the two sides silences the thread. One between two people in it changes nothing for the hub, as in every group (section 7.2): both stay on the list, and the device of whoever blocked hides what the other writes. The rule that a device leaves a group with a blocked account does not apply here, since a leave is for good. The hub gives neither of the two the key packages of the other, so somebody else in the thread has to bring in whichever is missing. If there is nobody else, the thread cannot begin until the block ends.

Decision: such a block takes nobody off the list. Rejected alternative: an owner, admin or added member who has a block with the person on the other side is not on it. The other would learn of the block at once, and whoever blocked would lose the conversation they may want to report from.

Decision: whoever hides the membership says themselves that they are in the thread. Rejected alternatives: they are on the list by their role and a sentence warns them, which tells the other side before they read it; they are never on it, which shuts out an organisation whose owner hides.

What the hub learns: which group carries the thread of which request. It knew both lists of accounts before. What a hostile hub can do: name an account of its own, which every member then sees join, as in any group with a founder on its side. A device takes the mark of a thread only with the welcome by which it first learns of the group, or by its own creation. So a hub cannot turn a group that a device knows into a thread and have its people added by any member. For a group that the device does not know yet, it has the hub's word alone. The same goes for a group that it knows only from a backup: the backup says which groups are threads, but what the welcome says counts.

### 7.10 An account that came back by mail

A person who lost every device can come back by mail with a new root key (identity section 23). Nothing proves that it is the same person (directory section 8.8). A device that knew the account before asks its person, and brings no device of the new root key in until they say yes.

**What a device keeps.** For each account that it asked the directory about for a conversation: the content id of the last root key change that needs no answer, or that there is none. It lies sealed beside the conversations. A recovery after that change in the pinned chain is asked about. A change that the root key before it signed is not, since only its holder can make one.

- The device goes by the place in the chain, not by the times. Whoever makes a recovery writes its time, and could choose one before the last yes.
- An account that the device never met has nothing to compare with. The device keeps the last change and asks nothing. The app shows the mark of directory section 8.8.
- An account that is in a conversation of the device, and of which it kept no change, is asked about for every recovery.
- An answer of the directory without the recovery ends no question. It can be an older one.

**The question is a fact that the device keeps with the account.** Whether it asks MUST NOT follow from the state of a conversation, which changes while the question stands.

- It begins when the device sees a recovery of an account that it knew.
- It also begins when a backup names the account, also in a conversation that is open here: the person knew it on another device. For this the device keeps a recovery that it took without a question. A backup holds no root keys, so the device cannot tell whether the person said yes elsewhere, and asks.
- It ends only with a yes that the person gives on this device. Whoever has two devices answers on each.

**Until the yes:**

1. The device MUST NOT add a device of the account, whether to a conversation that exists, a new one or a replacement. It still removes those that the recovery ended.
2. It MUST NOT send into a direct chat with the account, nor into a group into which a device of the new root key brought it. The same holds for a group into which another own device brought it while the account has a device in there: that own device may never have known the account. Whoever came back can start each of these, and is in there from the first epoch. It still holds after any member adds this device again, and in a group that takes the place of this one. It does not hold while the account has no device in there, since it reads nothing then. What the person writes waits on the device, and it uploads no sealed photo for it.
3. It MUST NOT add any device to such a conversation while a device of the account is in it, not even one of its own account: that one could know of no question, and would write to them.
4. It MUST accept a commit of another member that adds such a device, if section 5.3 holds. If it refused the commit, the device would fall out of the group (section 8.9), and the others would go on without it.

**In a group the yes of one member counts for all,** because any member brings a device of an account back (section 7.7). The question says so. The founder has no more to say about it than the others, and nobody learns who said yes: the group shows only that a device came.

**Known limit: an own device that never knew the account has no question to ask,** and shows only the mark. It adds devices of the account as those of anybody else. In a thread it learns from the hub's list that the account belongs there, and can bring it back while another own device still asks. That one then takes it as the yes of a member, although nobody said one.

The hub learns nothing from the question. It sees that a device of the account stays out, as it does while a key package is missing.

Decision: the device asks in each group again only for accounts that are not in it. Rejected alternative: each member's own yes before their messages go to the new device. MLS encrypts for all members, so a member without a yes could write nothing more in the group.

Decision: a device concludes no yes from a commit, not even in a direct chat from one of an own device. Rejected alternative: a commit that brings in a device of the account, where only own devices were left, counts as the yes of another own device. That one may never have known the account, and then it adds each of its devices without a question. Whoever came back could so give the yes themselves. The price: with two devices the person answers twice.

Decision: a device that an own one added asks about everybody in the group who came back. It can ask once too often, where another member already said yes. Rejected alternative: ask only about the founder. A thread has none, and whoever came back can start one with the own device that never knew them.

Decision: a "no" is no answer that anybody gets. The device stays out, and the question can wait for as long as it takes. Rejected alternative: a no that removes the account from the group. One member who is wrong would shut somebody out for good.

## 8. Delivery

### 8.1 Handshake and application messages

Handshake messages (proposals and commits) are `PublicMessage`, so that the hub can check them (section 8.7). They show it the membership, which it knows anyway. Application messages are `PrivateMessage`. Proposals travel inside commits, except those of section 7.8.

### 8.2 One commit per epoch

The hub orders everything a group receives. In one atomic step per group, it makes the checks of section 8.7, records the commit as the transition from the group's current epoch to the next, updates the ratchet tree, puts the commit into the queue of every member device, the sender's included, and puts each welcome into the queue of its new device. All of it is recorded or none.

Of two commits for one epoch, the hub accepts the first and refuses the second with `epoch_conflict`. A device MUST NOT apply its own commit before it knows that the hub accepted it (RFC 9420, section 14). It stores the pending commit before it sends it. After `epoch_conflict`, or when no answer came, the device:

1. Processes its queue. If the commit it finds there for that epoch is its own, byte for byte, it applies the pending commit and is done.
2. Otherwise it drops the pending commit, processes the other one, and issues a new commit on the new epoch if the change is still needed.

Decision: the hub is the arbiter of commit ordering. Rejected alternative: a consensus protocol among members. It adds latency and complexity for no gain when a single hub serves the group.

### 8.3 Message delivery

The hub keeps one queue per device. It puts a copy of each accepted application message, commit, leave proposal, welcome and notice into the queue of each recipient device, the sender's other devices included, in the order in which it accepted them, and numbers the entries of each queue. Beside a commit or an application message it delivers when it received it, and beside an application message the account and the device key id that sent it and its tag (section 12.2).

A device fetches its queue with a signed request and acknowledges entries by number: the number of an entry stands for it and every one before it. It MUST store the new MLS state and the decrypted message in one durable step before it acknowledges: the message key is gone after use, so a copy delivered again cannot be decrypted. It drops an entry whose number it already processed. It also drops, and acknowledges, an application message that it cannot decrypt or that fails section 9.2: the hub cannot check what is inside, and one broken message must not stop the queue. The hub deletes acknowledged entries. It logs no time of a fetch or an acknowledgement.

A sender that gets no answer encrypts the message again with the same message id (section 9.1) and sends it again. The receivers show it once.

The room in a queue counts for each group alone (section 13.2). A device for which a group has no room left does not block the group: the hub drops further entries of the group for that device, remembers that the device fell behind in it, and tells it so at its next fetch (`fell_behind`). What its other conversations send still reaches it. The device comes back through section 7.7. A welcome, a notice (section 5.5) and the commit that removes the device always get in: the first is the way back, without the second the device goes on writing to a leaf that has to go, and after the third the device has no place in the group in which it could fall behind. Until then the hub refuses its application messages in the group with `fell_behind`: among what it missed may be the notice of a revoked device, for which it would still encrypt. No sender gets a refusal for another device's queue. Section 13.3 covers a member who fills the queue of others on purpose.

### 8.4 Stale epoch for an application message

The hub refuses an application message of an earlier epoch than the group's current one with `stale_epoch`. The sender MUST process its queue, encrypt the message again under the current epoch with the same message id, and send it again.

### 8.5 Retention

Decision: the hub keeps undelivered entries for 30 days and then drops them, and the device has fallen behind, as with a full queue. Rejected alternative: 7 days, which would lose messages for anyone who leaves a secondary device at home for a week. Section 13.2 bounds what one group may put into a queue.

### 8.6 The ratchet tree

Decision: the hub serves the ratchet tree instead of putting it in the welcome (decision 0002, item 5). Rejected alternative: the tree in the welcome. It is about 1.5 MB at 100 leaves, once per welcome, which is too much on mobile networks.

The device that creates a group uploads the tree of epoch 0, which is its own leaf as the first and only node, and the signed `GroupInfo` of epoch 0, without the `external_pub` extension. The group context has no extensions: section 8.7 lets no commit change them, and every member would have to live with what the creator put there. The hub needs the `GroupInfo` and not the leaf alone: the signature of a handshake message covers the group context, whose transcript hash runs over the confirmation tag of every epoch from 0 (RFC 9420, sections 6.1, 8.2 and 11), and the hub cannot compute that first tag. From there it advances the public group state with each commit it accepts. OpenMLS does this with `PublicGroup`.

The hub keeps the tree of an epoch while a welcome of that epoch waits: not acknowledged, not expired (section 8.5), and not overtaken. A later commit that removes the welcomed device, or a later welcome for it into the same group, ends the wait, and the hub drops the old welcome. So a group never keeps more trees than it has leaves, however often a member adds and removes the same device.

The joiner names the welcome by its number in the queue, fetches the tree of the welcome's epoch and compares its hash with the one in the welcome's group info (RFC 9420, section 7.8) before it acknowledges the welcome. Another hash: `tree_hash_mismatch`. At 100 leaves the tree is 1,493,535 bytes (decision 0002, answer 6), within the limit of 2 MiB for the bytes of the tree. The hub refuses a commit that adds a device to a larger one with `over_limit`.

### 8.7 What the hub checks on a message

The hub checks, before it accepts anything:

1. The signed delivery request (identity section 10) comes from a device key that is not revoked, and that device has a leaf in the group's tree. Otherwise: `not_a_member`.
2. The size is within the limits of section 13.2.
3. The epoch in the message is the group's current one. An earlier one gives `stale_epoch` for an application message and `epoch_conflict` for a commit or proposal, a later one `future_epoch`.
4. For a `PublicMessage`: the sender leaf is the leaf of the device that signed the request, the signature verifies with that leaf's key, and the message applies to the hub's tree by RFC 9420, section 12.2.
5. For a commit: the sender is a member, not an external joiner, and the proposals are Adds, by value and at most 32, and Removes. Anything else gives `forbidden_proposal`: an Update, a pre-shared key, a ReInit, an external init or a change of the group context extensions. One hostile member could otherwise commit an external sender, on which every honest member's guard fails. An empty commit, which updates the committer's leaf, is allowed.
6. Every new leaf, in an Add or in the commit's path, passes sections 5.3 and 6.1, so that no hostile member can commit a leaf that the others refuse. The path keeps the account of the committer's leaf, and every key in it is an ML-KEM-1024 key (section 5.3). No two nodes of the tree the commit leads to have the same encryption key: OpenMLS refuses to join a group with such a tree. Nor do two leaves belong to one device (section 5.3).
7. The commit respects the founder's rule (sections 7.4 and 7.6), or the list of a thread (section 7.9), and brings back no account that left (`account_left`, section 7.4). It respects blocks, message requests (section 7.2), waiting leaves (section 7.8) and the size of the group (section 7.5), and brings one welcome of our cipher suite that covers every added device, or none if it adds no device.
8. For an application message: the `authenticated_data` field is exactly 32 bytes (the franking commitment, section 12.2). Otherwise: `malformed`.

A message that fails is refused and the epoch does not advance. The members make checks 5 and 6 as well, against a hostile hub.

What the hub cannot check, because it needs secrets of the group: the membership tag, the confirmation tag, the encrypted path secrets of a commit, the content of a welcome, and the signature, the sender leaf and the commitment inside a `PrivateMessage`. Section 8.9 covers a commit that is wrong there.

### 8.8 Forks

A fork occurs when the hub shows two members different commits for one epoch. Their epoch secrets diverge, and they can no longer read each other's messages. This version has no check that shows a fork (section 17, question 10).

### 8.9 A commit that members refuse

A hostile member can send a commit that passes every check of the hub and that some or all other members must refuse, because its confirmation tag or its encrypted path secrets are wrong (RFC 9420, section 16.12; RFC 9750, section 5.3). The hub has moved to the next epoch, and the members that refused have not: the hub takes no commit or message of theirs any more. A device that refuses a commit:

1. MUST keep the state of the epoch before, sends nothing more in the group, and acknowledges the entry.
2. Keeps whose commit it was, only if the membership tag and then the signature of the `PublicMessage` verified (RFC 9420, sections 6.1 and 6.2), and what is wrong is in the commit itself. In every other case it names nobody: also if the hub may have held back a proposal that the commit refers to, or if the time or the directory's answer about a device decided. It never names the own account.
3. Tells the hub that it is lost in the group (section 7.7).

Decision: both, the tag and the signature. The signature covers no confirmation tag. So a hub could put another confirmation tag into the commit of an honest member, and every other member would blame that member. The membership tag covers it, and only members can make one. A hub that works together with a member can still do it.

There are two ways back. While one device can still commit, it adds the lost ones again (section 7.7), and the group stays the same. If nobody does that, a member starts a replacement group.

### 8.10 A replacement group

A replacement group takes the place of a group that cannot go on: a commit that everybody refused, a direct chat in which both devices fell behind or were lost, a thread whose last device fell behind. It is a group of its own, with a new id and new keys, and the hub keeps which group it replaces. The rules of this document hold for it, with the differences below.

**Who starts it.** A person, on a device of any account that belongs to the old group by the hub's record: the account has a device in it, or lost its last one and may come back (section 7.7), or is one of the two of a direct chat. In a thread it is anybody on the list (section 7.9). An account that left cannot. A device MUST NOT start one by itself. It offers it once the old conversation is over on this device, because it refused a commit or a welcome, fell behind or was restored from a backup, and MUST process its queue first: a welcome may wait there, into the old group or into a replacement of it.

Decision: a person starts it. Rejected alternative: each device that refuses a commit does so at once. A commit that is broken for one member alone would then split a group in which all others can go on and could add that member again.

**Who is in it.** The device takes the accounts from its own last good state of the old group, or from the backup. It leaves out:

- who left, whose account is deleted or closed, and in a thread who is off the list;
- the account whose commit it refused, by the rule of section 8.9, and nobody else. The creation names this account. In a direct chat and in a thread nobody is left out.

It adds every other account of which it gets key packages, with at least one device of another account in the first commit. It MUST NOT add an account that only the hub names, except in a thread, where the list decides as in a first creation. If an account is missing because no package was there, any member's device that knows the old group brings it in later: such an account counts as one that may come back (section 7.7).

Decision: the whole account is left out. Rejected alternative: only the device whose commit was refused. The other members compare the group with the directory and would add that device again within the hour, and one person controls all devices of an account. The cost: a person with one broken device stays out until the founder adds the account.

Decision: nobody is left out of a thread. The hub's list says who belongs to it, and nobody takes out who is on it. If somebody breaks the thread again and again, the organisation takes them off the list, or the other side blocks or reports.

**The id of the new group** says what the group replaces:

```
random = 8 bytes from a secure random source
id     = random || BLAKE3("whitespace/messaging/v1/replacement" || random || old_group_id || without)[8..32]
```

`old_group_id` has 32 bytes. `without` is the 16 bytes of the account left out, or nothing if nobody is.

**The request.** `POST /messaging/groups` with one more field:

```json
{"group_info": "...", "tree": "...", "commit": "...", "welcome": "...",
 "replaces": {"group_id": "77c2...e1", "without": "6a1d...0f"}}
```

`group_id` is the old group, 64 hex digits. `without` is the account left out, 32 hex digits, or `null`. The hub checks the epoch 0 and the commit by themselves (section 8.7). Then it locks the old group and checks in this order:

1. `malformed`: `thread` is there too, or `without` is the caller, or the first commit adds no device of another account. In a direct chat that must be the other of the two.
2. `not_a_member`: the hub holds no old group with this id, or the caller may not start a replacement. One answer for both.
3. `malformed`: `without` is there for a direct chat or a thread, or the commit adds it, or the hub does not know it from the old group: it has no device there, did not leave and did not lose its last one. Somebody who broke a group and then revoked the device can so be left out too.
4. `thread_closed` for a thread that is closed. In a direct chat `account_left` if the other account left, and `not_reachable` if there is a block between the two or the hub closed the account.
5. `already_replaced`: a replacement of the same old group with the same `without` exists. In a thread, one that replaced the old group through others counts too, so a thread goes on in one group.
6. `not_reachable` for an added account that does not belong to the old group, or in a thread is not on the list, then `account_left` for one that left the old group. Both name every such account in `accounts`, so that the device can start once more without them.

Then the hub records, in one step with the creation:

- The kind: the two accounts of a direct chat, or the request of a thread, or a group. It copies them from the old group and does not count accounts, so a group of which only two were reachable stays a group.
- The founder of the old group. If that account is left out, nobody is the founder. The one who starts the replacement gets no rights by it.
- Who left the old group, so that nobody brings them into this one. Every other account of the old group that is not in the new one may come back, except the one left out: only the founder adds that one.
- The id of the old group, with those that the old one replaced, the newest 100 in all.
- That the starting device goes on in the new group.

Further commits for more than 32 devices follow as in section 7.3. They bring in only accounts that may come back, so they need no founder.

**Two at once.** The hub takes one replacement for each pair of an old group and an account left out, or nobody. Members who refused the same commit leave out the same account, so the first of them wins. The second gets `already_replaced`, drops its empty group as in section 7.9 and waits for the welcome. If none comes, somebody of the account can start a replacement of the replacement, since the account may come back there.

Decision: one for each pair. Rejected alternative: one for each old group. The hostile member who broke the group would start it first, with welcomes that nobody can open, and lock the others out of a way back. Rejected alternative: any number. Two members who start at the same moment would split the group.

**What the hub tells.** In the queue entry of the welcome, also in a direct chat: `"replaces": {"group_id": "...", "without": "..."}`. It does so for every welcome into the new group. Once the account left out is deleted, `without` is `null`. To each device that the account left out has in the old group it sends a notice, kind `replaced`, with the id of that account and nothing else: neither who started it nor the new id. The notice always gets into the queue.

Decision: the account left out learns it. Whoever is left out by a lie can say so in the old group, where the others still read it. Rejected alternatives: to name who started it, which exposes the person who acted against a hostile member; to tell nothing, after which an honest person writes to a group that nobody reads.

The hub does not check the id of the new group against them. A device takes both values as hints: it tries the id with `without` as the hub gives it, then with nobody, then with each account of its own last good state of the old group. If none gives the id, the group is an ordinary one for this device: it adds nobody whom only the old group had, and shows no connection between the two.

Decision: the id binds what is replaced. Without that, a dishonest hub could call an ordinary group a replacement. If somebody starts a group with a few people of another one, the devices in it would then bring in all the others by themselves. Rejected alternatives: to ask the person about each missing account, which is a question for every ordinary replacement; a field in the group, which may hold no extension (section 8.7); a first message that says it, which the hub can hold back. What it costs: whoever has the id of both groups and guesses the account left out can test the guess, also after that account is deleted and the hub forgot it. Only members and the hub know the ids.

**What a member follows without a question.** The device joins the new group as in section 7.3. It goes on there at once only if all of these hold, by its own state:

1. The old conversation is over on this device, and it follows no other replacement of it.
2. Every account in the new group belonged to the old one by its last good state. In a thread, every account is on the list.
3. `without` is `null`, or the account whose commit this device refused.
4. The founder is the one it knew, or nobody if that is the account left out.

The app then says that the conversation goes on in a new group, who is left out, and who is still missing.

A device that does not know the old group, such as a new one of a member, joins as in any group. A device whose account left the old group MUST leave the new one (section 7.8).

**What a member reads otherwise.** Until the person answers, the device shows what arrives, sends no message, adds nobody and starts nothing in the new group. The app MUST say:

- who added this device, by the signature in the welcome;
- whether the old conversation still works on this device;
- by name, which accounts of the old conversation are missing, and which of them the replacement leaves out;
- by name, which accounts this device did not know from the old one;
- that nobody can bring people in or take them out, if the founder is gone, or who the founder is, if it is another one.

It MUST NOT say as a fact that somebody broke the group. Only a device that refused the commit knows that, and only of itself. The person goes on in the new group or leaves it (section 7.8). Nothing presses for an answer.

So a hostile member who calls a healthy group broken gets a second group that nobody writes in before they read who is missing. The old one goes on as before, with everybody in it. Whoever goes on in the new one while the old one works has two conversations, and can leave only one of them (below).

A direct chat that another device replaced takes no message any more, also if it still works on this device, and whether the new one asks, goes on or is over. The device that began the new one gets nothing of the old one, and the hub does not tell the sender. At the end of the old one the app says that what the person wrote there last perhaps did not arrive on that device. If the new one is over too, the person can start an ordinary conversation.

In a direct chat the person answers the question with "go on" or ends the conversation, which leaves both.

Decision: no field for the old one. Rejected alternative: the field, as in a group. In a group the others still read there. In a direct chat a reply would show as sent, and the other person would perhaps never see it.

Decision: no answer that leaves only the new one of two direct chats. The old one takes no message, so the person would have to start anew with the same person, which is what going on gives them.

**The old conversation.** If it is over on the device, the app shows both as one, the old lines first. The device then tells the hub with `POST /messaging/groups/{group}/followed`, where the group is the old one: 204, also when sent again. The hub takes it only from a device that has a leaf in a replacement of that group, and answers any other `not_a_member`. From then on the device gets nothing of the old group but two notices: `replaced`, if a further replacement leaves its account out, and in a thread `account_deleted`, once its account is off the list (section 7.9). It does not wait to be added there (section 7.7), sends nothing there, and does not count as one that can commit. If a member adds it there again all the same, it is in the old group again until it sends the request once more. Once every device in the old group is revoked, is leaving or has followed, the hub deletes the old group with its tree and what waits (section 7.8).

**How far a leave goes.** The conversation of a group is that group, every one that it replaces, and every one that replaces it or one of those. A leave (section 7.8) is for all of them unless the request says `"only_this_group": true`:

- **The whole conversation.** The person wants out. The hub answers `account_left` to whoever adds the account to one of these groups or starts another replacement with it, for good (section 7.4). This holds whatever its devices did: went on, were revoked, or never heard of a replacement. A device that still used one of the other groups gets no message there any more, and `not_a_member` for what it sends. The others in that group hear nothing, so an app that can still sign there leaves it too with a request of its own, before or after.
- **Only this group.** The person declines this replacement, or keeps the other one of two conversations that both go on. Nothing changes in the other groups. In particular, an honest replacement can still bring the account in. Another member can offer one more replacement, and the app asks again.

Whoever leaves a conversation that the app shows as one leaves the whole. When a person declines a replacement of a group, the app asks which of the two they mean, and MUST NOT send the whole conversation for somebody who only declined. A device that declines sends no `followed`: it did not go on.

Decision: the request says it. Rejected alternative: the hub reads it from which devices went on. It cannot tell who declines a hostile replacement from who wants to be left alone. The first would then be shut out of the honest one, and the second brought back from the old group, as an old member and so past a block.

Decision: this request. Without it the old group would stay for good: a device that is lost in a group cannot sign a leave that the hub takes, because its epoch has passed. A device on which the old conversation works MUST NOT send it. It leaves by section 7.8.

- **Names.** The device shows the name it knew until a device of the founder sends it again (section 9.7), which it does after each commit that adds a device.
- **Replies and deletions** in the new group can name a message of the old one. The device looks for the id and the sender in both.
- **Messages the hub did not take** in the old group stay marked as not sent. The app sends them into the new one only when the person says so, since other people may read there.
- **Reports.** A line keeps the id of the group in which it arrived, because the hub's tag covers it. Whoever is a member of a replacement can report messages of every group that it replaced, also after the hub deleted those (section 12.3).
- **Attachments** of the old group stay as long as a device in a replacement can send (section 10.4).
- **Backups** name the old group with the new one (section 11.3), so that a restored device shows one conversation too.

**Blocks.** A replacement is no new meeting. Neither blocks nor the message request setting refuse an account that may be in it, and nobody leaves it because of a blocked account in it, as with a new device of a member (section 7.2). But the hub hands out no key package across a block. So an account that has a block with whoever starts it is missing at first, and somebody else brings it in. The app shows it as missing without a reason. In a direct chat a block refuses the replacement, as it refuses messages, or it would be a way to reach the person who blocked.

**Hidden members.** A device that starts a replacement of a thread reads the list first and adds nobody who is off it, also if they were in its last good state. The app does not name those as missing. It says of them only what the old conversation said when they went.

**Limits.** A replacement counts as a creation (section 13.1), and what it brings into queues counts in the day's bytes of the account. It takes one key package of each device, of the two a day (section 6.4), without an exception. A person who starts a third group with the same people on one day gets no package of them, and somebody else brings them in or they come the next day. Each group has its own room in a queue (section 13.2). A welcome always gets in. A suspended account starts no replacement, as it creates no group, and can be in one.

**What the hub learns.** Which group replaces which, who started it, which account it leaves out, and so whose commit a device refused, if that device tells the truth. Then which devices went on in the new group. It knew the members before. It keeps the account left out and the day as long as the new group. If that account is deleted, it keeps only that somebody was left out. No log line holds any of it, and the export of the account left out says that a group was started again without it, and when.

**What a hostile hub can do.** It cannot call a group a replacement that no member meant as one, or name another account as left out, since the id of the group says both. It can keep silent about a replacement. The group is then an ordinary one for the device, which adds nobody there by itself, and the person has two conversations. It can refuse every replacement, as it can refuse every message.

What stays open to a hostile member: who breaks the group with a welcome instead of a commit is not named by section 8.9, since the hub could have changed the welcome, and so is not left out. The same holds for a commit with a wrong membership tag, which the hub cannot check. So they can cut off devices in each replacement they are in, one a day for each device (section 7.7). The others can start an ordinary group without them, by section 7.3.

Decision: a replacement group. Rejected alternatives:

- The hub holds a commit as provisional until enough members acknowledge it (RFC 9420, section 16.12), and otherwise goes back an epoch. It repairs the group in place, but every change then waits for members who may be offline, and one of them can stop each change.
- The hub closes the old group. One hostile member could then end a healthy one.
- Whoever starts it becomes the founder. A false claim would then be the way to take a group over.
- The first message in the new group says what it replaces and why, so that the hub cannot change it. It needs a new message type, no device that joins later can read it, and the rules above do not rest on the reason.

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
| 129 | group name | the name of the group |

Code 0 is invalid. Other codes are unknown in version 1. A device that receives an unknown type MUST keep the message and show a fallback ("this message is not supported by your version"), so that a conversation does not lose messages when one device is older.

The message id is unique per sender account within the conversation. A sender that repeats a message, after a lost answer or `stale_epoch`, keeps its id, and a receiver that already holds that id from that sender drops the second one, also when the first was deleted since. The same id from another sender is another message. So a reply or a deletion names a message by its id and its sender. A group and those it replaces are one conversation here (section 8.10).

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
   - Type 129 (group name): text length 0 or a line break: `malformed`. Valid UTF-8 by the format rule of posts section 9.1.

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

Nothing proves that the story exists or whose it is. A receiver looks for the id among the live stories of the two accounts of the chat and shows the story it finds there, unless it is one of the sender's own. For any other id it says only that the message answers a story.

A device MUST NOT let the hub see which story a message answers: not in the request that sends it, and not by what it reads to show it. The hub can guess from the order of the requests that a message answers one: the first message to an account, sent right after a read of its stories, comes from the viewer. A person who reports a story reply shows the hub its plaintext, and the story id in it, which the hub does not keep (moderation section 1.3). A device that reads stories to show them beside replies reads them for every direct chat it opens, and loads no picture there, because that request names the picture.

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

The key is inside the encrypted MLS application message, so only group members can decrypt the attachment. Section 10 defines how the blob is created and stored. The nonce is not carried separately: `SymmetricKey::seal` writes it in front of the sealed bytes, and the receiver reads it from there. The locations list the providers where the blob can be fetched, as a media manifest's entries list their locations (storage section 7.3). In this version that is the hub's own provider (section 10.2).

A photo is a JPEG, a PNG, a WebP or an AVIF, media type codes 1 to 4. An AVIF holds one still picture in one AV1 stream of 8 bits, 4:2:0 and full range, shown in the size it is stored in, at most 2160 pixels on a side, with no more beside it than an ICC profile of at most 64 KiB: no grid, no second picture, no animation, no Exif and no XMP. It is to the byte what `file` of `crates/ws-avif` writes. A receiver MUST check that before a decoder reads the file, and shows the photo as damaged otherwise. A receiver that cannot decode AVIF says so in place of the photo. An attachment of another media type is a message that this version cannot show.

Decision: the receiver makes the check that the hub makes for a post, since the hub cannot open the photo. Rejected alternatives: no AVIF in messages, whose photos then take about a quarter more bytes for everybody who sends or opens one; and any AVIF, whose container a sender could fill with what no hub and no app has read.

Nothing tells a sender which types a device of the other side decodes. Decision: no device says so. Rejected alternative: a capability in the leaf node (section 5.3), by which every member and the hub would learn how old a person's device is.

### 9.6 Deletion (type 128)

**Delete for oneself.** A device marks a message as deleted in its local state. The hub is not involved. Other devices of the same account do not learn of the deletion unless a sync mechanism carries it (section 17, question 7).

**Delete for everyone.** A device sends a message of type 128 naming the message to delete. The hub cannot check who sent the original, since the deletion is in a `PrivateMessage`. A receiver MUST accept a deletion only from a device of the account that sent the message it names. A deletion that names another sender's message is ignored.

| Field | Type | Rule |
|---|---|---|
| message id | `bytes[16]` | the id of the message to delete |
| sender account | `bytes[16]` | the account id of the message's sender |

Every recipient device that holds the message marks it as deleted and stops showing it.

The deletion reaches every device that processes it, and nothing else: not a device that stays offline, not a copy made outside the app. The hub does not learn which message was deleted. If the message held an attachment, the sender's device also asks the hub to end the attachment (section 10.4).

### 9.7 Group name (type 129)

| Field | Type | Rule |
|---|---|---|
| text length | `u16` | 1 to 65535 |
| text | `bytes[text length]` | UTF-8, by the format rule of posts section 9.1, without a line break |

The name holds from this message on. A receiver takes it only from a device of the founder (section 7.1) and ignores any other. It shows the group by its members until it has a name. A composer allows 50 grapheme clusters and 1000 bytes.

A new device has no key of the message that brought the name, so a device of the founder sends it again after each commit that added a device.

Decision: the name is an encrypted message. Rejected alternative: a field at the hub, which would read what a group calls itself.

## 10. Attachments

### 10.1 Encryption

The sending device encrypts an attachment before uploading it:

1. Generate a random 32-byte XChaCha20-Poly1305 key with `ws_crypto::SymmetricKey::generate`.
2. Seal the plaintext with `SymmetricKey::seal`, passing the associated data `"whitespace/messaging/v1/attachment"` (ASCII). The seal draws a random 24-byte nonce and prepends it to the ciphertext. The sealed blob is nonce (24 bytes) + ciphertext + tag (16 bytes).
3. Compute the content id: algorithm byte `0x01` followed by the BLAKE3 hash of the sealed blob (storage section 5).
4. Upload the sealed blob through the storage protocol as an ordinary content-addressed object, using an upload grant the hub signs. The uploading device's request for the grant names the group id, and the hub checks that the device is a member of that group.
5. Send a message of type 3 (attachment reference) with the content id, the key and the plaintext size.

The associated data is a fixed string that binds the seal to this protocol. A fresh key per attachment seals once, so no nonce repeats under it. The key and the plaintext size travel only inside the MLS-encrypted message.

To forward an attachment into another conversation, a device seals it again under a new key and uploads it for that conversation. A copied reference would stop working when the first conversation ends.

### 10.2 The grant

An attachment needs an upload grant from the hub (storage section 10). The grant names the content id, size and a media type. For an encrypted attachment, the media type is `application/octet-stream`, which is not in the media type table of storage section 7.1. It gets its own code:

Decision: media type code 32 for `application/octet-stream`, used for encrypted messaging attachments. The hub recognises this code in a grant for a messaging upload. A viewer never decodes a type-32 object as media: it decrypts it first, and the plaintext's media type is in the attachment reference.

No manifest is needed: the reference inside the conversation carries everything a recipient needs, and leases keep the blob (section 10.4).

Decision: the grant names the hub's own provider, also for an account that uploads to a storage node of its own. Rejected alternative: the account's node. Whoever opens the conversation would show that person's computer their network address, and could not see the attachment while it is off. The hub's relay hides that address, but serves only what a post or a story names, and not every hub has it.

What the hub learns from an attachment: the account that uploads it, the conversation, the content id, the size of the sealed blob, when it was granted and when the uploader ended it. It knows the uploading device for as long as it keeps the grant's row, and until the next metering step how many bytes of the content id it served, which it then adds to a total of all objects. It does not learn what the attachment is or which message names it, unless a member reports that message. Its provider sees the network address of whoever downloads a content id, as for any object.

### 10.3 Scanning

Decision: the hub does not scan messaging attachments, because it cannot decrypt them. It scans public media at publication (storage section 8). The only moderation path for messages is reporting (section 12).

A reported message carries the attachment's key, so a moderator can decrypt and view it. If it is illegal, the hub delists the content id (storage section 16), and providers that follow the delist feed stop serving it. The same file sealed under another key has another content id, so delisting does not catch it. Sections 1.3, 3.7 and 5 of [moderation](moderation.md) have how.

### 10.4 Lifetime and deletion

The hub signs leases for an attachment's blob, as it does for any object (storage section 10.4). The lease names the uploader's account, which the hub knows from the grant request, and the blob counts in that account's footprint. The hub sends the first lease when it signs the grant, since the upload hold ends after six hours and the hub cannot see whether a message ever names the blob.

Decision: attachment leases last 30 days, and the hub renews them while the uploader's account exists, the conversation has members and the uploader has not ended the attachment. The hub cannot tell which blobs a conversation still references, so the uploader's app tells it: a signed request that names the content id and ends the renewals. The app sends it when the person deletes the message for everyone, and MAY send it for any attachment the account uploaded, also after leaving the conversation. The hub then knows that an attachment ended, and not which message held it. The bytes go when the last lease ends, up to 30 days later, or once no case needs a reported message with them any more: no lease ends early, or a sender could take an attachment away from a moderator right after a report. 30 days is also how long a queue keeps a message (section 8.3), so every device that still gets the message can load its attachment, unless the hub deleted the uploader's account or delisted the content id. A conversation has members while a device in it, or in a group that replaces it (section 8.10), can send. A blob that was never uploaded gets no second lease. Rejected alternatives: 90 days, which would keep a photo that was deleted for everyone for three months. Permanent storage. It would grow without bound and conflict with the plan's storage footprint accounting.

When an account is deleted, its leases are not renewed, and the hosted provider drops its bytes at once (storage section 10.4). What a receiver saved on its device stays there.

Known limit: whoever left a group, or was taken out of it, keeps the messages they got with the keys of their attachments, and can load those while the hub renews the leases. The provider asks nobody who downloads a content id for a membership.

## 11. Backups

### 11.1 What is backed up

Only what opens the account opens a backup: one of its openers (identity section 21) or the recovery phrase. Each device writes a backup of its own, in two kinds of object: the index (section 11.3) and the parts (section 11.4). It holds:

- The conversations of the device, with their group ids, whether each is a direct chat or a group, the other accounts in them and the name of a group.
- Their messages: the plaintext, with the sender, the time, whether the hub took it, and for a received message what a report of it needs (section 12.2).
- Attachment references with their keys, as part of the plaintext, without the blobs. A restored device fetches a blob again as long as its lease holds.

It does not hold:

- MLS group state. A backup of it would keep keys that forward secrecy needs deleted.
- MLS signing keys. A restored device generates new keys and rejoins its groups.
- A message that this device sends and that the hub has neither taken nor refused yet. It goes into a later backup, once its state is final: a full part is never written again (section 11.4), so the message would stay "waiting" in it for good.
- A message that this device could not read, of which it has no plaintext.
- A photo that never reached a provider, such as one that the hub refused. Its reference names no place to load it from.
- When devices joined or left a conversation. This says something about a group that the restored device is no member of.

### 11.2 The backup key

A device seals its backups to the backup key, an ML-KEM-1024 key pair that comes from the seed of the root key:

```
half(n)     = derive_key("whitespace/messaging/v1/backup-key", [root_seed, n])     n is one byte, 1 or 2
backup_seed = half(1) || half(2)
backup key  = the ML-KEM-1024 key pair of the 64-byte seed backup_seed (d, then z)
```

`root_seed` is the 32-byte seed of the root key (identity section 6.1), which the phrase encodes and of which each opener has a sealed copy, and `derive_key` is `ws_crypto::derive_key`, BLAKE3 in its key derivation mode, over the 33 bytes of the parts. The seed then gives two key pairs: the root key straight from the seed, and the backup key through this label, which nothing else uses. Neither tells anything about the other.

A device that does not hold the root key itself has the seed only while the account holder uses an opener or types the phrase (identity sections 6.2 and 21). It then derives the pair, keeps the public half, and wipes the private half with the root key, after it opened what it wants to restore. So what such a device holds opens no backup, its own included.

**The statement.** The root key signs which key the devices seal to. This is an envelope of storage section 6:

| Type code | Structure | Signer | Parameter set | Context string (ASCII) |
|---|---|---|---|---|
| 25 | backup key | root key | ML-DSA-87 | `whitespace/identity/v1/backup-key` |

The payload:

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| account | `bytes[16]` | the account id |
| backup key | `bytes[1569]` | the ML-KEM-1024 encapsulation key: tag byte `0x21`, then the 1568 bytes of FIPS 203 |
| number | `u32` | 1 or more; the place of the statement among those of the same root key |
| signed at | `u64` | seconds since the Unix epoch, signer's clock |
| extensions | extension list | storage section 6.6 |

Parsing, in the order of the fields: version other than 1 gives `unknown_version`; a first byte of the key other than `0x21` `unsupported_algorithm`; a key that FIPS 203 refuses, or the number 0, `malformed`; then no trailing bytes.

Verifying, with the account's current root key as the verifier pinned it (directory section 8.2), and the statement of that root key that the verifier holds already, if any:

1. Verify the envelope by storage section 6.2 as structure type 25, with the root key. Then parse the payload.
2. The account differs: `wrong_account`.
3. Signed at more than 300 seconds after the current time: `not_yet_valid`.
4. The number is lower than the held one's, or it is the same with another key: `broken_chain`.

**Which statement holds.** The root key comes first and the number second. A statement of the current root key beats every one of a root key before it, whatever their numbers. Among those of the same root key the highest number holds. The device that signs takes one more than the number of the statement it holds or gets from the hub, and 1 after a root key change. The time orders nothing, because clocks differ; the app can show it.

**What a device does with an older one.** It keeps the statement it holds, as received. Before a backup it reads the account's root key and changes from the directory, as before any check with the root key, and then the hub's statement:

- The statement was signed by a replaced root key (`wrong_signer`). The device seals nothing to it, and drops the one it holds if the same root key signed that. It makes no backup until a statement of the new root key is there. The device that replaces the phrase signs it together with the root key change, while it has the new root key in memory, and brings it in the same request (identity section 9.6) or once the hub recorded the change.
- The number is lower than the held one's, or the same with another key. The device goes on sealing to the key it holds, and sends the hub the held statement again.
- There is none. If the device holds one of the current root key, it sends that.

So after the phrase was replaced, no hub can hand a device that knows of the change an older key. A device that the hub does not tell of the change goes on with the old key. This is the withheld change of identity section 9.6, which reaches the backup as it reaches everything else, and it ends when the device sees the change.

A thief who has the phrase can sign a statement too, with a key of their own and the highest number. That gives them nothing that the phrase does not, but backups made then do not open with the phrase. So a device that has the phrase MUST compare the key in the statement with the one it derives, and if they differ, sign the right one with the next number. If there is no next number, only a new phrase helps, which the person needs anyway.

**What the hub does.** `PUT /identity/backup-key`, signed by a device key of the account, brings the statement. The hub verifies it with the account's current root key, and compares it with the one it holds in the same atomic step in which it checks that this is still the root key. It refuses one of the same root key with a lower number, or with the same number and other bytes, with `broken_chain`. The same envelope again succeeds. `GET /identity/backup-key` returns the last one to the account's own devices only, also after a root key change. The hub deletes it with the account.

Decisions:

- **A key pair, and only its public half on the device.** Rejected: the symmetric key derived from the phrase that this section had before. Every device would keep a key that opens all backups of the account. A stolen device would then open those written after the theft too, and revoking it would not change the key. After a replaced phrase, every other device would have to ask for the new words. Rejected too: a random key sealed under the phrase. It has the first fault, and needs a new key after each theft, which each device must learn.
- **ML-KEM-1024 from the seed, with the label of its own.** Rejected: a second secret beside the root key's seed, for which accounts that exist would have no phrase (identity section 6.1). Rejected: Argon2id on the phrase. It is for passwords, and the phrase encodes a seed with full entropy.
- **The root key signs it, not a device key.** A thief with a stolen device could otherwise name a key of their own, and the other devices would seal the history to it.
- **A number, not the hash of the statement before.** With a hash, a device that missed one statement cannot tell which of two is newer without all those in between, so the hub would keep and serve a chain. Between two root keys that chain exists already: each root key change names the one before it. Rejected: the time alone, because a clock that ran ahead once would block every statement after it.
- **The number starts again with a new root key.** Rejected: one count for the account. A thief could take the highest number, and the new phrase of the owner would come too late for it.

### 11.3 The index

The index says what a device backed up. It is signed first and sealed then.

**The signed index** is an envelope (storage section 6.2) with structure type 26 and the context string `whitespace/identity/v1/backup-index`, signed by the device key of the device that writes it. The payload:

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| account | `bytes[16]` | the account of the device |
| written at | `u64` | seconds since the Unix epoch, signer's clock |
| conversation count | `u16` | |
| conversations | conversation[] | in ascending order of the group id, none twice |
| part count | `u16` | |
| parts | part reference[] | see below |
| extensions | extension list | storage section 6.6 |

A conversation, as the device last knew it:

| Field | Type | Rule |
|---|---|---|
| group id | `bytes[32]` | |
| kind | `u8` | 0 direct chat, 1 group; another one is `malformed` |
| other account | `bytes[16]` | only in a direct chat |
| name length | `u16` | only in a group, in bytes, 0 without a name |
| name | `bytes[name length]` | only in a group, by the rules of a group name (section 9.2) |
| account count | `u8` | only in a group |
| other accounts | `bytes[16]` each | only in a group |
| extensions | extension list | storage section 6.6, see below |

A conversation has three extensions. Each is optional, so a reader that does not know it skips it and loses no line. Another length is `malformed`.

| Type | Value | When it is there |
|---|---|---|
| 1 | group id, `bytes[32]` | the group whose place this one took (section 8.10), if the device shows the lines of both as one conversation |
| 3 | account, `bytes[16]` | who leads the group, if the device knows somebody |
| 5 | request, `bytes[16]` | the request to work together that the messages are about (section 7.9) |

- **Type 1** makes a reader show the lines of both as one conversation, and of a chain all of them. It skips an id that the index does not hold, and one that leads back to the same conversation. A device MUST write it only while the account can go on in the replacement, or in a later one of the chain: that one is open on the device, or the device fell behind in it, refused a commit or a welcome of it, or has it from a backup. A group in which nobody else is and nobody is still to come counts as over; a thread does not. A device MUST NOT write it for a replacement that waits for the answer of the person, or whose old conversation still works on the device. A restore would otherwise close a group in which others go on. The index also names a group without a message if it stands in such a chain.
- **Types 3 and 5** count for a group only. A reader skips them in a direct chat. The leader is what this device wrote about itself. It decides what the app offers, and the hub still decides what goes through (section 7.6). If a welcome or the hub names another leader or request, or none, that counts.

A part reference is the content id of the sealed part (`bytes[33]`), its key (`bytes[32]`) and the length of the sealed part in bytes (`u32`, at most 1 MiB).

Verifying, with the key of the device that wrote it:

1. Verify the envelope by storage section 6.2 as structure type 26. Then parse the payload in the order of its fields, with no trailing bytes.
2. The account differs: `wrong_account`.
3. Written at more than 300 seconds after the current time: `not_yet_valid`.

The reader learns from the directory that a root key of the account certified that device key (directory section 11.3). A device key that was revoked since counts too.

**The sealed index** is what the hub keeps:

| Offset | Field | Type | Rule |
|---|---|---|---|
| 0 | magic | `bytes[4]` | ASCII `wsbi` |
| 4 | version | `u8` | 1 |
| 5 | recipient | `bytes[32]` | the BLAKE3 hash of the encoded backup key |
| 37 | KEM ciphertext | `bytes[1569]` | tag byte `0x22`, then the 1568 bytes of FIPS 203 |
| 1606 | sealed envelope | the rest | XChaCha20-Poly1305: nonce, ciphertext, tag, with empty associated data |

The sealing key is BLAKE3 `derive_key` with the context `whitespace/messaging/v1/backup-index` over the KEM shared secret, then the BLAKE3 hash of bytes 0 to 1605. A device seals to the key of the backup key statement that holds (section 11.2).

Opening, with the pair that the phrase gives: more bytes than the largest index has `over_limit`; then in the order of the fields `malformed`, `unknown_version`, and `unsupported_algorithm` for another tag byte; `bad_signature` if the envelope does not open, as with the pair of another phrase. A reader that finds another recipient can say that the backup belongs to earlier words.

Decisions:

- **Sign, then seal.** The device that replaces the phrase has both phrases in its hands for a moment. It opens each index of the account with the old one and seals it to the new one, and each keeps the signature of the device that wrote it, also of a device that is gone. Rejected: a signature over the sealed bytes, which that device could not renew for another one. The hub could check such a signature, but it knows from the signed request which device brings an index.
- **It seals them after the hub recorded the change.** Until then either phrase can hold, and the person has both. If the app stops in between, each device that stays signed in writes its own backup to the new key within a day, also with no new message. The others stay sealed to the key before, and nobody needs the old phrase for them: the change brings the earlier backup keys to the hub, sealed for the new root key (identity section 21.8). So the new phrase or an opener brings them back as they are, and seals them anew later. Rejected: to ask for both phrases then, for which the person would have to keep a paper that the app calls worthless. Rejected: before the change, after which the old phrase, if it still holds, opens nothing. Rejected: two sealed indexes for each device at the hub, which then serves one that the old phrase opens until somebody deletes it.
- **It checks the signature of each index first, as a restore does, and leaves it on.** The index verifies after as it did before. One that does not verify stays as it is, and the result counts it apart. Rejected: sealing whatever opens, with which the new phrase opens something that no device of the account wrote.
- **A signature at all.** The backup key is public to the hub, so without one the hub could write a history that nobody lived, and seal it.
- **The index of a revoked device counts.** What a person restores is most often the history of a phone that is gone. So a thief who holds a signed-in device can leave false messages in its backup, as they can in the conversations themselves.
- **At most 512 KiB**, the limit of every envelope. That is room for 7500 full parts, millions of messages. Rejected: a larger limit for this one structure, which every reader of envelopes would have to know.
- **No sign that a newer index exists.** The hub can hand out an old one. The app says up to when the messages go, from written at. A new device has nobody else to ask.
- **The leader and the request are in the index.** A device that starts a group in the place of a restored one gets no welcome that says who leads, and would take the messages about a request for an ordinary group. Rejected: the hub names the leader in its answer to a creation. That says nothing of the request, and the account knew both.
- **Who was left out and who is missing are not in the index.** The welcome into the new group says the first again, and the id of that group proves it. The second would be out of date.
- **The kind and the name of a group are in the index.** A group that all others but one left would otherwise come back as a direct chat with that one, and every group without its name. Both lie inside the sealed index, so the hub learns neither. Rejected: a message with the name in a part, since the lines of a conversation are its messages, and a device may have joined after the name was sent.
- **The hub learns** which backup key an index is sealed to, its size, and the parts, which the device names beside it so that the hub keeps them. It does not learn which conversations are in it.

### 11.4 The parts

A part holds messages of any conversations, in any order. Its plaintext is a version (`u8`, 1) and then lines up to the end:

| Field | Type | Rule |
|---|---|---|
| group id | `bytes[32]` | the conversation |
| place | `u32` | the place of the message in the conversation on the device that writes; a higher one came later |
| sender | `bytes[16]` | the account that sent it |
| at | `u64` | seconds since the Unix epoch: when the hub received it, or for one that this device sent, when it was written |
| state | `u8` | 1 received, 2 sent, 3 refused by the hub, 4 sent when the conversation had ended |
| plaintext length | `u32` | in bytes |
| plaintext | `bytes[plaintext length]` | the plaintext of section 9.1, without the opening key |
| evidence | `u8` | 0 none, 1 the four fields below follow |
| sender device | `bytes[32]` | the device key id that sent it |
| epoch | `u64` | the epoch it was encrypted in |
| opening key | `bytes[32]` | section 12.2 |
| tag | `bytes[32]` | the hub's tag |
| extensions | extension list | storage section 6.6 |

Another state or another value of evidence is `malformed`. A reader does not check the plaintext while it parses a part: a message of a version it does not know costs no other one. It shows no line of a conversation that the index does not name.

A device seals each part under a new random key with XChaCha20-Poly1305 and the associated data `whitespace/messaging/v1/backup-part`. The content id of the sealed bytes names it, and its key is in the index. A sealed part is at most 1 MiB. The reader checks the content id first (`hash_mismatch`), and a seal that does not open is `malformed`.

A part that has no room for the next line is full, and the device never writes it again. It seals the last one anew with each backup, under a new key.

Decisions:

- **Parts beside the index.** Rejected: one object with everything, which a device would upload anew for each message.
- **The plaintext as sent.** The hub checks a report against exactly those bytes. Rejected: a form of its own for text, answer and photo, a second format of the same thing that every new type of message would have to enter.
- **The group id in each line.** Rejected: a number into the list of the index, which would name another conversation once the list changes, while the part stays.
- **The place beside the time.** The time of a sent message comes from the clock of the device and that of a received one from the hub. Sorted by time alone, an answer could stand above its question. With two backups of one conversation the reader sorts by time across them, because their places count differently.

### 11.5 Where a backup lies

The parts are objects at the hub's provider, with a grant and a lease as for an attachment (sections 10.2 and 10.4) but without a conversation. `PUT /media/backups` brings the sealed index and the content ids of its parts, and the hub renews the leases of the parts while an index of the account names them. It keeps one index for each device, the last one, and returns them to the devices of the account only. `crates/modules/media/README.md` has the routes, limits and decisions.

A new device that has the root secret lists the indexes, opens those it can, also with the earlier keys that the hub keeps (identity section 21.8), loads their parts and verifies all of it. Its own first backup brings all messages in parts of its own, since their places count differently there. `PUT /media/backups/{device_key_id}` brings an index sealed to another key (section 11.3), and `DELETE` ends one backup. A device that is new (identity section 9.7) ends its own only, so the restored one deletes those it took over once it is no longer new, and only those of devices that are signed out.

### 11.6 What a restored device can read

A restored device reads the history the backup contains. It cannot read what was sent between the backup and its return, because it does not hold the keys of those epochs. It certifies a new MLS signing key, publishes key packages, and waits to be added to its conversations (section 7.7). If nobody adds it, because the others lost their devices too, the person starts a replacement group (section 8.10). Until then it shows them as restored and sends nothing: it is no member, and the hub refuses its messages.

If the index says that one conversation took the place of another, the person already went on in the newer one. The restored device goes on in that one without a question, once a member adds it. The older one stays over on the device, also if a member adds the device there first, and also if it would work. If the older one works on the device already, or is over there because everybody else went, the device asks as section 8.10 says. If this account left the older one there, the device leaves the newer one too, without a question.

A known limit: the newer one can end after the backup was written, while others still use the older one. If a member then adds the restored device to the older one, its messages arrive, but the person cannot answer there. The device cannot learn from the hub that the newer one ended: `not_a_member` is also the answer to a device that nobody added yet. A device whose index named the pair writes another backup when that changes, so this happens only if it did not come back after the end, or has the newer one only from a backup itself.

Decision: the order in which members add the device changes nothing. Rejected alternative: to go on wherever it is added first. The person would see one conversation or two by chance, and could write where their other devices read nothing.

## 12. Reporting abuse

The plan says: "The reporter's app sends the reported messages to moderation. Nothing else is readable by us." This section defines that path.

### 12.1 What MLS gives and does not give

MLS signs every message with the sender's leaf key, and a member can verify which leaf sent it. For an application message that signature is inside the encrypted payload (RFC 9420, section 6.3), so the hub cannot check it on receipt. A decrypted signature could be shown to a moderator, but it would prove to anyone else as well what a person wrote. So the protocol uses symmetric franking, which convinces only the holder of the hub's franking key.

### 12.2 Franking

Decision: this version uses a commitment-based franking scheme, following the constructions of Grubbs, Lu, Ristenpart (CRYPTO 2017) and Dodis, Grubbs, Ristenpart, Woodage (CRYPTO 2018). The sender commits to the plaintext with a secret opening key. The hub tags the commitment with the sender identity it knows from the signed request. A report reveals the plaintext and the opening key, and the hub checks both against its tag.

**The sender's commitment.** For every application message, the sending device:

1. Draws a fresh 32-byte opening key from a secure random source.
2. Computes the commitment: `BLAKE3_keyed(opening_key, plaintext)`, 32 bytes, where `BLAKE3_keyed` is BLAKE3 in keyed mode (the 32-byte opening key as the BLAKE3 key) over the plaintext bytes (the plaintext of section 9.1, without the opening key).
3. Places the 32-byte commitment in the MLS `authenticated_data` field (RFC 9420, section 6, "Message framing"). The `authenticated_data` travels unencrypted with the ciphertext but is authenticated by MLS.
4. Places the opening key after the plaintext, as the last 32 bytes of the application data (section 9.1). It is visible only to group members after decryption.

**Receiver verification.** Steps 1 to 3 of section 9.2. Step 1 catches a person who signs under one leaf and submits under another device: the message would show as from the first while the tag covers the second. Step 3 makes a sender that commits to random bytes unreadable: every receiver refuses the message.

**The hub's tag.** When the hub receives an application message, it checks that `authenticated_data` is exactly 32 bytes (the commitment). It then computes a tag. The hub holds a franking key: a 32-byte random key used only for franking. The tag is:

```
tag = BLAKE3_keyed(franking_key, sender_account || sender_device_key_id || group_id || epoch || received_at || commitment)
```

where `sender_account` is the 16-byte account id, `sender_device_key_id` is the 32-byte key id, `group_id` is the 32-byte group id, `epoch` is the 8-byte big-endian epoch number, `received_at` is the 8-byte big-endian time when the hub took the message, in whole seconds since the Unix epoch by the hub clock (identity section 11), and `commitment` is the 32 bytes from `authenticated_data`. The hub reads the clock once, as the last step before the message is in the queues, and the time in the queue entry is that same number, not a finer one.

The hub keeps sender account, sender device key id, received at and tag beside the ciphertext in each queue, delivers them with it, and keeps nothing of them after. The queue entry names the group too. The epoch and the commitment are not repeated in it: they stand unencrypted in the `PrivateMessage`, and the hub has checked the epoch there against the group. Every device that gets the message gets the same tag. Commits, proposals, welcomes and notices have none.

A device keeps the tag, the opening key and every tagged field with each message it receives and shows, unchanged, so that a person can report it. It keeps the plaintext too if a composer would not make the same bytes from the message, because the text breaks a rule for composers (it is over a limit, is not in NFC, has white space at an end or too many line breaks) or an extension stands behind it. A message without a tag cannot be reported, nor can the name of a group, one that the device cannot show, or one that it received before it kept these fields. Nothing need be kept with a message of one's own.

What a device has checked when it keeps them: the sender is the one of the MLS leaf (step 1 of section 9.2), the epoch is that of the group, and the plaintext opens the commitment (step 3). It cannot check the tag, since only the hub can make one: a hub that hands out a wrong tag, or changes the time beside it, refuses the report of its own message later.

Decision: a device keeps the plaintext only where it differs. Rejected alternative: with each message, which would store each text twice.

**The franking key.** Only the hub's server process holds it. When the hub changes the key, it keeps the old ones, as many as there are, for as long as it accepts reports of messages from their time, and the check of section 12.4 tries each. A key that leaked is accepted no longer.

Decision: a hub without a franking key does not start. Rejected alternative: it takes messages without a tag, and nobody can ever report one of them.

Decision: a tag does not say which key made it. Rejected alternative: a key id beside each tag, which every device would have to store and which saves the hub two hashes per old key.

Decision: no time limits an old key. Rejected alternative: a key accepts only times before its change. It does not stop a thief, who can date a tag back.

**What a hostile sender can do.** Nothing it sends is shown and cannot be reported: a message with a wrong commitment is never shown.

**What a hostile receiver can do.** It cannot forge a tag for another sender or change the sender in a report, because it does not hold the franking key.

**What a hostile hub can do.** It cannot test guesses of a short plaintext against the commitment or link equal plaintexts, because each commitment uses a fresh key that travels encrypted. It can forge a tag for any sender, since it holds the franking key. This is acceptable: moderation is the hub's own, and the tag convinces nobody else.

**What the hub's answer tells.** Whether it takes a report or refuses it says whether the messages are genuine. So the hub checks them for a member of the conversation alone (section 12.4): somebody to whom a member passed a message on, with its evidence, learns nothing from it. A member learns it, also about a message that their own device did not keep.

For the external crypto review: that one commitment opens to one plaintext, also when the sender picks the key, relies on keyed BLAKE3 resisting collisions under keys the adversary chooses. That is more than its use as a MAC. The BLAKE3 paper targets 128-bit collision resistance for all its modes (its section 4.1) and does not treat this use by name.

### 12.3 What the report discloses

A report of a message discloses:

- The plaintext of the reported message(s), including attachment decryption keys if any.
- The opening key of each reported message.
- The hub's tag for each reported message.
- The tagged fields: sender account, sender device key id, group id, epoch, received at time.

It does not disclose:

- Other messages in the conversation.
- The group's secrets or other members' keys.
- Other members' identities, unless they appear in the reported message text or a reported message answers one of theirs: the plaintext then names their account, which the hub does not keep.

The reporter chooses which messages to include, at most 20. A message of the reporter's own cannot be among them: a report is about one other account, and the hub refuses any other. Section 1.3 of [moderation](moderation.md) has the request, and what the hub keeps of it.

Decision: only a member reports, by the hub's own list: an account with a device in the group, or one of the two of a direct chat, also after it left. A member of a replacement group counts as a member of every group that it replaced (section 8.10), or whoever breaks a group would take the way to report them away with it. This lets an account that the founder brought into the replacement report an older message that a member handed to it. The tag does not say who received the message, so the evidence alone would let anybody report who got it from a member. Rejected alternative: to believe the evidence alone.

Decision: the name of a group cannot be reported in this version. It is a message of its founder with a tag like any other, but a case shows texts and photos, and a warning about a name has no words yet. Rejected alternative: to take it as a text, which would show staff and the founder a message that nobody wrote.

Decision: once the hub has deleted a conversation because everybody left (section 7.8), and no group replaces it, nobody can report its messages. Rejected alternative: to keep who wrote with whom for the case of a later report. The app says it before a person ends a conversation or leaves a group.

### 12.4 Moderation checks

The hub, which holds the franking key, checks each reported message before a moderator sees it:

Before the first step it asks whether the reporter is a member (section 12.3), and answers anybody else `conversation_not_found`, whatever the messages are.

1. It recomputes the commitment from the opening key and the plaintext in the report: `BLAKE3_keyed(opening_key, plaintext)`. The report carries no commitment of its own.
2. It recomputes the tag from the franking key, the tagged fields and that commitment. It compares in constant time, and does so with every franking key it accepts. If none gives the tag in the report, the hub refuses the report: the plaintext is not the one the sender committed to, a tagged field was changed, or the key of that time is gone.
3. It reads the plaintext by section 9.2, and refuses anything but a text or a photo.

If all three hold, the plaintext is what the account and device in the tag sent to the group at that time.

What the check cannot tell, such as whether messages are missing between the reported ones, stands in section 3.8 of [moderation](moderation.md).

Decision: the hub keeps the text, the time and what the message says of its photo, and drops the evidence once the check passed. Rejected alternative: to keep the evidence for a second check, which would need the old franking keys for as long as a case stays and would hold the conversation's id beside it.

### 12.5 What the reported person is told

The statement of reasons of moderation section 6: the messages the decision is about with their times, the reasons, and that a report led to it, never who reported or in which conversation. The hub can warn the person, and suspend or close the account. It cannot delete the message from the members' devices. It can delist the photos of these messages by their content ids (section 10.3), and the statement says so.

## 13. Limits and abuse

### 13.1 Rate limits

| Action | Limit |
|---|---|
| Sending messages (application messages) | 60 per minute per account per group, 300 per minute per account across all groups |
| Sending commits | 10 per minute per account per group |
| What messages, commits and new groups bring into queues | 32 MiB per day per account in all groups together, as base64url in the requests, and nothing counts as less than 6 KiB |
| Publishing key packages | 100 per hour per device |
| Fetching key packages | 50 requests per hour per account; 2 packages per day per source account per target device (section 6.4) |
| The queue | 240 requests per minute per account, fetches, trees and acknowledgements of all its devices together |
| Creating groups, replacements among them | 10 per hour per account |
| Asking to be added to a group again (section 7.7) | once per day per device and group |
| Attachments | a grant for at most 200 new ones in 24 hours per account |

### 13.2 Size limits

| Item | Limit |
|---|---|
| MLS application message ciphertext | 256 KiB |
| MLS commit | 1 MiB, at most 32 Adds (section 7.5) |
| MLS welcome | 256 KiB, without the tree (section 8.6) |
| MLS proposal to leave (section 7.8) | 32 KiB |
| Group info and tree of epoch 0 (section 8.6) | 25 KiB each, as a key package |
| Ratchet tree fetch | 2 MiB of tree, before base64url (section 8.6) |
| Plaintext text message | 10000 bytes of UTF-8, 2000 grapheme clusters |
| Attachment blob (encrypted) | 100 MiB |
| Part of a backup, sealed (section 11.4) | 1 MiB |
| Index of a backup (section 11.3) | 512 KiB of payload, 542318 bytes sealed |
| Room of one group in the queue of a device | 10000 entries, or 50 MiB of them without the trees, whichever is reached first (section 8.3 names what gets in regardless) |

### 13.3 What a hostile member can do to a group

- **Commit floods.** Every commit forces the others to process it and makes messages in flight stale. The limit of 10 per minute bounds this.
- **Broken commits.** The members who refuse one are added again, or start a replacement without the account that sent it (sections 8.9 and 8.10).
- **False claims that a group is broken.** Whoever makes one gets a second group. The old one goes on, and the others read who is missing before they write in the new one (section 8.10).
- **Huge groups.** The founder can fill the group with accounts, and each member with devices of its own. The limit of 100 leaves bounds the tree, and 10 devices per account (section 13.4) mean that 10 accounts can fill it.
- **Full queues.** One account can use up the room of its group in the queues of offline devices in about a day. These devices fall behind in that group. Their direct chats and other groups keep their own room, however many groups the account shares with them. Such a device still reads everything that waits, in order, before it is up to date: at most 24 MiB from one account, and 24 MiB for each day more. Section 17, question 12, gives the reasons and the costs.
- **Removing others.** The founder alone takes an account out (section 7.6). A hostile founder can throw everybody out, and they start another group. Any member can cut off a single device, by adding it again with a broken welcome (section 7.6), until another member adds it once more.

### 13.4 Devices per account

Decision: the hub allows at most 10 devices per account for messaging. Each device has its own leaf in every group, so more devices mean larger trees and more ciphertext copies. 10 covers a phone, a tablet, a computer and several older devices that have not signed out. The hub refuses key package publications from an 11th device.

Rejected alternative: unlimited devices. A hostile account could add hundreds of devices to inflate tree sizes and multiply delivery costs.

## 14. Versioning and extension

The plaintext format has its own version byte (section 9.1). The suite is fixed for all groups of this version.

| Change | How |
|---|---|
| A new message type (reactions, locations) | A new type code. Old devices show the fallback. |
| A new field in an existing message type | An extension, critical if old devices must not ignore it. |
| A new suite | A ReInit proposal (RFC 9420, section 12.1.5) starts a new group with it, and section 8.7 must then let that proposal through. All members must support both suites during the transition (decision 0002, answer 8). |
| Metadata reduction | A new protocol version with its own delivery paths. |

## 15. Error codes

| Code | Meaning |
|---|---|
| `malformed` | The bytes break the format: truncated, trailing bytes, an invalid type or value |
| `over_limit` | A length, count or size above its limit |
| `unknown_version` | A plaintext version or a certificate version the implementation does not know. |
| `unknown_critical_extension` | A critical extension of unknown type |
| `unsupported_algorithm` | An MLS key certificate whose MLS key is not ML-DSA-87, or a key package for a suite other than `0x0022` |
| `wrong_structure_type` | An MLS key certificate envelope of another type |
| `wrong_signer` | An MLS key certificate signed by a key that is not a device key of the expected account, or by a revoked one |
| `bad_signature` | A signature that does not verify, or a sealed index that does not open |
| `hash_mismatch` | Other bytes than the content id of a part or an attachment names |
| `wrong_account` | An MLS key certificate or credential that names another account |
| `not_yet_valid` | A certificate time more than 300 seconds in the future |
| `not_reachable` | The target account cannot be reached: a block in either direction, a message request setting or another hub rule that this version does not name |
| `epoch_conflict` | A commit or proposal for an epoch the hub has already advanced past, a commit that leaves out a waiting leave, or a group id the hub knows |
| `forbidden_proposal` | A proposal of a kind section 8.7 does not allow |
| `stale_epoch` | An application message for an epoch older than the group's current epoch |
| `future_epoch` | A message for an epoch the group has not reached |
| `group_full` | A commit that would take the group past 100 leaves |
| `not_a_member` | The sender is not a member of the group, or may not replace it (section 8.10) |
| `fell_behind` | The device's delivery queue was full; the hub dropped messages for it, or a notice waited its 30 days, or the device said that it is lost, and it must rejoin through section 7.7 |
| `direct_chat_full` | An add commit that would bring a direct chat above two accounts |
| `not_founder` | A commit of another account than the founder that adds an account to a group, or removes a device that could stay (sections 7.4 and 7.6) |
| `account_left` | An add commit that would bring back an account that left (section 7.4) |
| `thread_exists` | A second group for the thread of a collaboration (section 7.9) |
| `already_replaced` | A second replacement of the same group that leaves out the same account, or nobody (section 8.10) |
| `thread_closed` | A message in such a thread, or a new one, while its people cannot write to each other |
| `too_many_devices` | An 11th device tried to publish key packages |
| `rate_limited` | The request exceeds a rate limit of section 13 |
| `welcome_not_found` | The device asks for the tree of a welcome that does not wait in its queue any more: it reads its queue again |
| `tree_hash_mismatch` | A ratchet tree whose hash does not match the welcome's group info |
| `commitment_mismatch` | A message whose franking commitment does not open |
| `post_quantum_guard` | The post-quantum guard of section 5.4 failed |

## 16. Test vectors

The vectors decide when this document and the reference implementation disagree. Four files hold them. The first three are in `crates/ws-protocol/tests/vectors/`:

- `messaging-v1.json`: `envelopes` holds MLS key certificates (section 5.2). `messages` holds application data with its commitment (sections 9 and 12.2): a text, a reply to a message and to a story, an attachment, a name of a group, an unknown type, and extensions. `tags` holds the hub's tag and the check of a report (section 12.4). `attachments` holds a sealed file with its key, its content id and its size (section 10.1). `SymmetricKey::seal` takes no nonce, so the seal came from libsodium, under a fixed key and nonce.
- `messaging-backup-v1.json`: `phrases` holds the phrase, the seed, the root key, the 64-byte backup seed and the backup key. `statements` holds the statements of section 11.2, each with `envelope`, `root_key` (by name), `account`, `now` and `held`: null, or the number and the phrase of the statement that the verifier holds.
- `messaging-backup-contents-v1.json`: the index and the parts of a backup (sections 11.3 and 11.4), with the keys of `messaging-backup-v1.json` and `identity-v1.json` by name. `indexes` holds signed indexes, `sealed_indexes` sealed ones and the phrase to open them with, `part` a sealed part that the first of them names, and `part_plaintexts` what is in a part.
- `passive-client-mlkem1024-mldsa87.json` in `crates/ws-mls/tests/vectors/`: a group in our suite as one member reads it, who joins by a welcome and follows five epochs with their messages. Each epoch has its `epoch_authenticator` (RFC 9420, section 8.7). The [README](../../crates/ws-mls/tests/vectors/README.md) beside it says how to check it without our code.

There is no vector for the deletion (type 128, section 9.6). No code writes or reads one yet, and a device shows it as an unknown type. It needs one before version 1 is frozen, or the type goes. The vector of the group holds no refusals: a wrong certificate, a leaf without the extension and a suite that is not post-quantum need a group that breaks the rules, which the tests of `crates/ws-mls` make each time.

To regenerate the three files in `crates/ws-protocol/tests/vectors/`:

```sh
WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test messaging_vectors
WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test backup_key_vectors
WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test backup_vectors
```

The keys of the group are random, so it is made anew only after a deliberate change of the format.

## 17. Open questions

These are undecided. Each lists the constraints this document puts on the answer.

1. **The recovery phrase and the backup key.** Decided: a key pair derived from the phrase, whose private half no signed-in device keeps (section 11.2).

2. **MLS key rotation interval.** This version does not say how often a device updates its leaf key by an empty commit. More frequent updates let a group recover sooner from a leaked key. Recommendation: at least every 24 hours while the app is active, and on an app start after a gap of more than 1 hour. At 100 leaves each such commit is about 190 KB for every member, so large groups may need a longer interval.

3. **Reactions, read receipts, typing indicators and disappearing messages.** None is in the plan. Each would be a new message type (section 14) that the hub cannot read. Recommendation: reactions in a later version. Leave out read receipts and typing indicators, which show other members when a person reads or writes.

4. **Group administration.** Only the founder adds and removes accounts (section 7.1), and nobody takes the founder's place. Recommendation: roles (admin, member) in a later version, carried in a group context extension that the hub can check. Section 8.7 must then allow that one change.

5. **Delivery receipts from the hub.** Whether the hub tells a sender that a message was placed in each recipient's queue. Recommendation: yes, and not whether a device fetched it, which shows when a person is online.

6. **What an outside review covers.** Decided: [the review of the cryptography](../crypto-review.md) says it, with the questions it should answer.

7. **Sync between a person's devices.** A deletion for oneself on one device does not reach the others (section 9.6). Recommendation: an MLS group of the account's own devices, which carries local deletions and read state. Messages in the conversation's own group would reach every member.

8. **The group limit in accounts.** Section 7.5 limits groups to 100 leaves, and no limit in accounts is set. Recommendation: measure welcome and commit sizes at 200, 500 and 1000 leaves before raising the limit.

9. **A message request and accept flow.** Recommendation: a later version. It needs a queue at the hub for pending requests.

10. **Fork detection.** Recommendation: compare `epoch_authenticator` (RFC 9420, section 8.7) out of band, in a later version, once the delivery is stable.

11. **A group that cannot go on.** Decided: a member adds the lost device again while one can still commit (section 7.7), and otherwise a person starts a replacement group (section 8.10).

12. **A member who fills others' queues.** Decided: the limit counts per device and group, at 10000 entries or 50 MiB, and each account has one byte budget for all it sends into groups (sections 13.1 and 13.2). A text message is about 4,800 bytes, nearly all of it the signature, so 10000 of them take about 46 MiB.

    There is no limit for a device as a whole. Any sum over groups is room that one group can take from another, which is the hole this closes. What the hub stores is bounded where it comes in: a message is stored once for all its recipients, so 32 MiB a day in requests is at most 24 MiB a day of data, and about 750 MiB in the 30 days that the hub keeps it. Each entry of a queue costs about 210 bytes with its indexes, which adds up only for many messages that no device can read: the smallest ones to 99 offline devices are at most 110 MiB a day, and that is why nothing counts as less than 6 KiB. Before, one account could send more than 100 GB a day. The trees of waiting welcomes count nowhere, as before: at most 2 MiB for each commit that adds a device.

    Rejected:

    - 2000 entries or 20 MiB. That is 66 messages a day over 30 days, and a lively group would shut out everybody who goes on a long holiday.
    - A limit per device and sending account. An honest member would lose what another device of the same account sends, and the hub would have to keep who sent each commit.
    - One shared limit from which the hub drops the largest group's application messages first and never commits. It stores less, needs a rule for the messages that are missing, and an account with many groups pushes the share of each down.
    - A budget for messages alone. Commits of 1 MiB would fill what messages may not.

13. **The fetch limit for devices that join or return.** Two packages a day per source account and target device (section 6.4) also bind a friend who adds a new device back to the five groups they share. A new device in 50 conversations needs 50 packages and has 11. Recommendation: do not count a package for an account that already has a leaf in the group named, or may come back by section 7.7, and allow one of those per group and device a day. The alternative is that only the person's own devices add a new device while one of them is online. It takes no exception, and leaves the person with one device waiting. The hub cannot check the claim well enough today: its tables show that a device has no leaf in a group, not that the caller left it out on purpose. One package, the last-resort one too, starts any number of groups, so an account that starts 10 groups an hour without a device could take one more package of it for each. Until this is decided there is no exception, which is enough for direct chats: each friend adds the device to one. A replacement group (section 8.10) uses the same two.

14. **Two direct chats of the same two people.** Both can create one at the same moment, or a person can start a second. Recommendation: the hub keeps at most one open direct chat per pair and answers the second creation with the id of the first. The alternative is to allow both and let the app show them as one, which needs no rule at the hub and splits the history. For the replacement of a direct chat this is settled: the hub takes one, and the second device waits for it (section 8.10).

## 18. Changes this needs in other protocols

These are changes in other protocol documents that this document assumes but does not make. Each is a task for a separate change.

1. **Storage protocol, section 7.1.** Done: media type code 32 for `application/octet-stream`.

2. **Storage protocol, section 10.4.** Done: the reference of the lease of an attachment is its content id. Rejected alternative: the group id, which would tell a provider which attachments belong to one conversation, and section 3 rules that out.

3. **Moderation protocol, section 5.** Done: `delist_media` works without a manifest, for the photo of a reported message. Rejected alternative: a manifest for each attachment, which would tell the hub what a sealed file is before anybody reports it.

4. **`crates/ws-crypto`: keyed BLAKE3.** Done: `keyed_hash`, for the franking commitment.

5. **Moderation protocol, section 1.3.** Done: a member of a replacement counts as a member of the conversation that it replaced (section 12.3).

## 19. The order of building

Each step is small enough for one change and states what it needs from the ones before it.

1. **The MLS key and its certificate.** Done. The MLS key certificate (type 19) is in `crates/ws-protocol`, with parsing, verification and test vectors. `ws-crypto::SigningContext::new` refuses the empty context, and `SigningContext::mls()` gives it.

2. **MLS key certificate in `ws-mls`.** Done. `new_mls_identity` generates an MLS signing key and certifies it with a device key. The certificate travels in a leaf node extension of type `0xF001`. `verify_leaf` checks the credential and certificate on one leaf; `verify_all_leaves` checks every leaf of a group; `verify_staged_commit_leaves` checks a commit before the merge, also one the device made itself: the committer and the sender of each proposal are members, each proposal is an Add or a Remove, each added leaf and the leaf in the committer's update path pass `verify_leaf` and the guard, and the committer's leaf stays with its account. `verify_leaf` also refuses a leaf encryption key that is not an ML-KEM-1024 key, and the checks of a group and of a commit such a key in a parent node, and two leaves of one device. `ensure_post_quantum` refuses a member whose capabilities lack `0xF001`. These functions refuse a leaf whose device key is revoked or not listed, as section 5.3 asks for a key package. `ws_mls::Messenger` marks such a leaf in a commit it receives and in a tree it joins (step 6). Needs: step 1.

3. **Key packages in the hub.** Done, apart from the setting named below. `crates/modules/messaging` has the routes to publish, fetch, count and delete key packages. `ws_mls::verify_key_package` runs the seven checks of section 6.1. The hub hands out one package per device that is not revoked, a regular one once and the last-resort package when no regular one is left. A block in either direction answers as nothing there. A package past its lifetime is not handed out; its row goes at the account's next publish or with the account, not on the day it expires as section 6.5 asks. The rate limits are 100 publish or delete requests per hour and 50 fetches per hour, both per account. An account gets at most 2 packages of each device of another account per day of the hub clock, and its own devices have no limit (section 6.4). Not built: the same package again for the same account and group (section 6.2), so an answer that got lost uses up one of the two of the day; the message request setting (section 7.2); and an exception to that limit for a device that joins or returns (section 17, question 13). Needs: step 2.

4. **Persistent, encrypted MLS state on the device.** Done in `crates/ws-mls`; the stores are part of step 7. `DeviceState` keeps the groups, the MLS signing key and the private keys of the key packages, those of the last-resort package included (section 6.3), sealed under a key the app holds. One operation is one atomic write, and it is on disk before the device sends or acknowledges anything. The type's documentation says what the platform's store must do, what the store still shows and what holds when an old copy comes back. Nothing detects such a copy yet: step 5 can, when the hub knows of a later acknowledgement than the device does. Needs: step 2.

5. **Delivery, commit ordering and the hub-served tree.** Needs: step 3. In two halves:

   1. **The group as the hub sees it.** Done. `ws_mls::HubGroup` holds the public state of one group and makes the checks of sections 7.8, 8.6 and 8.7 that need no database, on epoch 0, a commit with its welcome, a leave and an application message. It gives the ratchet tree with its hash, the devices of the group, and what a commit adds and removes. It is one value to store for each group. Not done: the hub does not look again at leaves that are already in the tree.
   2. **The routes and the queues.** Done: per-device queues in the hub, acknowledgement, the 30-day retention, the one-commit-per-epoch rule, blocks and direct chats on an Add, what a revocation and a deletion do to groups and queues (section 5.5), the tree for a welcome, leaving, application messages, the room of a group in a queue, and the rate limits of section 13.1, of which those for commits and for the queue count by account alone. The hub's tag (section 12.2) is part of step 6.

6. **A conversation of two.** Needs: steps 4 and 5. In two halves:

   1. **While the devices stay the same.** Done. `ws_mls::Messenger` makes a device's identity and key packages, creates a conversation with the devices of one other account and of the own one, joins from a welcome with its tree, and sends and reads text messages. It checks each leaf against the directory's answers, the tree against the welcome, the guard of section 5.4, that the group holds two accounts, and each message by section 9.2. What an operation changes comes out as one write, and the bytes to send only after it. `ws_protocol::message` holds the plaintext and the commitment (sections 9.1 to 9.3 and 12.2); it writes and reads a text, a story reply (step 10) and an attachment (step 9), and reads a deletion as a type it does not know.
   2. **When the devices change.** Done. `ws_mls::Messenger` marks a leaf by section 5.3, in a commit, in a tree it joins, and after the notice of a revoked device or a deleted account (section 5.5), and sends nothing until the leaf is gone. `change` makes the commit that removes the marked leaves and adds the devices whose key packages it gets (section 7.7), or the leave that a person asked for with `leave` (section 7.8). `request` gives the bytes to send, the same ones after a restart, and `answered` takes the hub's answer. Of two commits for one epoch the one in the queue counts, and the other is made again. `devices` says who is in the conversation, so that the app can compare it with the directory. A device that lost its place keeps its leaf; `change` takes a new package of it and replaces the leaf, and `join` replaces what the device had of the group (section 7.7). A person's only device that was revoked comes back only if the other account is online, or by a replacement (section 8.10).

   The hub's tag (section 12.2) is built in the hub: it tags every application message it takes and hands the tag out with the queue entry, the franking key and those before it are settings of `ws-api`, and `FrankingKeys` there makes the check of section 12.4 for a report (step 12). A device keeps with each message it receives what a report needs: `Messages` of `packages/crypto` stores it in the sealed row of the message, on the web and on phones.

7. **The app's messaging core.** Needs: step 6. In two halves:

   1. **The client.** Done. `Messages` in `packages/crypto` runs the messenger through `ws-ffi` on the web, where it is a WebAssembly module that loads with the first conversation, and on phones: it publishes key packages, reads the queue, starts and ends conversations, sends and reads text, and follows the devices that the directory lists. Its README says where the state and its key are, what two tabs do, and what a sign-out erases. A device that lost its place in a conversation asks to be added again, and the devices of the members do that (section 7.7); until then what somebody writes there shows as sent. A block between the two ends nothing (section 7.2): the hub takes no message until an unblock.
   2. **The screens.** Done, for text between two people, behind the constant `MESSAGES_OFFERED` of the app, which stays off until the owner opens messages. `apps/mobile/README.md` says what a person sees, how often the app reads its queue, and what it says of a message the hub took or did not take. The hub can wake a device for a message (`crates/modules/notifications/README.md`).

8. **Groups.** Groups of three or more, up to 100 leaves. Needs: step 6. In parts:

   1. **The core and the hub.** Done. `ws_mls::Messenger` starts a group with several accounts, joins one, and makes the commits that bring an account in (`invite`) and take one out (`expel`), and the message with the group's name. The hub keeps the founder and who left, and refuses by sections 7.4 and 7.6.
   2. **The client.** Done. `Messages` in `packages/crypto` starts and changes groups, tells the members the name again after somebody came, and keeps the rules for blocks of section 7.2.
   3. **The screens.** Done, behind the constant of step 7.
   4. **The way out of a broken group** (sections 7.7, 8.9 and 8.10). In parts, each needs the ones before it: `lost` and `waiting` in the hub, done (`crates/modules/messaging/README.md`); a lost device comes back, done in the client (`packages/crypto/README.md`), and the core needed no change. The creation that names the group it replaces, the end of the old group, and reports and attachments across a replacement, in the hub: done. The notice to whom it leaves out, and whose commit a device refused (section 8.9): done in the client. Starting, following and asking: done in the client (`packages/crypto/README.md`) and in the app, behind the constant of step 7 (`apps/mobile/README.md`). The extensions of the backup index (section 11.3): done in the core, in the client and in the app.
   5. **The thread of a collaboration** (section 7.9). Done in the hub, in the client core and in the app, behind the switches for messages and for working together.

9. **Attachments.** Photos. Needs: step 6. In parts: the grant, the leases and their end in the hub, done (`crates/modules/media/README.md`, "Attachments of private messages"); the seal, the reference and the upload in the client, done (`ws_protocol::message`, `Messages.sendPhoto`, `uploadPhotos` and `openPhoto`); the photo in the app, in direct chats and groups, done (`apps/mobile/README.md`); a reported message with a photo in the hub, done (section 18, item 3, and `crates/modules/moderation/README.md`, "The photo of a message"), and in the report form, the staff app and the statement, done (`apps/admin/README.md`).

10. **Story replies.** Done, in `ws_protocol::message`, `Messages.send` and the story viewer of the app, behind the constant of step 7. Needs: step 7.

11. **Backups.** Needs: step 7. In parts: the backup key, its statement and the hub's routes for it (section 11.2), done; the format of the index and the parts (sections 11.3 and 11.4), done in `ws_protocol::backup`; the hub's storage of them (section 11.5), done; the backup in the client, done in `packages/crypto/src/messageBackup.ts`; the restore, done in `packages/crypto/src/messageRestore.ts`; what a replaced phrase does, done in `packages/crypto/src/backupPhrase.ts`; the question, the settings, the backup before a sign-out and the restore in the app, done (`apps/mobile/README.md`).

12. **Reports.** Needs: step 6. In parts: the evidence on the device, done with step 6; the report and its case in the hub, done (moderation sections 1.3 and 3.8); the decision on it with a warning, a suspension or a closed account, and what the reported person reads of it, done (moderation sections 4, 6 and 8); the pages for staff, done (`apps/admin/README.md`); the pages for the reporter and for the person who is warned, done (`apps/mobile/README.md`). Known limit: whoever left a group, or was taken out of it, can no longer report its messages (section 12.3). `MESSAGES_OFFERED` can go once the owner opens messages.

13. **Multi-device join.** A new device joining all conversations of its account. Needs: step 8. Done, as far as the members' devices compare each group with the directory at their start and once an hour, and add who is missing. A device that lost its place comes back by the first two parts of step 8.4. Not built: the exception to the fetch limit for a person in many groups (section 17, question 13).

14. **Hardening.** Rate limit tuning, the external crypto review. Needs: all previous steps.
