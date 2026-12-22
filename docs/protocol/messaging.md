# Whitespace messaging protocol, version 1

Status: draft, 2026-12-22. No reference implementation beyond the spike in `crates/ws-mls`.

This document defines how devices exchange end-to-end encrypted messages through the hub: the MLS groups that carry conversations, the keys and credentials that bind MLS to the identity protocol, the delivery of ciphertext, the plaintext format inside application messages, encrypted attachments, backups and reporting abuse. It is written so that anyone can build a client or a hub from this text alone, under any licence, without our code.

It does not cover the HTTP API that moves ciphertext between the app and the hub. The identity protocol, `docs/protocol/identity.md`, defines accounts, device keys and signed requests. The storage protocol, `docs/protocol/storage.md`, defines content addressing, manifests and grants. Decision 0002, `docs/decisions/0002-mls.md`, records the spike that proved OpenMLS runs the required suite end to end.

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
3. Messages are MLS application messages. The plaintext inside them follows a format this document defines: text, a reply to a story, an attachment reference, or an extension.
4. Commits that change the group (adding or removing members and devices, updating keys) go through the hub, which enforces one commit per epoch.
5. Attachments are encrypted on the device with a random key, stored through the storage protocol as ordinary content-addressed objects, and referenced in the plaintext by their content id and key.
6. The hub queues ciphertext per device and delivers it when the device connects.

## 3. Roles and what each learns

### Account holder

A person with an account. Through their devices, they hold MLS group state, encryption keys and plaintext. They choose whom to message and what to say.

### Device

One installation of the app, signed in to one account. It holds its own MLS signing key, the MLS group state of every conversation its account belongs to, and the plaintext of messages it has sent and received. A device is trusted to act for the account while its MLS key certificate and its device key certificate are both valid and not revoked.

What one device of an account learns about the account's other devices: it sees their MLS signing keys in the group's leaf nodes. It knows they belong to the same account because the credential of each leaf names the account (section 5). It does not learn which physical device each leaf is, beyond what the hub's key package directory reveals (section 6).

### Hub

The hub is the MLS delivery service (RFC 9420, section 2.4) and the directory of key packages. It is not a member of any group.

What the hub knows:

- Which accounts belong to a conversation, and how many devices each has in the group.
- The sizes and times of every ciphertext, commit and welcome it delivers.
- Which device sent each message, commit or proposal, from the sender's authentication in the delivery request (identity section 10).
- Key packages: one MLS signing key per device, the account it belongs to, and the device key that certified it (section 6).
- The ratchet tree of each group, which lists the MLS signing keys and credentials of every leaf (section 8.5).

What the hub never holds:

- Plaintext of any message.
- Group secrets: the epoch secret, the application secret, the encryption keys that protect application messages.
- The content of attachments (the hub stores ciphertext blobs whose keys it does not have).

The plan's sentence is the bound: "The server stores and forwards ciphertext. It knows who belongs to a conversation, and not what they say."

### Metadata the hub sees and what could reduce it

The hub knows group membership because it routes ciphertext. Hiding membership would need a scheme in which the hub cannot tell which group a message belongs to, such as a PIR-based delivery service. That is a research topic and outside this version.

The hub knows which device sent each ciphertext because delivery uses signed requests (identity section 10). An anonymous submission channel would remove that link, but the MLS framing already carries the sender's leaf index, which the hub can read from the unencrypted part of the MLS message (RFC 9420, section 6.3.1). Removing both needs padding and a mixnet or similar relay, with costs in latency and complexity that this version does not take on.

Decision: this version accepts the metadata the hub sees. The plan's bound holds: the hub knows membership and not content. Reducing metadata is future work, with its own protocol version.

### Storage provider

A storage provider that holds an encrypted attachment learns its size, its content id and the IP addresses of uploaders and downloaders. It cannot read the attachment, because the decryption key travels only inside the MLS group. It cannot tell which conversation an attachment belongs to.

## 4. Threats

### A network attacker

The protocol makes no security property depend on TLS. An attacker who can read and change all traffic cannot:

- read any message. MLS application messages are encrypted under keys derived from secrets that never travel on the wire.
- forge a message, a commit or a proposal. Each is authenticated by the sender's MLS signing key within the group.
- add a device to a group without a valid key package signed by an MLS key that a valid device key certified for a real account.
- replay a delivered ciphertext. The hub accepts each ciphertext once (identity section 11), and MLS uses nonces that do not repeat within an epoch.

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

The owner revokes the stolen device's key through the identity protocol. Each group the device belongs to processes the revocation: a remaining device of the owner, or the hub on behalf of any member that notices, issues a remove commit for the stolen device's leaves. Section 7.6 defines this.

### A malicious hub

It cannot:

- read any message or attachment. It holds only ciphertext and never the group secrets.
- forge a message or a commit. Each is signed by an MLS key the hub does not hold.
- silently add a device of its own to a group. Every add commit carries a key package whose MLS key certificate chains to a device key that chains to an account's root key. Members verify this chain on every add (section 5.3). A hub that fabricates a key package fails this check, unless it also controls the identity directory for the account it impersonates (identity section 4).

It can:

