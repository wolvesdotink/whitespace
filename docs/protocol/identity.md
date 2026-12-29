# Whitespace identity protocol, version 1

Status: draft, 2026-12-22. The reference implementation is the `identity` module of `crates/ws-protocol`. The hub's records and checks are implemented in `crates/modules/identity`. Replacing the recovery phrase (sections 6.4, 6.5, 9.6 and 9.7) is built in the order of section 19.

This document defines which keys act for which account, how an account's root key certifies and revokes device keys and deletes the account, and how the app signs every API request with a device key. It is written so that anyone can build a hub, an app or a verifier from this text alone, under any licence, without our code.

It covers what is signed, how it is encoded and how it is verified. It does not cover the HTTP API: endpoints, status codes and how a client fetches certificates. It does not define the key directory either: that is `docs/protocol/directory.md`, which carries the certificates and revocations of this document in signed, timed answers. Section 12 states what the hub must record so that the directory can be built on it, and section 18 lists what stays open.

The storage protocol, `docs/protocol/storage.md`, is the companion document. This document reuses its conventions, its envelope and its error codes, and refers to its sections as "storage section N".

## Contents

1. Conventions
2. Overview
3. Roles and trust
4. Threats
5. Account ids
6. Keys
7. Encoding and signatures
8. Device certificate
9. Revocation and account deletion
10. Signed requests
11. Replay protection
12. What the hub records
13. Time
14. Limits
15. Versioning and extension
16. Error codes
17. Test vectors
18. Open questions
19. The order of building root key changes
20. An organisation's account
21. Openers
22. Approval by a device that is signed in
23. The way back by mail

## 1. Conventions

The key words MUST, MUST NOT, SHOULD, SHOULD NOT and MAY have the meanings of storage section 1, and so do the other conventions there: unsigned big-endian integers, `bytes[n]`, lowercase hex, BLAKE3 with 256-bit output, and ML-DSA in pure mode with a context string.

Also:

- ASCII means the bytes of the given characters, with no terminator.
- Base64url means the URL-safe alphabet of RFC 4648 section 5, without padding.
- A key id is the key id of storage section 6.4: BLAKE3 over the encoded verifying key, tag byte included.

## 2. Overview

Every account has one root key and one or more device keys.

1. When a user creates an account, the app generates a root key and a device key. The root key signs a device certificate, which says that the device key acts for the account. The app sends the root key's verifying key and the certificate to the hub, in a request signed by the new device key (section 10.8). The hub assigns the account id before the certificate is signed, see section 5.
2. The app signs every API request with its device key. The hub looks up the device key by the key id the request names, checks that a valid certificate of the account's root key covers it and that it is not revoked, and verifies the request.
3. A second device gets its own device key. The root key signs a certificate for it, and the second device sends the certificate in a request it signs with its new key (section 10.8). The account holder brings the root key to it by typing their recovery phrase (sections 6.1 to 6.3).
4. A device that signs out signs a sign-out with its own key. The root key can revoke any device key of the account with a device revocation, for example after a phone was lost.
5. Anyone who knows an account's root key can check every device certificate and revocation of that account without trusting the hub.

## 3. Roles and trust

### Account holder

A person with an account. They hold the root key in their recovery phrase (sections 6.1 and 6.2), and one device key per signed-in device. The account holder is trusted for one thing: the choice of which device keys act for the account.

An organisation can have an account too. Its keys are held by several people, see section 20.

### Device

One installation of the app, signed in to one account. It holds its own device key and never shares it. A device is trusted to act for the account while its key is certified and not revoked. It is not trusted to change which other devices act for the account.

### Hub

The central server. It assigns account ids, stores each account's root key, certificates and revocations, records when it received each of them, and verifies every API request. It is trusted for:

- assigning account ids that are unique;
- availability: it can refuse any request, account or certificate;
- recording honestly when it received a revocation (section 9.4);
- passing on certificates and revocations, within the limits of the directory protocol, `docs/protocol/directory.md`;
- keeping the rules for new devices (section 9.7), which no other verifier can check.

The hub is not trusted to make a key act for an account. It cannot sign a device certificate, because it does not hold the root key. Whether it can replace the root key itself depends on the directory, see section 4.

### Verifier

Any party that checks a certificate, a revocation or a request: the hub, a viewer's app, a storage provider. A verifier trusts its own copy of the root key or the key directory for the root key, and checks everything else.

## 4. Threats

This section states what each kind of attacker can and cannot do when every party follows this document.

### A network attacker

The protocol makes no security property depend on TLS. An attacker who can read and change all traffic cannot:

- make a request that the hub accepts, or change any signed part of one: method, path, query, body, time, nonce, account, key id or audience (section 10);
- replay a request the hub has already accepted (section 11), or replay a request for one hub to another hub or to a storage provider;
- forge a certificate, revocation or sign-out.
- make the hub record a device key it saw in flight, in a certificate on its way to the hub, for any account but the one the key's holder enrolled it for (section 10.8).

It can:

- block, delay or drop requests, enrolments among them. A device whose enrolment is dropped is not certified until the app sends it again. A request delayed by more than the allowed clock skew is refused as expired, so the attacker can make the app's requests fail.
- hold a request back and deliver it later within the clock skew, before the app's own copy arrives. The hub then accepts the attacker's copy and refuses the app's copy as a replay. The request runs once, as the app signed it, so this only reorders requests and makes the app see an error.
- see every request and its headers unless the transport hides them. A signed request reveals its account and device key id.
- change anything the signature does not cover: request headers other than the signature header, and responses. Section 10.6 says what a server must ignore for that reason. An attacker can alter HTTP response metadata or interrupt delivery. Section 10.9 authenticates the signed export header and the encrypted chunk sequence. The device verifies supplied certificates individually against its trusted hub root. Other identity HTTP responses, including deletion status and error responses, are unsigned and can be changed in transit.

### A stolen device

A signed-in device holds one signing key, its own device key (section 6.2). An attacker who has it can act for the account until the key is revoked, which takes the recovery phrase. They cannot:

- certify a new device key, because that needs the root key;
- revoke another device key of the account (section 9.3);
- make their own sign-out take effect earlier than when the hub receives it (section 9.4), so they cannot use it to invalidate what the device did before;
- delete the account (section 9.5).

The device that created the account is the exception until the account holder has confirmed that they kept the phrase. Until then it stores the root key too, and an attacker who can read that storage has what a stolen recovery phrase gives (next heading).

### A stolen recovery phrase

Whoever holds the phrase holds the account: they can sign in on a device of their own, revoke every device of the holder and, once their own is no longer new (section 9.7), delete the account. The phrase alone says which account it is (section 6.3). A revocation ends one device key, and the phrase certifies the next one. The holder takes the account back by replacing the phrase, if they do it in time: section 6.4 says who wins when. Until the app offers that, the holder can block the devices they do not know, which stops no new sign-in, or delete the account. The holder sees the thief's device in the hub's list of the account's keys, unless the hub hides it.

### A malicious hub

It cannot:

- make a device key act for an account in the eyes of a verifier that knows the account's real root key. That needs a certificate signed by the root key.
- forge a request of a device, or make a request for another account count for this one.
- forge a revocation or a sign-out.

It can:

- refuse, delay or drop any request, certificate or revocation, and delete accounts.
- hide a revocation from other verifiers, or claim it received one later than it did. Verifiers rely on the hub for revocation, see section 9.4.
- replace an account's root key in what it tells verifiers, and then certify device keys with a root key it made. A verifier that has not pinned the root key and does not use key transparency cannot detect this. This is the gap that storage section 12 already names, and section 18 keeps it open.
- see every request.

### A malicious storage provider

A provider never needs to verify identity structures. If it accepts device-signed requests in a later version, the audience (section 10.2) keeps requests for the hub from being replayed to it and the reverse.

### What this design does not protect

- Root key authenticity against a hub that controls the directory, for a verifier that has not pinned the root key. The directory protocol pins root keys (its section 8.2) and does not protect first contact or against a split view (its section 8.4).
- Revocation freshness beyond the directory's bound. A verifier knows of a revocation only when the hub tells it, and the directory protocol bounds how stale that knowledge may be at 86400 seconds plus the skew (its section 10).
- Responses. Section 10.9 authenticates the signed export header and the encrypted chunk sequence of a sealed export. Other identity HTTP responses, including deletion status and error responses, are unsigned and can be changed in transit. See section 18.
- Confidentiality of requests. A signed request is not encrypted. TLS hides it from the network, and this document makes no claim about that.
- Unlinkability. Every request names the account and the device key.

## 5. Account ids

### 5.1 Decision: the hub assigns account ids

An account id is the 16-byte `AccountId` of the storage protocol (storage section 8). The hub assigns it when it creates the account. The first device certificate is signed over the account id, so the hub hands the id out before it creates the account, and creates the account once that certificate arrives (section 8). An id the hub handed out counts as assigned, also if no account is ever created with it. The hub MUST NOT assign an account id twice, also not after an account was deleted. The hub SHOULD draw account ids from a secure random source, so that an account id does not reveal when the account was made or how many accounts exist.

Account ids are scoped to one hub. Two hubs may assign the same account id to different accounts. Every structure in this document names its account, and a verifier gets the root key for that account from the hub it trusts for it, so a statement for an account on one hub does not verify for another account.

Why the hub assigns the id, and the id is not derived from the root key:

- An account keeps its id when its root key changes. A root key changes after a compromise, after a recovery, or in a planned rotation (section 18). Follows, posts, manifests and grants name the account id, so they keep working. An id derived from the root key would change with every root key. An id derived from the first root key only would name a key that, after a compromise, the attacker holds.
- A derived id would need to be longer. At 16 bytes, a truncated hash gives about 2^64 collision resistance, so someone could make two root keys with the same id and show each to different verifiers. Second-preimage resistance would be 2^128 work, or about 2^64 with Grover's algorithm. Both are below NIST category 3, the level the plan sets for signatures. A safe derived id needs 32 bytes, and every storage structure that names an account would change. A hub-assigned id needs no hash property at all: its uniqueness comes from the hub's records.
- A derived id does not protect against the hub as much as it seems to. Storage section 12 requires that the hub cannot silently replace an account's root key. A derived id makes the first root key self-certifying. But recovery after a compromise needs some party to vouch for a new root key, and in this design that party is the hub. So the protection against a silent replacement must come from making every root key change visible to the account's devices and to verifiers, through key transparency or pinning. A derived id does not remove that need. It only covers accounts that never change their root key.

What this costs: a verifier cannot tell the right root key of an account from the account id alone. It needs the directory or its own pinned copy. The hub can replace an account's root key for a verifier that has not pinned it, as section 4 states and section 8.4 of the directory protocol repeats.

### 5.2 Changes to the storage protocol

None to the formats. `AccountId` stays 16 bytes. Storage section 12 now refers to this section for how account ids are assigned, and `AccountId` in `crates/ws-protocol` documents the same rule.

## 6. Keys

| Key | Parameter set | Held by | Signs |
|---|---|---|---|
| root key | ML-DSA-87 | the account holder | device certificates, device revocations, root key changes, root key replacements of an organisation, account deletions, backup keys (messaging section 11.2), lists of openers (section 21.4) |
| device key | ML-DSA-65 | one device | sign-outs, API requests, media manifests (storage section 8), posts (posts protocol, section 6) |

Rules:

- An account has exactly one root key at a time. The hub records it when it creates the account, and a new one with a root key change (section 9.6).
- A root key belongs to at most one account of a hub at a time. The hub MUST refuse to create an account with the root key of another one, or with one that a root key change replaced (section 9.6), and it MUST refuse a change to such a root key. Only the holder of the root key can try, because the first certificate is signed by it. So a recovery phrase never leaves a choice between accounts (section 6.3), and nobody can take a root key away from its holder. Rejected alternative: several accounts for one root key, which the app would have to list for a person who only meant to sign in.
- A root key MUST NOT sign anything but the identity structures in its row. It never signs a storage structure, a post or a request. The envelope enforces this: each structure type allows one parameter set (section 7.3).
- A device MUST generate its own device key and MUST NOT export it. A device MUST use a separate device key for each account it is signed in to. The one exception is the voice key of an organisation, which its holders pass on in the way of section 20 and in no other.
- The hub MUST refuse a certificate for a device key whose key id it has already certified for another account, and a certificate for any key id whose revocation it has recorded (section 9.4). The same holds for every device key of an account the hub deleted (section 9.5). So a key id names at most one account, and a revoked key never acts again.
- The hub MUST record a certificate only from a request signed by the device key it certifies (section 10.8). So no one can make the hub record a key they do not hold, and the one account a key id names is the account its holder enrolled it in.
- The key id of a key is computed by storage section 6.4. Because the tag byte is part of the hash, a root key and a device key never share a key id.

Room for more key kinds. Each device generates a separate ML-DSA-87 key for MLS messaging, certified by the device key. The MLS key certificate is structure type 19 under the context `whitespace/identity/v1/messaging-key-certificate`, defined in `docs/protocol/messaging.md` section 5.2.

### 6.1 Decision: the recovery phrase is the root key's seed in BIP-39 words

The recovery phrase is the 32-byte FIPS 204 seed of the root key, encoded as BIP-39 encodes 256 bits of entropy with its English word list. It is 24 words.

Writing a phrase:

1. Append the first byte of the SHA-256 of the seed to the seed. That is 264 bits.
2. Split them into 24 groups of 11 bits, from the highest bit of the first byte.
3. Each group is an index, from 0, into the word list. Write the words in this order, in lowercase, with one space between them.

Reading a phrase, in this order:

1. Split the text at white space, that is at every run of characters with the Unicode property White_Space. White space before the first and after the last word means nothing.
2. Compare each word with the list, with ASCII letters equal in either case. The first word that is not in the list is an error that MUST name its position, from 1. A reader MAY stop at a 25th word, which is a wrong count.
3. Any count but 24 is an error.
4. Turn the words back into 264 bits. If the last byte is not the first byte of the SHA-256 of the first 32 bytes, the checksum is wrong.

An implementation MUST tell the account holder which of the three errors it met, MUST NOT correct or complete a word, and MUST NOT put the phrase or a word of it into an error, a log or a request.

The word list is `bip-0039/english.txt` of https://github.com/bitcoin/bips: 2048 words of 3 to 8 letters `a` to `z`, one to a line, each line ended by a line feed. Its SHA-256 is `2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda`. The repository holds a copy with its MIT licence in `crates/ws-ffi/third_party/bip39`.

Version. The count of words is the version: 24 words of this list are version 1, for good, so a phrase written down today reads the same later. A later format MUST use another count, and a reader that knows both decides by the count.

A phrase made for a wallet. Phrases of 12, 15, 18 or 21 words have a wrong count here. A wallet's English phrase of 24 words is well formed here, because the format is the same, and gives a root key that no account has. Signing in with it ends at step 2 of section 6.3: the hub sees a public key that no wallet uses and that no account has. The other way round, a wallet accepts a Whitespace phrase and shows an empty wallet. Because the same words would then open both, an app MUST generate the seed of a root key itself, from a secure random source, and MUST NOT create an account from a phrase a person brings.

A checksum of 8 bits lets one in 256 texts of 24 wrong list words through. Section 6.3 catches those.

Rejected alternatives:

- A format of our own, or BIP-39 with a tag for Whitespace in the checksum. It would refuse a wallet's phrase at once, and nobody could check or restore a phrase with the many tools that read BIP-39. Section 6.3 stops a wallet's phrase as safely.
- A version word in front of the 24. It would make every phrase longer, and no BIP-39 tool could read it. The count does the same.
- The 64-byte seed that BIP-39 derives from the words and a passphrase with PBKDF2, from which wallets make their keys. The phrase could not be made from a root key that exists, and a forgotten passphrase would give another key instead of an error.
- A new secret from which the root key and later the messaging backup key are derived. Accounts that exist would have no phrase. The backup key is derived from the root key's seed instead (messaging section 11.2).
- The NFKD normalisation of BIP-39. The list is ASCII, which no Unicode normalisation form changes. It would only turn letters such as full-width ones into ASCII. They are a wrong word here, with its position.
- Accepting the first four letters of a word, which are unique in the list, or guessing the nearest word. A mistyped word would pass for another one.
- Word lists in other languages. A phrase would then need its language to be read, and some words are in two lists.

### 6.2 Decision: a device keeps its own key and not the root key

A signed-in device stores its own device key and, of the root key, only the public half, to check what the hub says about the account. The recovery phrase is the only copy of the root key.

- A device that signs in with the phrase MUST use the root key in memory only, to certify its device key, and MUST NOT store it. It stores the certificate, so an enrolment whose answer was lost can be sent again without the root key.
- The device that creates the account stores the root key until the account holder has confirmed that they kept the phrase. It MUST then delete it, and can no longer show the phrase. It MUST NOT delete it before the hub acknowledged the account.
- A sign-out deletes the device key. If the device still holds the root key, it keeps it, because it can be the only copy, until the account holder confirms the phrase or removes the account from the device. With this root key it MAY certify a new device key of its own (section 10.8), and it keeps the root key through that sign-in and after it, whatever the hub answers. Otherwise it deletes its record of the account, and the next sign-in starts on an empty device.
- The device that takes the last opener off the list (section 21), for an account that keeps another way back, stores the root key again. It MUST do so before it sends the list.
- Revoking a device key and deleting the account take the phrase, typed on a signed-in device. The device MUST check that the phrase's root key is this account's, sign the one statement and forget the root key again.

What this costs: an account holder who confirmed the phrase and lost it can go on with the devices they have, and can add no device, revoke none and never delete the account.

Rejected alternative: every device that signs in keeps the root key, and could then revoke a lost device or delete the account without the phrase. A thief who reads the storage of one device would hold the account for good, and revoking that device would not help, because the root key certifies the next one.

### 6.3 Signing in with the phrase

The new device has the phrase, from the account holder, and the hub root key, from the app. It MUST do this in order:

1. Read the phrase (section 6.1). On an error it sends nothing.
2. Send the hub the phrase's root key, the public half alone, and ask which account it belongs to. If none, the device stops. Then ask for that account's root key statement with the hub key certificates.
3. Verify the statement for that account id with the hub root key, as directory section 11.4 says, and compare the root key it names with the phrase's root key. If the statement does not verify, or names another key, the device stops. If the root key changes served with it lead from the phrase's root key to the one it names (directory section 8.6), the device says that newer words replaced these ones, and on which day the change was signed. Until here it has sent nothing that depends on the phrase but that public key.
4. Make a device key, certify it with the root key (section 8), store the device key with the certificate, and wipe the root key (section 6.2).
5. Send the enrolment request (section 10.8). If no answer comes, it sends the same certificate again under a new signature, so that one sign-in never leaves two device keys at the hub.

Step 2 is what tells a person that the phrase opens nothing here: a phrase with a typo that passes the checksum, the phrase of an account at another hub, or of a wallet. The hub answers for every account it has, also one without a profile, one whose profile a moderator removed and a suspended one, so each of these people gets in and can read and contest a decision. It also answers for a root key that a change replaced, so that a person with the old paper learns to look for the newer one. For the root key of a deleted account it MUST give the answer it gives for one that nobody ever had, and it answers nothing for a reservation, which proves nothing about who holds the key.

What the answer tells. A root key is public: whoever knows the id of any of these accounts reads its root key from the directory, without a signature, and the statement there names both. The changes that the directory serves beside it name every root key the account had. So who holds a root key and asks for its account learns what the directory already says, and nothing about a profile, a suspension or a deletion. Nobody can go through root keys: finding one means guessing 256 bits. The public key of a wallet's phrase, or of one with a typo, tells the hub nothing it could use: no wallet uses this key, and the phrase does not follow from it.

