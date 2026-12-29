# Whitespace key directory protocol, version 1

Status: draft, 2026-12-12. The reference implementation is the `directory` module of `crates/ws-protocol`. `crates/modules/directory` serves the answers.

This document defines how a verifier learns which keys belong to whom: the hub's own keys, the device keys and root key of each account, and the identity key and addresses of each storage provider. Every answer is a signed statement that a verifier checks itself. It is written so that anyone can build a hub, an app or a verifier from this text alone, under any licence, without our code.

It covers what is signed, how it is encoded, how it is verified and how fresh it must be. It does not cover the HTTP API that carries the answers. Section 13 states what that binding must carry. Key transparency is not part of version 1; section 18 lists it.

The storage protocol, `docs/protocol/storage.md`, the identity protocol, `docs/protocol/identity.md`, and the posts protocol, `docs/protocol/posts.md`, are the companion documents. This document reuses their conventions, their envelope and their error codes, and refers to their sections as "storage section N", "identity section N" and "posts section N". Storage section 12 lists what a directory must answer and the requirements it must meet. This document is that directory.

## Contents

1. Conventions
2. Overview
3. Roles and trust
4. Threats
5. Encoding
6. Hub keys
7. Key standing answers
8. Accounts and root keys
9. Providers
10. Freshness
11. Verification
12. Receipt times of manifests that no post names
13. What the hub records and serves
14. Limits
15. Versioning and extension
16. Error codes
17. Test vectors
18. Open questions

## 1. Conventions

The key words MUST, MUST NOT, SHOULD, SHOULD NOT and MAY have the meanings of storage section 1, and so do the other conventions there: unsigned big-endian integers, `bytes[n]`, lowercase hex, BLAKE3 with 256-bit output, and ML-DSA in pure mode with a context string. A key id is the key id of storage section 6.4. Times are seconds since the Unix epoch. The clock skew is the 300 seconds of storage section 13.

Also:

- For every directory verification, pin and cached-answer use, now is the reading of a durable verifier or provider clock floor that MUST never decrease, including after clock correction or restart. The verifier MUST persist the reading before acting on the result and MUST use the same reading throughout one verification.
- An answer is a signed directory statement about one subject: one hub working key, one device key, one account's root key, or one provider.
- The answered at of an answer is the time, by the hub's clock, at which the hub states that what the answer says was true.
- For directory time comparisons, implementations MUST saturate a sum that would exceed the largest `u64` at that value.

The floor follows the rule of the time floor of storage section 13 or the provider clock of storage section 10.3, with one difference: storage section 13 lets an app lower its floor after the user confirms the system clock, and the floor a verifier uses for the directory is never lowered. Lowering it would let an answer or certificate that the verifier already found expired count again. After a clock correction, the verifier continues to check against its stored floor until the system clock catches up, so answers and certificates that expired by that floor stay refused and verification can succeed only when the required inputs are usable at that reading. The only other way out is to discard the whole directory state, the keyring, the pins, the revocation evidence and the floor, and start again from the hub root key the app ships with. That costs what losing the stored state costs (sections 8.4 and 10.4): the verifier pins every account again on first contact, and forgets the revocations it authenticated. An app SHOULD warn the user when its clock differs much from the answered at of fresh answers, before it stores a floor far ahead. A viewer verifies a post with one reading of this floor, for the signer standing and for every time check of posts section 11, including the manifest checks of storage section 8 that it runs there, and never with the storage time floor of storage section 13.

## 2. Overview

The hub runs the directory. Four kinds of statement make it up:

1. A hub key certificate (structure type 48). The hub root key states what one hub working key is for, until when the statement holds, and whether the key is active, retired or revoked. The hub root key ships with the app, `ws-node` learns it by its key id (section 3), and it is kept offline.
2. A key standing answer (structure type 49). The hub directory key states, at a time, that a device key acts for an account. It carries the device certificate exactly as the hub recorded it and, for a revoked key, the revocation or sign-out exactly as recorded, with R.
3. A root key statement (structure type 50). The hub directory key states, at a time, which root key the hub recorded for an account.
4. A provider entry (structure type 51). The hub directory key states, at a time, a provider's identity key and addresses.

A verifier holds the hub root key, a keyring of the hub working keys it learned from certificates (section 6.5), pinned root keys of accounts (section 8.2), and the device revocations it authenticated (section 10.4). It verifies an answer with the hub directory key from its keyring, checks that the answer is fresh (section 10), and checks the device certificate and revocation inside it with the pinned root key. The result is what the posts protocol and the storage protocol take as the directory's answer.

What the hub signs is never the only evidence for a device key. A device key acts for an account only through a certificate signed by the account's root key, and a revocation counts only through an envelope signed by the root key or by the revoked key. The directory adds the time: that the hub still stood by the certificate at the answered at, and the R of a revocation.

## 3. Roles and trust

### Hub root key

An ML-DSA-87 key that the hub operator keeps offline. Its key id is the audience of identity section 10.2. It signs hub key certificates and nothing else. It ships with the app, as storage section 12 requires, so that hub working keys can change without an app update. A `ws-node` serves whatever hub its operator chose, so it is built with no root key: its operator gives it the key id, the node reads the key from the hub, and it MUST refuse a key with another key id. The key needs no signature, because the key id is a hash of it (storage section 6.4).

### Hub working keys

Three ML-DSA-65 keys on the hub's servers: the grant key and the media key of storage section 3, and the directory key of this document (section 6.1). Each is trusted for its role only while a certificate from the hub root key says so.

### Hub

Records root keys, certificates, revocations and provider entries (identity section 12 and section 13 below), and signs answers with the directory key. The hub is trusted to state when it received a revocation, and to give every verifier the answers it has. Section 4 says what follows when it does not.

### Account holder

Holds the account's root key. Only the root key makes a device key act for the account, and only the root key or the device key itself revokes it (identity section 9.3).

### Verifier

Any party that checks an answer: a viewer's app, the account's own devices, a storage provider, `ws-node`. A verifier trusts the hub root key it was built with or knows by its key id, the root keys it has pinned, and its own clock. It checks everything else.

## 4. Threats

This section states what each kind of attacker can and cannot do when every party follows this document. Where version 1 cannot meet a requirement of the other documents, it says so here and in section 18.

### A malicious hub

The hub holds the directory key, so it can sign any answer. It can:

- hide a revocation: sign answers that show a revoked device key as active, to every verifier;
- report a later R than the true one, so that more of what a thief signed counts; or an earlier one, down to the time it recorded the certificate, so that less of what the owner signed counts;
- give a verifier that has not pinned an account a root key of its own choice, and with it device keys of its own (section 8.4);
- give different verifiers different answers, for example the true root key to the account's own devices and a false one to new viewers (section 8.4);
- withhold answers, so that verifiers refuse what depends on them;
- withhold a root key change, so that verifiers go on with the old root key, and refuse what new devices of the account sign;
- with a root key of the account that was replaced, for example from an old recovery phrase someone found, lead a verifier that pinned that key and has not seen the change to a root key of its own choice;
- list false addresses for a provider.

It cannot:

- make a device key act for an account whose root key a verifier has pinned: the certificate inside every answer is checked with the pinned root key;
- make a verifier that has pinned a root key accept another one without a root key change that the pinned key signed (sections 8.2 and 8.6), or, for an organisation, a replacement to a root key that the reader agreed to (section 8.7), or, for a person, a recovery with the consent of the pinned key, which the verifier never takes in silence (section 8.8);
- claim that a device key is revoked when it is not: an answer with a revocation carries the revocation envelope, signed by the root key or by the device key, and the verifier checks it;
- tie a revocation of one device key to another device key: `revocation_mismatch` (section 11.3);
- make a verifier that authenticated a revocation treat the key as active for that account again (section 10.4), with one exception. A hub that kept a root key change back can serve it later. A device revocation signed by the root key it replaces then stops counting for a device the change lists as going on (section 11.3). An honest hub never records such a change after the revocation (identity section 9.6);
- make a verifier accept an answer older than the freshness bound (section 10);
- move content: a provider address is a location hint, and content ids keep integrity (storage section 6.5).

### A network attacker

Without a hub key, an attacker between a verifier and the hub can:

- replay an older answer while it is still within the freshness bound. A revocation the hub recorded after that answer stays hidden from the verifier for up to 86700 seconds after the answered at of the replayed answer;
- replay an older hub key certificate to a verifier that has not yet seen a later one for the same key. Once a verifier has added a certificate that retires or revokes a key, no replay brings the key back (section 6.5);
- block answers or certificates, so that the verifier refuses what depends on them, or keeps using a hub working key that the hub root key has revoked, until that key's certificates expire;
- see which keys, accounts and providers a verifier asks about. Answers are not secret.

It cannot change an answer, make one up, or make a stale answer count. None of this depends on TLS.

### A compromised directory key

Whoever holds the directory key can sign answers as the hub can: hide revocations, report R as they choose, give unpinned verifiers false root keys and list false provider addresses. They cannot do what a malicious hub cannot do, above. The hub operator revokes the key with a certificate from the hub root key (section 6.4) and certifies a new one. A verifier stops trusting the old key when it adds that certificate, or a certificate that retires it: it refuses every answer of a retired or revoked directory key, whatever its answered at, so a key obtained after its retirement signs nothing that counts for a verifier that knows of the retirement. A verifier that never receives the revocation keeps trusting the key until the key's last certificate expires, at most 90 days after the root signed it, plus the skew. Version 1 does not bound this further: a network attacker who controls a verifier's connection can withhold the revocation for that long. Section 18 lists a signed keyring statement that would let a verifier detect it. A false root pin accepted before a verifier learns that the signing key was retired or revoked survives that key's removal.