- refuse to deliver ciphertext, effectively blocking a conversation.
- delay or reorder messages within the delivery queue.
- drop a remove commit, so a removed member stays in the group longer. Members detect this when the epoch does not advance as expected (section 8.1). A member that sees a stale epoch SHOULD re-issue the remove.
- withhold a welcome, so a new device cannot join a conversation.
- serve a stale ratchet tree to a joiner. The joiner verifies the tree against the group's tree hash in the welcome (section 8.5), so a stale or altered tree fails verification.
- learn the membership and traffic patterns of every conversation.
- drain key packages of an account by fetching them without using them. Rate limits on key package requests bound this (section 6.4).

Members SHOULD check that the group state advances as they expect: a commit they issued should produce the next epoch, and a member they asked to remove should disappear. If the hub suppresses a commit, the member re-issues it.

### Forward secrecy and post-compromise security

MLS provides forward secrecy: each application message uses a one-time key derived from the sender's ratchet, and each epoch derives new secrets from the previous ones. Once a device deletes an old epoch's keys, messages encrypted under them cannot be read even if the device is later compromised.

MLS provides post-compromise security: after a compromised device is removed and the remaining members commit, the new epoch's secrets are unknown to the attacker, because they depend on a fresh key exchange the attacker cannot influence.

Both properties hold only when devices update their keys and when compromised devices are promptly removed. This document does not mandate an update interval; a later version may set one.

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

Type code 19 and the context string are reserved by identity section 6. The payload:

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

Verifying an MLS key certificate. The verifier knows the account it expects and has that account's device keys from the directory. It MUST:

1. Verify the envelope by storage section 6.2 as structure type 19, with the device key. A key or signature that is not ML-DSA-65 gives `unsupported_algorithm`, another signer `wrong_signer`, a failed signature `bad_signature`.
2. Parse the payload as above.
3. Account differs from the expected account: `wrong_account`.
4. Issued at more than 300 seconds after the verifier's current time: `not_yet_valid`.
5. The device key that signed the certificate is not revoked. Use the directory's key standing, as identity section 8 requires.

The chain is: root key certifies device key (identity section 8), device key certifies MLS key (this section). A verifier that trusts the root key for the account can trust the MLS key for it.

An MLS key certificate does not expire, as device certificates do not (identity section 8). It stops counting when the device key that signed it is revoked.

### 5.3 The MLS credential

Each device's MLS leaf carries a basic credential whose identity is the account id (16 bytes). The credential is paired with the MLS signing key.

When a member processes an add commit or a welcome, it MUST verify the new leaf's credential:

1. The credential is a basic credential. Any other type: refuse the commit.
2. The identity is 16 bytes. Otherwise: refuse.
3. The account has a device key whose key id matches the signer of the MLS key certificate the new member presents. The key is not revoked at the time of verification.
4. The MLS key certificate verifies as section 5.2 says, for the account the identity names and the MLS signing key the leaf carries.

The MLS key certificate travels alongside the key package (section 6.1) and is included in the welcome for a joiner to verify.

### 5.4 The post-quantum guard

Every device MUST run `ensure_post_quantum` (decision 0002) on the group after every merged commit. The check ensures:

- The group suite is `0x0022` and purely post-quantum.
- No external senders.
- Every member's signature key is ML-DSA-87.
- Every member's credential is basic.
- Every member advertises only post-quantum suites.

A member that fails the guard MUST leave the group and warn the user.

### 5.5 Revoked devices and deleted accounts

When the hub records a device key revocation (identity section 9), every MLS key certificate that device key signed stops being valid. Any group the device belongs to should remove its leaves:

- The hub SHOULD refuse to deliver ciphertext from a device whose device key is revoked.
- A remaining device of the same account SHOULD issue a remove commit for the revoked device's leaf in every group they share.
- If no device of the same account remains, any other member's device MAY issue the remove.
- The hub MAY issue a remove proposal (not a commit) for the revoked device's leaves, which any member can then commit.

Decision: the hub issues remove proposals for revoked devices, not commits. Issuing a commit would require the hub to hold MLS group state and signing keys, making it a group member. The hub as an external sender is forbidden by the post-quantum guard. Rejected alternative: the hub as an external sender. It would need an ML-DSA-87 key in the group context, and `ensure_post_quantum` refuses external senders because their credentials are not checked by OpenMLS (decision 0002).

When the hub deletes an account (identity section 9.5), it removes every device of that account from every group by issuing remove proposals. The hub deletes the account's key packages, queued ciphertext and group memberships.

## 6. Key packages

A key package is what another device fetches to add a device to a group (RFC 9420, section 10). The hub stores key packages and serves them on request.

### 6.1 Publishing

A device publishes key packages to the hub in a signed request (identity section 10). Each key package is an MLS KeyPackage for the suite, generated by the device's MLS signing key, with the capabilities of `ws_mls::capabilities` (decision 0002): only the suite `0x0022` and basic credentials.

Alongside each key package, the device sends its MLS key certificate (section 5.2). The hub stores the certificate with the key package and serves both together.

The hub MUST verify each key package:

1. The key package is well-formed MLS for the suite.
2. The MLS signing key in the key package's leaf matches the MLS key in the certificate.
3. The certificate verifies as section 5.2 says, with the device key that the directory lists for the account the request names.
4. The device key that signed the certificate is not revoked.