What a hub that lies about the account can do:

- It names no account, or refuses. The person cannot sign in, which a hub can always bring about.
- It names an account with another root key. That account's true statement names the other key, and the device stops in step 3.
- It names an account of its choice and signs a false statement, that this account has the phrase's root key. The device then enrols for that account id, with a certificate that the phrase's root key signed. The hub gains no key: the device key stays on the device, and the certificate holds for no verifier that knows that account's real root key (section 4). The person does not get into anybody's account. They see what the hub shows them, as after any false statement at first contact (directory section 8.4).

Rejected alternatives:

- Asking for the account's handle beside the phrase. A person whose account has no profile, or whose profile was removed, would be locked out for good, and one who mistypes or forgot the handle until they find it.
- Asking with the root key's key id instead of the key. The hub would have to keep the id beside the key only for this, and learns as much from it.

### 6.4 Decision: the phrase and an older device together outrank either alone

A thief who has the phrase can sign everything its holder can. The hub cannot tell the two apart by the phrase, so it looks at a second thing: how long the device that asks has been signed in. A device is **new** for 14 days after the hub recorded it. The device that created the account is never new. Section 9.7 gives the exact rules. In short:

| What the person has | What they can do |
|---|---|
| the phrase and a device that is not new | replace the phrase, block any device for good, delete the account, all at once |
| the phrase and a new device | sign in, act as the person, and block any other device except a new one that signed in earlier. The block pauses the device at once and becomes final when the asking device stops being new. Only replacing the phrase lifts it |
| a device without the phrase | act as the person. It can block, replace and delete nothing |

A paused device can do two things until the block is final: sign out, and replace the phrase if its holder types the old one and the device is not new. Replacing the phrase ends every pause and every device the holder does not keep. So an owner whom a thief paused gets back in with what the thief lacks, an older device, and an owner who lost a phone stops it on the same day with what the finder lacks, the phrase.

Who wins, at a hub that follows this document. "Older" means not new.

| Case | Who wins | How long it takes |
|---|---|---|
| The owner has an older device and the phrase, the thief the phrase. The owner acts after an hour | the owner | at once. Until then the thief posts and reads as the owner, and can delete single posts |
| The same, the owner acts after a month | the thief, if they replaced the phrase or blocked the owner's devices for good. If they only waited, the owner still wins at once | the thief can act from day 14 |
| The thief adds a device first and waits | the owner, if they act before day 14. Then a block the thief asked for is final. Without one, the first to act wins | 14 days for the owner to act without a race |
| The owner has only the phrase, and so has the thief | whoever signed in first. They pause every later device at once, and replace the phrase when their 14 days are over | 14 days after the first sign-in |
| The owner's only device is new, and the thief has the phrase | as the row above | as the row above |
| The thief has the phrase and a stolen older device that is still signed in. The owner has the phrase and another older device | whoever acts first | at once |
| The same, but the owner has no other older device | the thief | at once |
| The thief has a stolen phone and no phrase, the owner only the phrase | the owner | an older phone is paused at once and blocked for good on day 14. A phone that is itself new goes on until its own 14 days are over, and only then can the owner's later device pause it |
| The owner has a device and no copy of the phrase, the thief the phrase | the thief | day 14 |
| The hub is hostile and has no phrase | nobody can take the account, for a verifier that pinned its root key (directory section 8.4). The hub can refuse the owner's change and hide it | as long as the hub likes |
| The hub is hostile and works with a thief of the phrase | the thief | at once |

These cases stay lost: the thief holds the phrase and the owner's only older device; the owner has no copy of the phrase and a thief has; the owner notices only after the thief used the end of the 14 days; the thief signed in before an owner who has no older device; and a hub that helps the thief. The staff cannot give an account back, because the hub never decides which key is the right one. What a thief posted, read or deleted meanwhile is not undone. A new device can also export the account's data (section 10.9).

What the wait costs an honest person who lost their phone today: they sign in on a new one, use the account at once and pause the lost phone at once. If the lost phone itself signed in less than 14 days ago, they can pause it only when those days are over: until then the hub would have to let a thief who signs in second pause the owner. For 14 days they cannot replace the phrase or delete the account. A person who signs in to a browser anew each time never has an older device there, and has to stay signed in on one device for 14 days before they can do either.

Why 14 days: a pause already covers what is urgent, so the wait can be long enough for an owner who does not open the app on a two-week holiday. It also has to leave time for a deletion within the month that article 12(3) of the GDPR gives.

Rejected alternatives:

- Older devices cannot be blocked at all by a new one, without a pause. A person who lost an unlocked phone could not stop it for 14 days. That happens more often than a stolen phrase.
- A device without the phrase can object to a new one, or stop it. The finder of a phone could then keep its owner out for good. The price is the lost case of an owner without a copy of the phrase.
- No wait when the account has no other device. An owner who had signed out everywhere would lose the account to a thief at once, and nobody would be told.
- The phrase alone suffices, as section 9 has it today. A thief wins every case at once.
- A device's signature inside the change, for every verifier to check. It proves nothing to them: a thief certifies a device of their own with the phrase, and only the hub's records say how old a device is.

### 6.5 Replacing the phrase on the device

The device MUST do this in order. Its account record is what it stores of the account by section 6.2. An account with openers can do it without a phrase, as the end of this section says.

1. Read the account's root key statement and changes from the directory and verify them (directory section 8.6), and the hub's list of the account's device keys (section 9.7), page by page. If this device is new, say from when it can replace the phrase, and stop. If the account has 24 changes or more, say that it can make no more here, and stop: the other 8 are for the way back by mail (section 9.6).
2. Let the person type the old phrase, unless this device still holds it, and check that it gives the account's current root key.
3. Show the account's other devices that are not revoked, those that are not new first, with the day each signed in. None is selected. The person selects those to keep. This device stays.
4. Generate the new root key in memory, show its phrase, and let the person confirm that they wrote it down, as at the creation of the account. Say that the old phrase holds until the app says otherwise.
5. Ask the hub which account the new root key belongs to, as section 6.3 does. If it names one, the person needs new words: go back to step 4. Nothing is signed yet, so a false answer costs nothing else. Check the devices to keep and sign the change with both root keys (section 9.6), store the signed envelope in the account record in one write, and wipe both root keys. The new root key also signs which key the devices seal the backups of messages to (messaging section 11.2), and that statement is stored with the envelope. Neither holds a secret.
6. Send the envelope in a signed request, with the stored statement. If no answer comes, also after a restart, send the same envelope again under a new request signature.
7. Read the root key statement and the changes from the directory, whatever the hub answered, because the answer is not signed. The last root key of the verified chain decides:
   - The new root key of the stored change. Store the new pin. Then replace the public half of the root key in the account record and drop the envelope, in one write. A crash in between repeats this step. Only then say that the new phrase holds and that the old one can be destroyed. If the hub has backups of messages that are sealed to a key before, seal them to the new one first, or say that some are left (messaging section 11.3). The new phrase opens those too.
   - Still the old root key. Go back to step 6. But if the statement was answered more than 86700 seconds after the stored change's signed at, the change can no longer be recorded (section 9.6): drop the envelope and say that the old phrase still holds.
   - Another root key. The words were replaced on another device, instead of this change or after it. Drop the envelope and say that only the words the other device showed count, and that those on both papers do not.

Until the envelope is dropped, the app says to keep both papers.

If the hub refuses the change, for example with `revoked` because a device to keep was signed out meanwhile, the device keeps the envelope, because the refusal is not signed. It reads the keys again, and lets the person type the old and the new phrase from the two papers. Then it signs a change with the same new root key, the devices as they are now and a signed at not before the first one's, and stores it in place of the first, in one write. So a forged refusal costs the person only the typing: whichever of the two changes the hub records, the same new phrase holds.

| Interrupted | What holds | What the device does at its next start |
|---|---|---|
| before the write of step 5 | the old phrase. The new words are worth nothing | nothing is stored. It starts again with new words if the person asks |
| after it, before the hub recorded the change | the old phrase | sends the stored envelope again |
| after the hub recorded it, before step 7 | the new phrase | sends again, gets the recorded result, does step 7 |

**By an opener.** Where the account has openers (section 21), one of them can take the place of both phrases:

- Step 1 also reads and verifies the list of openers. Step 3 shows each with its name and day, and none is selected. The device seals the new root secret to those that the person selects, and signs the first list of the new root key (section 21.6). So does a change to a new phrase.
- In step 2 the person uses an opener, or the device takes the root key that it holds.
- The change can bring a new opener, made for the new root key. The device MUST refuse one whose id is on the list already: a password manager can hand out the passkey that somebody took. Without a new one, the opener of step 2 MUST be one that stays.
- Step 4 shows nothing, and step 5 asks nobody whose the new root key is. Before the write, the new opener, or without one that of step 2, MUST open its copy of the new root secret, and that MUST be the new root key. A new passkey does it with the secret of a use, not with the one of its creation. The request names it as the one that opened its copy (section 21.6). The record then holds the envelope, the statement, the list and the sealed copies, and no secret of the new root key. The change, the statement, the list and the copies go to the hub in one request (section 9.6).
- After a refusal the person uses an opener that the stored change kept or brought. One that it kept gives the old root secret through the hub's list, and the new one through the stored copy. If the change brought a new opener, the next one MUST bring the same: the hub may have recorded either of the two, and an opener that is in one of them alone may open nothing.
- An opener that stays opens the account before and after the change, so there is no paper to keep and none to destroy. A phrase that the account had opens nothing afterwards.

| Interrupted | What holds | What the device does at its next start |
|---|---|---|
| before the write of step 5 | the old root key. A new opener opens nothing | nothing is stored. A root key that it held is still there |
| after it, before the hub recorded the change | the old root key | sends the stored request again |
| after the hub recorded it, before step 7 | the new root key, for the openers of the new list | sends again, gets the recorded result, does step 7, which deletes a root key that it held |
| for more than a day | the old root key | drops the envelope. A new opener opens nothing |

Rejected: an opener that does not stay as the only one the person uses, after which nothing has shown that one of the new list opens the account. Rejected: a list with the new opener before the change. A paused device cannot send one, and its entry would name the root key that somebody else may have.

So at every moment one of the two papers holds, unless another device replaced the words too, and the person has confirmed both. The person can also type a phrase to ask whether it is the account's: the app compares it with the pinned root key and sends nothing. A device that signs in with a phrase whose root key the changes show as replaced says so at step 3 of section 6.3.

Rejected alternatives: keeping the new root key on the device until the hub answered, which would put it back into storage (section 6.2), where the signed envelope does the same job; and sending first and showing the words afterwards, which loses the account in a crash between the two. Also rejected: showing the new words before the choice of the devices. The change is sent right after the person typed the new words back, so nothing stands between a confirmed paper and the change that makes it count.

**Notices.** A device compares the account's keys and changes with those it has shown, when the app starts, when it comes to the front, and once a day. It shows each difference until the person dismisses it on that device. A key that has signed out again counts too. The hub also wakes the other devices with a push: the branch `push-hub` builds `PushProvider` and the event `identity.account_keys_changed`, which the identity module publishes when it adds a device. A pause, a replaced phrase and another email address (section 23.1) publish the same event, with the device that asked for it as the one that is not told.

| What happened | Who sees it | The sentence | What the person can do there |
|---|---|---|---|
| A device signed in | every other device | "Someone signed in to your account on 22 December." | dismiss it, or say that it was someone else |
| This device was paused | this device, in place of the app | "Another device of your account blocked this one." | make a new root key, if this device is not new, or sign out |
| Another device was paused | the devices still active | "A device of your account was blocked and will be signed out for good on 5 January." | dismiss it, or say that it was someone else |
| The email address came, changed or went, or its way back was switched on or off | every other device that is not paused | "The way back into your account by email was switched on, for mira@mail.example. That was on 22 December." A device takes the consent that it finds first as known | dismiss it, look at the address, or say that it was someone else |
| The root key was replaced, this device stays | every device kept | "Your account got a new key on 22 December. Only the passkeys that were chosen then, or the words that were shown, open it now." The device that replaced them shows it for every replacement but its own, and for its own too if it cannot tell that it was | dismiss it, or read that only the new words help if it was not them |
| The root key was replaced, this device ended | this device, in place of the app | "Your account got a new key on another device, and this one was signed out." | sign in with a passkey that stayed, or the new words |

"Someone else" means that someone has the words, and blocking one device does not stop them from signing in again. So the app then offers a new root key, on one page that leaves out the device that signed in. A new device cannot do that yet, and the page says from which day it can. Until then it blocks the device that signed in, and leads to the list of devices, where the person can block one they do not know. The app says so at each start until the root key is replaced.

The app lists the account's devices in its settings, where the person blocks a lost one. For that they type the phrase again, because step 4 of section 6.3 wiped the root key. If the hub cannot pause that device yet (section 9.7), the sentence is: "That device signed in shortly before this one. It stays signed in, and you can block it from 3 January." A question about a lost device right after a sign-in can follow the first version.

Rejected alternative: entries of the notifications module. They would hold a copy of what the identity records say, and a paused device could not read them.

## 7. Encoding and signatures

### 7.1 Decision: identity structures use the storage envelope

Device certificates, device revocations, sign-outs and account deletions travel in the envelope of storage section 6.2, with their own type codes and context strings. Signed requests do not use the envelope, see section 7.2.

Why the envelope:

- The rules are the ones we want. The signature covers the exact bytes as sent, the payload has one encoding, the type code sits in the signed header, the key id names the signer, and every limit is checked while parsing. Storage section 6.1 gives the reasons, and they hold here unchanged.
- One parser and one set of checks for the app and the hub, which handle both protocols. The type code space is shared, so a type code never means two things, and a verifier that expects one type refuses every other type, storage structures included, with `wrong_structure_type`.
- The envelope already accepts both ML-DSA signature tags, so root keys fit without a layout change.

What changes: each structure type now fixes the one parameter set its signer uses (section 7.3). Step 2 of envelope verification in storage section 6.2 compares the key and the signature with that parameter set, where it used to name ML-DSA-65 for every type. For the storage types, which all use ML-DSA-65, the result is the same, so no storage envelope verifies differently.

Rejected alternative: a separate envelope with its own magic. It would duplicate the parser, the limits and the tests for the same rules. The separation it would add, a different magic, comes from the type code and the context string already.

### 7.2 Decision: requests use their own canonical form

A signed request never travels as one byte string. The client and the server each build the canonical form from the HTTP request, and only the fields the server cannot know travel, in one header (section 10). An envelope would add 42 header bytes and a payload length to bytes that the server must rebuild anyway.

The canonical form starts with its own magic, ASCII `wsrq`. An envelope starts with `wssp`, so the bytes a device key signs for a request can never be the signed part of an envelope, and the reverse. The context string separates them a second time at the ML-DSA level.

### 7.3 Structure types and context strings

| Type code | Structure | Signer | Parameter set | Context string (ASCII) |
|---|---|---|---|---|
| 1 | media manifest | device key | ML-DSA-65 | `whitespace/storage/v1/media-manifest` |
| 2 | upload grant | hub grant key | ML-DSA-65 | `whitespace/storage/v1/upload-grant` |
| 3 | derivation | hub media key | ML-DSA-65 | `whitespace/storage/v1/derivation` |
| 4 | lease | hub grant key | ML-DSA-65 | `whitespace/storage/v1/lease` |
| 5 | delist page | hub grant key | ML-DSA-65 | `whitespace/storage/v1/delist-page` |
| 6 | connection statement | provider identity key | ML-DSA-65 | `whitespace/storage/v1/connection-statement` |
| 16 | device certificate | root key | ML-DSA-87 | `whitespace/identity/v1/device-certificate` |
| 17 | device revocation | root key | ML-DSA-87 | `whitespace/identity/v1/device-revocation` |
| 18 | sign-out | device key | ML-DSA-65 | `whitespace/identity/v1/sign-out` |
| 19 | MLS key certificate | device key | ML-DSA-65 | `whitespace/identity/v1/messaging-key-certificate` |
| 20 | root key change | old root key, and the new one inside | ML-DSA-87 | `whitespace/identity/v1/root-key-change` |
| 21 | account deletion | root key | ML-DSA-87 | `whitespace/identity/v1/account-deletion` |
| 22 | export header | hub directory key | ML-DSA-65 | `whitespace/identity/v1/export-header` |
| 23 | receiving key | device key | ML-DSA-65 | `whitespace/identity/v1/receiving-key` |
| 24 | root key replacement | an organisation's new root key | ML-DSA-87 | `whitespace/identity/v1/root-key-replacement` |
| 25 | backup key | root key | ML-DSA-87 | `whitespace/identity/v1/backup-key` |
| 26 | backup index | device key | ML-DSA-65 | `whitespace/identity/v1/backup-index` |
| 27 | openers | root key | ML-DSA-87 | `whitespace/identity/v1/openers` |
| 28 | recovery consent | root key | ML-DSA-87 | `whitespace/identity/v1/recovery-consent` |
| 29 | root key recovery | a person's new root key | ML-DSA-87 | `whitespace/identity/v1/root-key-recovery` |
| 30 | opener request | device key | ML-DSA-65 | `whitespace/identity/v1/opener-request` |
| 32 | post | device key | ML-DSA-65 | `whitespace/posts/v1/post` |
| 33 | publication record | hub media key | ML-DSA-65 | `whitespace/posts/v1/publication` |
| 34 | story | device key | ML-DSA-65 | `whitespace/posts/v1/story` |
| 48 | hub key certificate | hub root key | ML-DSA-87 | `whitespace/directory/v1/hub-key-certificate` |
| 49 | key standing | hub directory key | ML-DSA-65 | `whitespace/directory/v1/key-standing` |
| 50 | root key statement | hub directory key | ML-DSA-65 | `whitespace/directory/v1/root-key` |
| 51 | provider entry | hub directory key | ML-DSA-65 | `whitespace/directory/v1/provider` |
| 64 | comment | device key | ML-DSA-65 | `whitespace/comments/v1/comment` |
| 65 | comment record | hub media key | ML-DSA-65 | `whitespace/comments/v1/record` |
| 80 | terms signature | device key | ML-DSA-65 | `whitespace/collaborations/v1/terms-signature` |
| none | signed request | device key | ML-DSA-65 | `whitespace/identity/v1/api-request` |

Codes 1 to 6 are defined in the storage protocol. Codes 32 and 33 are defined in the posts protocol, `docs/protocol/posts.md`, which reserves codes up to 47 (its section 6.2). Codes 48 to 51 are defined in the directory protocol, `docs/protocol/directory.md`, which reserves codes up to 63 (its section 5.2). Codes 64 and 65 are defined in the comments protocol, `docs/protocol/comments.md`, which reserves codes up to 79 (its section 6.2). Code 80 is defined in the collaborations protocol, `docs/protocol/collaborations.md`, which reserves codes up to 95 (its section 7). Codes 16 to 31 are for identity structures. 19 is the MLS key certificate, defined in `docs/protocol/messaging.md` section 5.2. 20 is the root key change of section 9.6, whose inner signature has the context `whitespace/identity/v1/root-key-acceptance` and no type code. 22 is the export header of section 10.9, the one identity structure a hub key signs. 23 is the receiving key of section 20.3 and 24 the root key replacement of section 20.6. 25 is the backup key, defined in `docs/protocol/messaging.md` section 11.2, and 26 the backup index of its section 11.3. 27 is the list of openers of section 21.4 and 30 the opener request of section 21.6. 28 is the recovery consent of section 23.1 and 29 the root key recovery of section 23.2. 31 is not assigned: it stays free for a second key for important changes ([decision 0016](../decisions/0016-sign-in.md), "Rejected"). No other protocol may use a context string that starts with `whitespace/identity/`.