A compromised directory signer can attach an earlier R to a genuine revocation and cause a verifier to refuse receipts between that R and the true R while the forged standing still verifies. It can also sign an answer that attributes a device key of one account to a second account, whose root key certified that key without holding it. While that answer is fresh, verifiers leave the key out (section 10.3), so what it signed is refused. It cannot make such an answer, or a revocation of the key for the second account, count against the first account: evidence holds only for the account and device key it names.

### A compromised hub root key

Whoever holds the hub root key can certify working keys of every role, and so do everything the hub can do: sign grants, records, derivations and answers. The root key is offline to make this unlikely. Version 1 has no way to replace the hub root key without an app update, and no way to revoke it. Section 18 lists root rotation.

### A compromised device key

The owner revokes the key with the root key, or the device signs itself out (identity section 9). The hub records R. An honest hub serves revoked standing after it records R. A network attacker can withhold it indefinitely, but a verifier using its durable clock stops accepting the previously active answer when that answer expires. So a verifier that last accepted an active answer with answered at A treats the key as active at most until A plus 86700 seconds, whether or not the revocation ever reaches it, and from then on refuses what the key signed until it gets a fresh answer. The 43200 seconds of section 13 are a cache age for served answers, not a delivery deadline: they bound how old an answer the hub serves may be, not when a verifier learns of R. What the hub received from the key before R stays valid (identity section 9.4). A thief who holds only the device key cannot sign an answer that hides the revocation, because the hub, not the device, signs the answers. Once a verifier has authenticated the revocation, it keeps it (section 10.4).

### A stale cache

A verifier keeps verified answers and uses them later. Every answer is checked against the freshness bound again each time it is used (section 10.3), so an answer older than 86400 seconds plus the skew never counts, however it was kept. A hub key certificate stops counting at its valid until plus the skew.

### An archived copy outside the hub

A derivation, publication or figures record that someone keeps outside the hub, in an archive or a cache, verifies only while the media key that signed it has a certificate that holds. If the hub renews the certificate of a retired media key (section 6.4), the copy keeps verifying. If the hub instead signs the record again under a current media key and lets the old key's certificates end, the copy stops verifying at the last certificate's valid until plus the skew, with `wrong_signer`. Its holder must then fetch the new record from the hub. If the hub no longer serves the post, because it deleted it or stopped, no derivation or publication record verifies any more, although the copy is the one the hub signed. Version 1 has no statement that keeps a record valid after its key's certificates end.

### What version 1 does not protect

- Root key authenticity on first contact. A verifier that has not pinned an account takes the root key the hub gives it (section 8.4).
- Split views. Without key transparency, the hub can show different root keys and different standings to different verifiers, and no verifier can tell (section 8.5).
- A revocation hidden by the hub, or reported with a false R. Verifiers learn of revocations only from the hub.
- A device key that a dishonest hub or a compromised directory key attributes to a second account. Verifiers leave it out while that answer is fresh (section 10.3).
- A hub working key revocation withheld from a verifier, up to the key's last certificate expiry (above).
- A false root pin made with a stolen directory key before the verifier learned of the key's retirement or revocation. The pin stays after the key is removed, because version 1 has no way to tell a false pin from a true one (section 8.2).
- A compromised hub root key.
- The receipt time of a manifest that no post names, such as a story's (section 12).
- An archived record whose media key's certificates ended because the hub signed the record again instead of renewing them (above).
- Changes to the verifier's own stored state. The verifier trusts its stored pins, floor and record of dropped candidates to be intact and current (sections 1, 8.2 and 10.4). Whoever can rewrite them can let a later R count, leave a device key out, or make the verifier accept a different root key.

## 5. Encoding

### 5.1 Decision: directory statements use the storage envelope

Every directory statement is a storage envelope (storage section 6.2) with its own structure type and context string, as identity and posts statements are. A verifier asks for the type it expects, so no signature of one kind verifies as another, and the parsers, limits and error codes of the storage protocol apply.

### 5.2 Structure types and context strings

| Type code | Structure | Signer | Parameter set | Context string (ASCII) |
|---|---|---|---|---|
| 48 | hub key certificate | hub root key | ML-DSA-87 | `whitespace/directory/v1/hub-key-certificate` |
| 49 | key standing | hub directory key | ML-DSA-65 | `whitespace/directory/v1/key-standing` |
| 50 | root key statement | hub directory key | ML-DSA-65 | `whitespace/directory/v1/root-key` |
| 51 | provider entry | hub directory key | ML-DSA-65 | `whitespace/directory/v1/provider` |

Codes 48 to 63 are for directory structures. Codes 52 to 63 are not assigned. No other protocol may use a context string that starts with `whitespace/directory/`.

### 5.3 Shared payload rules

Payloads follow storage section 6.6: fields in the order of the tables, `malformed` for running out of bytes, the extension list at the end, and `malformed` for bytes after it. Version 1 defines no extension types for directory structures. An optional extension of unknown type is kept and ignored, and a critical one gives `unknown_critical_extension`, as in storage section 6.6.

An encoded ML-DSA-65 key is the tag byte `0x31` followed by the 1952-byte FIPS 204 public key, 1953 bytes. An encoded ML-DSA-87 key is the tag byte `0x41` followed by the 2592-byte public key, 2593 bytes (storage section 6.2). Every byte string of the right length after the right tag is a valid key, so a key field needs no further check.

An embedded envelope is a `u32` length followed by that many bytes, which are a whole envelope by storage section 6.2. A length of 0 is `malformed`. A length above the envelope limit of storage section 14 is `over_limit`. Fewer bytes left than the length is `malformed`. The bytes are parsed as an envelope at once, so a bad magic gives `malformed` and an unknown envelope version `unknown_version`, but the signature inside is checked only at verification (section 11).

A time field is a `u64`. Version 1 has no field that means "never".

## 6. Hub keys

### 6.1 Decision: a separate hub directory key

The hub has three working keys, each ML-DSA-65, each with a role code:

| Role code | Role | Signs |
|---|---|---|
| 1 | grant | upload grants, leases, delist pages (storage section 3) |
| 2 | media | derivations, publication records, comment records (storage section 3, posts section 12.5, comments section 7) |
| 3 | directory | key standing answers, root key statements, provider entries, and the export header of identity section 10.9 |

Codes 4 to 255 are not assigned. A certificate with such a role parses, and its key is never used for a role of this table. Code 0 is `malformed`.

The directory key is a key of its own because:

- Its statements are timed and short-lived. It signs every answer again at least twice a day (section 13), so it is used far more often than the media key, on the servers that answer lookups.
- It rotates on a routine schedule without touching records or grants that must stay valid: an answer stops counting 86700 seconds after its answered at anyway, the freshness bound plus the skew, so once the hub has signed every answer again with the successor and 87000 seconds have passed, retiring the old key costs nothing (section 6.4).
- A leak has a different reach. A stolen directory key hides revocations and misleads unpinned verifiers. A stolen media key forges what viewers see. A stolen grant key makes providers store bytes. Keeping them apart means a revocation of one leaves the others in place.

Rejected alternatives:

- The media key signs answers. Viewers already hold it. But revoking a leaked media key makes every publication record refuse (posts section 12.5) until the hub signs them again, and the media key would be online for every lookup.
- The hub root key signs answers. It would have to be online, and its loss cannot be repaired in version 1.
- The grant key signs answers. Providers trust it for uploads, and storage section 3 keeps it apart from viewer-facing statements.

### 6.2 Hub key certificate

Structure type 48, signed by the hub root key. The payload is 1980 bytes plus the extension list.

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| role | `u8` | role code of section 6.1, not 0 |
| key | `bytes[1953]` | encoded ML-DSA-65 verifying key, first byte `0x31` |
| issued at | `u64` | when the root signed, by the signer's clock |
| valid until | `u64` | after issued at, at most 7776000 seconds (90 days) later |
| state | `u8` | 1 active, 2 retired, 3 revoked |
| since | `u64` | 0 for active; for retired and revoked, the time the state began, not 0 |
| extensions | extension list | storage section 6.6 |

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. Role 0: `malformed`.
3. Fewer than 1953 bytes left for the key: `malformed`. First byte of the key other than `0x31`: `unsupported_algorithm`.
4. The issued at and valid until fields. Valid until not after issued at: `malformed`. Valid until more than 7776000 seconds after issued at: `over_limit`.
5. The state and since fields. State other than 1, 2 or 3, active with since other than 0, or retired or revoked with since 0: `malformed`.
6. The extension list, then no trailing bytes.

Since may lie before issued at: a revocation names the time from which the key is no longer trusted, which is often before the root could sign. Since may lie after valid until, and after now. What a since in the future means depends on the state (section 6.4): a revocation disables the key at once whatever its since, and a retirement in the future moves the grant cut-offs after it.

### 6.3 What the offline root signs, and how often

The hub root key signs hub key certificates only. The operator brings it out to:

- certify a new working key, before the hub uses it;
- renew the certificate of each working key in use, at least every 30 days, so that each always has a certificate valid for at least 60 more days, and of each retired media key whose records the hub serves without signing them again (section 6.4);
- retire a key at a rotation;
- revoke a key that leaked, at once.

A certificate is valid for at most 90 days. If the root does not sign for 90 days, every working key stops counting, and the hub stops working for verifiers. That is deliberate: a revocation that a verifier never receives stops mattering when the revoked key's certificates expire.

A verifier SHOULD fetch the hub's current certificates (section 13) at least once a day and whenever it meets a signer key id its keyring does not know. It MUST keep every certificate it added (section 6.5).

### 6.4 Rotation, retirement and revocation