The hub stores the key package, indexed by the account, and marks it as belonging to the device that published it.

### 6.2 Fetching

A device that wants to add an account to a group fetches one key package per device of that account from the hub, in a signed request. The hub serves one key package per device and marks each served package as consumed. A consumed package is not served again.

What a requester learns: the number of devices the account has, one MLS signing key per device, and the account the key belongs to. It does not learn the device key ids, only the MLS keys and their certificates. The number of devices is new information the requester gains, but it already learns the same from the group tree once the account joins.

### 6.3 The last-resort package

Each device MUST keep one last-resort key package at the hub at all times. A last-resort package has the MLS KeyPackageTBS lifetime extension set to the maximum and is never consumed. The hub serves it only when every regular package for the device is gone. The last-resort package avoids the case where a device cannot be added because all its packages were used. It weakens forward secrecy for the add: the init key does not change between uses. The device SHOULD publish fresh regular packages before the last-resort is needed.

Decision: each device keeps at least 10 regular key packages at the hub and one last-resort package. 10 is enough for a device to be added to 10 conversations before it needs to publish more. The app publishes fresh packages whenever the hub reports that fewer than 5 remain.

Rejected alternative: 100 packages. Key packages for the suite are about 15 KB each (decision 0002, answer 6). 100 packages is 1.5 MB of storage per device, and most accounts will not join 100 groups between app starts.

### 6.4 Rate limits and package draining

An account that fetches key packages of another account is rate-limited by the hub (section 13). The limit bounds how fast one account can drain another's packages. The hub SHOULD also limit how many key packages one account can fetch for the same target account in a time window.

Decision: the hub allows at most 50 key package fetches per source account per hour, and at most 10 fetches for the same target account per source account per day. These limits are the hub's and can be tuned.

Rejected alternative: no rate limit. A hostile account could drain every package of a target, forcing the target onto its last-resort package and weakening forward secrecy.

### 6.5 Lifetime

A regular key package is valid for 7 days from publication. After that the hub deletes it. The device publishes fresh packages on each app start and whenever the hub reports a low count. The last-resort package has no expiry but SHOULD be replaced monthly by the device to limit the window of a compromised init key.

## 7. Conversations

### 7.1 Direct chats and groups

Both direct chats (two accounts) and groups (three or more accounts) are MLS groups. A direct chat is an MLS group with two members, each with one or more devices. The protocol treats them the same, with one difference: a direct chat does not allow adding a third account (section 7.5).

Decision: a direct chat is a two-member MLS group, not a special protocol. This keeps one code path for encryption, delivery and state. Rejected alternative: a separate ratchet for direct chats. It would duplicate the protocol for no gain, since MLS handles two members as a case of its general design.

### 7.2 Who may create a conversation

Any account may create a direct chat with any account that has not blocked it. Any account may create a group and add any accounts that have not blocked it.

A blocked account MUST NOT be able to open a conversation with the blocker or add the blocker to a group. The hub enforces this:

- When a device fetches key packages to start a conversation or add a member, the hub checks the block list.
- If the target has blocked the requester, the hub refuses with `blocked`.
- If the requester has blocked the target, the hub allows the fetch (the requester chose to reach out despite their own block, which the app may prevent in the UI but the hub does not enforce).

Decision: message requests from strangers. A person can set who may start a conversation with them: anyone, accounts they follow, or nobody (which allows only conversations started by the person). The default is anyone. The hub checks this setting alongside blocks when serving key packages. A group invitation from a stranger is treated the same way.

Rejected alternative: no setting, anyone can message anyone. This would make the platform usable for harassment through direct messages.

### 7.3 Creating a conversation

1. The creating device generates a fresh MLS group with the suite and its own leaf.
2. It fetches key packages for every device of every account to add.
3. It issues an add commit for each device, or a single commit that adds all devices at once (RFC 9420 allows both).
4. It sends the commit to the hub. The hub verifies and delivers the welcome to each added device.
5. Each added device processes the welcome, verifies every credential in the tree (section 5.3), runs the post-quantum guard (section 5.4) and stores the group.

The group id is chosen by the creating device. It MUST be 32 bytes from a secure random source, so that group ids do not collide and do not reveal the creator.

### 7.4 Adding a member

A device of an existing member fetches key packages for the new account's devices and issues an add commit. Every member processes the commit, verifies the new leaves' credentials and runs the guard. The hub delivers the welcome to the new devices.

A device MUST NOT add a device whose MLS key certificate does not verify (section 5.2) or whose account is blocked by any current member. The hub rejects the commit if the add violates a block.

### 7.5 Groups and size limits

Decision: the maximum group size is 100 members (accounts). At 100 members the welcome is about 900 KB (decision 0002, answer 6), which is the practical bound on mobile networks. The hub refuses a commit that would take a group past 100 members.

A direct chat (section 7.1) is a group that was created with two members and has never had a third. The hub marks it as a direct chat and refuses any add commit that would bring it above two members. This is a hub rule, not an MLS rule.

Rejected alternative: 50 members. 100 is what the spike measured, and welcome size grows linearly. Groups of 50 to 100 are uncommon enough that the larger welcomes are acceptable.

### 7.6 Removing a member

A device of a member issues a remove commit for one or more leaves. After the commit, the removed leaves' devices can no longer decrypt new messages.