Every purpose outside MLS uses a nonempty FIPS 204 context string, so a signature for MLS cannot verify for another purpose and the reverse (see `ws_crypto::SigningContext`). A device key signs eleven kinds of message: manifests, posts, stories, comments, terms of collaborations, sign-outs, requests, MLS key certificates, receiving keys, backup indexes and opener requests. The hub media key signs four: derivations (storage section 9), publication records, comment records (comments section 7) and figures records (collaborations section 11). Each has its own context, and each envelope type its own type code, so no signature of one kind verifies as another.

A staff key, which acts for a staff member and not for an account, signs requests in the canonical form of section 10.3 under the context `whitespace/staff/v1/api-request`, see [staff requests](staff.md).

### 7.4 Shared payload rules

Payloads follow the rules of storage section 6.6: fields in the order of the tables, `malformed` for running out of bytes, the extension list at the end, and `malformed` for bytes after it. The extension list is the one of storage section 6.6, and version 1 defines no extension types for identity structures either.

### 7.5 Encoded verifying keys

A device certificate carries the whole device key: the tag byte `0x31` followed by the 1952-byte FIPS 204 public key, 1953 bytes. This is the encoding of storage section 6.2.

## 8. Device certificate

The root key states that a device key acts for the account. Structure type 16, signed by the account's root key. The payload is 1978 bytes plus the extension list.

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| account | `bytes[16]` | the account id |
| device key | `bytes[1953]` | encoded ML-DSA-65 verifying key, first byte `0x31` |
| issued at | `u64` | seconds since the Unix epoch, signer's clock |
| extensions | extension list | storage section 6.6 |

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. Fewer than 1953 bytes left for the device key: `malformed`.
3. First byte of the device key other than `0x31`: `unsupported_algorithm`.
4. The issued at field, then the extension list, then no trailing bytes.

Every 1952-byte string is a valid FIPS 204 public key encoding, so the device key needs no further check.

Verifying a certificate. The verifier knows the account it expects and has that account's root key from a source it trusts for that account: its own pinned copy, or the key directory. It MUST:

1. Verify the envelope by storage section 6.2 as structure type 16, with the root key. A root key or signature that is not ML-DSA-87 gives `unsupported_algorithm`, another signer `wrong_signer`, a failed signature `bad_signature`.
2. Parse the payload as above.
3. Account differs from the expected account: `wrong_account`.
4. Issued at more than 300 seconds after the verifier's current time: `not_yet_valid`.
5. Check that the device key is not revoked (section 9). This needs the verifier's record of revocations and has no error code of its own here.

The chain root key, certificate, device key is then complete: a verifier that trusts the root key for the account can trust the device key for it, until a revocation.

A certificate does not expire. Expiry would force the root key to sign again on a schedule, and the root key may be offline, see section 18. A certificate stops counting only through a revocation.

The hub MUST verify a certificate this way before it records it, MUST check that the request that brings it is signed by the device key it certifies (section 10.8), and MUST refuse it if the device key's key id is certified for another account or has a recorded revocation (section 6). The hub creates an account only together with its first device certificate, which proves that whoever creates the account holds the root key, in a request whose signature proves that they hold the device key too.

Why the hub needs proof of the device key as well. A certificate is not secret: its device key is visible to anyone who sees it in flight. Without the request signature, the holder of any root key could certify that same device key for their own account and send it first. The hub would then record the key for the wrong account, and the rule that a key id names at most one account would refuse the rightful certificate when it arrives.

What a verifier may conclude from a valid certificate: the holder of the root key of this account stated, at the time given by their own clock, that this device key acts for the account. Nothing about whether the device still exists.

## 9. Revocation and account deletion

### 9.1 Device revocation

The root key revokes one device key of its account. Structure type 17, signed by the account's root key. The payload is 57 bytes plus the extension list.

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| account | `bytes[16]` | the account id |
| device key | `bytes[32]` | key id of the revoked device key |
| signed at | `u64` | seconds since the Unix epoch, signer's clock |
| extensions | extension list | storage section 6.6 |

Parsing: version other than 1 gives `unknown_version`, then the fields, the extension list and no trailing bytes.

Verifying, with the account's root key: storage section 6.2 as structure type 17, then parsing, then `wrong_account` if the account differs from the expected one, then `not_yet_valid` if signed at is more than 300 seconds after the current time. Same order as section 8.

The revocation names the device key by key id. The checks above do not look at whose key that is, so they are not enough to act on a revocation. Before the hub records a device revocation, it MUST check that the key id names a device key it has recorded for the signing account, under a certificate of that account. If it does not, the hub MUST refuse the revocation with `wrong_account` and record nothing: no revocation, no time R, and no ban on certifying that key id. Without this check, the root key of one account could revoke a device of another account, or block a key id that another account is about to certify.

A verifier other than the hub applies the same rule: a revocation counts only against a device key of the account whose root key signed it.

One revocation revokes one key. To revoke several, the root key signs several.

Section 9.7 changes who may send a revocation and when it is recorded.

### 9.2 Sign-out

A device key revokes itself. Structure type 18, signed by the device key it revokes. The payload is 25 bytes plus the extension list.

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| account | `bytes[16]` | the account id |
| signed at | `u64` | seconds since the Unix epoch, device clock |
| extensions | extension list | storage section 6.6 |

The revoked key is the signer: the key whose key id is in the envelope header. The payload does not name it a second time.

Verifying, with the device key that the envelope's signer key id names, looked up in the verifier's record of the account's device keys: storage section 6.2 as structure type 18 (the key and signature must be ML-DSA-65), then parsing, then `wrong_account`, then `not_yet_valid`, as in section 9.1. The lookup needs the signer key id before the envelope is verified. A verifier SHOULD first check the structure type in the header and refuse another type with `wrong_structure_type`, so the order of storage section 6.2 holds. If the signer key id names no device key that the verifier recorded for the account, the verifier refuses the sign-out with `wrong_signer`.

A device that signs out SHOULD send the sign-out to the hub and then delete its device key.

### 9.3 Who may revoke what

| Statement | Signed by | Revokes |
|---|---|---|
| device revocation | the account's root key | any one device key of the account |
| sign-out | a device key | that device key only |
| root key change | the account's old and new root key | every device key that it does not list as going on (section 9.6) |
| root key replacement, of an organisation only | the account's new root key | every voice key that it does not list as going on (section 20.6) |
| root key recovery, of a person only | the account's new root key, with the consent of the old one inside | every device key that no earlier change ended (section 23.2) |
| account deletion | the account's root key | every device key of the account, and the account (section 9.5) |

The hub cannot revoke a device key in the sense of this section. It can refuse requests from any key, which is availability and is in its hands anyway.

Why a device key must not revoke other device keys: the person who steals a device gets its key. If a device key could revoke others, the thief could sign out every other device of the owner. The owner would need the root key to certify a new device, so stealing one device would lock the owner out of the account. In a recovery through a second signed-in device (section 18), the thief could also race the owner and revoke the device the owner recovers with. The power to change which devices act for an account stays with the root key. A signed-in device does not store that key (section 6.2).

### 9.4 When a revocation takes effect

A revocation or sign-out takes effect at the time the hub records it. Call that time R. The signed at field does not decide it. The hub records a device revocation only after the ownership check of section 9.1. A sign-out needs no such check, because the key it revokes is the key that signed it, which the hub looked up among the account's device keys.

- Requests. From R on, the hub MUST refuse every request signed by the revoked key, including requests signed before R that arrive after it. What decides is the request's acceptance point, the atomic step of section 11, or of section 10.8 for an enrolment request: a request is accepted only if that step happens before the hub records the revocation.
- Manifests. Storage section 12 states that a manifest signed by a device key revoked at R stays valid only if the hub recorded receiving the manifest before R. R is the time defined here.
- Posts. Section 15 of the posts protocol states the same for posts, with the same R. A viewer takes the hub's receipt time of a post and of its manifest from the post's publication record, which the hub media key signs (posts protocol, section 12.4).
- Certificates. Once it has recorded the revocation, the hub never certifies the key id again, for any account.
- Later revocations. The first revocation or sign-out the hub records for a key decides R. A later one for the same key, of either kind, changes nothing: R stays, and the hub need not record it.

Why the receipt time and not the signed time: the signed time comes from the signer's clock, and the signer can choose it. A thief who signs out a stolen device with a signed time far in the past would otherwise invalidate every manifest the owner posted from that device. The hub's receipt time cannot be moved back by the signer. The cost: an owner who learns of a theft late cannot use a revocation to invalidate what the thief posted in between. The owner deletes those posts through the hub instead.

Revocation is permanent. To use a device again after its key was revoked, the device generates a new device key, and the root key certifies it.

A verifier other than the hub learns of a revocation, and of R, from the directory: a key standing answer carries the revocation envelope exactly as the hub recorded it, with R (directory section 7). A hub that hides a revocation, or reports a later R than the true one, is not detected by this protocol, see section 4.

### 9.5 Account deletion

The root key asks one hub to delete the account. Structure type 21, signed by the account's root key. The payload is 57 bytes plus the extension list.

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| account | `bytes[16]` | the account id |
| audience | `bytes[32]` | the audience of the hub that shall delete the account: the key id of its hub root key (section 10.2) |
| signed at | `u64` | seconds since the Unix epoch, signer's clock |
| extensions | extension list | storage section 6.6 |

Parsing: version other than 1 gives `unknown_version`, then the fields, the extension list and no trailing bytes.

Verifying, with the account's root key and the verifier's own audience: storage section 6.2 as structure type 21 (the key and signature must be ML-DSA-87), then parsing, then `wrong_account` if the account differs from the expected one, then `wrong_audience` if the audience is not the verifier's own, then `not_yet_valid` if signed at is more than 300 seconds after the current time, then `expired` if the current time is more than 300 seconds after signed at. Each bound is inclusive, as for requests (section 13).

Why the root key signs it, and never a device key: a deletion cannot be undone. A thief who holds only a device key must not be able to end the owner's account, for the reason section 9.3 gives for revocations. A holder who lost every device can still delete the account, because their recovery phrase holds the root key: from a new device, once it is no longer new (section 9.7).

Why the deletion names its hub: the holder may use the same root key with another hub. A deletion sent to one hub, or seen in flight by a network attacker, must not delete an account elsewhere. The audience is the one of signed requests, so the app already knows it.

Why it expires: someone who captures a deletion in flight could otherwise hold it back and send it months later, when the holder has changed their mind. With the window, a captured deletion takes effect only within 300 seconds of its signing, when the holder meant it to. A captured deletion can be the first submission the hub accepts within the permitted window, and subsequent copies leave the recorded deletion time unchanged.

What the hub does. The hub takes the root key from its record of the account (section 12), verifies the deletion as above, and records it in one atomic step. In that step it checks the time once more, against its clock that does not go back: if that clock is more than 300 seconds after signed at, the hub refuses the deletion with `expired` and records no deletion. A hub that refuses a deletion with `expired` after its signature verified stores the clock reading it acted on, as section 11 requires for requests, so a clock set back later cannot accept the same deletion. Call the time the hub records the deletion D. From D, the hub refuses new requests by the account and withholds its data from new origin reads; background cleanup removes the remaining rows and outbox payloads when their handlers finish. In detail, from D on:

- The hub MUST refuse every request signed by any device key of the account, as if it had recorded a revocation of each key at D. Section 9.4 decides by the acceptance point, the same way.
- The hub MUST refuse every certificate, revocation, sign-out and enrolment for the account, and MUST NOT certify any device key id of the account again, for any account (section 6).
- The hub MUST NOT assign the account id again (section 5.1).
- The hub MUST stop serving the account's root key, its device keys and everything they signed, and serves no directory answer for them: a verifier gets "no such key" (directory section 7.1). An answer the hub signed before D stays usable by a verifier until it is no longer fresh (directory section 10).

The hub accepts a deletion only in a request signed by a device key of the account that is not new (section 9.7). It then records the deletion at once. There is no delay in which the holder can cancel it, for three reasons: only the root key signs it, which a thief of a device key does not hold; a delay would keep data that the holder asked to delete; and a cancel would need another statement of the root key, with its own rules, for little gain.

What the hub keeps after D, and nothing more:

- the account id, and that the hub deleted it at D, so that it never assigns the id again and can say the id was deleted;
- the key id of every device key the account had, without the account it belonged to, so that it never certifies these keys again.

The hub's own storage provider may keep the account id, and the ids of the account's upload grants without the account, until its sweep finds that no lease or grant the hub signed before D can still be accepted, and longer while it does not sweep (storage HTTP binding, section 13 item 11).

The encrypted groups the account was in name it until their other members removed it, and what waits for their devices names it until they fetched it or it expired: messaging section 5.5 says which and for how long.

Of what else it held, such as the account's posts, the hub keeps nothing that names the account. It need not keep the account's deleted post ids (posts section 12.1): it accepts no request of the account any more, so no post of the account can be published again.

The hub refuses the repeat of a deletion with `wrong_signer`, because it no longer keeps the device keys of the account. A device that got no answer, or this one, reads the deletion status instead, which takes no signature.

### 9.6 Root key change

The old and the new root key state together that the new one takes over the account, and which device keys go on. Structure type 20. The old root key signs the envelope, the new one signs inside it. The payload is 9905 bytes, 33 more for each device key listed, and the extension list.

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| audience | `bytes[32]` | the audience of the hub (section 10.2) |
| account | `bytes[16]` | the account id |
| old root key | `bytes[2593]` | encoded ML-DSA-87 verifying key, first byte `0x41`; the signer of the envelope |
| new root key | `bytes[2593]` | encoded ML-DSA-87 verifying key, first byte `0x41`; not the old one |
| previous change | `bytes[32]` | BLAKE3 of the whole envelope of the account's change before this one, or 32 zero bytes for its first |
| signed at | `u64` | seconds since the Unix epoch, signer's clock |
| device count | `u16` | 1 to 1024 |
| devices | device count times: key id `bytes[32]`, then state `u8` | key ids strictly ascending; state 1 goes on, 2 ended; at least one goes on |
| acceptance | `bytes[4628]` | the new root key's signature: tag byte `0x42`, then the 4627-byte ML-DSA-87 signature |
| extensions | extension list | storage section 6.6 |

The acceptance covers the payload without the acceptance field: the bytes before it, then the bytes after it, under the context `whitespace/identity/v1/root-key-acceptance`. It shows that whoever made the change holds the new root key, and makes the new key vouch for the devices listed.

Parsing, in the order of the fields: version other than 1 gives `unknown_version`; a first byte other than `0x41` for a key, or `0x42` for the acceptance, `unsupported_algorithm`; a device count above 1024 `over_limit`; every other broken rule of the table `malformed`; then no trailing bytes.

Verifying, with the root key the verifier expects to be replaced, the account and the audience it expects:

1. Verify the envelope by storage section 6.2 as structure type 20, and parse the payload.
2. The old root key is not the envelope's signer: `wrong_signer`.
3. The account differs: `wrong_account`. The audience differs: `wrong_audience`.
4. Signed at more than 300 seconds after the current time: `not_yet_valid`.
5. The acceptance does not verify with the new root key: `bad_signature`.

**What the device lists.** The device keys in the hub's list (section 9.7): those the person keeps as going on, and the others, revoked ones included, as ended. It verifies nothing of the ended ones, because a key id listed as ended gives nobody anything. The list is not signed, and someone who swaps the dates of two devices in transit could make the person keep a thief's device. So before it signs, the device MUST verify the key standing answer of each one that goes on (directory section 11.3), and check that it is not revoked and that its certified at is the recording time from the list. If one fails, it signs nothing, wipes both root keys and says: "The list of your devices does not match what the server signed. Nothing was replaced, and your old words still hold." This does not stop a hub that signs a false time, or one that leaves a device out of the list. A device left out ends with the change, but until then the person does not learn of it. If there are more than 1024, the places that the kept ones leave go to the ended ones the hub recorded last and those it recorded first, half each, and the ones in the middle are left out. A device key that is not listed ends too, and nothing it signed verifies any more. So a thief who adds devices all the time cannot hold up the change, and pushes the owner's devices out of the list only if there are about 500 of them. A person who signs in anew every week reaches 1024 after 19 years, and a change starts the count again.

**What the hub does.** It takes the change in a request signed by a device key of the account, also a paused one, in the body of `POST /identity/accounts/{account}/root-key-changes`. If it has recorded the same envelope for the account, it answers 200 with the time it recorded it and changes nothing, and it looks for that again in the atomic step. Otherwise it verifies the change with the account's root key, and then, in one atomic step that excludes every enrolment, revocation, deletion and accepted request of the account, and in which a key whose waiting revocation is due counts as revoked (section 9.7):

1. The account's root key is not the old root key any more: `wrong_signer`. So of two changes that replace the same key, only the first is recorded.
2. The previous change is not the last one it recorded: `broken_chain`. The new root key is the root key of another account, or one that a recorded change replaced, of any account: `root_key_in_use`. The person then makes a new phrase, because this one can never open the account. The account has 24 changes, recoveries included: `root_key_changes_over`. The other 8 of 32 places are for the way back by mail (section 23.4), so a thief cannot use them up.
3. The device key that signed the request is revoked or not listed as going on: `wrong_signer`. It is new: `device_too_new` (section 9.7).
4. A listed key id is not a device key of the account: `wrong_account`. One listed as going on is revoked: `revoked`. Section 6.5 says what the device does then.
5. The hub clock is more than 86400 seconds plus the skew after signed at: `expired`. So an envelope that a device kept and the person gave up cannot take effect later. It is more than 300 seconds before signed at: `not_yet_valid`. A change dated after C would verify for nobody.
6. It records the envelope and the time C by the hub clock, makes the new root key the account's, writes down the revocations that are due, records the change as the revocation, at R = C, of every device key that does not go on and has none yet, and drops the other waiting ones.

A person with openers sends their next list with the change, and the hub checks and records it in the same step (section 21.6). The request can also carry the first backup key statement of the new root key (messaging section 11.2), which the hub checks and records in this step too, and it carries the backup keys of the earlier root keys (section 21.8).

The change takes effect at C, with no delay. A key revoked before keeps its first revocation and its R (section 9.4). The hub MUST keep every change until it deletes the account.

**What follows.**

- The old root key can do nothing more at the hub. A certificate, revocation, deletion or change it signed that the hub had not recorded before C is refused with `wrong_signer`. The hub MUST check the root key again in the atomic step that records any of them.
- A device key that goes on keeps its key, its certificate, the time the hub recorded it and its messaging leaves. The change is the new root key's signature for it. Wherever sections 8 to 13 ask for a certificate of the account's current root key, a certificate of an earlier one counts for a device key that every change since lists as going on.
- A device that was offline notices nothing if it goes on, except for the notice. If it ended, its next request gets `wrong_signer`. It then reads the changes from the directory, which takes no signature, and shows the notice. An enrolment that was under way with a certificate of the old root key is refused, and the person signs in with the new phrase. A device that signs in again is new.
- The hub answers every request of a device key that ended with `wrong_signer`, status 401, whenever the device signed it. A change that comes too late, because another one was recorded first, gets `wrong_signer` with status 403. Either way the directory says what holds, and step 7 of section 6.5 decides by it.
- A repeated change gets the answer of the first time, also when a later change was recorded since. A revocation or sign-out of a device key that a change ended gets, as section 9.4 says, the first revocation: the change and C. If the old root key signed it, it is refused, also when the hub had recorded that revocation before C. The app then reads the list of section 9.7, which no longer has the key.
- What a device key signed before stays valid by section 9.4, also for a device that the change lists as ended (directory section 11.3). Only what an unlisted one signed does not.