A rotation certifies a new key as active, moves the hub to it, and then certifies the old key as retired, with since set to the time the hub stopped signing with it. Retired means that what the key signed before stays valid within the rules of its role. Revoked means that nothing the key signed counts, whatever its time.

Learning a revocation disables the working key immediately for all roles. The since field records the event and MUST NOT authorize further use. So a verifier refuses a key from the moment it adds a certificate that revokes it, also when its since lies in the future, and a revoked key has no cut-offs.

For each role:

- Grant key. A provider applies each grant's own validity window, and takes the three cut-offs of storage section 12 from the keyring. For a key retired at T, it refuses grants signed by the key at or after T plus 3900 seconds (the grant lifetime of 3600 seconds plus the skew), leases at or after T plus 3900 seconds (the lease delivery window of 3600 seconds plus the skew) and delist pages at or after T plus 900 seconds (the delist page age of 600 seconds of storage section 16 plus the skew). A grant, lease or page the key signed before T is still valid by its own rule until no later than its cut-off, so the cut-offs refuse none of them early. The cut-offs are computed from T as the certificate states it, also when T lies after the provider's clock: a retirement in the future announces when the hub stops signing, and the key counts as before until then. A key revoked at any T is refused at once, by the rule above, and has no cut-offs. Each cut-off is compared with the provider's clock, at the points storage section 12 names. This replaces the cut-offs that an operator configured before the directory existed.
- Media key. Derivations and publication records signed by a retired media key stay valid while the keyring lets the verifier use the key, that is until its latest valid until plus the skew. Before the last certificate of a retired media key expires, the hub MUST renew its certificate or replace every derivation and publication record it still serves under that key with an equivalent record signed by a currently certified media key. A certificate for a retired key can be renewed: the root signs a new certificate for the key that says retired since T, with the same T and a later valid until. The keyring merges it (section 6.5), so the key stays retired and stays usable for what it signed while the renewal holds. A verifier refuses every publication record signed by a revoked media key, whatever since says, because a record carries no time of its own signature (posts section 12.5). The hub signs those records again with its current media key.
- Directory key. A verifier MUST refuse answers signed by a retired or revoked directory key with `wrong_signer`, regardless of their answered at. An answered at is the signer's own claim: whoever obtains the private key after its retirement at T can sign an answer dated T minus 1, so a rule that kept answers dated before T would let that person create root pins, standings and provider entries that a verifier accepts.

The hub MUST stop signing with a key at the time it names as since in the key's retirement, and MUST NOT name a retirement time before a time at which it still signed with the key.

A rotation of the directory key goes in this order, so that no verifier is left without a usable answer:

1. The root certifies the successor as active. The hub publishes the certificate with the others (section 13). A verifier that meets the successor's key id before it has the certificate fetches the certificates (section 6.3).
2. The hub signs every answer it serves again under the successor and from then on serves and signs only with the successor. Both keys are certified as active during the overlap, but the hub signs with the old key no longer.
3. For a routine rotation, the root certifies the old key as retired no earlier than 87000 seconds after step 2, allowing for the answer freshness bound and the 300 seconds by which a verifier can accept the retirement certificate early, and sets since to the time of step 2. The certificate's issued at is that time or later. An answer the old key signed at step 2 counts until 86700 seconds after it, and a verifier adds a certificate from 300 seconds before its issued at (section 11.1), so a certificate issued 87000 seconds after step 2 reaches no verifier while such an answer is still fresh. Retiring earlier is allowed, and makes every verifier fetch new answers at once, because a retired directory key's answers stop counting when the verifier adds the retirement.

A leaked directory key is revoked at once instead, with no overlap. The hub signs every answer again under a successor certified at the same time.

### 6.5 The keyring

A verifier keeps a keyring: the hub root key of section 3, and, for each hub working key it learned, the role, the key, the state, the earliest issued at and the latest valid until. Adding a certificate:

1. Verifies the certificate (section 11.1).
2. If the keyring does not know the key, records it with the certificate's role, state, issued at and valid until.
3. If the keyring knows the key for another role: `role_conflict`, and the keyring is unchanged.
4. Otherwise merges: of the held state and the certificate's state, revoked wins over retired and retired over active, and of two states of the same kind the earlier since wins. The earliest issued at becomes the earlier of the two, and valid until the later of the two.

So the keyring only learns. A key's state never goes back from revoked to retired or from retired to active. For certificates that agree on a key's role, the merged state and validity do not depend on arrival order. Certificates that disagree on the role do: the first one added fixes the role, and the others give `role_conflict`. The hub root MUST NOT certify the same key for more than one role. A verifier stores every certificate it added and adds them again after a restart. The keyring does not refuse an expired certificate: an expired certificate still tells a verifier that a key was retired or revoked.

Using a key of a role at now (section 11.2) needs that the keyring holds the key for that role, that it is not revoked, that now is at most 300 seconds before the earliest issued at, and that now is before the latest valid until plus the skew. The keyring keeps both bounds, so a verifier that added a certificate and then restarts, or whose clock reading is earlier than the certificate's issued at for another reason, does not use the key outside the time it is certified for.

Rejected alternative: the latest certificate decides. A network attacker could replay an older active certificate after a revocation and bring the key back.

## 7. Key standing answers

### 7.1 Decision: one key per answer, no signed negative answers

Each key standing answer is about one device key. An answer for several keys is several answers side by side. That lets the hub sign each key once per serving interval, whoever asks and in whatever combination, and lets caches keep answers per key. Asking for every key of an account gives every answer for that account, up to a cap: a hub MAY refuse a request for which it would have to sign too many. The reference hub signs at most 256 for one request and then answers 503. Asked again, it goes on with the rest. An answer costs one ML-DSA-65 signature per device key per 12 hours, which the hub can afford.

A "no such key" answer is not signed. A verifier that gets no answer for a key treats it as a key the directory does not list, which is refused with `wrong_signer` wherever a lookup needs a key. A signed negative answer would only prove that the hub chose to deny the key, which a hub can do by withholding as well.

Rejected alternatives:

- One signature over a batch of answers. Each different batch would need its own signature, and a cache could not reuse a part.
- A Merkle tree over all answers with one signed root. It saves signatures but adds a proof format, and it is the start of key transparency, which version 1 leaves for later (section 8.5).

### 7.2 Layout

Structure type 49, signed by the hub directory key. The payload has these fields:

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| account | `bytes[16]` | the account the device key acts for |
| answered at | `u64` | hub's clock |
| certified at | `u64` | when the hub recorded the certificate, not after answered at |
| certificate | embedded envelope | the device certificate (identity section 8), exactly as the hub recorded it |
| revoked | `u8` | 0 no revocation recorded, 1 revoked |
| revoked at | `u64` | only if revoked is 1: R, not before certified at, not after answered at |
| revocation | embedded envelope | only if revoked is 1: the device revocation, the sign-out, the root key change (identity section 9), the root key replacement (identity section 20.6) or the root key recovery (identity section 23.2) that ended the key, exactly as the hub recorded it |
| extensions | extension list | storage section 6.6 |

The answer states that at the answered at, the hub had recorded this certificate for this account at certified at, and either no revocation of its device key, or this revocation at R. The device key is the one in the certificate, and the answer is about it. The hub MUST put the first revocation it recorded for the key in the answer, with its R (identity section 9.4).

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. The account, answered at and certified at fields. Certified at after answered at: `malformed`.
3. The certificate as an embedded envelope (section 5.3).
4. Revoked other than 0 or 1: `malformed`.
5. If revoked is 1: the revoked at field. Before certified at or after answered at: `malformed`. Then the revocation as an embedded envelope. A structure type other than 17 (device revocation), 18 (sign-out), 20 (root key change), 24 (root key replacement) or 29 (root key recovery): `wrong_structure_type`.
6. The extension list, then no trailing bytes.

The certificate's structure type is checked when it is verified (section 11.3).

## 8. Accounts and root keys

### 8.1 Layout

Structure type 50, signed by the hub directory key. The payload is 2626 bytes plus the extension list.

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| account | `bytes[16]` | the account id |
| root key | `bytes[2593]` | encoded ML-DSA-87 verifying key, first byte `0x41` |
| recorded at | `u64` | when the hub recorded this root key, not after answered at |
| answered at | `u64` | hub's clock |
| extensions | extension list | storage section 6.6 |

Parsing, in this order: version other than 1 gives `unknown_version`; fewer than 2593 bytes left for the root key `malformed`, a first byte other than `0x41` `unsupported_algorithm`; recorded at after answered at `malformed`; then the extension list and no trailing bytes.

### 8.2 Pinning

A verifier keeps a pin for each account it cares about: the account id and the root key. A verifier pins on first use. It asks the hub for the root key statement of an account, and at pinning time verifies the statement again and compares its account with the one it asked about, as the end of section 11.4 says. Then:

1. If it holds no pin for the account, it pins the statement's root key.
2. If it holds a pin with the same root key, nothing changes.
3. If it holds a pin with another root key, it applies section 8.6. Unless the root key changes there lead from the pinned key to the statement's, the answer is `root_key_changed`, and the pin stays as it was.

Verifying again at pinning time matters for a statement the verifier kept: one that verified before the verifier learned that its signer was retired or revoked pins nothing afterwards. Comparing the account matters for a statement the hub or a network attacker gives in reply to a lookup for another account: a valid statement for account B never becomes a pin for account A.

A verifier MUST NOT replace a pin because of a root key statement alone. A changed root key without the changes that lead to it is a hub that lies, a hub that was compromised, or an answer from which someone on the path removed them. The app asks again, then shows the conflict to the user, and does not verify anything of the account with the new key.