Removing an account means removing all its leaves. A device that removes an account SHOULD remove every leaf of that account in one commit.

After a device key revocation:

1. The hub issues a remove proposal for each leaf of the revoked device (section 5.5).
2. Any member's device may commit the proposal.
3. If no member commits within a timeout the hub chooses, the hub MAY drop messages for the revoked device's queue.

### 7.7 A person's new device joining their conversations

When a person signs in on a new device:

1. The new device generates its MLS signing key, certifies it, and publishes key packages (sections 5.1, 5.2, 6.1).
2. An existing device of the same account fetches a key package for the new device and issues an add commit in every group the account belongs to.
3. The hub delivers the welcome for each group to the new device.
4. The new device processes each welcome, verifies credentials and the guard, and receives the group state.

The new device cannot read messages sent before it joined. MLS forward secrecy means the keys of earlier epochs are not available to the new device.

Decision: only an existing device of the same account adds the new device. The hub could list the groups the account belongs to, but issuing the add commit requires the group state, which only a device that is already a member holds. Rejected alternative: the hub adds the new device as an external sender, which the guard forbids.

### 7.8 Leaving

A device that leaves a conversation issues a remove commit for its own leaf (or proposal, which another member commits). If the last device of an account leaves, the account is no longer a member.

## 8. Delivery

### 8.1 One commit per epoch

The hub enforces that exactly one commit is accepted per epoch of a group. This is the ordering rule of RFC 9420, section 13.

When the hub receives a commit:

1. It checks that the sender is a member of the group (from its record of the group's membership, or from the ratchet tree it holds).
2. It checks that the commit's epoch matches the group's current epoch.
3. In one atomic step, it records the commit as the transition to the next epoch.

If two commits arrive for the same epoch, the hub accepts the first and refuses the second with `epoch_conflict`. The losing device MUST:

1. Fetch the winning commit from the hub.
2. Process it to reach the new epoch.
3. Re-create its own commit on the new epoch if the operation is still needed.

Decision: the hub is the arbiter of commit ordering. This is the standard approach for MLS delivery services. Rejected alternative: a consensus protocol among members. It adds latency and complexity for no gain when a single hub serves the group.

### 8.2 Message delivery

The hub maintains a queue per device. When it receives a ciphertext (an MLS application message, a commit or a welcome), it places a copy in the queue of each recipient device.

A device fetches its queue with a signed request. The hub delivers messages in the order it received them and marks each as delivered when the device acknowledges it.

Acknowledgement: the device sends an acknowledgement for each message it successfully processed. The hub removes acknowledged messages from the queue.

### 8.3 Retention

The hub keeps undelivered ciphertext for 30 days. After 30 days, the hub deletes the ciphertext from the device's queue. A device that was offline for more than 30 days loses messages sent during the gap.

When a device reconnects after a gap longer than 30 days:

1. It fetches what remains in its queue.
2. For each group whose epoch it cannot reach (because intermediate commits were lost), it performs an external join (RFC 9420, section 11.3) if it has a path from its current state, or it asks another device of the same account to re-add it.
3. Messages from lost epochs cannot be recovered. The app tells the user that some messages were missed.

Decision: 30 days. This balances storage cost against the common case of a device offline for a holiday. Rejected alternative: 7 days, which would lose messages for anyone who leaves a secondary device at home for a week. The hub's rate limit on queue size per device (section 13) bounds the storage.

### 8.4 Welcomes

A welcome is delivered to the device it is addressed to, identified by the key package's leaf. The hub does not place the welcome in a general queue: it routes it to the specific device. The device processes the welcome to join the group.

### 8.5 The ratchet tree

Decision: the hub serves the ratchet tree instead of including it in the welcome (decision 0002, item 5). The welcome carries only the group info and the path secrets, and the joiner fetches the ratchet tree from the hub separately.

The hub stores the ratchet tree of each group and updates it after each commit. When a device fetches the tree, it verifies it by checking the tree hash against the tree hash in the group info from the welcome (RFC 9420, section 7.8). A tree that does not match the hash is refused.

This saves bandwidth on welcomes. At 100 members, the ratchet tree is about 895 KB (decision 0002, answer 6). Including it in the welcome would make each welcome nearly 1 MB. With the tree served separately, the welcome shrinks to the group info and path secrets, and the tree is fetched once.

Rejected alternative: tree in the welcome. Simpler, but prohibitively large for groups above 20 members on mobile networks.

### 8.6 What the hub checks on a message

The hub does not decrypt messages. For each ciphertext it receives, it checks:

1. The sender's device key is a certified, non-revoked key of the account, through a signed delivery request (identity section 10).
2. The sender's device is a member of the group, by checking its membership record or the ratchet tree.
3. The epoch in the unencrypted MLS framing matches the group's current epoch. The hub refuses a ciphertext for a past epoch with `stale_epoch` and for a future epoch with `future_epoch`.
4. The ciphertext size is within the limit (section 13).

The hub does not check the content, the sender's leaf index (which is inside the encrypted part for application messages in the sender data), or the MLS signature (which requires the group secrets to find the sender). These are checked by the recipient device after decryption.

## 9. Messages

### 9.1 The plaintext format

The plaintext inside an MLS application message follows a format this document defines. It is a byte sequence:

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| type | `u8` | the message type |
| body | varies | depends on the type |
| extensions | extension list | storage section 6.6 |

Message types:

| Code | Type | Body |
|---|---|---|
| 1 | text | a text message |
| 2 | story reply | a reply to a story |
| 3 | attachment | an attachment reference |

Code 0 is invalid. Other codes are unknown in version 1. A device that receives an unknown type MUST keep the message and show a fallback ("this message is not supported by your version"), so that a conversation does not lose messages when one device is older.

### 9.2 Text message (type 1)

| Field | Type | Rule |
|---|---|---|
| text length | `u16` | 1 to 65535 |
| text | `bytes[text length]` | UTF-8, by the format rule of posts section 9.1 |
| reply flag | `u8` | 0 or 1 |
| reply target | `bytes[32]`, only if reply flag is 1 | the message id of the message this replies to |

A text message follows the text rules of posts section 9.1 where they fit: valid UTF-8, NFC, the same limits on grapheme clusters and line breaks. The publish rule of posts section 9.1 does not apply, since the hub does not read the text.

The message id is the BLAKE3 hash of the plaintext bytes (the content of the MLS application message, before MLS encryption). Two devices that hold the same plaintext can compute the same id. A reply names the message it answers by this id.

### 9.3 Story reply (type 2)

The plan says a reply to a story is a direct message (plan, "Stories", "Replies and likes"). A story reply is:

| Field | Type | Rule |
|---|---|---|
| story id | `bytes[33]` | the content id of the story envelope (stories section 5) |
| text length | `u16` | 1 to 65535 |
| text | `bytes[text length]` | UTF-8, by the format rule of posts section 9.1 |

The story id names the story the reply answers. The app shows the reply in the conversation with the story creator. The comment review does not run on story replies, because the hub cannot read them (plan, "Stories", "Replies and likes").

### 9.4 Attachment reference (type 3)

| Field | Type | Rule |
|---|---|---|
| content id | `bytes[33]` | the content id of the encrypted blob (storage section 5) |
| key | `bytes[32]` | the XChaCha20-Poly1305 key that decrypts the blob |
| nonce | `bytes[24]` | the nonce used to seal the blob |
| size | `u64` | the size of the plaintext, before encryption |
| media type | `u16` | storage section 7.1 |
| text length | `u16` | 0 to 65535 |
| text | `bytes[text length]` | an optional caption, UTF-8, by the format rule of posts section 9.1 |

The key and nonce are inside the encrypted MLS application message, so only group members can decrypt the attachment. Section 10 defines how the blob is created and stored.

### 9.5 Deletion

**Delete for oneself.** A device marks a message as deleted in its local state. The hub is not involved. Other devices of the same account do not learn of the deletion unless a sync mechanism carries it (section 11).

**Delete for everyone.** A device sends a control message (a message of type 128, reserved for control) naming the message id of the message to delete. Every recipient device that holds the message marks it as deleted and stops showing it.

| Field | Type | Rule |
|---|---|---|
| message id | `bytes[32]` | the id of the message to delete |

What "delete for everyone" can and cannot promise:

- It can remove the message from every device that processes the control message in time.
- It cannot remove it from a device that has already displayed and cached the message and does not process further messages (for example, a device that went offline).
- It cannot remove it from a device that made a copy outside the app.
- The hub does not learn which message was deleted, since the control message is encrypted.

## 10. Attachments

### 10.1 Encryption

The sending device encrypts an attachment before uploading it:

1. Generate a random 32-byte XChaCha20-Poly1305 key with `ws_crypto::SymmetricKey::generate`.
2. Seal the plaintext with `SymmetricKey::seal`, which draws a random 24-byte nonce and prepends it to the ciphertext. The sealed blob is nonce (24 bytes) + ciphertext + tag (16 bytes).
3. Compute the BLAKE3 hash of the sealed blob. This is the content id.
4. Upload the sealed blob through the storage protocol as an ordinary content-addressed object, using an upload grant the hub signs.
5. Send a message of type 3 (attachment reference) with the content id, the key, the nonce and the plaintext size.

The key, the nonce and the plaintext size travel only inside the MLS-encrypted application message.

### 10.2 The manifest and the grant

An attachment needs an upload grant from the hub (storage section 10). The grant names the content id, size and a media type. For an encrypted attachment, the media type is `application/octet-stream`, which is not in the media type table of storage section 7.1. It gets its own code:

Decision: media type code 32 for `application/octet-stream`, used for encrypted messaging attachments. The hub recognises this code in a grant for a messaging upload. A viewer never decodes a type-32 object as media: it decrypts it first, and the plaintext's media type is in the attachment reference.

The hub signs the grant as it does for any upload. The difference: the hub cannot scan the blob, because it is encrypted. See section 10.3.

No manifest is needed for a messaging attachment. The blob lives on a storage provider under its content id, and the attachment reference inside the conversation carries everything a recipient needs. The hub tracks the blob's lifetime through leases (section 10.4).

### 10.3 Scanning

The hub scans public media at publication (storage section 8, the publish gate). For encrypted messaging attachments, the hub cannot scan, because it cannot decrypt the blob.

Decision: the hub does not scan messaging attachments. The only content moderation path for messages is reporting (section 12). This is the same position as every other end-to-end encrypted messenger.

What this means for delisting: the hub can delist a content id (storage section 16). If a reported message contains an attachment, the reporter's forwarded message carries the decryption key, so a moderator can decrypt and view it. If the moderator decides the content is illegal, the hub can delist the content id, which makes the blob unavailable from providers that follow the hub's delist feed. However, the same blob encrypted with a different key would have a different content id, so delisting does not catch re-uploads with new keys.

### 10.4 Lifetime and deletion

The hub signs leases for a messaging attachment's blob, as it does for any object (storage section 10.4). The lease keeps the blob on the provider for as long as the conversation exists and has members.

When a conversation ends (all members leave or the group is dissolved), the hub stops renewing the leases of its attachments. The blobs expire from providers when their leases end.

When an account is deleted, the hub removes the account from its conversations. If the account was the only one in a conversation (a direct chat where the other left), the conversation ends and its attachments expire.

Decision: attachment leases last 90 days and are renewed while the conversation has members. A blob that no conversation references is not renewed and expires. 90 days matches the storage protocol's default lease period.

Rejected alternative: permanent storage of attachments. It would grow without bound and conflict with the plan's storage footprint accounting.

## 11. Backups

### 11.1 What is backed up

A backup is encrypted with a key derived from the recovery phrase (plan, "Messaging", "Backups"). MLS group state cannot be restored without breaking forward secrecy: restoring a device to an older epoch would give it keys it already deleted. A restored device therefore cannot read messages sent after the backup and before the restore.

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

where `recovery_phrase_seed` is the 32-byte seed that the recovery phrase encodes (identity section 18, question 3). `derive_key` is `ws_crypto::derive_key`, which is BLAKE3 in its key derivation mode.

The backup is sealed with `SymmetricKey::seal` (XChaCha20-Poly1305), which draws a random nonce per backup. A backup is a single sealed blob.

Decision: BLAKE3 key derivation with XChaCha20-Poly1305, the primitives `ws-crypto` already has. No new cryptographic construction. Rejected alternative: Argon2id on the recovery phrase. Argon2id is for passwords. The recovery phrase encodes a 32-byte seed with full entropy, so key stretching is unnecessary. BLAKE3 key derivation is the standard way to derive a key from a high-entropy secret.

Mark for the external crypto review: the backup key derivation and the choice of BLAKE3 over HKDF-SHA384 (which the MLS suite uses internally).

### 11.3 What a restored device can read

A device restored from a backup can read the message history the backup contains. It cannot read messages sent between the backup and the restore, because it does not hold the MLS keys for those epochs.

After restoring, the device:

1. Generates a new MLS signing key and certifies it (sections 5.1, 5.2).
2. Publishes key packages (section 6).
3. Asks an existing device of the account, or the hub, to re-add it to its conversations (section 7.7).
4. From the new epoch on, it can send and receive messages.

Attachment blobs whose leases have not expired can be re-fetched and decrypted with the keys from the backup. Blobs whose leases expired are gone, and the app tells the user.

## 12. Reporting abuse

The plan says: "The reporter's app sends the reported messages to moderation. Nothing else is readable by us." This section defines that path.

### 12.1 What MLS gives

MLS application messages are authenticated by the sender's MLS signing key within the group. A recipient can verify that a message came from a specific leaf in the group. However, MLS does not provide non-repudiation to third parties: the authentication keys are symmetric keys derived from group secrets, so anyone who holds the group secrets can produce a valid-looking message.

For the signature on the MLS framing (RFC 9420, section 6.1), the sender signs the `FramedContent` with its MLS signing key. This signature is verifiable by anyone who has the sender's MLS signing key, which all group members and the hub have from the ratchet tree. A recipient can show this signature to a third party, and the third party can verify it. However, the signature covers the `FramedContent`, which is a structure specific to the group and the epoch, so a third party also needs the group context to verify it.

### 12.2 Franking

Decision: this version uses sender-key franking, a construction where the sender includes a commitment to the plaintext in every message, and the hub stores the commitment without being able to read the message. When a report is filed, the reporter reveals the message and the opening, and the moderator checks the commitment against the hub's stored copy.

The construction:

1. For every application message, the sending device computes a frank: `BLAKE3(message_plaintext)`, 32 bytes.
2. The frank is included in the MLS `FramedContent`'s `authenticated_data` field (RFC 9420, section 6.3.1), which is not encrypted. The hub stores it alongside the ciphertext.
3. When a user reports a message, the app sends to the moderation endpoint:
   - The plaintext of the reported message.
   - The group id, the epoch and the content id within the epoch that identify the ciphertext.
   - The sender's account id and the sender's MLS signing key (from the leaf at the time of the message).
4. The moderator (a person, as the moderation protocol says) verifies:
   - `BLAKE3(reported_plaintext)` equals the frank the hub stored for that ciphertext.
   - The frank was part of the `authenticated_data` that all recipients received with the ciphertext.

This proves that the plaintext matches what the hub delivered. It does not prove that the sender intended to send it (a compromised device could have sent it), but it proves that the hub delivered exactly this content to every member of the group at that epoch.

Decision: BLAKE3 as the franking hash, since the protocol already uses BLAKE3 for content addressing and the repository has it. Rejected alternative: HMAC-SHA384 keyed by the epoch secret. It would tie the frank to the MLS key schedule and require the reporter to reveal an epoch secret to the moderator, which would let the moderator decrypt other messages of that epoch.

Mark for the external crypto review: the franking scheme and whether BLAKE3 as a plain hash gives the properties a franking construction needs (binding: given a frank, it is infeasible to find two plaintexts that produce it).

### 12.3 What the report discloses

A report of a message discloses:

- The plaintext of the reported message(s), including attachment decryption keys if any.
- The group id, epoch and content id of each message.
- The sender's account id.
- The sender's MLS signing key at the time of the message.

It does not disclose:

- Other messages in the conversation.
- The group's secrets or other members' keys.
- Other members' identities, unless they appear in the reported message text.

The reporter chooses which messages to include. A single report can include several messages for context, as the moderation protocol allows.

### 12.4 What the reported person is told

As the moderation protocol (`docs/protocol/moderation.md`) says:

- The reported person receives a statement of reasons if the moderator decides to remove content or restrict the account.
- The statement says what was decided, the facts, the ground and how to contest it.
- The statement does not say who reported, as moderation section 6 specifies.
- The reported person does not learn the identity of the reporter from the protocol.

For a message, "removing content" means the hub can delist attachments by content id and can suspend or close the reported account. The hub cannot delete the message from other members' devices, since it cannot decrypt or identify specific messages in their queues. The hub can drop the ciphertext from its queues.

## 13. Limits and abuse

### 13.1 Rate limits

| Action | Limit |
|---|---|
| Sending messages (application messages) | 60 per minute per account per group, 300 per minute per account across all groups |
| Sending commits | 10 per minute per account per group |
| Publishing key packages | 100 per hour per device |
| Fetching key packages | 50 per hour per account; 10 per day per source account per target account |
| Queue fetch (pulling messages) | 120 per minute per device |
| Creating groups | 10 per hour per account |

These are the hub's limits. They are enforced per signed request, so the hub ties each to the account or device.

### 13.2 Size limits

| Item | Limit |
|---|---|
| MLS application message ciphertext | 256 KiB |
| MLS commit | 1 MiB (a commit that adds 100 devices carries 100 key packages of about 15 KB each) |
| MLS welcome | 256 KiB (the tree is served separately, section 8.5) |
| Plaintext text message | 10000 bytes of UTF-8, 2000 grapheme clusters |
| Attachment blob (encrypted) | 100 MiB |
| Queue per device | 10000 messages, or 100 MiB of ciphertext, whichever is reached first |

### 13.3 What a hostile member can do to a group

**Commit floods.** A member that sends many commits forces other members to process them. The hub's rate limit on commits (10 per minute per account per group) bounds this. A member that exceeds the limit has commits refused.

**Forks.** Two members that issue commits for the same epoch create a fork. The hub's one-commit-per-epoch rule (section 8.1) prevents forks: the second commit is refused. A hostile member that constantly races other members' commits causes the others to retry, but the rate limit on commits bounds the disruption.

**Huge trees.** A hostile member that adds many devices (each with its own leaf) grows the tree. The hub enforces the group size limit of 100 members (section 7.5). The number of devices per account is bounded by the hub at 10 (section 13.4), so the tree has at most 1000 leaves.

**Spam messages.** A member that sends many messages fills other members' queues. The rate limit on messages (60 per minute per group) bounds this. Members can also leave the group.

### 13.4 Devices per account

Decision: the hub allows at most 10 devices per account for messaging. Each device has its own leaf in every group, so more devices mean larger trees and more ciphertext copies. 10 covers a phone, a tablet, a computer and several older devices that have not signed out. The hub refuses key package publications from an 11th device.

Rejected alternative: unlimited devices. A hostile account could add hundreds of devices to inflate tree sizes and multiply delivery costs.

### 13.5 What a hostile hub can do and how members detect it

| Attack | Detection |
|---|---|
| Drop a message | The recipient never receives it. No detection by the protocol alone. The sender can ask the recipient out of band. |
| Delay a message | The recipient sees a late timestamp. No detection from the timestamp alone, since clocks differ. |
| Reorder messages | The recipient sees messages out of epoch order. MLS epoch numbers make reordering within an epoch ambiguous, but across epochs detectable. |
| Hide a member's removal | The removed member stays in the tree. Other members see the member's leaf in the ratchet tree and can compare with what they expect. A member that issued a remove and does not see the epoch advance SHOULD re-issue it. |
| Add a device of its own | The added device's MLS key certificate must chain to a valid device key and account. Members verify this on every add (section 5.3). A hub that fabricates the chain is detected unless it also controls the identity directory for that account. |

## 14. Versioning and extension

The plaintext format has its own version byte (section 9.1). Unknown message types are kept and shown as a fallback. Unknown extensions of the plaintext are kept and ignored if optional, and refuse the message if critical.

The MLS layer follows RFC 9420's own versioning and negotiation. The suite is fixed for all groups.

A change of the suite requires a ReInit proposal (RFC 9420, section 12.1.5) to start a new group with the new suite. Decision 0002, answer 8, discusses this path. This version builds only the one suite.

What each kind of change needs:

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
| `unknown_version` | A plaintext version the implementation does not know |
| `unknown_critical_extension` | A critical extension of unknown type |
| `unsupported_algorithm` | An MLS key certificate whose MLS key is not ML-DSA-87, or a key package for a suite other than `0x0022` |
| `wrong_structure_type` | An MLS key certificate envelope of another type |
| `wrong_signer` | An MLS key certificate signed by a key that is not a device key of the expected account, or a revoked device key |
| `bad_signature` | A signature that does not verify |
| `wrong_account` | An MLS key certificate or credential that names another account |
| `not_yet_valid` | A certificate time more than 300 seconds in the future |
| `blocked` | The target account has blocked the requester |
| `epoch_conflict` | A commit for an epoch the hub has already advanced past |
| `stale_epoch` | A message for an epoch older than the group's current epoch |
| `future_epoch` | A message for an epoch the group has not reached |
| `group_full` | A commit that would take the group past 100 members |
| `not_a_member` | The sender is not a member of the group |
| `queue_full` | The device's delivery queue has reached its limit |

## 16. Test vectors to produce

No test vectors exist yet. The following vectors are needed before version 1 is frozen:

1. MLS key certificate: signing, parsing and verification, with the same structure as the identity vectors. Good and bad cases: wrong algorithm, wrong account, revoked device key, expired.
2. Plaintext format: encoding and decoding of each message type, including unknown types and extensions.
3. Attachment encryption: encrypt, compute content id, decrypt, with known key and nonce.
4. Franking: compute frank, verify frank, mismatched frank.
5. Backup key derivation: derive from a known recovery phrase seed, seal and open.
6. The MLS-level group tests from `crates/ws-mls/tests/` extended with credential verification and the post-quantum guard across the full flow.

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

9. **Multi-device sync of local state.** When a person deletes a message on one device, the other devices do not learn of it (section 9.5). Syncing local state across devices without the hub is an open design question. Recommendation: carry local deletions and read state as encrypted control messages inside the MLS group, addressed to the account's own devices.

10. **Message retention policy.** Whether an account can set a timer that deletes messages from all devices after a period. This is a feature question. Recommendation: leave for a later version. The protocol supports it as a control message type.

## 18. Changes this needs in other protocols

These are changes in other protocol documents that this document assumes but does not make. Each is a task for a separate change.

1. **Identity protocol, section 6.** Type code 19 and the context string `whitespace/identity/v1/messaging-key-certificate` are already reserved. The identity protocol must add the MLS key certificate structure definition from section 5.2 of this document, or reference this document for it.

2. **Identity protocol, `ws-crypto`.** Every non-MLS purpose MUST use a nonempty FIPS 204 context string. `SigningContext::new` currently accepts the empty context. It should refuse it, and a new constructor (such as `SigningContext::mls()`) should produce the empty context exclusively for MLS signing. Decision 0002, answer 7, already says this.

3. **Storage protocol, section 7.1.** Media type code 32 for `application/octet-stream` is not in the current table. The storage protocol must add it, or define a range for protocol extensions.

4. **Storage protocol, section 6.5.** The structure types table should note that codes 80 to 95 are reserved for the messaging protocol, alongside the ranges for identity, posts, directory and comments.

5. **Identity protocol, section 7.3.** The structure types and context strings table should include code 19 with its full definition, once the MLS key certificate is finalized.

## 19. The order of building

Each step is small enough for one change and states what it needs from the ones before it.

1. **The MLS key and its certificate.** Add the MLS key certificate (type 19) to `crates/ws-protocol`, with parsing, verification and test vectors. Forbid the empty context in `ws-crypto::SigningContext::new` and add `SigningContext::mls()`. Needs: nothing beyond what exists.

2. **MLS key certificate in `ws-mls`.** Extend the spike to generate MLS keys, certify them with device keys, and verify credentials on add. Needs: step 1.

3. **Key packages in the hub.** Add routes for publishing, fetching and deleting key packages in the hub, with rate limits and the last-resort package. Needs: step 2.

4. **A conversation of two.** Create a group, add one other account's devices, send and receive one application message. The plaintext format, the franking field. No attachments, no groups larger than two. Needs: step 3.

5. **Delivery queues.** Per-device queues in the hub, acknowledgement, the 30-day retention, the one-commit-per-epoch rule. Needs: step 4.

6. **The app's messaging core.** The conversation list, the message composer, the message view, sending and receiving text messages in the app through `ws-ffi`. Needs: steps 4 and 5.

7. **Groups.** Groups of three or more, up to 100 members. Adding and removing members, the ratchet tree served by the hub, the group size limit. Needs: step 5.

8. **Attachments.** Encrypted attachment upload and download, the attachment reference message type, media type code 32, leases for attachment blobs. Needs: step 7 (or step 4 for direct chats only).

9. **Story replies.** The story reply message type. Opening a direct chat from a story. Needs: step 6.

10. **Backups.** The backup format, encryption with the recovery phrase, restore flow. Needs: step 6 and the recovery phrase (identity protocol, open question 3).

11. **Reports.** The reporting flow, franking verification, the moderation endpoint for messages. Needs: step 4 and the moderation module.

12. **Multi-device join.** A new device joining all conversations of its account. Needs: step 7.

13. **Hardening.** Rate limit tuning, fuzz targets for MLS message parsers, the external crypto review. Needs: all previous steps.