Why the list is in the change: one statement ends the old key, keeps some devices and ends the others, so there is no state in between, and the new root key is needed for one signature. Rejected alternatives:

- New certificates and revocations by the new root key, one for each device. Each device costs about 11 KB. And the certificate that keeps the old posts of an ended device verifying would let a hub that hides its revocation show that device as active under the new root key.
- Verifiers accept every certificate of an old root key that the hub says it recorded before C. Whoever finds the old phrase later could, with the hub, add devices to the past.
- Every device goes on. The thief's would too.

Why it names the previous change: the newest root key then vouches for the whole history, so an old phrase and a dishonest hub cannot rewrite it for a verifier that knows the newest key.

Why it names its hub: section 9.5 gives the reason for deletions, and another hub could assign the same account id.

### 9.7 New devices and waiting revocations

A device key is new until the hub clock is 1209600 seconds (14 days) or more after the hub recorded its certificate. The key whose certificate created the account is never new. A root key change does not start the time again.

- **Root key change and account deletion.** The hub accepts one only in a request signed by a device key of the account that is not new, and refuses it with `device_too_new` otherwise. It checks this again in the atomic step.
- **Money.** A new device neither sets up nor corrects the account that payouts go to, and neither divides the money of a project nor accepts a share of it nor removes a member who accepted one, for the person or for an organisation. The hub refuses that with `device_too_new`. Otherwise a thief names their own bank on the first day.
- **Backups of messages.** A new device deletes its own and no other: the hub refuses that with `device_too_new` (messaging section 11.5).
- **Device revocation.** The hub accepts one only in a request signed by a device key of the account, the asking device, which is not the revoked one: a device does not revoke itself, it signs out, and the hub refuses such a revocation with `wrong_signer`. It records or keeps the revocation in one atomic step that excludes every other step for either of the two keys, and checks there again that the asking key is neither revoked nor paused: `wrong_signer` or `device_paused`.
  - The asking device is not new: the hub records the revocation at once, as section 9.4 says.
  - It is new, and the target is new and was recorded before it: `device_too_new`. Of two keys recorded in the same second, the one with the smaller key id counts as recorded before.
  - It is new otherwise: the hub keeps the revocation as waiting. The target is **paused** from then on, and the revocation is due when the asking device stops being new. If one waits for the target already, nothing changes.
- **Only a root key change lifts a pause.** A recovery does not (section 23.4). Nothing that happens to the asking device ends the waiting revocation: no sign-out, no pause and no revocation. A device that is blocked while it is new therefore never acts again, unless a root key change keeps it. The hub let only a device that signed in before it ask, or one that is not new, so the block is final before the blocked device stops being new. A paused device MAY sign out.
- **A paused device key.** The hub MUST refuse every request it signs with `device_paused`, except a root key change and the reads of its own account's keys and openers (section 21), and does so in the atomic step of section 11. It is not revoked: the directory goes on answering that it acts for the account, and the hub tells nobody else of the pause. An owner or admin of an organisation that the person publishes for can infer it, because the hub leaves a paused device out of the list of those that can receive a key (section 20.3). Content that the key signed and another device of the account sends counts until the revocation is due, and the hub MUST NOT take it from then on, as if the revocation were recorded at the due time. The hub does not refuse it before: the other device could sign the same content itself, so a refusal would stop nobody.
- **A due revocation holds at once.** From the time it is due, its target counts as revoked in every atomic step: that of a request, an enrolment, a revocation, a root key change and a deletion. The step compares the due time with its own reading of the hub clock and MUST NOT rely on a background task having run. The task only writes the revocation down, with R the time it does so. A step that would itself record something about the target does the same first.

**The list of the account's device keys.** `GET /identity/accounts/{account}/keys` answers, for each device key that no root key change ended: the key id, when the hub recorded it, until when it is new, when it was revoked, and, if it is paused, when the revocation is due. Only a device key of the account can ask for it: the hub shows the whole of it, with when each device signed in and which one is paused, to nobody else. The key standings of the directory name an account's keys too, with certificates whose time the device set, and an owner or admin of an organisation that the person publishes for reads when those that can receive a key were recorded (section 20.3). The hub refuses every other device with `wrong_account`, whether or not the account exists. It is in the order of recording, then of key id, in pages of at most 1024 keys and 200 KB. A request for the next page names the last key id of the one before. A key recorded in the second in which a page ends can be missing from that read. So a device reads from the first page each time and finds the key at the next read, and a root key change ends a key it does not list. It holds no certificates and no revocations: whoever needs one reads the key standing answer of that one key from the directory. A thief can add 10 devices an hour, 3360 in 14 days. That makes 4 pages, where the certificates would take 30 MB or more. The hub needs no further limit at enrolment, because no device reads what a certificate holds unless the person keeps that device.

A paused device keeps what it already holds, and stays in its messaging groups until R, as the hub gives it nothing from their queues.

A device of the thief must not be able to use up what the owner needs to win. The read of an account's keys, of its openers and of its email address, the root key change, the device revocation and the deletion MUST NOT spend a rate limit budget of the account. They spend one of the device key that signs the request and one of the client address. A thief behind the same address can still use up the second, until the holder changes the network. An enrolment does spend a budget of the account, but it takes the phrase to spend it: a holder who is signed in needs none, and one who is not has lost to a signed-in thief with the phrase anyway (section 6.4).

Rejected alternatives: a structure of its own for a pause, where the signed revocation that waits already says it; and a block that ends when the device that asked for it is blocked. A thief could then block their second device from their first, the holder would see it as blocked and block the first, and the second would act again. The price: a device of the holder that a thief paused comes back only with a replaced phrase or a new sign-in.

## 10. Signed requests

### 10.1 What the signature covers

The app signs every API request to the hub with its device key. The server checks the signature before it does anything the request asks for. The signature covers:

- the audience: which service the request is for;
- the account and the signer's key id;
- the time and a random nonce, for replay protection;
- the method and the path, exactly as sent;
- the query, in canonical form;
- the BLAKE3 hash of the body.

Nothing else. Other headers, including `Content-Type`, are not signed, and section 10.6 says what the server must do about them.

### 10.2 Audience

The audience is the key id of the identity key of the service the request is for:

- For the hub, the key id of the hub root key, the key that ships with the app and certifies the hub's other keys (storage section 12).
- For a storage provider, if a later version lets it verify requests, the key id of its identity key, which is its provider id (storage section 3).

The audience never travels. The client puts the audience of the service it calls into the canonical form, and the server puts its own. A request for another service therefore fails with `bad_signature`. A key id needs no canonical form, unlike a host name with its case, port and encodings.

### 10.3 Canonical form

The canonical form of a request is these bytes:

| Field | Type | Rule |
|---|---|---|
| magic | `bytes[4]` | ASCII `wsrq` |
| version | `u8` | 1 |
| audience | `bytes[32]` | section 10.2 |
| account | `bytes[16]` | the account the request acts for |
| key id | `bytes[32]` | key id of the signing device key |
| time | `u64` | seconds since the Unix epoch, device clock |
| nonce | `bytes[16]` | from a secure random source, new for each request |
| body hash | `bytes[32]` | BLAKE3 of the body |
| method length | `u8` | 1 to 16 |
| method | bytes | the method |
| path length | `u16` | 1 to 2048 |
| path | bytes | the path |
| pair count | `u16` | 0 to 128 |
| pairs | see below | the canonical query |

Each query pair:

| Field | Type |
|---|---|
| name length | `u16` |
| name | bytes, decoded |
| value length | `u16` |
| value | bytes, decoded |

The signature is ML-DSA-65 over the canonical form, with the context `whitespace/identity/v1/api-request`.

Method. The method token from the request line, as sent. It MUST be 1 to 16 bytes, each an ASCII capital letter `A` to `Z`. HTTP methods are case-sensitive, and the standard ones are upper case. Other methods are refused.

Path. A signed request uses a request target in origin form (RFC 9112 section 3.2.1): a path that starts with `/`, then optionally `?` and the query. In HTTP/2 and HTTP/3 the request target is the `:path` pseudo-header. The path is the request target from the start up to the first `?`, or to its end if there is no `?`, exactly as sent: not decoded, not normalised, with no dot segments removed. It MUST start with `/` and be at most 2048 bytes, and every byte MUST be in the range `!` to `~` (0x21 to 0x7e) and not `?` or `#`. A request target in absolute form, such as `http://hub.example/path`, in authority form or in asterisk form therefore fails with `malformed`: taken this way, its path does not start with `/`. A server whose HTTP parser splits an absolute-form target into a scheme, an authority and a path MUST put the scheme and the authority back in front of the path, or refuse the request, before it builds the canonical form. A proxy that rewrites the path breaks the signature. That fails safe: the request is refused, never misread.

Fragments. A request target never contains a fragment: the grammar of RFC 9112 has no `#` in it, and a client MUST NOT send one. A server that sees a `#` in the request target refuses the request with `malformed`, by the rules for the path and the query. Many HTTP parsers instead drop a `#` and every byte after it before the server sees the target, and the server then cannot tell that there was one. Such a server MAY verify the target that remains, provided that it also routes by that target and reads the query from it, as section 10.6 requires anyway. This is as safe as refusing. The verifier and the handler see the same bytes, so the server acts on exactly the request the signature covers, and the dropped bytes can change nothing it does. An attacker who appends a fragment gains nothing: the request means what it meant without it, or fails verification because the signed query held bytes the server never received.

Body. An empty body and a request without a body both hash as BLAKE3 of zero bytes.

### 10.4 Canonical query

The raw query is the request target after the first `?`, without the `?`, exactly as sent. It is empty if there is no `?`. The canonical query is built in these steps:

1. Raw query longer than 4096 bytes: `over_limit`.
2. Any byte outside `!` to `~`, or a `#`: `malformed`.
3. Split the raw query at every `&`. Drop empty pieces, so `a=1&&b=2&` has two pieces.
4. For each piece in order: if this would be pair number 129, `over_limit`. Split the piece at its first `=` into name and value. A piece without `=` has an empty value, so `a` and `a=` are the same pair. Decode the name and the value: `+` becomes a space (0x20), `%` followed by two hex digits in either case becomes the byte they name, and every other byte stays. A `%` not followed by two hex digits: `malformed`.
5. Sort the pairs by name, comparing the decoded bytes as unsigned numbers. The sort is stable: pairs with the same name keep the order in which they were sent.

Why the query is canonical and the path is not: HTTP libraries and intermediaries change query strings more often than paths. A client library may encode the same parameters in another order or with other escapes than the app signed, for example a space as `+` or as `%20`. The canonical form makes those changes harmless.

Why exactly this form. The danger of a canonical form is two requests with the same canonical form that the server reads differently: an attacker could then turn one into the other. This form maps two queries to the same bytes only if a server that follows section 10.6 reads them the same way:

- Decoding uses the rules of `application/x-www-form-urlencoded`, the way the hub reads queries. A form that kept `+` as a plus sign would map `q=a+b` and `q=a%2Bb` to the same bytes, while the server reads the first as `a b` and the second as `a+b`.
- Pairs are ordered by name, but repeated names keep their order. A server may read `tag=a&tag=b` as an ordered list, so `tag=b&tag=a` must not verify for it.
- The pairs are written with explicit lengths, not re-encoded as text, so no escaping question arises.
- Invalid escapes are refused instead of passed through, so two different raw forms cannot decode to the same bytes by a lenient decoder.

### 10.5 The signature header

The client sends the fields the server cannot rebuild in one header, `Whitespace-Signature`. Its value is the base64url encoding, without padding, of this block:

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| account | `bytes[16]` | as in the canonical form |
| key id | `bytes[32]` | as in the canonical form |
| time | `u64` | as in the canonical form |
| nonce | `bytes[16]` | as in the canonical form |
| signature | rest of the block | tag byte `0x32`, then the 3309-byte ML-DSA-65 signature |

The block is 3383 bytes, so the header value is 4511 characters.

Decoding is strict: only the 64 characters of the alphabet, no padding, no whitespace, no length that leaves one character over, and the bits of the last character that carry no data MUST be zero. So each block has exactly one header value.

Why one header. The signature alone is 3310 bytes. Common servers and proxies limit a single header line to about 8 KiB and all headers of a request to 16 KiB or more. A 4511-character header fits under both and leaves room for the rest. The fields travel in the same header as the signature, so the server parses one value and no field can arrive twice in different forms. Rejected alternatives:

- The signature in the body: a `GET` has no body, and an upload streams its body.
- An HTTP trailer: many clients, servers and proxies drop trailers.
- HTTP Message Signatures (RFC 9421): it builds a text signature base from components that the signer chooses. We need a fixed set of components, a binary form and the query rule of section 10.4. A later version can carry this signature in RFC 9421 fields if that helps interoperability.

Cost: every request carries about 4.5 KB more. Header compression in HTTP/2 and HTTP/3 does not help, because every signature differs.

Parsing the header. A server MUST perform these checks in this order:

1. No `Whitespace-Signature` header: `missing_signature`.
2. More than one: `malformed`.
3. Value longer than 8192 bytes: `over_limit`.
4. Value not strict base64url: `malformed`.
5. Block shorter than 73 bytes: `malformed`.
6. Version not 1: `unknown_version`.
7. No bytes after the nonce: `malformed`.
8. Signature tag `0x32` or `0x42` with the wrong length: `malformed`.
9. Any other signature tag: `unsupported_algorithm`.

The parser accepts both ML-DSA tags, like the envelope parser.

### 10.6 Verifying a request

After parsing, the server looks up the device key by the account and the key id from the block. It uses only a key that a verified certificate of the account's current root key covers and that is not revoked (sections 8 and 9). If it finds none, it refuses the request with `wrong_signer`: the block names a key that does not act for the account. A key of another account is not found by this lookup, so a server that looks up keys this way refuses such a request with `wrong_signer` and never reaches step 3. An enrolment request takes the key from the certificate it carries instead, see section 10.8. Then the server MUST perform these checks in this order:

1. The device key or the signature is not ML-DSA-65: `unsupported_algorithm`.
2. The key id in the block is not the key id of the device key: `wrong_signer`.
3. The account in the block is not the account of the device key: `wrong_account`.
4. Build the canonical form from its own audience, the block's account, key id, time and nonce, the method, path and query of the request as received, and the BLAKE3 hash of the body as received. The request target as received is the target as sent, or that target without a fragment if the server's HTTP parser dropped one (section 10.3). The method, path and query rules of sections 10.3 and 10.4 give `malformed` or `over_limit`.
5. ML-DSA-65 verification of the canonical form with the device key and the request context fails: `bad_signature`.
6. Time more than 300 seconds after the server's current time: `not_yet_valid`.
7. Server's current time more than 300 seconds after the time: `expired`.
8. For an enrolment request, perform the atomic step of section 10.8. For every other signed request, perform the atomic step of section 11, which checks the replay clock, checks again that the key still acts for the account, and records the nonce, or refuses with `expired`, `wrong_signer` or `replayed`.

A changed method, path, query, body, time, nonce, account or audience fails at step 5, a changed key id at step 2 or 5.

The server MUST read the whole body and compute its hash before step 5, and MUST NOT act on the body before step 8 succeeds.

What the server must do so that unsigned parts cannot change the meaning of a request:

- Read the query only as decoded `application/x-www-form-urlencoded` pairs, and never let the order of pairs with different names matter. A server that reads the raw query string, or reads `+` as a plus sign, breaks the argument of section 10.4.
- Read the body as the one media type the endpoint accepts. A server MAY refuse a request whose `Content-Type` names another type, but MUST NOT parse the same bytes differently because of it.
- Let no other header decide what the request does. Headers such as `Accept-Language` may shape the response, which is unsigned anyway.
- Route by the path as received, the same bytes that were verified.

What the server may conclude from a request that passed every step: the holder of this device key of this account asked this service, at about this time, to perform exactly this method on this path with this query and this body, and has not asked for it before under this nonce.

### 10.7 What the client does

- Build the request, then sign it with the time from its clock and a new nonce from a secure random source. Never reuse a nonce.
- Sign the path and query bytes it will actually send. A client library that re-encodes the query after signing is harmless as long as the decoded pairs stay the same.
- After any failure, sign again with a new nonce before it retries. A server records a nonce only when it accepts a request in the atomic step of section 11, or of section 10.8 for an enrolment request. A copy with the same nonce is refused with `replayed` when it passes the earlier checks and finds its nonce recorded. A copy whose first copy failed before that step, for example with `bad_signature`, finds no record.
- Sign the request that brings the certificate of a new device key with that new key, for the account the certificate names (section 10.8).

### 10.8 Enrolment requests

A request that asks the hub to record a device certificate, when it creates an account or later, is an enrolment request. The hub has no record of the device key yet, so the key lookup at the start of section 10.6 would find nothing. Instead, an enrolment request MUST be signed by the device key that its certificate certifies, for the account the certificate names: the block's key id is the key id of that device key, and the block's account is the certificate's account.

The hub checks an enrolment request in this order:

1. Parse the signature header (section 10.5).
2. Verify the certificate (section 8) for the account the request names, with that account's root key. When the hub creates an account, that is the root key the reservation holds (section 5.1).
3. Perform steps 1 to 7 of section 10.6, with the device key from the certificate in place of a key the hub looked up. A block that names another key fails with `wrong_signer` at step 2 of section 10.6, a block that names another account with `wrong_account` at step 3.
4. Perform the atomic step below.

A hub may be closed to new accounts or ask for an invitation. It refuses at the reservation, before the client made anything it has to keep. If the account spends the invitation, the hub does so in the atomic step below, and not again for a retry.

A hub may ask for more in the body of the request that creates an account, such as the acceptance of its terms, and refuse the request without it. It asks in the atomic step below, only while no account was created from the reservation, and after the checks of that step, so a retry passes whatever the hub asks for by then. If it refuses, it MUST close the reservation in the same step, so that no other copy of the request creates the account and the client can drop the keys.

The atomic step depends on whether the hub has a record of the device key:

- No record. In one atomic step, the hub records the device key and its certificate, reads the replay clock, refuses the request with `expired` if the replay clock is after the request's time plus 300 seconds, and creates the request's replay record. If it refuses the request, for this or any other reason, the request leaves nothing behind: no account, no certificate, no record of the device key and no replay record. The replay clock reading it used stays stored, as section 11 requires for every reading the server acts on. So a key has no replay records before the hub records it, and the request that enrols a key is the first request of that key the hub accepts.
- A record for another account, or a recorded revocation: the hub refuses the request (section 6).
- A record for this account and no revocation: the request is a retry. In the same atomic step as this check of the record, the hub reads the replay clock, checks it and records the nonce, as steps 1, 2 and 4 of section 11 say, and keeps the certificate it recorded first. The check of the record takes the place of step 3 of section 11, and it comes before the reading of the replay clock.

Retries. A client that got no answer signs the enrolment again with a new nonce and sends it again, as section 10.7 says for every request. If the first copy was recorded, the retry is accepted under the key's replay records. Once the first copy was recorded, a copy of it, like a retry that was signed again, goes through the same checks in the same order. From step 6 of section 10.6 on, these are the checks that can refuse it, and the first that fails decides the answer:

1. The system time checks, steps 6 and 7 of section 10.6. A request whose time is more than 300 seconds after the hub's system time fails with `not_yet_valid`. For a copy that was accepted before, this can happen only if the system time was set back. A request fails with `expired` if the hub's system time is more than 300 seconds after its time, that is, after the end of its time window (section 13).
2. The record of the device key, in the atomic step above. If a revocation of the key is recorded, the hub refuses the request because the key is revoked (section 6). It does so before it reads the replay clock. So a copy for a revoked key gets this answer also when the replay clock is past the copy's time window, which can happen when the hub's system time was set back. The hub may delete the replay records of a revoked key at once, and this check is what refuses copies after that.
3. The replay clock check, step 2 of section 11. A copy fails with `expired` if the replay clock is after its time plus 300 seconds, whether or not its replay record is still stored.
4. The nonce check, step 4 of section 11. A copy that passed the checks before finds its record and is refused with `replayed`: for a key that is not revoked, the hub deletes a record only once the replay clock is past the record's expiry, which is also the end of the window. A retry that was signed again carries a new nonce, finds no record and is accepted.

What the signature adds. The certificate shows that the holder of the root key wants the device key to act for the account. The request signature shows that the holder of the device key wants the same, for this account and this certificate, since it covers the account, the path and the body. Section 8 says why the hub needs both.

What an attacker on the path can still do. It can drop or delay an enrolment, so the device is not certified until the app tries again. It can deliver a captured enrolment before the app's own copy arrives. That records the certificate the app meant to record, and the app's copy fails as a replay, as section 4 says for every request. It cannot make the hub record the device key for any other account, and it cannot use the signature for any other request.

### 10.9 Sealed account export

A device asks for the account export with a signed request whose body names a fresh ML-KEM-1024 encapsulation key. The hub encrypts the bundle for the requesting device and binds it to the signed export request. The answer is a sealed export: a header signed by the hub directory key, the hub key certificates of that key, and the bundle in sealed chunks. Its confidentiality and integrity do not depend on TLS. A network observer can see the export request, the signed header, the certificate frames and ciphertext lengths. The device authenticates the signed header and chunks. It verifies each supplied certificate independently against its trusted hub root.

The request. `POST /identity/accounts/{account}/export`, signed (section 10) by a device key of the account, for the account. An owner of an organisation adds the query `organisation` with its account id. The hub MUST check that role, and the exported account of the header is then the organisation's. The JSON body is `{"recipient_key": "<base64url>"}`, the encoded encapsulation key: the tag byte `0x21` followed by the 1568-byte FIPS 203 ML-KEM-1024 encapsulation key, 1569 bytes. The device generates a new key pair for each request and keeps the decapsulation key until it has opened the answer. The request signature covers the body hash, so the key is bound to the request; an attacker cannot swap in their own key without breaking the signature.

The request id is the BLAKE3-256 hash of the signature block of the request (section 10.5), the bytes the `Whitespace-Signature` header carries after base64url decoding. The hub accepts each block at most once (section 11), so the id names one accepted request.

The export header. Structure type 22, signed by the hub directory key (directory section 6.1). The payload is 1690 bytes plus the extension list.

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| audience | `bytes[32]` | the audience of the hub (section 10.2): the key id of its hub root key |
| account | `bytes[16]` | the exported account |
| request | `bytes[32]` | the request id |
| recipient | `bytes[32]` | the BLAKE3-256 hash of the encoded encapsulation key of the request |
| ciphertext | `bytes[1569]` | the ML-KEM-1024 ciphertext encapsulated to that key: the tag byte `0x22` followed by the 1568-byte FIPS 203 ciphertext |
| exported at | `u64` | when the export started, by the hub clock |
| extensions | extension list | storage section 6.6 |

Parsing: version other than 1 gives `unknown_version`; a ciphertext whose tag is not `0x22` gives `unsupported_algorithm`; then the extension list and no trailing bytes.

The hub signs a header only when, at the hub clock reading in exported at, its directory key is active and that reading lies within the key's certified time: at or after the earliest issued at of its certificates and before their latest valid until, with no clock skew. It checks this for each export before it answers, and answers 503 `export_unavailable` otherwise. A device whose verification time is within 300 seconds of the hub clock then accepts the header.

The chunk key. Encapsulation gives a 32-byte shared secret. The chunk key is the BLAKE3 key derivation with the context string `whitespace/identity/v1/export-key` over the shared secret followed by the BLAKE3-256 hash of the whole signed header envelope. Because the key depends on the signed header, chunks sealed for one header do not open under another.

The byte layout of the answer. All integers are big-endian.

| Part | Layout |
|---|---|
| preamble | the ASCII magic `wsxb`, then the version `u8` 1 |
| header | a `u32` length, then the export header envelope |
| certificates | a `u8` count of at most 8, then each hub key certificate envelope (directory section 6.2) as a `u32` length and the envelope |
| chunks | one or more chunks, each a `u8` last flag (0, or 1 for the last chunk), a `u32` length, and that many sealed bytes |

An envelope length is 1 to 16384. A sealed chunk is 40 to 65576 bytes: XChaCha20-Poly1305 under the chunk key, with a random 24-byte nonce in front, the ciphertext of 0 to 65536 plaintext bytes, and the 16-byte tag. The associated data of chunk `i`, counting from 0, is the ASCII `wsxc`, then `i` as a `u64`, then the last flag as a `u8`. The stream ends right after the chunk whose last flag is 1. A chunk at index `2^64 - 1` must be final. The plaintext of the chunks, in order, is the bundle, which the identity module's README describes.

Opening, by the device. It holds the hub root key, the decapsulation key, the account and the request id. The device takes its verification time once, when it starts to read the response, and uses it for every check below, also when the download lasts past the end of a certificate. It checks, in this order, and refuses the export at the first failure:

1. The preamble.
2. Each certificate, added to its keyring of hub keys (directory section 6.5). A certificate that does not verify with the hub root key refuses the export.
3. The header, verified with the directory key its signer key id names (directory section 11). Use a directory key that is usable in the device's keyring at the verification time. Refuse a key the keyring knows as retired or revoked. Refuse an export time more than 300 seconds before the key's earliest certified issue time or more than 300 seconds after the verification time. A certificate carried in the response proves certification by the hub root. It does not prove that the device has received the latest retirement or revocation. The audience must be the key id of the hub root key, the account the one asked for, the request the id of its own request, and the recipient the hash of its own encapsulation key.
4. Decapsulation, the chunk key, and each chunk in order with its index and last flag. A chunk that does not open refuses the export.
5. The end. The export is complete only if the stream ends exactly after the chunk marked last. A stream that ends before it is incomplete, and bytes after it refuse the export.

Only then does the device use the bundle, and it checks the bundle's own end line and record count. The hub ends a stream before the last chunk when the export fails or runs past its deadline, so a device tells a failed export from a complete one by the framing alone.

What this protects. The authenticated bundle covers the records described in the identity module's export inventory. The hub has access to the plaintext it exports. The requesting device decrypts the sealed records with its decapsulation key. The hub derives the chunk key and drops the encapsulated shared secret before sealing chunks. The device drops the decapsulated shared secret after deriving the chunk key. A complete copy of the same response can open for the same expected request while its decapsulation key is retained. The device accepts at most one result for that request and discards the decapsulation key after use. The directory key's signature binds the ciphertext to the hub, the account, the request and the recipient key, so an attacker cannot answer a request with another export, another hub's export or an export for another device. The chunk index and last flag in the associated data stop reordering, cutting and joining. The device authenticates the directory key through the certificates and the hub root key it already holds, not through the connection.

What it does not protect. The length of the bundle and the time of the export are visible on the path. A device whose decapsulation key leaks before it is deleted exposes that one export. A hub that wants to can read what it exports: the bundle is the hub's own records.

Why the directory key signs it. The export header is a timed statement of the hub about its records, like a directory answer, and the directory key is the hub key that is online for such statements, rotates on a routine schedule, and that a device already learns to verify. The media key signs what viewers keep for long, and a grant key what providers check; neither fits. Rejected alternative: a key of its own for exports, which would need another role and another rotation for one route.

Why ML-KEM-1024 and a new key per request. The bundle holds the account's records, so it gets the strongest parameter set this protocol uses. A new key per request means no long-lived decryption key exists on the device, and an export that leaks later cannot be read with a key taken later.

## 11. Replay protection

The signature alone does not stop a recorded request from being sent again within the clock skew. The server keeps state for that. This is the scheme of storage section 10.3 for grants, applied to requests.

A server keeps a replay record for each request it accepted, keyed by the pair of key id and nonce. A record holds the request's time plus 300 seconds, its expiry.

A server also keeps a replay clock. The replay clock is the larger of the system time and the largest replay clock value the server has stored durably. Before the server acts on a replay clock reading, it stores that reading durably. So the replay clock never goes back, whatever the system time does, also across restarts. A server that runs as several processes shares one replay clock and one set of records, for example in the database.

This atomic step is for every signed request except an enrolment request. An enrolment request takes the atomic step of section 10.8, which checks the record of the device key first, before it reads the replay clock, and then treats the clock and the nonce as steps 1, 2 and 4 here do. After step 7 of section 10.6 and before it acts on the request in any way, the server MUST, in one atomic step:

1. Read the replay clock.
2. If the replay clock is after the request's time plus 300 seconds, refuse the request with `expired`.
3. Check again that the device key still acts for the account: a certificate of the account's current root key covers it, and no revocation or sign-out of it is recorded. If not, refuse the request with `wrong_signer`.
4. Create a replay record for the key id and nonce if none exists. If one exists, refuse the request with `replayed`.

The check of the clock, the check of the key, the check for a record and the creation MUST be one atomic decision. Nothing else that touches the same key may happen between the clock reading and the creation of the record: no recording of a revocation, and no deletion of a replay record of that key. So two copies of one request can never both pass, and a copy that passed the signature check and then waited cannot pass after its record was removed.

A device key the hub has no record of has no replay records. Its first accepted request is the enrolment request of section 10.8, whose replay record the hub creates in the same atomic step as the key's record.

One way to get this: a transaction first takes a lock on the device key, then reads the replay clock, then does steps 2 to 4. The recording of a revocation and the deletion of that key's replay records take the same lock, and the deletion reads the replay clock after it holds the lock. The order matters. A transaction that reads the replay clock first and waits for the lock afterwards holds a stale reading: the cleanup can delete the original record in between, and the unique key then lets the copy in.

This step is the request's acceptance point. A server that records a revocation or sign-out (section 9.4) MUST order that recording against this step for the same key: every request of the key is either accepted before the revocation is recorded, or not accepted at all, as section 9.4 requires. A request that reaches step 3 after the recording is refused there. A request can also be refused before it reaches step 3: by the key lookup of section 10.6, by step 2, or, for an enrolment request, by the check of the record in section 10.8. The key lookup at the start of section 10.6 does not give this by itself, because a revocation can be recorded between that lookup and this step.

A server MUST keep each record until its replay clock is after the record's expiry, and MAY delete it then, in a step that is atomic against the acceptance step for the same key, as above. From then on, every copy of the request that reaches step 2, or the replay clock check of section 10.8, fails there, because the replay clock never goes back. A copy can be refused before that, for example by a system time check or because its key is revoked.

A server MAY also delete every record of a key once it has recorded a revocation or sign-out of that key, in the same step that records it. A copy of a request of that key can then still be inside its time window, and step 2 lets it through. The check of the key's standing refuses it instead: the key lookup of section 10.6, or step 3 of this step, refuses it with `wrong_signer`. An enrolment request of the key is refused because the key is revoked (section 10.8). Neither refusal creates a record. So the records of a revoked key protect nothing, and deleting them is safe.

Either way, a record lives at most about 600 seconds of replay clock time: a request may carry a time up to 300 seconds in the future, and stays acceptable until 300 seconds after that time.

Why the key includes the key id: nonces are random, so they do not collide by chance. But a network attacker sees nonces in flight. If the key were the nonce alone, a malicious device of any account could send its own request with a nonce it saw, before the honest request arrives, and the honest request would be refused. With the key id in the record key, only the signer's own requests compete for its nonces.

A request that passed the replay step and then failed, for example because the handler refused it, keeps its record. The client signs again with a new nonce to retry. Whether a retried operation runs twice is a question for the API, such as idempotency keys, not for this protocol.

A reference implementation of the per-request part is `VerifiedRequest::check_not_expired` in `crates/ws-protocol`. The state is the server's.

## 12. What the hub records

The directory protocol, `docs/protocol/directory.md`, defines the signed answers built from these records, and its section 13 adds what the hub records for them. This section states what the hub must keep so that those answers can be built and so that sections 8 to 11 work:

- For each account: its account id, its current root key, and when the hub recorded that root key.
- For each account whose creation accepted the hub's terms: the text and its version, when the hub recorded the acceptance, and the body and the signature header of the request, exactly as received. The device certificate of that request verifies the signature (section 10.3).
- For each device key: its certificate envelope, exactly as received, and when the hub recorded it. The hub records it only together with the enrolment request of section 10.8 that brought it.
- For each device key that named one and is not revoked: its receiving key envelope, the last one it sent (section 20.3).
- For each revoked device key: the envelope of the revocation or sign-out that revoked it, exactly as received, and R, the time the hub recorded it. Later ones for the same key need not be kept (section 9.4).
- For each account: its root key changes, exactly as received, with their times (section 9.6), and the waiting revocations of its device keys and when each is due (section 9.7).
- For each account: the last backup key statement, exactly as received (messaging section 11.2).
- For each deleted account: its account id and D, and the key ids of its device keys without the account. The hub removes every other record of a deleted account listed here (section 9.5).
- The replay records and the replay clock of section 11.
- The receipt time of each manifest, which storage section 12 requires, and of each post, which section 15 of the posts protocol requires.
- For each published post: its publication time and its publication record, as the posts protocol's section 12 defines them. The hub keeps the first publication time across retries.

The hub MUST record each of these times by a clock that does not go back, such as the replay clock.

## 13. Time

Times are those of storage section 13: `u64` seconds since the Unix epoch, without leap seconds, compared with a clock skew of 300 seconds and computed without overflow, so a sum that would exceed the largest `u64` stays at the largest value.

- A certificate, revocation or sign-out whose time is more than 300 seconds after the verifier's current time fails with `not_yet_valid`. None of them expires.
- An account deletion is valid while `signed at - 300 <= now <= signed at + 300`, with the same errors and inclusive bounds as a request.
- A request is valid while `time - 300 <= now <= time + 300`. Before that window it fails with `not_yet_valid`, after it with `expired`. Each bound is inclusive, so the window is 601 seconds long.

Effects of a wrong clock:

- A device whose clock is off by more than 300 seconds has every request refused. The app SHOULD compare its clock with the `Date` header of hub responses and warn the user, and MAY sign with a corrected time. The `Date` header is not signed, so a network attacker who changes it can make requests fail, which it can do anyway by dropping them.
- A server whose clock is behind accepts requests that are up to the skew older than intended. It still accepts each only once, because records live until the replay clock passes their expiry.
- A server whose clock is ahead refuses requests until it is fixed.

## 14. Limits

A parser MUST check each limit as soon as it has read the value the limit applies to, as in storage section 14.

| Item | Limit |
|---|---|
| envelope length, payload length, extensions | as in storage section 14 |
| signature header value | 8192 bytes |
| method | 1 to 16 bytes |
| path | 1 to 2048 bytes |
| raw query | 0 to 4096 bytes |
| query pairs | 0 to 128 |
| device keys listed in a root key change, replacement or recovery | 1 to 1024 |
| mail address in the hash of a recovery consent | 1 to 254 bytes of UTF-8 (section 23.1) |
| voice keys of an organisation that no change or replacement has ended | 1024 |
| openers of an account | 16 (section 21) |
| credential id of a passkey | 1 to 1023 bytes, as WebAuthn allows |
| name of an opener | 1 to 64 bytes of UTF-8 |
| first message of an approval | 4096 bytes |
| second and third message of an approval | 12288 bytes |
| lifetime of the box of an approval, and of a code that a signed-in device shows | 600 seconds |
| root key changes of an account | 32, one a year for a working life. A change that lists ten devices takes 15 KB, and 32 of the largest ones 1.8 MB, extensions included. Replacements and recoveries count, and the last 8 of the 32 places are for them alone (sections 9.6 and 20.6) |
| age of a root key change or replacement when it is recorded | 86400 seconds, plus the skew |
| a device key is new | 1209600 seconds (14 days) |
| a way back by mail waits, then can finish | 1209600 seconds (14 days), then 2592000 seconds (30 days) (section 23.4) |
| clock skew | 300 seconds |
| replay record lifetime | until the replay clock passes the request time plus 300 seconds |

Everything else in the formats has a fixed length.

## 15. Versioning and extension

Identity structures follow storage section 15: the envelope version covers the envelope, the list of structure types, the context strings and the allowed parameter sets, and each payload has its own version byte.

The canonical request and the signature header block share one version byte, version 1. A server MUST refuse a block of another version with `unknown_version`. A new version gets a new context string, `whitespace/identity/v2/api-request`, so that a signature for one version can never verify under another.

New certificate kinds, such as the messaging key certificate of section 6, get new structure types in the identity range. A verifier asks only for the type it expects, so an older verifier refuses a new kind with `wrong_structure_type` and never mistakes it for a device certificate.

A new signature parameter set for device or root keys gets a new payload version for the device certificate, because the device key field has a fixed length.

## 16. Error codes

This document uses the codes of storage section 18 and adds six. An implementation MUST agree with the vectors on whether each case is accepted, and SHOULD report the same code, which it does if it performs the checks in the order this document gives.

| Code | Meaning |
|---|---|
| `malformed` | the bytes break the format, as in the storage protocol; also a bad method, path, query or header value |
| `over_limit` | a length or count above its limit |
| `unknown_version` | an envelope, payload or signature block version the implementation does not know |
| `unknown_critical_extension` | a critical extension of unknown type |
| `unsupported_algorithm` | a key or signature of a parameter set the structure does not allow, or an unknown signature tag |
| `wrong_structure_type` | the envelope holds another structure type than expected |
| `wrong_signer` | the envelope or block names another key than the expected one |
| `bad_signature` | the signature does not verify, including because a request part or the audience differs |
| `not_yet_valid` | a time lies more than the allowed skew in the future |
| `expired` | a request's or account deletion's time lies more than the allowed skew in the past; a root key change reached the hub more than a day and the skew after it was signed |
| `wrong_account` | a structure or request names another account than expected; also a device revocation for a key that is not a device key of the signing account |
| `wrong_audience` | an account deletion, a root key change, a root key replacement, a list of openers, an opener request, a recovery consent or a root key recovery names another hub than the one that verifies it |
| `broken_chain` | a root key change does not follow the account's recorded changes; a backup key, a list of openers or a recovery consent is older than the one held |
| `opener_mismatch` | a list has no entry of this opener, or the opener did not make the entry's tag, or an opener request names another root key than the current one (section 21) |
| `device_too_new` | the device that asks is new, and what it asks for needs one that is not |
| `device_paused` | a waiting revocation pauses the device key that signed the request |
| `missing_signature` | a request without a `Whitespace-Signature` header |
| `replayed` | a request whose key id and nonce the server has already recorded |

`replayed`, `device_too_new` and `device_paused` need the server's records. The reference implementation never returns them and offers the codes for servers to use.

## 17. Test vectors

The file `crates/ws-protocol/tests/vectors/identity-v1.json` holds machine-readable test vectors. As for the storage vectors, the vectors decide when this document and the reference implementation disagree, and the reference tests check every vector and regenerate the file on each change.

The file is JSON with these members:

- `keys`: the signing keys by name, as in the storage vectors: `algorithm`, `seed`, `verifying_key` and `key_id`. The key `hub` stands for the hub root key, whose key id is the audience.
- `accounts`: account ids by name, in hex.
- `envelopes`: certificate, revocation, sign-out, root key change, root key replacement, recovery consent, root key recovery and account deletion cases. Each has `envelope` (hex), `verify_as` (`device-certificate`, `device-revocation`, `sign-out`, `root-key-change`, `root-key-replacement`, `recovery-consent`, `root-key-recovery` or `account-deletion`), `key` (the expected signer), `account` (the expected account, by name), `now`, in each case that names a hub also `audience_key` (the name of the key whose key id is the verifier's audience), and `expected`: either `{"result": "error", "code": ...}`, or `{"result": "ok", "id": ..., "contents": ...}` with the content id of the envelope and every parsed field.
- `recovery_addresses`: addresses with their `salt`, and the `hash` of section 23.1 or the error.
- `queries`: raw query strings with either their canonical pairs, each a list of the name and the value in hex, or the error.
- `requests`: signed request cases. Each has `headers` (every value of the `Whitespace-Signature` header the request carries, so none or two are possible), `method`, `path`, `query` (raw, without the `?`), `body` (hex), `audience_key` (the name of the key whose key id is the server's audience), `key` (the name of the device key the server looked up), `account` (by name), `now`, and `expected`: either `{"result": "error", "code": ...}`, or `{"result": "ok", ...}` with the account, key id, time, nonce and the canonical form in hex.

The signatures were made in the deterministic mode of FIPS 204, so an implementation can reproduce every envelope and header byte for byte from the seeds.

The file `crates/ws-protocol/tests/vectors/identity-export-v1.json` holds a stored sealed export (section 10.9) for an independent opener: the hub root key, the directory key and its certified time, the recipient's ML-KEM-1024 seed and encapsulation key, the expected account and request id, the export time, the sealed bytes, and cases that each give a prefix length of the sealed bytes, a verification time and the expected outcome: the plaintext, or the error. Its keys are test-only values generated for the vector. Sealing is randomized, so the sealed bytes cannot be reproduced; the reference tests open them and keep them while they still open as the cases say.

The file `crates/ws-protocol/tests/vectors/identity-phrase-v1.json` holds the vectors of the recovery phrase (section 6.1): seeds in hex with their phrases, other spellings that read as the last of these, and texts that are refused with the fault and the position of a wrong word. The entries named after BIP-39 are published vectors of that scheme. A test of `crates/ws-ffi` checks the file.

The file `crates/ws-protocol/tests/vectors/identity-key-sharing-v1.json` holds the vectors of section 20: `keys` and `recipients` by name with their seeds; `receiving_keys`, each with `envelope`, `key`, `account`, `status` (`active` or `revoked`, the directory's word on the device key) and `now`; and `shares`, each with `share`, `organisation`, `expected_key` and `recipient`. `expected` is the error code or the contents, for a share the kind of the key and its seed. Sealing is randomized, so the reference tests keep the stored shares while they still open.

The file `crates/ws-protocol/tests/vectors/identity-openers-v1.json` holds the vectors of section 21. `openers` gives each opener's secret with the key pair, the tag key and the tag that come from it. `lists` and `requests` are envelopes with the keys, the account and the hub that the verifier expects, for a list also the one it `held`. `sign_ins` are answers of a hub to a device that signs in, by an honest hub and by one that lies, each with the `share`, the `openers`, the `statement` and the `changes`. The case with a `note` is an attack that passes (section 21.7). `shares` holds the sealed copies of these cases again, by name: sealing is randomized, so the reference tests keep them while each case gives its outcome.

The file `crates/ws-protocol/tests/vectors/identity-approval-v1.json` holds the vectors of section 22: the `secret`, the `audience`, the `account`, the `root_key` and the seeds of the new device's two keys, and an exchange for each direction with its `code`, `box_name`, `offer` and `answer`, what is inside the answer, and for an `S` code the `nonce` and the `digits`. Sealing is randomized, so the reference tests keep the stored messages while they still open.

The file `crates/ws-protocol/tests/vectors/identity-earlier-backups-v1.json` holds the vectors of section 21.8. `keys` gives each root key's seed with the seed of its backup key pair. Each of the `cases` has the `sealed` bytes, the `root_key` and the `account` that the device knows, and what it gets: the seeds, or the error. The stored bytes are kept as in the file before.

The command that regenerates `identity-v1.json` is in its `regenerate` member:

```sh
WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test identity_vectors
```

Regenerating is only for deliberate changes to the format. A change that alters the vectors is a change to the protocol, and this document changes with it.

## 18. Open questions

These are undecided. None of them blocks version 1 of the formats. Each lists the constraints this document already puts on the answer.

1. Key transparency. Signed directory answers are answered by `docs/protocol/directory.md`: its answers carry certificates and revocations as the exact envelopes of sections 8 and 9 with R, a time, and a signature by the hub directory key with a context under `whitespace/directory/`. A change of an account's root key is visible to the account's own devices, which check the hub's root key statement (directory section 8.3), and to verifiers that pinned the old key, which refuse the new one. It is not visible to verifiers on first contact, and the hub can show different root keys to different verifiers (directory section 8.4). Closing that needs key transparency, which stays open (directory section 18, question 1).
2. Recovery of an account whose phrase is lost or taken for good. Replacing a phrase the holder still has is answered by section 9.6. A person who lost it can come back by mail if the old root key allowed that beforehand (section 23). For everybody else only the hub could vouch for a new root key, and version 1 does not offer that.
3. Letting a new device in from one that is signed in, by a QR code. Answered by section 22. The root key does not travel: its holder touches an opener on the device that is signed in, which signs the certificate of the new one.
4. Email. Answered by section 23. An address is no key and signs nothing: it brings notices, and starts the way back if the root key allowed that beforehand.
5. Response signing. Section 10.9 authenticates the signed export header and the encrypted chunk sequence of a sealed export. Other identity HTTP responses, including deletion status and error responses, are unsigned and can be changed in transit. Certificates and revocations inside responses are signed already. If responses get signatures, they get their own context, `whitespace/identity/v1/api-response`, with the hub's key, and bind the request's nonce, so a response cannot be replayed for another request.
6. Hardware key storage. On iOS 26 and later the device key is to live in the Secure Enclave (plan, section Cryptography). Today it is a software key on every platform, so it exists in memory while signing. Constraints: the platform MUST sign in pure ML-DSA-65 with a context string, and the key cannot be exported, which this document already requires. `canonical_request` in the reference implementation returns the bytes such a signer needs. Android's Keystore signs in ML-DSA-65 from Android 17 on, but takes no context string. So on Android the device key stays in software, sealed under a Keystore key.
7. Device suspension by a device without the phrase. Section 9.7 pauses a device at once, but asks for a revocation signed with the phrase, so a holder who does not have it at hand cannot stop a thief at once. Section 6.4 says why a device alone does not suffice.
8. Certificate expiry. Certificates do not expire (section 8). An expiry would limit how long a forgotten key acts, but a device cannot renew its own certificate, because it does not hold the root key (section 6.2): the holder would type the phrase for each renewal. It would come as a critical extension or a new payload version.
9. Signing more of a request. `Content-Type` and other headers are not signed, and section 10.6 makes servers ignore them for meaning. If an endpoint ever needs a header to decide what to do, the canonical form must grow a field for it.
10. Storage providers that verify requests. The audience already allows it (section 10.2). Version 1 of the storage HTTP binding signs no request to a provider, see section 5.7 of `docs/protocol/storage-http.md`.
11. A cargo-fuzz target for the identity parsers and the query canonicalisation. Done: [`identity`](../../fuzz/README.md).
12. The concrete limits in section 14 need checking against real API usage before version 1 is frozen.

## 19. The order of building root key changes

Each step is one change of at most 600 lines, tests included, vectors and generated files not counted, and leaves the hub and the app working. Steps 3 and 4 come before the route that records a change, so the hub never holds one it cannot serve.

1. **The structure.** `crates/ws-protocol`: `identity/root_key_change.rs` with the type, signing with both keys, parsing and verification; structure type 20 in `envelope.rs`; the limits; `broken_chain`, `device_too_new` and `device_paused`. Vectors in `identity-v1.json`: a first and a second change; each error of section 9.6 that needs no records; an acceptance by another key, and one over an extension list that was changed. A property test of the parser.
2. **The chain.** `crates/ws-protocol/src/directory`: `RootKeyChain` in `root_key.rs`, the value of a pin, with the checks of directory section 8.6; steps 7 and 8 of directory section 11.3 in `standing.rs` take it; `state.rs` checks evidence against it. Vectors in `directory-v1.json` for the cases of those sections: a device kept, ended and not listed, under a pin that is current, behind and new.
3. **The records.** `crates/modules/identity`: table `root_key_changes` (account, number, envelope, hash, recorded at), and in `revocations` the kind `root_key_change`, whose row names the change and copies no envelope. `delete_locked` deletes the changes with the account. `KeyRecords` in `ws-core` gives the changes with the root key. Enrolment, revocation and deletion check the root key under the account's lock: today `add_device` and `record_revocation` in `store.rs` do not look again, and `delete_locked` answers 500.
4. **The directory.** `crates/modules/directory`: `GET /directory/accounts/{account}/root-key` gets the member `changes`; `check_evidence` in `store.rs` checks against the chain; a standing carries a change as its revocation, and a key that the changes leave out gets no answer (directory section 13), also if it was revoked before. `GET /directory/accounts/{account}/key-standings` keeps its cap (directory section 7.1); no app calls it, and none may start to. `api/openapi.json` and the client.
5. **The core.** `crates/ws-ffi`: `RootKey::change` signs with both keys; `ViewerState` pins with changes, and its stored form gets a new version that holds them. The WebAssembly module and the generated bindings. `pinAccount` in `packages/crypto/src/directory.ts`, which the app and the admin app use, and the app's own `#pin` pass the changes on.
6. **The route.** `POST /identity/accounts/{account}/root-key-changes` with the check for a new device, in a new class `own_keys` without an account budget: 6000 requests in 60 seconds for a client, and 60 in 60 seconds for the device key that signed, a budget that `ws-core` and `rate_limit.rs` get here. `GET /identity/accounts/{account}/keys` moves into it from `account_read` and becomes the list of section 9.7, in pages; the tests that read envelopes from it read the directory. `DeviceRevoked` for every key that ends, which the messaging module already handles; `AccountKeysChanged` for the push, which the branch `push-hub` adds and which has to be merged before; the record kind `root_key_change` in the export; `api/openapi.json` and the client. Races in the crate's unit tests: a change against a change, an enrolment, a revocation and a deletion. One test records a change for an account with 3360 device keys. A change locks the account row, then every device key row of the account in key id order, not only those it ends: otherwise a lookup beside it could still answer, after the change, for a key that was revoked before and is now left out. It also marks the keys it leaves out in `device_keys.left_out`, for keys that no earlier change ended: true if it does not list the key, false if it lists it as ended. A key that an earlier change ended is not left out (directory section 13) and keeps its mark. Every lookup of another module already goes by the mark, `KeyDirectory::device_keys` included, so one post, comment or story of such a key never blocks the page it is on.
7. **Revocation from a device, with the pause.** The two come together, so that a lost phone can be blocked at every step of this plan. The revocation route takes a signed request, in the class `own_keys`. Table `waiting_revocations` (device key, envelope, due at), which `delete_locked` empties too. The step that writes to it locks the account row shared, then both device keys in key id order, then reads the clock, as the lock table of `store.rs` has it, and checks the asking key again. Every step of `store.rs` that asks whether a key is revoked asks for a due revocation too; a task of the worker writes the due ones down. The due time in the list, and `AccountKeysChanged`.
8. **Deletion from a device.** The route takes a signed request in the class `own_keys` and refuses a new device. The deletion screen signs its request, and reads the deletion status after a lost answer. `docs/data-export-and-deletion.md` and the READMEs say so.
9. **The client flow.** `packages/crypto/src/account.ts`: the stored envelope in the account record, `replaceRootKey`, which reads the list page by page, its resumption, and a device revocation. Tests against a real hub, with a lost answer at each row of the table of section 6.5.
10. **The notices.** `apps/mobile`: the comparison, the five sentences in both languages, the screen of a paused or ended device, and the list of devices in the settings with the block. The app reads an author's root key again when a standing fails with `wrong_signer`, and that read goes past the HTTP cache, which could still hold the answer from before the change. In a browser it uses the fetch option `cache: "reload"`, because the hub takes neither a `cache-control` header from a page nor a query on that route; a shared cache in between can still give the old answer for as long as it may keep it. So the hub adds `s-maxage=300` to the answers of `GET /directory/accounts/{account}/root-key`: a shared cache keeps one for 5 minutes, and a browser for up to 12 hours as before. The cost is one read per account and shared cache every 5 minutes, in a short transaction that signs nothing while the stored statement is fresh. Rejected: a shorter `max-age`, with which every browser would ask that often too.
11. **The screens for replacing the words.** The steps of section 6.5 and one browser test of the whole way. Needs the screens that show and confirm a phrase.

The messaging backup, once it exists, follows messaging section 11.

## 20. An organisation's account

[Decision 0007](../decisions/0007-organisation-voice.md) says why an organisation has an account and why its members share one key. This section says what a hub and an app do differently for such an account. A verifier checks a post in an organisation's voice like a person's. The one difference is a root key that the organisation lost (section 20.6).

### 20.1 The account and its keys

The account has the id of the organisation, 16 random bytes that the hub drew when the organisation was made. An account belongs to a person or to an organisation from its creation to its end.

| Key | Parameter set | Held by | Signs |
|---|---|---|---|
| root key | ML-DSA-87 | devices of the organisation's owners | certificates and revocations of voice keys |
| voice key, in every format a device key | ML-DSA-65 | devices of its owners, admins and editors | posts, stories and media manifests of the organisation, and its own enrolment |

The hub MUST refuse everything else that a key of such an account signs: every request but the enrolment of section 20.2, sign-outs, comments and MLS key certificates. It MUST NOT take a revocation, a root key change or a deletion of the account through the requests that a person's device sends for its own account. Without these rules, a former editor who kept the voice key could sign it out, and a former owner who kept the root key could delete the account. The hub refuses each as if it knew neither the key nor the account: a request with `wrong_signer`.

A voice key is a software key. A device stores it encrypted at rest, and passes it on only as a key share (section 20.4).

### 20.2 Approval, enrolment, revocation and end

The people who act for the organisation sign requests with the device keys of their own accounts. The hub knows their roles, and no verifier can check them. The hub MUST refuse what 1, 3 and 4 below ask for in a request that a new device of the owner signed (section 9.7), with `device_too_new`. It MUST refuse the same way a request of an owner or admin that makes someone an owner or an admin or invites someone as one, and one that takes the role of owner from anyone, the signer included. Otherwise a thief gives the role to an account of their own, and its device is not new. An admin counts here because an admin decides for the organisation in its projects. So whoever signs in with a stolen phrase cannot take over or close an organisation before the owner had 14 days to notice.

1. An owner's request asks the hub to approve a voice key: for the first one it names the organisation, its root key and the key id of the voice key, for a later one the key id and the key id of the voice key it replaces. The hub approves a later key only while the named one is the current voice key, so of two owners who replace it at once, one wins. An organisation has at most one approval, and a new one takes the place of the old one. It ends after 600 seconds.
2. The voice key signs the enrolment request of section 10.8 for the organisation's account. In the atomic step there, the hub also checks that an approval names this key, that it has not ended by the replay clock, that the person who asked for it is still an owner, and that the device key that signed their request is neither revoked nor paused. The first enrolment creates the account. From then on this key is the current voice key, and the approval is used up. A retry needs no approval, because the hub has a record of the key.
3. To revoke a voice key, an owner's request carries a device revocation (section 9.1) signed by the organisation's root key. The hub refuses it for the current voice key, so an open organisation always has one that works.
4. An organisation ends by an owner's request alone, or by the hub when nobody is left to act for it. The hub then does what section 9.5 says from D on. No key of the account signs this, because an owner who does not hold the root key must be able to close the organisation too.

### 20.3 Receiving key

A device names the key to which others encrypt an organisation's keys for it. Structure type 23, signed by the device key, in the person's own account. The payload is 1594 bytes plus the extension list.

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| account | `bytes[16]` | the person's account id |
| receiving key | `bytes[1569]` | an ML-KEM-1024 encapsulation key in the `ws-crypto` encoding, tag byte `0x21` |
| issued at | `u64` | seconds since the Unix epoch, device clock |
| extensions | extension list | storage section 6.6 |

Parsing: version other than 1 gives `unknown_version`; another tag byte gives `unsupported_algorithm`, an invalid key `malformed`; then the extension list and no trailing bytes.

Verifying, with a device key that the directory shows for the account: storage section 6.2 as structure type 23 (the key and signature must be ML-DSA-65), then parsing, then `wrong_account`, then `not_yet_valid`, and last `wrong_signer` if the device key is revoked. The statement does not expire.

The device MUST generate the key pair itself and MUST NOT export the decapsulation key. Rejected alternative: the key packages of MLS, which are used once and belong to another protocol.

A device MAY derive the key pair from its device key, so that it stores no further secret: the 64-byte ML-KEM-1024 seed is BLAKE3 `derive_key` with the context `whitespace/identity/v1/receiving-key` over the 32-byte seed of the device key and the byte 0, then the same with the byte 1. The cost: whoever has such a device key can open every share that was ever sealed to the device, also one the hub should have deleted. Rejected alternative: a random key pair in storage of its own. It protects nothing more while both keys lie in the same storage, and a device that loses one of the two would lose its shares. A device whose device key it cannot read, as in a Secure Enclave, needs a random one.

A device has one receiving key, the last one the hub accepted from it. The hub accepts one only from the device that signed it, and drops it when the device key ends. A receiving key needs no revocation of its own: one whose device key is revoked does not verify. A dishonest hub can hand out an earlier key of the same device, which was the device's own too, but no key of its own, because it cannot sign for the device.

The hub lists the receiving keys to the owners and admins of an organisation, for the devices of everybody who may publish in its voice at that moment, each with when the hub recorded the device key and whether the person is an owner, whose devices alone can get the root key. A dishonest hub can call anybody an owner, so a person MUST confirm that role before a device seals the root key. The list leaves out a device that is paused, and every device of a person who is suspended or whose account is closed, because none of them may get a key then. The directory still answers that such a key acts, so an owner or admin can infer from the two that a member's device is paused or a member suspended.

### 20.4 Key share

A share carries the 32-byte seed of the voice key or the root key to one receiving key, in 1727 bytes. It has no envelope, no type code and no signature.

| Offset | Field | Type | Rule |
|---|---|---|---|
| 0 | magic | `bytes[4]` | ASCII `wsks` |
| 4 | version | `u8` | 1 |
| 5 | kind | `u8` | 1 voice key (ML-DSA-65), 2 root key (ML-DSA-87) |
| 6 | organisation | `bytes[16]` | the organisation's account id |
| 22 | key id | `bytes[32]` | the key id of the shared key |
| 54 | recipient | `bytes[32]` | BLAKE3 of the encoded receiving key |
| 86 | KEM ciphertext | `bytes[1569]` | ML-KEM-1024, tag byte `0x22` |
| 1655 | sealed seed | `bytes[72]` | XChaCha20-Poly1305: nonce, ciphertext, tag, with empty associated data |

The sealing key is BLAKE3 `derive_key` with the context `whitespace/identity/v1/key-share` over the KEM shared secret, then the BLAKE3 hash of bytes 0 to 1654. So the seed opens only in the share it was sealed in.

Parsing: another magic or length gives `malformed`, version other than 1 `unknown_version`, another kind or ciphertext tag `unsupported_algorithm`.

Opening needs the key the recipient expects: the organisation's root key it has pinned, or the voice key of a certificate that this root key signed. In this order:

1. `wrong_account` if the share names another organisation.
2. `wrong_signer` if the key id or the kind is not that of the expected key.
3. `bad_signature` if the recipient is not this device's receiving key, or if the sealed seed does not open.
4. `wrong_signer` if the seed does not give the expected key.

Step 4 is why a share needs no signature: a false one never gives the expected key, whoever made it.

Before a device seals a share it MUST verify the receiving key and its device's certificate against the root key of the recipient's account, and a person MUST have confirmed the recipient by name. The hub passes on who the members are, so without the confirmation a dishonest hub could name an invented one and be sent the key. The hub stores a share for its recipient and can open none.

The hub takes a share of the current voice key from an owner or admin, for a device of an owner, admin or editor, and a share of the root key from an owner, for a device of an owner. The device must be neither revoked nor paused, and the share must name its current receiving key. The hub hands the share to that device alone. It deletes the share in the same step in which one of these ends or changes: the role that allows it, the device key, its receiving key, the voice key, for a share of it, the account, or the organisation.

A device whose share does not open tells the hub the key id in it, and the hub drops the share, so that the owners and admins see that the device needs it again. An owner reads since which day the voice key should be replaced (`replace_since`): a device to which it was shared was blocked, or its person lost the role or the account. This is a help and no proof, because the hub learns nothing of a copy, and a dishonest one can keep it to itself.

What a dishonest hub can still do:

- Withhold a share, or deny that there is one. The recipient cannot publish in the voice until it gets the key another way.
- Hand out a false share. The recipient finds out by step 2 or 4 and gets no key from it.
- Hand out an old share of a replaced voice key, which opens. While the hub hides the new certificate and the revocation, the recipient cannot tell, and signs with a key that a former member may still have.
- Keep shares it should have deleted. It cannot open them. But whoever later gets the decapsulation key of a recipient can open every share the hub kept for it, because a receiving key is used more than once. So the voice key must be replaced when a holder's device is lost, and not only the share deleted.
- See which devices hold which key of an organisation, and since when.

Deleting a share takes no key back from a device that has opened it. Only the replacement of the voice key does.

### 20.5 Comparing a root key

The confirmation of section 20.4 holds only if the root key that the hub shows for the recipient is the recipient's. So both people compare a code, best face to face, and in no case through the hub. The code comes from the root key of the recipient's account alone: BLAKE3 over the encoded key, its first 24 bytes as six `u32`, each modulo 100,000, written as six groups of five decimal digits with leading zeros. These are about 99 bits. The recipient's own device shows the code of its account, and the sharing device the one of the root key it got from the directory.

A device MUST remember which code a person confirmed for which organisation and account, and for which of the two keys: a confirmation for the root key, which says that the person is an owner, covers the voice key as well, and never the other way round. It MUST ask again when the account's root key gives another code, also after a root key change that verifies. Rejected alternative: following such a change without a question. Whoever has the recovery phrase can sign one.

A device MUST forget a confirmation once the hub no longer lists the account. A dishonest hub can leave out that somebody was gone in between. Their devices then get the next voice key without a question, and only the list of devices shows it.

What the code does not show:

- Who holds the recovery phrase. Whoever has a member's 24 words has the same root key, and so the same code.
- Whether the organisation's own root key is the right one. A device that gets its first key of an organisation has no root key of it pinned and takes the one that the directory shows. A dishonest hub can give it keys of its own making there. What the device then publishes does not verify for a reader who pinned the real root key.

Rejected alternative: a code of both root keys, as messengers show one for each conversation. The recipient would have to know which owner or admin shares, and pick theirs.

### 20.6 Changing and replacing the root key

**A planned change** is the root key change of section 9.6. The voice keys stand where a person's device keys do.

**A replacement** is for an organisation whose owners have all lost the root key, or whose root key a thief changed. Structure type 24, signed by the new root key alone. The payload is that of section 9.6 without the acceptance: version, audience, account, old root key, new root key, previous change, signed at, the devices and the extension list, with the same rules and the same errors. It is 5277 bytes, 33 more for each voice key listed, and the extension list.

It proves that whoever made it holds the new root key, and nothing about the holder of the old one. That is why it has a type of its own: a verifier that takes it for a root key change would let the hub replace the root key of anybody.

Verifying, with the account and the audience the verifier expects:

1. Parse the payload and verify the envelope by storage section 6.2 as structure type 24, with the new root key that the payload names.
2. The account differs: `wrong_account`. The audience differs: `wrong_audience`.
3. Signed at more than 300 seconds after the current time: `not_yet_valid`.

What a verifier does with one that verifies is in directory section 8.7.

**What the hub does.** It takes either in a request that an owner of the organisation signed with a device key of their own account. The device MUST be neither new (section 9.7), `device_too_new`, nor paused. The hub MUST refuse a replacement for a person's account, as if it knew no such account. For a replacement, the organisation's website MUST show the code of the new root key at that time, as below. Then the atomic step of section 9.6 holds, with these differences:

- The request's signer is a device of an owner, so step 3 asks for the role in place of the list.
- The list MUST hold every voice key of the account that no earlier change ended, and the current voice key MUST go on, alone: `voice_key_replaced`. So whoever changes the root key cannot take the old posts of the organisation away from its readers by leaving out the key that signed them, and the organisation always has a voice key that works. The rest are listed as ended.
- It refuses a planned change with `root_key_changes_over` once the account has 24 changes, replacements included. So a thief cannot use up all 32 places with planned changes and leave none for the way back. Rejected: a time between two planned changes, which would also keep an owner from changing the root key again after a mistake.
- It approves no further voice key, `over_limit`, while the account has 1024 that no change ended, revoked ones included. So the list always has room for all of them, and after a replacement, which ends all but one, for new ones.

It takes effect at once, and the hub tells every owner and admin of either.

**What the website shows.** The code of section 20.5 for the new root key, as 35 ASCII characters: the six groups with one space between two. It is all that the file `/.well-known/whitespace-root-key.txt` of the website holds, apart from white space around it, or all that one TXT record of the name `_whitespace-root-key` under that of the website holds. The website MUST be the one that verifies the organisation, and the hub MUST have known it as the organisation's for at least 1,209,600 seconds, counted up to the last look at which it found the code of the verification there. Otherwise somebody with an owner's device could name a website of their own. The hub asks the website without a lock, after a first run of the whole step that it takes back, and then runs the step again. The device that signed the request MUST still act at that second run: `wrong_signer` if it ended meanwhile, `device_paused` if it is paused.

An organisation can stop being verified by a website and come back to it, for example because a thief named another one. The time before counts then if it was already 1,209,600 seconds and the hub last found the code at most 2,592,000 seconds ago. Otherwise it starts anew. It also starts anew once the website showed the code of another organisation.

**After a theft.** A thief with an unlocked device of an owner can make a planned change A from the root key to their own. The way back is a replacement B: its old root key is the thief's, its previous change is A, and it lists the voice keys that the thief added as ended, except the current one, which the owner's app replaces next. For every app that took B, no change or certificate counts any more that the thief's root key or the one before it signs afterwards. An honest hub records nothing from them. A revocation that one of them could make before B still verifies for the voice keys that B ends, with whatever time R the hub names, so against a dishonest hub B does not settle how much of what those keys signed still counts. A second change that the thief signs after A names the same previous change as B, and the hub records one of the two. A change that names B as the one before it needs the signature of B's new root key.

Decision: a type of its own, with the fields of a change. Rejected alternatives: a root key change with an empty acceptance or a flag, which every reader of type 20 would have to refuse by a rule instead of by its type; the signature of the current voice key beside it, because that key can be lost too and former editors have it.

## 21. Openers

[Decision 0016](../decisions/0016-sign-in.md) replaces the recovery phrase of section 6.1 with passkeys and key files. This section defines what a hub stores for them and what a device checks. The app gives an account a passkey beside the phrase, and sections 6.1 to 6.5 hold until it drops the phrase.

The **root secret** is the 32-byte FIPS 204 seed of a person's root key. The hub keeps it sealed, once for each **opener** of the account, and can open none of the copies. An organisation has no openers: its root key is passed on by section 20.

### 21.1 What an opener is

An opener gives the same 32 secret bytes whenever its holder uses it:

- A passkey: the output of the WebAuthn extension PRF for the input `whitespace/identity/v1/opener`, in ASCII.
- A key file: 32 bytes from a secure random source, in the format of section 21.9.

From this secret a device derives two things, each with BLAKE3 `derive_key`:

| What | Context | Over |
|---|---|---|
| the 64-byte seed of an ML-KEM-1024 key pair | `whitespace/identity/v1/opener-key` | the secret and the byte 1, then the secret and the byte 2, 32 bytes each |
| the 32-byte tag key | `whitespace/identity/v1/opener-tag` | the secret |

The hub gets the public key and never the tag key. A device MUST NOT store the secret, the key pair or the tag key, and MUST wipe them after the act they were for.

### 21.2 Entry and tag

| Field | Type | Rule |
|---|---|---|
| kind | `u8` | 1 passkey, 2 key file |
| public key | `bytes[1569]` | an ML-KEM-1024 encapsulation key in the `ws-crypto` encoding, tag byte `0x21` |
| credential id length | `u16` | 1 to 1023 for a passkey, 0 for a key file |
| credential id | bytes | the WebAuthn credential id |
| made on | `u32` | days since 1 January 1970, UTC, by the device's clock |
| name length | `u8` | 1 to 64 |
| name | bytes | UTF-8 without LF and without the code points that posts section 9.1.1 refuses |
| tag | `bytes[32]` | see below |
| tagged root key | `bytes[32]` | key id of the root key in the tag |

The **tag** is BLAKE3 in keyed mode under the tag key, over 80 bytes: the key id of the hub root key, the account id, and the key id of the account's root key at the time the opener is added. Whoever has the opener can check it, and nobody else.

An entry never changes. After a root key change the openers that stay keep their entries byte for byte, with the tag over the earlier root key. Rejected alternative: a new tag whenever the opener is at hand. A hub that kept the old entry could go on using it, and devices would sign lists that nobody asked them to change.

The name and the day are for people to read. Whoever made the entry chose both.

Parsing: another tag byte of the public key gives `unsupported_algorithm`; a credential id or a name above its limit `over_limit`; an invalid public key, another kind, a length that does not fit the kind, an empty name and a refused one `malformed`.

### 21.3 The sealed copy

A copy of the root secret is a key share of section 20.4 with these differences:

- The kind is 3.
- The account of the person stands in place of the organisation.
- The recipient is the hash of the opener's public key.

A reader of an organisation's shares MUST refuse kind 3, and a reader of openers' shares every other kind: `unsupported_algorithm`.

A device that knows the account's root key opens a copy as section 20.4 says, with that root key as the expected one. A device that signs in knows none and MUST do all of section 21.5.

A device seals a copy only to the public key of an opener it holds in this moment, or of an entry in the list that the person was shown (section 21.6).

### 21.4 The list of openers

Structure type 27, signed by the root key.

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| audience | `bytes[32]` | the key id of the hub root key |
| account | `bytes[16]` | the account id |
| number | `u32` | 1 for the first list of a root key, one more for each later one |
| signed at | `u64` | seconds since the Unix epoch, device clock |
| count | `u8` | 0 to 16 |
| entries | entries of section 21.2 | sorted by the BLAKE3 hash of the public key, strictly ascending |
| extensions | extension list | storage section 6.6 |

Parsing: version other than 1 gives `unknown_version`, number 0 and entries out of order or twice `malformed`, a count above 16 `over_limit`.

Verifying, with the root key the verifier expects: storage section 6.2 as structure type 27, then parsing, then `wrong_audience`, `wrong_account`, `not_yet_valid`, and last `broken_chain` if the verifier holds a list of the same root key with a higher number, or one with the same number and other contents. The number counts for one root key, so whoever used up the numbers of a root key has used them up for that one alone.

The number keeps a device from going back behind a list it has seen. It shows no device that a list is the newest.

### 21.5 Signing in with an opener

The device asks the hub with the hash of the opener's public key. It gets the sealed copy, the list, the account's root key statement and the root key changes, oldest first. It knows the hub root key and nothing of the account. In this order:

1. It parses the copy and opens it with the opener's key pair. `bad_signature` if it is sealed to another opener or was changed, `wrong_signer` if the secret does not give the key that the copy names. The account of the copy is the account from here on.
2. It verifies the list with the root key of the copy, and finds the entry of its own public key. There is none: `opener_mismatch`.
3. It computes the tag over the root key that the entry names and compares in constant time. Another tag: `opener_mismatch`.
4. It verifies the statement (directory section 11.4). Another account in it gives `wrong_account`, and another root key than that of the copy `root_key_changed`. Then it verifies the changes by steps 3 to 5 of directory section 8.6. The root key in the tag stands where the pinned one stands in step 6 there: it is a root key of the chain, at any place, or the answer is `root_key_changed`. Every step after it is a root key change (type 20), or the answer is `root_key_replaced`.

Then the device pins the root key by the same statement and changes (directory section 8.6), as somebody who was told of it (directory section 8.8): a recovery that is still in the chain lies before the root key in the tag, so the holder of the opener is the person who took the way back. Without that, nobody who came back by mail could ever sign in with an opener. If it knows a later root key of the account, that fails, and so does the sign-in. At last it certifies its device key with the root key and enrols by section 10.8.

An error at any step ends the sign-in. Until then the device MUST NOT send anything but the hash, and MUST NOT offer to go on.

Why each step is there. The hub knows the public key, so it can seal a root secret of its own to it, sign a list with it and state that this is the account's root key: steps 1, 2 and the statement show nothing alone. It cannot make a tag, so step 3 leaves it only the root key that was the account's when the opener was added. Step 4 leads from there to the root key of the copy over the signatures of each holder before.

### 21.6 Who may change the list

A device signs a list only because the person changes something in it. It MUST read and verify the list first, take none below the highest number it has seen of this root key, and show the person every entry of it. Adding and removing an opener takes the root secret, and so an opener at hand.

The hub MUST take a list only with the next number: 1 for the first list of a root key, then one more than the last. Otherwise one list with the highest number of all ends every change of the openers until the root key is replaced.

A new device (section 9.7) may add openers and nothing else. The hub MUST refuse a list from it, `device_too_new`, unless

- every entry of the list before is still there byte for byte,
- at least one entry is new,
- and it has at most 12 entries. So four places always stay for a device that is not new.

The hub MUST take shares from a new device only for the entries that are new. Without these rules a stolen passkey locks the owner out on the first day: by a removal, a false tag, a share that does not open, or a full list. Rejected alternative: a limit for each device. A thief passes it with more devices.

From every device the hub takes a list only if each entry that is new in it names the root key that signs the list, or refuses it with `opener_mismatch`. That holds for the first list of a new root key too, and after a way back every entry is new. One over another root key may never open the account, and the person would hear of it when they need it.

The hub also takes a list only with a share for each entry that is new in it. Each share names the account, its root key and an opener of the list. Whether a share opens, the hub cannot see.

The hub MUST take an opener into one account only. Otherwise a key file that somebody put into two accounts opens one of them, and nobody can say why it does not open the other.

**A root key change takes the openers along.** The request with the change (section 9.6) carries the first list of the new root key and a share for every entry in it. The hub MUST record both in the same step, and MUST refuse a change without them for an account that has a list: nobody could sign in with an opener afterwards. If no opener stays, the list is empty. An entry can also be new in it. That is the only way to a new opener for a paused device, whose lists the hub refuses otherwise: whoever took the only passkey of an account pauses its other devices on the first day.

The request can name one opener of that list, by the hash of its public key, that opened its copy on the device before anything was sent. The hub notes the day, as for one that a device names later. A name that is not in the list is `malformed`. Like every such note it is a device's word, and no proof.

**What a thief with a stolen passkey can still do on the first day:** hold the root secret and read the backups with it, enrol devices, pause older ones, and add openers up to that limit under names and days of their choice. So the hub MUST keep the day on which it took each entry and the device that sent it, and the app shows these beside the name and the day that the maker chose. An entry that stays keeps both, also in the list of a new root key.

A name can consist of spaces or of characters that nobody sees. Parsing takes it, because which characters those are changes with each version of Unicode. The app refuses such a name when it makes an entry, and shows "without a name" when it reads one.

**A device without an opener at hand** makes one and asks the others. Structure type 30, signed by its device key:

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| audience | `bytes[32]` | the key id of the hub root key |
| account | `bytes[16]` | the account id |
| signed at | `u64` | seconds since the Unix epoch, device clock |
| entry | entry of section 21.2 | as it is to stand in the list |
| extensions | extension list | storage section 6.6 |

Verifying, with a device key that the directory shows for the account: storage section 6.2 as structure type 30, then parsing, then `wrong_audience`, `wrong_account`, `not_yet_valid`, `expired` once 7 days and 300 seconds have passed since signed at, `wrong_signer` if the device key is revoked, and last `opener_mismatch` if the entry names another root key than the account's current one.

The request adds nothing. A device of the account shows it to the person, and after their consent seals the root secret to the entry's public key and signs a list with the entry in it. It cannot check the tag: a device that asks with a false one shuts out its own opener and no other.

The hub verifies a request as above and refuses one whose opener is in a list already. It keeps the last one of each device and gives it to the account's devices only. It MUST give it to nobody once the opener is in the list, the device key ended or is paused, or the root key was replaced. A new device (section 9.7) may delete its own request and no other, `device_too_new`: a thief could otherwise keep the owner's from ever being answered.

A request ends after 7 days, for the hub and for the devices, because whoever agrees should have asked just now. Without an end the hub could show an old one again, whose opener the person has given away since.

### 21.7 What a dishonest hub can still do

- Refuse, or say that no account belongs to the hash.
- Hide a root key change: hand out the copy and the list from before it, with a fresh statement for the old root key. The device then acts with a replaced root key. Everybody who knows of the change refuses what it signs, and the hub learns no secret.
- Hand out an old list of the current root key, with an opener that was removed since or without one that was added. With such a hub, an opener that was removed still opens the account. Only a new root key shuts it out.
- **Make a false change together with somebody who holds an earlier root secret of the account,** such as the thief of an opener. If the tag of an opener names that root key or an earlier one, the change leads from there to a root key of the hub's own, and every step of section 21.5 passes. A new root key does not end this. It ends once every opener whose tag names that root key or an earlier one is replaced by one with a fresh secret, whose tag names the new root key, and the old ones are gone from the person's devices. The same key file added again does not help: its secret is the same, and the hub can go on using the old entry. For a device that pinned an earlier root key the same holds (directory section 8.6). The vector `a-false-change-by-the-hub-and-the-holder-of-an-old-root-secret` passes and says so.
- Keep copies that it should have deleted, of openers that were removed and of earlier root secrets. It can open none. But whoever gets such an opener later, a passkey from an old computer for example, gets with the hub's help the root secret of that time. With it they read the backups of that time, and together with the hub they can make the false change above.
- Break the rules of section 21.6, which it alone enforces. A device still shows every entry before it signs.
- Give out the state from before an account was deleted.
- Take one key file into two accounts of a person, against the rule of section 21.6, and choose between them. Both are theirs.

Anybody who knows the hash of an opener's public key gets the answer of section 21.5: the account, the copy, which they cannot open, and the whole list with the names, days and credential ids of its openers. The hash comes from the opener's secret, and the hub, whoever reads its database and the account's devices know it.

What a hub sees: how many openers an account has, their kinds, names, days and credential ids, and when each is used to sign in.

### 21.8 The backup keys of earlier root keys

The root secret also gives the key to which the account's devices seal their backups (messaging section 11.2). After a root key change every backup is still sealed to the key before. The device that makes the change has both root secrets in this moment, and seals each index anew once the hub recorded the change (messaging section 11.3). If it stops halfway, no opener gives the earlier root secret any more. So the change also brings the earlier backup keys, sealed for the new root key:

| Offset | Field | Type | Rule |
|---|---|---|---|
| 0 | version | `u8` | 1 |
| 1 | account | `bytes[16]` | the account id |
| 17 | root key | `bytes[32]` | the key id of the new root key |
| 49 | sealed seeds | the rest | XChaCha20-Poly1305: nonce, ciphertext, tag, with bytes 0 to 48 as associated data |

The plaintext is 1 to 32 seeds of 64 bytes, each the `backup_seed` of messaging section 11.2: that of the root key before the new one, then those that the device opened from the copy for that one, newest first. No seed stands twice. 32 is the most root key changes of an account. The sealing key is BLAKE3 `derive_key` with the context `whitespace/identity/v1/earlier-backups` over the 32 bytes of the new root secret. It has no signature: only who has the root secret can make one that opens.

Parsing: another version gives `unknown_version`; missing bytes, no seed and a part of one `malformed`; more than 32 `over_limit`. Opening, with the root key and the account that the device knows: `wrong_account`, `wrong_signer` for another root key, and `bad_signature` if it does not open.

**What a device does.** Before a root key change it reads the copy that the hub has and opens it. It seals the seed of the root key that it replaces first, then those it opened, without duplicates and at most 31 of them, the oldest of which go first. So whoever had the root secret before cannot keep the owner from replacing it with a copy that is full. If the hub has a copy that does not open, the device tells the person that older backups may be lost, and seals the seed of the root key that it replaces alone. That is always possible, so a copy that does not open never stands in the way of a change. An opener at hand gives the root secret, and with it the copy, so any later touch can seal anew what is left. A device MUST wipe the seeds with the root secret. Once no index of the account is sealed to an earlier key any more, it tells the hub to delete the copy.

**What the hub does.** It reads the open part, checks the account and the new root key, and refuses more seeds than this change has root keys before it, `over_limit`: one for the first change, two for the second. Their number follows from the length. Then it records the copy in the same step as the change. It MUST refuse a change without one, `earlier_backups_missing`, if it holds one: the seeds in it would be lost. It hands the copy to the account's devices only, and deletes it with the account, or when a device that is not new (section 9.7) says so and names the root key that the copy is for. So a device that finished late deletes no copy of a later change. After the deletion only the earlier root secret itself opens a backup that no device sealed anew. For a person who does not have it any more, that backup is lost.

Decisions:

- **The seeds of the backup keys, not the earlier root secrets.** Whoever opens the copy reads old backups and can sign nothing with it. Rejected: the shares of the old root secret, one for each opener, which would need a route, an end and a mark of their own.
- **The device says when it can go.** Rejected: the hub looks whether an index is still sealed to an earlier key. The indexes belong to another module, and a device that is about to write one could not be seen.
- **It is in no export.** Nobody can open it without the root secret, which the export never has, and the person's backups are not in the export either.

A thief who has the root secret can bring a copy with false seeds. The hub cannot see that. They could as well delete the backups.

### 21.9 The key file

A key file is text in UTF-8, at most 4096 bytes. One line in it is the key:

```
whitespace-key-1:<secret>:<check>
```

- `secret` is the 32 bytes of section 21.1 in 64 lowercase hex digits.
- `check` is the first 8 bytes of the opener's id in 16 lowercase hex digits. The id is the hash of the public key by which section 21.5 finds the account.

Everything else in the file is for people. A reader looks for the first line that begins with `whitespace-key-1:`, computes the opener of the secret and compares the check. The key is the whole line, which ends with a line feed, a carriage return or the file, and a byte order mark may stand before the first line. A reader MUST refuse a larger file, a line with anything else before or after the key, another digit and a check that differs, and it says the same of all of them. Another format gets another number after `whitespace-key-`.

With the secret of 32 bytes `e2`, the line is:

```
whitespace-key-1:e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2:a5e7b2426eb23118
```

Above the line a device writes in plain words what the file is and what somebody can do with it. It MUST NOT write into the file or its name whose account it is, the handle and the account id included: whoever finds the file must not learn that from the file alone. With the hub they do, since the file opens the account.

A device puts the opener on the list only after it read the file back from where the person saved it, and makes the entry from what it read.

Decisions:

- **Text, with the check from the opener itself.** A person who opens the file reads what it is, and nothing but the key derivation of section 21.1 is needed to check it. Rejected: bytes alone, which open as rubbish. Rejected: a checksum of its own, such as CRC-32, which would be one more algorithm and would say nothing about the opener.
- **No password.** The app says so before it makes the file. Rejected: a key from a password. Whoever forgets it has lost this way in, on the day when it is the only one, and a short one falls to somebody who has the file and can try without end. A person who wants a lock puts the file on a stick or into a safe that has one.

## 22. Approval by a device that is signed in

A device that is signed in lets a new one in, over a QR code and a box at the hub that the hub cannot read. The root secret does not travel: the approving device signs the certificate of the new device key itself. This section replaces nothing of section 10.8, by which the new device enrols afterwards.

Either device can show the code. Whoever photographs it knows everything in it, and so does somebody who sends a picture of their own code. The rules below hold against both, also if they work together with the hub.

### 22.1 The code

The text of the code has 132 characters: `WS1`, then `N` if the new device shows it or `S` if the device that is signed in does, then 64 bytes in uppercase hexadecimal:

| Field | Type | Rule |
|---|---|---|
| secret | `bytes[32]` | from a secure random source, new for each code |
| bound | `bytes[32]` | the BLAKE3 hash of the offer (`N`), or of the nonce (`S`) |

A text that begins with `WS` and another digit gives `unknown_version`, and every other text `malformed`. A device that expects the other letter gives `wrong_structure_type`. The text is no web address, so that the camera app of a phone does nothing with it.

The QR code has version 6, error correction level M and one segment in alphanumeric mode, so every code has 41 modules a side. A device shows it dark on light with four light modules around it.

Every device derives with BLAKE3 `derive_key`. `hub` is the audience of section 10.2, and `shown by` the byte 1 for `N` and 2 for `S`:

| What | Context | Over |
|---|---|---|
| the name of the box | `whitespace/identity/v1/approval-box` | the secret |
| the key of the offer | `whitespace/identity/v1/approval-key` | the secret, `hub`, `shown by`, the byte 1 |
| the key of the answer | `whitespace/identity/v1/approval-key` | the secret, `hub`, `shown by`, the byte 2, the shared secret of the encapsulation, the BLAKE3 hash of the offer |
| the six digits | `whitespace/identity/v1/approval-digits` | the secret, `hub`, the BLAKE3 hash of the offer, the nonce |

The digits are the first eight bytes of the last one as a `u64`, modulo 1,000,000, written with six digits.

### 22.2 The messages

The **offer** comes from the new device, which makes a device key and an ML-KEM-1024 key pair for it and stores neither: the version byte 1, then XChaCha20-Poly1305 under the key of the offer as in section 10.9 (24 bytes of random nonce, then ciphertext and tag), with the version byte as associated data. Inside are the encoded device key and the encoded encapsulation key.

The **nonce** is 32 random bytes in the clear. Only an approval with an `S` code has it.

The **answer** comes from the device that is signed in: the version byte 1, the encoded ciphertext of an encapsulation to the key in the offer, then XChaCha20-Poly1305 under the key of the answer, with all bytes before it as associated data. Inside are the account id, the encoded root key and the device certificate (section 8).

Another version byte gives `unknown_version`, a seal that does not open `bad_signature`, and a key of another parameter set `unsupported_algorithm`.

### 22.3 The new device shows the code

1. The new device puts its offer into the box and shows the code.
2. The device that is signed in scans it, reads the box and compares the hash of the offer with the code. Another one gives `hash_mismatch`, and it MUST stop.
3. It asks the person whether to sign in a new device that can read and write everything as they do. After their yes and a touch on an opener it signs the certificate and puts the answer into the box.
4. The new device opens the answer as section 22.5 says.

### 22.4 The device that is signed in shows the code

For a computer without a camera. Its code cannot bind the offer, which does not exist yet. So the digits do.

1. The computer draws the secret and the nonce, and shows a code that binds the nonce.
2. The new device scans it and puts its offer into the box.
3. The computer takes the first offer it reads and MUST NOT take another one for this code. It MUST take none once 600 seconds have passed on its own clock since it made the code. Then it puts the nonce into the box.
4. The new device compares the hash of the nonce with the code, `hash_mismatch` for another one, and only then shows the six digits. Before that it MUST NOT open an answer, which gives `hash_mismatch`, too.
5. The person types the digits on the computer. Others give `hash_mismatch`. For the right ones the approval goes on as in step 3 of section 22.3.

The nonce comes after the offer, so nobody can look for an offer whose digits fit those of the honest one, whatever they know of the code and even if the hub helps them: they have one try in a million. Rejected alternative: digits over the secret and the offer alone. Whoever photographed the code finds an offer with the same digits in seconds, and then only the hub's rules on the box stand between them and the account.

### 22.5 What the new device checks

It opens the answer with its own key, verifies the certificate with the root key inside (section 8) and compares its own device key, `wrong_signer` for another one. Then the device MUST NOT keep the account before it has

- compared the root key with that of the root key statement of the account (directory section 11.4),
- enrolled by section 10.8,
- shown the person the handle that the hub gives for the account, and got their yes.

The last one stands against somebody who photographed the code and answers first, with an account of their own. No handle is in the answer, since they would write the one the person expects there. On a no the device signs out (section 9.2).

### 22.6 The box

A box holds up to three messages in a fixed order, and its name is all that the hub is told. Whoever knows the name may read it, write the next message and empty it, without a signature: a signature would tell the hub which account approves.

- The first message makes the box. The hub deletes it 600 seconds later.
- Each place takes one message. The same one again is no error, and any other one is refused, `approval_used`.
- Emptying a box deletes the messages and **keeps the name taken** until the 600 seconds are over. Otherwise somebody who photographed the code could take the honest offer out and put their own in.

The device that opened the answer empties the box.

### 22.7 What stays open

- Somebody sends a person a picture of their own `N` code. If the person scans it in the app, says yes and touches their opener, the stranger is in. The question of step 3 stands against it, and that the device is new for 14 days (section 9.7). An offer carries no name of the device, because a stranger would write a friendly one there.
- Two devices approve the same new one. The answer of the later one is refused, `approval_used`, and its certificate reaches nobody.
- An answer that comes after the new device gave up opens nowhere: the keys were never stored.
- A device whose key is revoked can still approve if its holder has an opener of the account, because the root key signs and not the device. A stolen opener ends with a new root key (section 21.6), not here.
- The hub sees that two addresses use one box, and when. It can compare them with the enrolment that follows.
- Whoever photographed the code can use up the box, so that the person has to begin anew.

## 23. The way back by mail

For a person who lost every opener and every device ([decision 0016](../decisions/0016-sign-in.md), section 4). They have no signature of the old root key any more. So the root key says beforehand, while its holder has it, which address the account has and whether it opens such a way back. This section says what is signed. The 14 days, the codes and the mails are rules of the hub, which no signature shows.

### 23.1 The consent

Structure type 28, signed by the account's root key.

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| audience | `bytes[32]` | the key id of the hub root key |
| account | `bytes[16]` | the account id |
| number | `u32` | 1 for the first consent of a root key, one more for each later one |
| state | `u8` | 1 no address, 2 an address for notices only, 3 an address with the way back |
| address | `bytes[32]` | in states 2 and 3 only: the hash of the address, below. In state 1 the next field follows at once |
| signed at | `u64` | seconds since the Unix epoch, device clock |
| extensions | extension list | storage section 6.6 |

The hash of the address is BLAKE3 `derive_key` with the context `whitespace/identity/v1/recovery-address` over a salt of 32 random bytes, then the address: the 1 to 254 bytes of UTF-8 that the person sent. Capital letters stay as they are, and nobody brings the address into another form first. The hub stores and returns these bytes. Each consent has a new salt.

**The salt never goes where others read the consent.** The directory shows the consent after a way back, and whoever has hash and salt can try addresses against it. The device sends the salt beside the consent. The hub keeps it with the address, and hands both to the account's own devices. So the hash ties the consent to one address for the hub and for these devices, and proves nothing to others.

Parsing: version other than 1 gives `unknown_version`, number 0 and another state `malformed`.

Verifying, with the root key the verifier expects: storage section 6.2 as structure type 28, then parsing, then `wrong_audience`, `wrong_account`, `not_yet_valid`, and last `broken_chain` if the verifier holds a consent of the same root key with a higher number, or one with the same number and other contents. The number goes up over all three states, so an old way back never beats a later "no address".

**When it counts.** Only the newest one, and only under the account's current root key. An account without one allows nothing. A new root key therefore signs a new consent in the request that brings it, with the same address and state. The hub refuses a change without one with `email_consent_missing` if the account has an address, one with another address or state with `email_consent_wrong`, and one with another number than 1 with `broken_chain`: after the highest number the root key could sign no other one. If the hub cannot open the address, it takes the change and keeps no consent. It does the same if a paused device sends the change without one, since that device may not read the address, and a thief's new device may have paused it. For an address without a consent only state 2, notices only, counts as the same state.

**What the hub does.** `PUT /identity/email` brings the consent and the salt, in a request of a device key that is neither new nor paused. The hub holds the account's row, verifies the consent with the root key of that moment and the last one it took, and compares the hash with the address. A new address needs a code that the hub sent there. Then it stores the consent, the salt and the address in one step, with its own time. If the account has another address than before, or the same one for something else, the hub tells the other devices (section 6.5) and the address that the account had. Whoever holds the root key for a moment could otherwise name their own address, and nobody would hear of it before they take the account.

Decisions:

- **Three states.** Section 4 of decision 0016 keeps the address for notices when somebody switches the way back off, so a plain "not allowed" cannot say that the address is gone. Rejected: the hub deletes the address at a "not allowed". Rejected: no statement at all for a removed address, because then the last "allowed" would stay the newest.
- **The bytes as sent.** Rejected: the hash over a normal form, such as small letters. A device and the hub that differ in one rule of it would compute two hashes for one address.
- **No hash without an address.** Rejected: 32 zero bytes in state 1, which a reader could take for a hash.

### 23.2 The recovery

The new root key states alone that it takes over, and that no device key goes on. Structure type 29, signed by the new root key. The payload is that of section 9.6 without the acceptance: version, audience, account, old root key, new root key, previous change, signed at and the devices. Then follow the consent of the old root key, as a `u32` length and the envelope as received, and the extension list.

The rules and the errors are those of section 9.6, with one turned round: **every listed device key is ended**, and one that goes on gives `malformed`. An empty list gives it too: an account always has a device key that no earlier change ended, revoked or not. A consent of no bytes gives `malformed`, and one longer than an envelope may be `over_limit`.

Verifying, with the account and the audience the verifier expects:

1. Parse the payload and verify the envelope by storage section 6.2 as structure type 29, with the new root key that the payload names.
2. The account differs: `wrong_account`. The audience differs: `wrong_audience`.
3. Signed at more than 300 seconds after the current time: `not_yet_valid`.
4. Verify the consent by section 23.1 with the old root key that the payload names, the same account and the same audience. An error there is the error here. A consent in another state than 3 gives `malformed`.

It proves that the holder of the old root key allowed the way back at some time, and that whoever made it holds the new one. It proves neither that the consent was the last one nor who took the way back. What a verifier does with it is in directory section 8.8.

A recovery is a change of the account's chain like the others: it names the one before it, a later one names it, and it counts for the most that an account can have.

**Which device keys it lists.** All that no earlier change ended, revoked ones included, so that what they signed still verifies. The new device is not among them. The new root key certifies it.

Decisions:

- **A type of its own.** An organisation's replacement (section 20.6) counts after a person compared a code with a website, and a person's recovery only with the consent of the key before. A verifier that mixed the two up would let a hub call a person an organisation. Rejected: the consent as an extension of type 24, which a verifier that does not know the extension would leave out.
- **The consent goes inside.** Whoever reads the chain later needs both, and a consent served beside it could be left out. Rejected: a consent in the directory for every account, which would tell everybody who allowed the way back.
- **The hub's rules stay out of the signature.** Rejected: the day on which the way back began, signed by the hub. A hub that lies about the 14 days signs a false day too.

### 23.3 What a dishonest hub can do

- **Invent the way back for an account that allowed it.** It has the consent, makes a root key of its own and signs a recovery at once, without mail and without 14 days. What shows it: the old devices end, and every app that is not lied to marks the account (directory section 8.8).
- **Hide that the consent was withdrawn.** It keeps an old consent and uses it. Only a new root key makes an old consent worthless, for everybody who knows of it.
- **Not invent it for an account that never allowed it,** before everybody who knows the root key.

### 23.4 The 14 days at the hub

No signature shows these rules, so they bind an honest hub alone. All times are of the hub clock.

1. **Beginning.** A device that is not signed in makes a device key and sends its public half, the address and the code from a mail there, signed with that key. The hub MUST refuse it without the right code, if the account has not allowed the way back to this address, if an attempt runs, and if the account has all 32 changes. The key is not a device key of the account and gives no right but to read this attempt and to finish it.
2. **Waiting.** The attempt can finish from 1209600 seconds (14 days) after its beginning on, and for 2592000 seconds (30 days) from then. After that it is over. The account goes on as it is, and nothing of it is changed or handed out.
3. **Telling.** The hub MUST send a mail to the address and wake every device of the account when an attempt begins, on days 7, 13 and 14 and when it is stopped. The mail of day 14 says that the attempt can finish now. The last step does not wait for a reminder that is late. No daily limit of an account may hold these mails back. Each mail about an attempt that runs has a link that stops it.
4. **Stopping.** Every device key of the account that is not paused can stop it, a new one too, and so can whoever has the link. Reading what the link names stops nothing, because programs open the links in mails. A new root key, another address, an address without the way back and the end of the account end it too.
5. **A stop that the hub confirmed holds.** The hub decides a stop and the last step one after the other. After a confirmed stop, no request signed with that device key reads or finishes that attempt. The same key can begin a new one, with a new code.
6. **Finishing.** From day 14 on the hub tells the device that began, and nobody else, what the recovery has to name: the last consent, the address, the last root key change and every device key that no change ended. The device asks for a new code, which goes to the address and counts apart from every other code. It sends the code with the recovery (section 23.2), a certificate of its own key by the new root key, and a consent of the new root key for the same address and the way back. The hub MUST take all of it in one step or nothing, and MUST refuse a recovery that does not end exactly the device keys that the account has at that moment. It ends every device key and every opener and deletes the backup keys and the backups of the root key before. Everything else of the account stays.
7. **A block that still waits** (section 9.7) is not lifted. In the step that it takes, and after every check, the hub MUST write each waiting revocation of the account's device keys down before it records the recovery, also one that is not due yet. So the block is the first revocation of its key and stands in the key standing answer, and the recovery is that of every other key without one. Its R is the time of the last step, not the time at which the other device asked for it: what the paused device signed meanwhile counts as it does without a way back, until R. The recovery lists the paused device like every other one. A last step that is refused leaves the block waiting, with its due time.

Why the block is written down: the holder of a blocked device may be a thief. With the recovery alone as its revocation, the device could not tell that it was blocked, and an app that lets the ended devices of the person go on showing old messages would show them to the thief too. The price: whoever signed in with stolen words can have asked for the block, and then the blocked device is the one of the person who comes back. The hub cannot tell the two cases apart, so the answer says that another device blocked it, and not whose hands it is in. Rejected: R at the time the other device asked. The hub accepted content of the paused device after it, and each verifier would drop that.

What a guess gets somebody: a code has 8 digits and ends after 5 wrong tries, wherever it is given, and an address gets at most 10 a day. So a day of guessing hits once in two million days, and a hit only begins the 14 days, with a mail and a push.