A viewer SHOULD pin the root key of every account it follows, when it follows. It MAY pin any account whose posts it shows. It MUST verify every device certificate with the pinned root key (section 11.3), and an account without a pin gives `wrong_signer` at a key standing answer.

### 8.3 The account's own devices

A device knows the root key of its own account: the root key signed its device certificate, so the device knows the root key's key id from the certificate's signer key id, and the root key itself from enrolment. A device SHOULD fetch the root key statement of its own account at least once a day and check it against that key id, and SHOULD read the hub's list of the account's device keys (identity section 9.7) and show the user every one it does not know. It does not ask for the key standing answers of all of them, because a thief who adds devices can push them over the cap of section 7.1. A statement with another root key, or a device key the user did not add, is shown to the user at once.

This is how version 1 makes a change of root key visible to the account's devices, as identity section 18 asks. It does not make the change visible to every verifier: the hub can show the true root key to the account's devices and another one to others.

### 8.4 What pinning protects, and what it does not

Pinning protects a verifier that pinned an account's root key against device keys the hub adds to that account, and against a root key the hub swaps in later. It does not protect:

- the first contact: a verifier with no pin takes the root key of the first fresh statement it gets, from the hub;
- a verifier that loses its pins, for example after reinstalling the app;
- against a split view: different verifiers can pin different root keys for the same account, and none of them can tell.

Storage section 12 asks that viewers learn an account's root key in a way the hub cannot silently replace, "for example key transparency, or pinning the root key of accounts a viewer follows". Version 1 meets this with pinning, for accounts a viewer pinned, and does not meet it for first contact.

### 8.5 What key transparency would add

A transparency log would hold every root key statement the hub ever made, in an append-only structure that anyone can audit. Each answer would carry a proof that it is in the log, and verifiers and the account's own devices would compare the log heads they see. A hub that showed two different root keys for one account would have to put both in the log, where the account's own devices would find the false one, or fork the log, which comparing heads exposes. That closes the split view and the first-contact gap, and makes every change of root key visible to everyone, as identity section 18 asks. It needs a log format, proofs in answers, and a way for verifiers to compare heads. Version 1 leaves all of it to a later version (section 18).

### 8.6 Root key changes

In this section a change is a root key change or, for an organisation, a root key replacement (identity section 20.6), which section 8.7 adds a rule for, or, for a person, a root key recovery (identity section 23.2), for which that is section 8.8. A pin is a chain: the root keys an account had, in order, and the root key changes (identity section 9.6) between them. The last key is the current one, and sections 8.2 and 11.4 mean it when they say the pinned root key. An account whose root key never changed has a chain of one key and no change.

The hub serves, next to the root key statement of an account, every change it recorded for the account, oldest first, each envelope as recorded. The hub signs nothing about them: a root key change carries the signatures of both root keys, a replacement that of the new one, a recovery that of the new one and a consent of the old one.

A verifier that gets a statement for an account, and changes with it, first verifies the statement (section 11.4). Then:

1. The statement names the pinned root key: the pin stays. A chain pinned without changes, such as the own root key that a device pinned from the phrase, takes the served ones by steps 3 to 5 and 7. If they fail, it stays without them.
2. The statement names an earlier key of the pinned chain: the statement is older than what the verifier knows. It counts as no answer, `expired`, and the pin stays.
3. More than 32 changes: `over_limit`. No changes, with another key pinned: `root_key_changed`.
4. It verifies each change by identity section 9.6, with the old root key the change itself names, the account, and the hub root key's id as the audience, a replacement by identity section 20.6, or a recovery by identity section 23.2. An error there is the error here.
5. Each change after the first names as old root key the new root key of the one before, and as previous change the BLAKE3 of its envelope; the first names 32 zero bytes. No root key appears twice. The last new root key is the one the statement names. Otherwise: `broken_chain`.
6. With a pin that has changes, they are the first of the served ones, byte for byte. With a pin without changes, the pinned key is a root key of the served chain, at any place. If the change after it is a root key change, the pinned key signed that, and with it the hash of the one before; if it is the last key, it signed or accepted the last change. If it is a recovery, the pinned key signed the consent in it. A replacement after it shows nothing of the kind, and section 8.7 is for that. Otherwise: `root_key_changed`. Then section 8.7 or 8.8 for the oldest change that the pin does not have and that is a replacement or a recovery.
7. It replaces the pinned chain with the served one, checks its revocation evidence for the account again by steps 7 and 8 of section 11.3, drops what fails, and stores all of it in one write, before it uses the new key.

With no pin, steps 3 to 5 and 7 apply, with sections 8.7 and 8.8 before step 7, and the verifier pins the whole chain. A chain from a first contact is worth what the root key in the statement is worth (section 8.4).

A verifier fetches the statement and the changes again when a certificate or a revocation in an answer fails with `wrong_signer` for an account it pinned, once for each answer. An account's own device does so once a day (section 8.3), with the root key it pinned for itself in place of the signer of its certificate.

What a viewer sees. If the changes verify and the new ones are root key changes, nothing: a new phrase is the account holder's own business. A replacement asks first (section 8.7), and a recovery is shown (section 8.8). Without them, the viewer keeps the old root key. What devices that went on have signed verifies as before, because their certificates are of the old key. What a device signed that joined after the change does not, and the app says "We cannot check this right now." instead of showing it.

What a hub can forge. At first contact, what it can today: a root key of its own, with devices, and now also a history of its own for it, which adds nothing. Against a verifier that pinned the current root key, nothing: the newest change commits to every earlier one and to every device in them. Against a verifier that pinned a replaced key and has not seen the change: a false root key change, if the hub has that key's phrase. A false replacement needs no phrase, so no verifier takes one by itself (section 8.7). A hub that is honest once, while the verifier asks, ends this. The reference app keeps the pins of other accounts only until it closes (`#newOthersPins` in `apps/mobile/src/session/controller.ts`), so for it each start is a first contact. Only two kinds of pins last: the account's own, and those of the organisations the person follows or belongs to.

Two different changes signed by one root key show that somebody besides the holder had the phrase, or that the holder tried twice. The hub records one of them (identity section 9.6). A verifier keeps the one it took first.

Decision: the hub serves the changes beside the statement. Rejected alternatives: the chain inside the statement, which the hub would sign and send again twice a day, up to 1.8 MB for what does not change; only the changes after the verifier's pin, which tells the hub what each verifier has pinned; and telling followers of a change, which would make a person's security precaution public.

### 8.7 A replaced root key

A replacement shows nothing about the holder of the old root key, so a verifier never takes one by itself. If a change that the pin does not have is one, the answer is `root_key_replaced`, and the pin stays, also at first contact. A replacement that the pin has, or that lies before a pinned key without changes, asks nothing.

The verifier then takes the chain only with the root key that somebody agreed to. It verifies the statement again, and if that names another root key than the agreed one, the answer is `root_key_replaced` again, whatever the changes say and whatever is pinned. Then section 8.6 holds. So a hub cannot ask about one key and serve another afterwards, also not one that a planned change leads to, and an older answer from a cache does not pass for the agreed key.

What the reader's app does:

- **An organisation whose pin it kept.** It asks the person once: it shows the code of the new root key and names the website to compare it with. It does not fetch the website itself, because that would tell the site who reads the organisation. Without a yes it shows what the old root key vouches for, and nothing newer. After a no it asks again only for another root key.
- **An organisation of which this device keeps no root key.** It agrees to the statement's root key itself, because at first contact it can only believe the hub (section 8.4). In a list of posts or stories, and for a draft of a collaboration, only the hub says that the author is an organisation, and the app believes that too: the hub names the author there, and it could serve a false root key at first contact anyway. Once this device keeps a root key of an account, whatever its kind was then, the app never agrees to a replacement by itself, also in a list. The organisation's page shows the date in the replacement. Rejected: agreeing by itself only on the organisation's own page. Everywhere else, such as in Explore or a search, posts that need the new root key would show as ones the app cannot check, for good. Known limit: a reader without an account sees them that way still, because the hub names organisations only to people who are signed in.
- **A person.** Never a question. It counts `root_key_replaced` as `root_key_changed`, at first contact too, for every account that the hub does not call an organisation: it refuses and says so. What decides is what kind of account the app knew when it took the pin, and not what the hub says beside the replacement. Otherwise a hub could call a person an organisation and ask for its own key. The reference app knows the kind from the page on which the person followed. Of a follow that the device did not see, such as one from another device, only the hub's list of follows says it. Known limit: a dishonest hub can call a person an organisation there, and the app then takes a replacement of that person's root key at first contact and asks about a later one.
- **No change, but another root key.** `root_key_changed` for an organisation as for a person: it refuses and says so, and never asks. A question would teach people to agree to a key without any statement behind it.

A chain with a thief's root key in it needs no rule of its own. If the thief changed the root key and the owner replaced it (identity section 20.6), the served chain holds both, and what the thief's root key signs later stands in no chain: after the replacement it gives `broken_chain`, because its old root key is not the one before it, and in place of the replacement `root_key_changed`, for every verifier that took the replacement.

What a dishonest hub can do with this: ask the followers of an organisation about a root key of its own, and lie about what the website shows. Who compares the code on the website finds out. At first contact it can put a false root key behind the true old posts, which the listed voice keys keep verifying. Without the replacement they would have failed beside the false key. The date on the organisation's page is no protection: whoever makes the replacement chooses it, and a dishonest hub can date it back. Nothing protects a first contact but the code on the organisation's website.

Decision: each verifier asks once. Rejected alternatives: taking the new root key with a notice, with which whoever breaks into the hub posts as any organisation; a waiting period, in which nobody could shut out a stolen device.

### 8.8 A recovered root key

A recovery is the way back by mail of a person who lost the root key (identity section 23). It holds the consent of the key before, so a hub cannot invent one for a person who never allowed it. It says nothing about who took the way back. So a verifier takes one, and never in silence.

If a change that the pin does not have is one, the answer is `root_key_recovered`, and the pin stays, also at first contact. A recovery that the pin has, or that lies before a pinned key without changes, asks nothing. The verifier then takes the chain only together with the root key of which it tells the person who looks. It verifies the statement again, and if that names another root key, the answer is `root_key_recovered` again, whatever the changes say. Then section 8.6 holds. A replacement in the same chain still gives `root_key_replaced`, and the other way round: no account has both.

What the reader's app does, for an account that it does not call an organisation:

- **On the person's page and beside what they publish** it takes the root key and says for 90 days that the account got a new key by mail, and that nobody can prove that it is the same person. The days count from the later of two times: signed at, and when this app first saw the recovery, which it keeps with the pin. Signed at is only the word of whoever made the recovery. An honest hub records one within a day of that time, but a dishonest hub can sign one that is 91 days old, and by signed at alone no mark would ever show.
- **In a conversation** it asks before the new device gets in, whether or not it took the key elsewhere. Between two people that device reads nothing before a yes. In a group the yes of one member brings it in, and where it is in already it reads what the others write, while what this person writes waits for their own yes. Messaging section 7.10 has the rules, also for what the app keeps to know whom to ask about.
- **For an organisation** it counts `root_key_recovered` as `root_key_changed`: it refuses and says so. An organisation has the website for this.

What a dishonest hub can do: the way back for anybody who allowed it, at once (identity section 23.3). It cannot do it unseen by an app that kept the pin. At first contact the mark says no more than the hub wants, because it could as well serve a root key without any history. An app that drops its pins when it closes is at first contact again after each start, as the reference app is with persons (section 8.6). It has kept no time either, so it counts from signed at. Rejected: counting anew from each start, with which the mark would never end.

Decision: an answer of its own, which the caller has to take up. Rejected alternatives: taking the recovery like a change, with a note in the result that an app can overlook; and refusing it as `root_key_changed`, with which a person who came back would stay invisible to everybody who knew them.

## 9. Providers

### 9.1 Layout

Structure type 51, signed by the hub directory key. The payload has these fields:

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| provider | `bytes[32]` | the provider id, which is the key id of the identity key |
| identity key | `bytes[1953]` | encoded ML-DSA-65 verifying key, first byte `0x31` |
| answered at | `u64` | hub's clock |
| address count | `u8` | 1 to 4 |
| addresses | address count times: `u16` length, then that many bytes | base URLs, in order of preference |
| extensions | extension list | storage section 6.6 |

An address is a base URL of section 3.1 of the HTTP binding (`docs/protocol/storage-http.md`), with the syntax of section 9.3. No address may appear twice. A client uses an `http` address only where section 3.1 of the HTTP binding allows it.

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. The provider field. Fewer than 1953 bytes left for the identity key: `malformed`. First byte other than `0x31`: `unsupported_algorithm`. The provider not the key id of the identity key: `malformed`.
3. The answered at field.
4. Address count 0: `malformed`. Above 4: `over_limit`.
5. For each address in order: length 0 `malformed`; length above 2048 `over_limit`; fewer bytes left `malformed`; an address that breaks the syntax of section 9.3, or equals an earlier one, `malformed`.
6. The extension list, then no trailing bytes.

### 9.2 Who signs, and how fresh

The hub directory key signs provider entries, with the freshness bound of section 10. The provider's identity key signs connection statements (storage section 6.7), but the hub's signature on the provider entry is the only evidence viewers see for the addresses. That is enough because addresses are location hints: a false address can make a download fail or reveal who fetches it, but cannot change content, which the content id checks (storage section 6.5). A false identity key cannot be listed for a provider id, because the provider id is the key id of the identity key.

Rejected alternative: the provider signs its own entry. It would protect only the addresses, which content ids already make harmless, and would need every provider to sign again at least daily.

A replayed entry with a former address can send requests to a previous operator of that address within the freshness window: a client keeps using an address for up to 86700 seconds after the answered at of the last entry that listed it. The harm is bounded. Content ids keep integrity, so the former operator cannot change what a client downloads. An upload grant names the provider id, and a provider refuses a grant for another provider with `wrong_provider` (storage section 10.2), so the former operator cannot accept an upload as the provider the grant names. It can see which objects a client asks for, withhold downloads, and read the bytes of an upload sent to it before it refuses the grant, which the client then retries at another address.

### 9.3 Address syntax

An address MUST be an absolute HTTP or HTTPS base URL with a nonempty host, an optional numeric port and an optional path. It MUST NOT contain user information, a query, a fragment or a backslash, and MUST NOT end in `/`.

Exactly, an address is 1 to 2048 bytes that match `address` in this grammar, in the ABNF of RFC 5234 with the case-sensitive string literals (`%s`) of RFC 7405, where every literal is case-sensitive:

```
address    = scheme "://" host [ ":" port ] path
scheme     = %s"https" / %s"http"
host       = dns-name / ipv4 / "[" ipv6 "]"
dns-name   = *( label "." ) last-label
label      = let-dig [ *61( let-dig / "-" ) let-dig ]
last-label = lower [ *61( let-dig / "-" ) let-dig ]
let-dig    = lower / DIGIT
lower      = %x61-7A                       ; a to z
ipv4       = octet "." octet "." octet "." octet
octet      = DIGIT / %x31-39 DIGIT / "1" 2DIGIT / "2" %x30-34 DIGIT / "25" %x30-35
port       = %x31-39 *4DIGIT               ; value 1 to 65535
path       = *( "/" segment )
segment    = 1*( unreserved / sub-delims / ":" / escape )
unreserved = ALPHA / DIGIT / "-" / "." / "_" / "~"
sub-delims = "!" / "$" / "&" / "'" / "(" / ")" / "*" / "+" / "," / ";" / "="
escape     = "%" HEXUP HEXUP
HEXUP      = DIGIT / %x41-46               ; 0 to 9, A to F
```

And these rules, which the grammar does not express:

- A `dns-name` is at most 253 bytes. Each label is 1 to 63 bytes, which the grammar gives. The last label starts with a letter, so a host never reads as a DNS name to one parser and as a numeric address to another. Upper case letters, a trailing dot, an empty label and an underscore are not allowed.
- An `ipv4` is four decimal numbers from 0 to 255 without leading zeros. A host whose last label starts with a digit must be an `ipv4`.
- An `ipv6` is an IPv6 address written exactly in the text form of RFC 5952, section 4: lower case hex digits, no leading zeros in a group, the longest run of two or more zero groups replaced by `::` (the first of several equally long runs), a single zero group written as `0`, and no embedded IPv4 part or zone. A verifier checks this by parsing the eight groups and writing them out again in that form: the result equals the address bytes.
- A `port` is a decimal number from 1 to 65535 without a leading zero.
- A segment MUST NOT be exactly `.` or `..`.
- An `escape` does not encode an unreserved character, `/` (`%2F`) or `\` (`%5C`).

So an address holds only bytes from `0x21` to `0x7e`, and never `?`, `#`, `@`, `\`, a space or a `/` at the end. Each address has one spelling: two addresses that differ in their bytes are different addresses. The reference implementation checks this grammar in `check_base_url`, which the HTTP binding's base URLs use as well.

## 10. Freshness

### 10.1 The bound

An answer counts at now when:

- its answered at is at most 300 seconds after now, and
- now is before its answered at plus 86400 seconds plus 300 seconds.

The freshness deadline of an answer is its answered at plus 86400 seconds plus 300 seconds. An answer more than the skew in the future gives `not_yet_valid`. An answer at or past the bound, when now is at or after its freshness deadline, gives `expired`. A missing answer counts as no answer: wherever a verifier needs one, it refuses with `wrong_signer`, the code posts section 11 already uses for a key the directory does not list.

The bound is the same for key standing answers, root key statements and provider entries. It applies to every answer, with or without a revocation: an old answer that shows a revocation does not prove that the hub still stands by its R.

### 10.2 Why 86400 seconds

The bound is the longest a verifier can go without learning of a revocation the hub recorded. A day matches the longest manifest lifetime of storage section 14, lets a viewer that was offline overnight verify what it cached without a fetch, and limits the replay window of a network attacker to a day. A shorter bound, such as an hour, would make the hub sign every answer 24 times as often and make cached posts unverifiable after a short offline period. A longer one, such as a week, would let a thief's posts count for a week after the owner revoked the key.

The hub serves answers at most 43200 seconds old (section 13). At the hub's serving time, the freshness deadline is at least 12 hours away if that time is at least 12 hours below the largest `u64` value. Section 1's saturation rule can shorten the remaining interval near that limit. The verifier checks freshness against its own clock floor.

### 10.3 Directory answers for posts

The posts protocol takes the directory's answers as one value, one answer per key (posts section 11). A verifier resolves it from its keyring, its known revocations (section 10.4) and the key standing answers it has, at the time it verifies a post, with the now of that verification:

1. For each hub media key in the keyring: a revoked key is listed as revoked at its since; an active or retired key that the keyring lets it use at now (section 6.5) is listed as active; any other is left out.
2. Each key standing answer, received now or kept from earlier, is verified by section 11.3 at now, and one that fails is left out. A stale answer contributes no standing. If resolution leaves the signer out, the post is refused with `wrong_signer`. The candidates for R that the verifier keeps (section 10.4) take part like any other answer. For a received answer carrying a revocation that fails section 11.3, the verifier MUST retain it as pending under section 10.4 if every check passes with only the latest-valid-until check of section 11.2 skipped. The pending answer contributes no standing to this resolution.
3. Of several answers for the same device key and the same account: one with a revocation wins over one without; of two with a revocation, the earlier R; of two without, the later answered at.
4. A verifier MUST apply known revocation evidence only to the same account and device key id authenticated by the embedded certificate and revocation, and MUST omit a device key when fresh answers attribute it to more than one account.
5. A device key whose key id the keyring holds as a hub working key, of any role, is left out.
6. Each remaining device key is listed with its account and, if revoked, R.

By step 4, a device key is left out when the answers that passed step 2 name more than one account for it, and when the verifier knows its revocation for the account of the answer that won step 3 and that answer shows it active. Evidence for one account changes nothing for another. The honest hub never certifies one key id for two accounts, and records a certificate only from the key's holder (identity section 6). A verifier cannot check that proof of possession: the root key of any account can certify any public key, so two accounts for one key show a dishonest hub, a compromised directory key or a root key that certified a key it does not hold, and the verifier cannot tell which account is true. Step 5 keeps one key id from standing for a device and a hub role at once, because the post's lookup has one answer per key id. A post whose signer is left out fails at the signer lookup with `wrong_signer` (posts section 11, steps 4 and 11).

Post verification MUST resolve signer standing from the current keyring and authenticated answers using the same now as the post verification, and MUST refuse a signer when its standing cannot be authenticated at that time.

A verifier MUST keep authenticated device revocation evidence across restarts and MUST NOT treat that device key as active for that account on the strength of a later lookup or a replay. Only a change of section 8.6 that it verified can end what a device revocation proves, as section 11.3 says. If it lacks fresh standing that accounts for the known revocation, it MUST omit the key.

Posts section 11 asks for "signature-authenticated key standing within the directory's freshness bound for that signer, including when the hub supplies the answer directly". These steps meet that duty. The reference implementation offers them as `DirectoryState::verify_published_post`, which takes the raw record, post and manifest, the signed key standing answers and one now, and as `DirectoryState::resolve` for inspecting the standing at a time. Its `DirectoryAnswers` value, which post verification takes underneath, is built from raw answers only through `DirectoryAnswers::from_hub_records`, the trusted path for the hub's own records.

### 10.4 What a verifier keeps

A verifier keeps four things durably and loads them again after a restart:

- every hub key certificate it added to its keyring (section 6.5);
- its root key pins, each with its chain of changes (sections 8.2 and 8.6);
- its clock floor (section 1);
- its revocation evidence: for each account and device key it learned was revoked, a key standing answer whose embedded envelopes prove the revocation, the answers it keeps as candidates for R, and the record of candidates it dropped above four. Each stored answer records whether it is the proof, a candidate, or both: the proof can be an answer the third rule below dropped, and restoring it as a candidate would let a restarted verifier use an R that the bound holds back.

The evidence has two parts with different strength. The embedded device certificate is signed by the account's root key, and the embedded revocation by that root key or, for a sign-out, by the device key itself (identity section 9). Checked against the pinned root key, they prove on their own that the device key was revoked for the answer's account, whatever the hub's signature and the answer's age. They prove nothing about the same key for another account: the root key of one account can certify the public device key of another account and revoke it, without holding it. R is different: it is the hub's statement. A verifier MUST retain the revocation fact independently of the hub's R, and MUST select the earliest R among retained and incoming answers that pass section 11.3 at now. A restored answer MUST pass section 11.3, or fail it only because its signer's certificate validity has ended, before it can replace or displace an authenticated candidate, and its R counts only while it passes section 11.3. A device key with evidence but no answer with a revocation that passes section 11.3 at now is left out, by step 4 of section 10.3, so everything it signed is refused at the signer lookup until such an answer comes.

A candidate for R is an answer with a revocation that passed section 11.3 when the verifier took it, received or restored, or failed it only because its signer's certificate validity had ended while the answer was fresh. Only a candidate that passes section 11.3 at now gives an R. The verifier keeps at most four candidates for each account and device key, and drops them by these rules, the first two before the third:

- Discard a candidate once its freshness deadline is at or before now, or its signer is known to be retired or revoked. If the signer's current certificate validity has ended while the answer remains fresh, keep the answer and count it only if it passes section 11.3 after the verifier learns a renewal.
- Of two candidates signed by the same directory key, drop one whose R is no earlier and whose answered at is no later than the other's. If both have the same R and the same answered at, drop the one whose envelope is lexicographically greater by raw bytes. The other passes whenever the dropped one does and gives no later R, with one exception: if the kept one has a device revocation that a later root key change ends, and the dropped one a sign-out, the device key is left out until a new answer with a revocation comes.
- Above four candidates, drop the candidate with the latest R, then the earliest answered at, then the lexicographically greatest signer key id by raw bytes. Durably record the minimum R and maximum freshness deadline of candidates dropped by this rule. Until that deadline, omit the device key whenever no passing retained or incoming candidate supplies an R at or below that minimum.

Before merging records of dropped candidates, discard each record whose freshness deadline is at or before now. Merge the remaining records by taking the smallest R and the latest deadline.

Apply the rules after each candidate is taken, in intake order. If a later candidate frees a slot, an answer already dropped by the cap remains represented by the bound unless the verifier takes that answer again and retains it. So two verifiers that took the same answers in different orders can keep different candidates and bounds. Both keep the R they use no later than that of any answer they took that passes section 11.3; the one that holds a bound can leave the device key out where the other uses an R.

The record of the third rule is needed because a dropped candidate can outlive the ones kept. Take five answers from one directory key whose answered at and R both increase: none makes another redundant, so the fifth is dropped. When the first four expire, the fifth can still pass section 11.3, and a sixth answer with a later R must not count while it does. The record keeps that R from counting until the fifth has expired, without keeping the fifth. So the R the verifier uses is never later than the R of any answer it took that passes section 11.3 at now.

An honest hub reports the first R it recorded in every answer for a key (section 7.2), so a verifier that refreshes its answers keeps one candidate per directory key.

When it loads evidence after a restart, a verifier checks the embedded certificate and revocation by steps 6 to 8 of section 11.3 against its pins, whose chains keep the replaced root keys (section 8.6), and keeps the fact even if the answer is stale or its hub signature fails. A stored proof record establishes the revocation fact and carries any dropped-candidate bound. An answer is eligible for restoration as a candidate only if it was stored as a candidate and either passes section 11.3 at now or fails only because its signer's certificate validity has ended. A candidate of the second kind counts only once it passes section 11.3, after the verifier learns a renewal while the answer is fresh. It loads its keyring, pins and floor before its evidence. A verifier that loses its stored state loses its evidence with it, as it loses its pins (section 8.4).

The verifier MUST restore stored revocation evidence, including answer roles and dropped-candidate bounds, only from local state it trusts to be intact and current. It MUST NOT restore such evidence from a directory response or other untrusted input. The embedded envelopes authenticate the revocation fact, and the verifier trusts the stored record for the bound. Nothing signs the record: a changed record can relax the bound, so that a later R counts while a dropped candidate still passes section 11.3, or tighten it, so that the device key is left out until a deadline of the changer's choice. The same holds for the role stored with each answer: a changed role can make an answer that the third rule dropped a candidate again.

Of several answers whose embedded envelopes prove the same revocation, the verifier keeps one as the proof of the fact. It MUST keep one with a sign-out or a root key change before one with a device revocation, because a later root key change can end what a device revocation proves (section 11.3) and a change that keeps the key does not end the other two. Among equals it keeps any one. The reference implementation keeps the one whose envelope is lexicographically smallest by raw bytes, whatever the intake order.

The reference implementation has a type for this state, `DirectoryState`, next to the keyring and the pins. As for the keyring, the caller stores the bytes: the certificates it added, the pins with their changes, the floor that `DirectoryState::clock_floor` returns, and the evidence that `DirectoryState::revocation_evidence` returns. `DirectoryState` checks every now it is given against its floor and refuses an earlier one with `clock_went_back`; the answered at of an answer never raises the floor. It cannot cover the keyring, which the caller changes directly with the reading of the same floor. A state built again from stored parts starts from the floor the caller gives it, which must be the highest floor the caller trusts.

## 11. Verification

### 11.1 Verifying a hub key certificate

The verifier has the hub root key of section 3. It MUST:

1. Verify the envelope by storage section 6.2 as structure type 48 with the hub root key. A root key or signature that is not ML-DSA-87 gives `unsupported_algorithm`, another signer `wrong_signer`, a failed signature `bad_signature`.
2. Parse the payload by section 6.2.
3. Issued at more than 300 seconds after now: `not_yet_valid`.

The valid until is not checked here. Adding the certificate to the keyring then follows section 6.5, which can give `role_conflict`.

### 11.2 Using a hub key

To verify an envelope signed by a hub working key of a role, the verifier takes the envelope's signer key id and, at now:

1. The keyring holds no key with that id, holds it for another role, holds it as revoked, now is more than 300 seconds before its earliest issued at, or now is at or after its latest valid until plus 300 seconds: `wrong_signer`.
2. Otherwise it verifies the envelope with that key, then applies the rule of the role: the grant cut-offs of section 6.4 for a grant key, the publication record rule of posts section 12.5 for a media key, and the retirement check of sections 11.3 to 11.5 for a directory key.

### 11.3 Verifying a key standing answer

The verifier has its keyring and its pins. It MUST, in this order:

1. Look up the directory key under the envelope's signer key id by section 11.2, then verify the envelope by storage section 6.2 as structure type 49 with it. A failed lookup is surfaced at the signer check of storage section 6.2, not at the lookup: the envelope framing is parsed first, then the structure type, the parameter set and the signer are checked in that order. So a wrong type gives `wrong_structure_type` and an envelope signed by an ML-DSA-87 key `unsupported_algorithm`, whatever the lookup found, and a signer the keyring does not let the verifier use gives `wrong_signer` before the signature is checked.
2. Parse the payload by section 7.2.
3. The directory key is retired, or the answered at lies more than 300 seconds before the key's earliest issued at: `wrong_signer`. An answer dated before the root certified its signer is not legal, because the hub uses a key only after the root certified it (section 6.3).
4. Answered at more than 300 seconds after now: `not_yet_valid`.
5. Now at or after answered at plus 86400 plus 300 seconds: `expired`.
6. No pinned root key for the answer's account: `wrong_signer`.
7. Verify the certificate by identity section 8 with the pinned root key and the answer's account. This gives `wrong_structure_type`, `unsupported_algorithm`, `wrong_signer`, `bad_signature`, the payload errors, `wrong_account` or `not_yet_valid`. Then the certificate's issued at more than 300 seconds after certified at: `not_yet_valid`.
8. If revoked is 1, for a device revocation: verify it by identity section 9.1 with the pinned root key and the answer's account, then, if it names another key id than the certificate's device key, `revocation_mismatch`. For a sign-out: verify it by identity section 9.2 with the certificate's device key and the answer's account. Then the revocation's signed at more than 300 seconds after R: `not_yet_valid`.

If the root key of the account changed (section 8.6), "the pinned root key" of steps 7 and 8 is found so:

- **The certificate.** Its signer is a key of the pinned chain, current or replaced: otherwise `wrong_signer`. The verifier verifies the certificate with that key. Then it goes through the changes from the one that replaced the signer on, until one does not list the device key as going on. If that one does not list it at all: `wrong_signer`. If it lists it as ended, that change ends the device key, and an answer without a revocation gives `wrong_signer`.
- **A device revocation.** Its signer is a root key that was current after the last change that lists the device key as going on, or from the certificate's signer on if none does, and before the change that ends it, if one does: otherwise `wrong_signer`. So a replaced root key cannot revoke a device that went on.
- **A root key change, replacement or recovery as the revocation.** It is, byte for byte, the change that ends the key in the pinned chain, which the verifier verified when it took the chain: otherwise `wrong_signer`. A verifier that has not taken the change yet fetches the changes then (section 8.6), and verifies the answer again. Its signed at more than 300 seconds after R: `not_yet_valid`.
- **A sign-out** needs no root key.

So a post, a comment or a story that the hub received before a change verifies as before: a device that went on has no revocation, and one that a change lists as ended has one with R at the change, or before if it was revoked before. No protocol of content needs a new rule. A verifier that has the change accepts no answer in which the hub hides that it ended a device.

The answer then says that the certificate's device key acts for the account, with no revocation or revoked at R. The time checks come before the certificate, so a stale answer gives `expired` whatever its certificate holds, and a check that needs no network comes before one that does.

Steps 7 and 8 compare the signed times inside the embedded envelopes twice: with now, by the identity protocol, and with the hub's receipt time in the answer, plus the skew. A certificate is signed before the hub records it, and a revocation or sign-out before the hub receives it, so an inner time more than the skew after the receipt time shows an answer that cannot be true. The comparison with now comes first, so an inner time more than the skew after now gives `not_yet_valid` from the identity check, whatever the receipt time.

### 11.4 Verifying a root key statement

The verifier MUST, in this order:

1. Look up the directory key and verify the envelope as structure type 50, as step 1 of section 11.3.
2. Parse the payload by section 8.1.
3. The directory key is retired, or the answered at lies more than 300 seconds before the key's earliest issued at: `wrong_signer`, as step 3 of section 11.3.
4. Answered at more than 300 seconds after now: `not_yet_valid`.
5. Now at or after answered at plus 86400 plus 300 seconds: `expired`.

At pinning time the verifier MUST verify the statement again against its current keyring and current time, refuse a statement for another account with `wrong_account`, and only then apply sections 8.2 and 8.6.

### 11.5 Verifying a provider entry

The verifier knows the provider id it looks up. It MUST, in this order:

1. Look up the directory key and verify the envelope as structure type 51, as step 1 of section 11.3.
2. Parse the payload by section 9.1.
3. The directory key is retired, or the answered at lies more than 300 seconds before the key's earliest issued at: `wrong_signer`, as step 3 of section 11.3.
4. The provider differs from the one it looks up: `wrong_provider`.
5. Answered at more than 300 seconds after now: `not_yet_valid`.
6. Now at or after answered at plus 86400 plus 300 seconds: `expired`.

## 12. Receipt times of manifests that no post names

Storage section 12 requires that a verifier take the hub's receipt time of a manifest from a signed statement. For the manifest of a post, the publication record carries it (posts section 12.4). For a manifest that no post names, such as a story's, version 1 has no such statement.

Decision: the directory does not carry receipt times. A receipt time is the hub's fact about content, like a publication time, and belongs in a statement about that content, signed by the media key, as the publication record is. A story's manifest is named by a story, and the story's publication record carries its receipt time (stories section 6.2). For the manifest of a draft that no post was made of yet, the hub's word stands in place of a signed time (storage sections 9.2 and 12). For a manifest that nothing names:

- A fresh answer reporting no revocation supplies no R to compare with the receipt time. Such an answer proves only that the hub had recorded no revocation of the signer by the answer's answered at. A verifier with a fresh answer reporting no revocation MAY accept the manifest's signer only if it has no authenticated revocation evidence for that account and device key. If the hub records a revocation after that answered at, a manifest it received after R still verifies for this verifier until the answer passes the freshness bound, the same window as a replayed answer (section 4).
- A verifier whose answer shows the signer as revoked MUST refuse such a manifest with `wrong_signer`, because it cannot tell whether the hub received it before R. So does a verifier that has revocation evidence for the account and device key: with step 4 of section 10.3, the signer is left out or listed as revoked.

The reference implementation offers no call that verifies such a manifest. A caller looks its signer up with `ResolvedDirectory::device_key`, which follows section 10.3 and so these rules.

Rejected alternative: a directory statement of receipt times. The directory key would sign facts about content, and the hub would sign one for every manifest, which is the job of the publication record.

## 13. What the hub records and serves

The hub records what identity section 12 lists, and also:

- every hub key certificate the root signed, as it received them;
- for each provider it works with: the provider id, the identity key and the current addresses;
- the signed answers it serves, so that it can serve them again until they are 43200 seconds old.

The hub MUST:

- serve answers whose answered at is at most 43200 seconds before the time it serves them;
- sign new answers for a device key, an account or a provider as soon as it records a change to it: a certificate, a revocation, a root key, or a provider entry change, so that no answer it serves after the change says otherwise;
- set answered at by a clock that does not go back, the same clock by which it records R and certified at;
- serve the same answer to everyone who asks at the same time;
- serve no answer for a device key if the first root key change after its certificate that does not list it as going on does not list it at all (identity section 9.6). No verifier accepts one, also if the key was revoked before that change.

A later HTTP binding MUST carry:

- the hub root key, for a verifier that knows its key id only;
- the hub's current hub key certificates, all of them, so that a verifier can refresh its keyring;
- the key standing answer for a device key id, and the answers for every device key of an account, up to the cap of section 7.1;
- the root key statement of an account, with every root key change recorded for it, oldest first (section 8.6);
- the provider entry of a provider id;
- several answers in one response, each as its whole envelope, with its length;
- "no such key" as a response without a signed answer, which a verifier treats as no answer (section 7.1);
- the envelopes exactly as signed, so that a verifier can keep them and show them to others.

Like every binding, it MUST NOT make a security property depend on TLS. It SHOULD let caches keep answers for up to 43200 seconds.

## 14. Limits

A parser MUST check each limit as soon as it has read the value the limit applies to, as in storage section 14.

| Item | Limit |
|---|---|
| envelope length, payload length, extensions | as in storage section 14 |
| embedded envelope | 1 byte to the envelope length limit |
| hub key certificate validity | 1 to 7776000 seconds (90 days) |
| root signing cadence | at least every 30 days (section 6.3) |
| routine retirement of a directory key | issued at least 87000 seconds after the hub stopped signing with it (section 6.4) |
| freshness bound | 86400 seconds after answered at, plus the skew |
| age of a served answer | at most 43200 seconds |
| root key changes of an account | 0 to 32 (identity section 14) |
| provider addresses | 1 to 4 |
| provider address | 1 to 2048 bytes; a DNS name at most 253 bytes, each label at most 63 |
| clock skew | 300 seconds |

Everything else in the formats has a fixed length.

## 15. Versioning and extension

Directory structures follow storage section 15: the envelope version covers the envelope, the list of structure types, the context strings and the allowed parameter sets, and each payload has its own version byte. A verifier MUST refuse a payload version it does not know with `unknown_version`.

New kinds of answer get new structure types in the range 52 to 63, and a verifier asks only for the type it expects. New hub key roles get new role codes. A verifier that does not know a role keeps the certificate and never uses the key for a known role. A new signature parameter set for a key field gets a new payload version, because each key field has a fixed length.

An extension that changes what an answer means, such as a transparency proof a verifier must check, MUST be critical. One that only adds information MAY be optional.

## 16. Error codes

This document uses the codes of storage section 18 and identity section 16, and adds five of its own. An implementation MUST agree with the vectors on whether each case is accepted, and SHOULD report the same code, which it does if it performs the checks in the order this document gives.

| Code | Meaning here |
|---|---|
| `malformed` | the bytes break the format, as in the storage protocol; also a time, state, address or provider id that breaks a rule of this document, such as an address outside the grammar of section 9.3 |
| `over_limit` | a length, count or validity above its limit |
| `unknown_version` | an envelope or payload version the implementation does not know |
| `unknown_critical_extension` | a critical extension of unknown type |
| `unsupported_algorithm` | a key or signature of a parameter set the structure or field does not allow |
| `wrong_structure_type` | the envelope holds another structure type than expected; also a revocation that is none of a device revocation, a sign-out, a root key change, a root key replacement and a root key recovery |
| `wrong_signer` | the envelope names a key the keyring or pin does not allow for it; an answer signed by a retired directory key, whatever its answered at; an answer dated more than the skew before its signer's earliest issued at; no pin for the account; no answer for a key |
| `bad_signature` | a signature does not verify |
| `not_yet_valid` | an issued at or answered at more than the skew in the future; a device certificate issued, or a revocation signed, more than the skew after the hub's receipt time in the answer |
| `expired` | an answer at or past the freshness bound |
| `wrong_account` | a certificate or revocation names another account than the answer; a root key statement for another account than the one the verifier asked about |
| `wrong_provider` | a provider entry for another provider than the one looked up |
| `revocation_mismatch` | a device revocation in an answer names another device key than the answer's certificate |
| `root_key_changed` | a root key statement, or a pin, names another root key than the one pinned for the account, and no root key changes lead from one to the other |
| `root_key_replaced` | the root key changes lead to the statement's root key through a replacement that the pin does not have, and nobody agreed to a root key; or somebody agreed to another one than the statement names (section 8.7) |
| `root_key_recovered` | the root key changes lead to the statement's root key through a recovery that the pin does not have, and the verifier has not said that it tells the person; or it said so of another root key than the statement names (section 8.8) |
| `broken_chain` | the root key changes served for an account do not follow one another, or do not end at the root key of its statement |
| `role_conflict` | a hub key certificate names a key the keyring holds for another role |
| `clock_went_back` | a verifier's reading of now is earlier than one it used before (section 1). A local error: no party sends it to another |

## 17. Test vectors

The file `crates/ws-protocol/tests/vectors/directory-v1.json` holds machine-readable test vectors. As for the other vectors, the vectors decide when this document and the reference implementation disagree, and the reference tests check every vector and regenerate the file on each change. They cover every error code of section 16 and, with cases that break two rules at once, the order of the checks.

The file is JSON with these members:

- `keys`: the signing keys by name: `algorithm`, `seed`, `verifying_key` and `key_id`. `hub-root` is the hub root key, `other-hub-root` a hub root key of another hub, `root`, `other-root`, `second-root` and `third-root` account root keys, `device`, `other-device` and `new-device` device keys, `provider` a provider identity key, and the `hub-` keys the hub working keys of their name.
- `accounts`: account ids by name, in hex.
- `hub_root`: the name of the hub root key every case uses.
- `hub_key_certificates`: certificate cases. Each has `envelope` (hex), `keyring` (the names of earlier cases of this list that the keyring holds before this one is added), `now`, and `expected`: either `{"result": "error", "code": ...}`, or `{"result": "ok", "id": ..., "contents": ...}` with the content id of the envelope and every parsed field. A case passes when adding it to that keyring gives the outcome.
- `keyring`: the keyring every later case uses. `certificates` names the cases of `hub_key_certificates` it adds, in order, at `now`.
- `pins`: the root key pinned for each account, by name, for the key standing cases.
- `hub_key_lookups`: using a hub key (section 11.2). Each has `role`, `key` (by name) and `now`, and `expected` with the merged state, since, earliest issued at (`issued_from`), latest valid until and grant cut-offs.
- `root_key_changes`: root key change, replacement and recovery envelopes (sections 8.6 to 8.8) that later cases name. Each has `envelope` (hex). They carry no outcome of their own.
- `key_standings`: each has `envelope` (hex), `now` and `expected`, with the account, device key id, signer, times, certificate and revocation content ids, and revocation kind. A case with `pinned` replaces the pin of `pins` by that root key, with the changes that `pinned_changes` names, oldest first. A case with `pad_with_zeros_to_len` is padded with zero bytes to that length first.
- `root_key_statements`: each has `envelope`, `account` (the account the verifier asked about, by name), `pinned` (the root key pinned for that account before the case, by name, or `null`), `now` and `expected`. `pinned_changes` names the changes of the pin and `changes` those served with the statement, oldest first; a case without the member has none. `agreed` names the root key that the person agreed to (section 8.7); without it, nobody did. `told` names the root key of which the verifier tells the person that a recovery leads to it (section 8.8). A case passes when pinning by sections 8.2 and 8.6, which verifies the statement and compares its account first, gives the outcome. `pinned_changes` in `expected` is the number of changes in the pin afterwards. After an error, the pin is the one from before.
- `provider_entries`: each has `envelope`, `provider` (the name of the key whose key id is the provider id looked up), `now` and `expected`.
- `directory_answers`: the steps of section 10.3, for a verifier that holds the keyring and the pins above. Each has `pins` (root keys pinned in addition to `pins` above, by account and key name), `history` (earlier resolutions, in order, each with `standings` and `now` as below, which the verifier runs first and whose outcome the case does not check), `evidence` (the names of cases of `key_standings` that the verifier restores as revocation evidence by section 10.4 at the case's `now`, in order, before it resolves, each stored as the proof and as a candidate), `standings` (the names of cases of `key_standings`, each verified at the case's `now`, and left out if it fails), `now`, and `expected`: for each listed key, its device key answer (account and revoked at, or `null`) and whether a publication record signed by it would find a hub media key (`ok` or the error code).

The signatures were made in the deterministic mode of FIPS 204, so an implementation can reproduce every envelope byte for byte from the seeds. The command that regenerates the file is in its `regenerate` member:

```sh
WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test directory_vectors
```

Regenerating is only for deliberate changes to the format. A change that alters the vectors is a change to the protocol, and this document changes with it.

## 18. Open questions

These are undecided. None of them blocks version 1 of the formats. Each lists the constraints this document already puts on the answer.

1. Key transparency. Section 8.5 says what it would add. Constraints: it MUST close the split view and the first-contact gap of section 8.4, MUST let the account's own devices find every root key statement made for their account, and MUST NOT depend on TLS. Proofs would come as a critical extension or a new payload version of the root key statement. A log would also expose a false root pin made with a stolen directory key before a verifier learned of the key's retirement, which version 1 cannot detect (section 4).
2. Recovery for accounts whose root key is lost (identity section 18, question 2). Section 8.6 answers the change that the old root key signs, section 8.7 the loss of an organisation's root key, and section 8.8 that of a person who allowed the way back by mail. For a person who did not, another root key stays `root_key_changed`. Key transparency would also show a verifier that pinned a replaced root key which change is the real one.
3. Hub root key rotation and revocation. Version 1 replaces the hub root key only with an app update. A rotation could be a certificate of the new root key signed by the old one, with type code 52 as a candidate. A stolen hub root key can sign anything a revocation could say, so revoking it needs an app update.
4. Withheld hub key revocations. A verifier that never receives the certificate revoking a working key keeps trusting it until the key's certificates expire, up to 90 days (section 4). A signed keyring statement would be a list of all current certificates with a time, signed by the directory key and fresh by section 10. A verifier that requires a fresh authenticated keyring statement can detect missing certificates or fail closed when the statement is withheld. It does not help against a stolen directory key, which would sign a false list, unless the root signs it, which needs the root online.
5. Receipt times of manifests that no post or story names (section 12).
6. Answers about the hub's own working keys. Version 1 takes them from certificates only. Storage section 12, question 4, asks the directory for the currently usable hub grant and media verification keys. The keyring answers it: every key of the role that the keyring lets a verifier use at now (section 6.5). During a rotation more than one key of a role can be active, and no signed field says which one the hub uses for new signatures. No party needs that in version 1: a provider and a viewer look a key up by the signer key id of what they verify, and the app gets grants from the hub and does not check which key signed them. Whether a later version needs a signed statement of the key the hub signs with is open.
7. Privacy of lookups. A hub learns which accounts a viewer looks up. Fetching every answer for every followed account in one batch, at fixed times, hides some of it. Whether to go further is open.
8. The concrete numbers: the freshness bound of 86400 seconds, the serving age of 43200 seconds, the certificate validity of 90 days and the root signing cadence of 30 days need checking against real use before version 1 is frozen.
9. A cargo-fuzz target for the directory parsers. Done: [`directory`](../../fuzz/README.md).
10. Records that outlive their media key. A derivation or publication record kept outside the hub stops verifying when its media key's certificates end, if the hub signed it again instead of renewing them (section 4). A statement that keeps such a record valid, or a rule that the hub always renews, is open.
11. Revocation evidence across devices and reinstalls. A verifier keeps the device revocations it authenticated (section 10.4), but loses them with its stored state, as it loses its pins. Whether a viewer should get revocation evidence from somewhere other than the hub, such as the account's own devices, is open.
12. A bound on R. A compromised directory key can report an earlier R than the true one with a genuine revocation, and verifiers refuse what the key signed between the two (section 4). R is the hub's statement, so version 1 cannot bound it. Key transparency, or a receipt for the revocation that the account's own device keeps, would let the account show the true R.
13. Keys claimed by two accounts. A verifier leaves out a device key that fresh answers attribute to two accounts (section 10.3), because it cannot check which account holds the key. A compromised directory key can so make a device key unusable for up to the freshness bound after each answer it signs. Proof of possession that verifiers can check, such as a statement the device key signs for its account, would let a verifier keep the true account.
