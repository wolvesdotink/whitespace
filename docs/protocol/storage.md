# Whitespace storage protocol, version 1

Status: draft, 2026-12-12. The reference implementation is `crates/ws-protocol`.

This document defines the data formats of the Whitespace storage protocol and the rules for checking them. It is written so that anyone can build a storage provider, a viewer or a hub from this text alone, under any licence, without our code.

It covers what is signed, how it is encoded and how it is verified. It does not cover the HTTP API that moves these bytes between the app, the hub and storage providers: endpoints, methods, status codes and authentication of requests. That API is the HTTP binding, `docs/protocol/storage-http.md`. The key directory is defined in its own document, `docs/protocol/directory.md`, see "Keys and the directory". Which keys act for which account, through device certificates and revocations, is defined in the identity protocol, `docs/protocol/identity.md`.

## Contents

1. Conventions
2. Overview
3. Roles and trust
4. Threats
5. Content addressing
6. Encoding and signatures
7. Object entries
8. Media manifest
9. Derivation
10. Upload grants and leases
11. Downloads
12. Keys and the directory
13. Time
14. Limits
15. Versioning and extension
16. Delisting
17. Expiry
18. Error codes
19. Test vectors
20. Open questions

## 1. Conventions

The key words MUST, MUST NOT, SHOULD, SHOULD NOT and MAY have these meanings:

- MUST and MUST NOT state an absolute requirement. An implementation that breaks one does not implement this protocol.
- SHOULD and SHOULD NOT state a strong recommendation. An implementation may depart from it only for a reason it can state, and must accept the consequences.
- MAY marks something optional.

These are the meanings of RFC 2119, and they apply only when the words are in capitals.

Other conventions:

- All integers are unsigned and big-endian. `u8`, `u16`, `u32` and `u64` are 1, 2, 4 and 8 bytes long.
- `bytes[n]` is a field of exactly `n` bytes.
- Hex means lowercase hexadecimal, two digits per byte.
- KiB, MiB and GiB are 1024, 1024² and 1024³ bytes.
- BLAKE3 means BLAKE3 with its default 256-bit output, as in the BLAKE3 specification.
- ML-DSA means ML-DSA as in FIPS 204, pure mode (not HashML-DSA), with a context string.

## 2. Overview

Whitespace is a social platform for photos, videos and text. The media bytes do not live on the central server. They live on storage providers: Whitespace's hosted storage, or a provider a user runs, such as our `ws-node` binary.

A post goes through these steps.

1. The creator's app hashes each file it wants to upload.
2. For each file, the app asks the hub for an upload grant. The hub signs a grant that names the exact content id, size and media type, the target storage provider and a short validity period.
3. The app uploads the bytes straight to the provider, with the grant. The provider checks the grant before it accepts bytes and checks the hash after it has received them.
4. The app tells the hub that the upload is done. The hub fetches the object from the provider, checks it against the grant and scans it. It can start to make derived objects, such as resized images and HLS video segments, at this point.
5. The app signs a media manifest with the creator's device key. The manifest lists each object by content id, size, media type and role, and where to fetch it. The app sends the manifest to the hub.
6. The hub checks that every object the manifest lists passed step 4, or fetches, checks and scans it now.
7. The hub signs a lease for each provider that holds objects of the post. A lease tells the provider how long to keep those objects. The provider answers, for each object, whether it holds it. The hub publishes the manifest only after each provider has answered that it holds every object.
8. The hub signs a derivation for each original it derived objects from, which lists the derived objects and binds them to the manifest. It serves a derivation only after the providers that hold its objects have answered a lease for them in the same way.
9. A viewer's app gets the post, the manifest and the derivations from the hub. It checks each signature, fetches the objects it needs from storage providers, and checks every object against its content id before it uses a single byte.

A story works the same way, with an expiry time in its manifest. The app signs a story's manifest only after step 4, so that the slow work does not eat into the story's 24 hours, and the hub refuses to publish a story whose manifest is more than a few minutes old. Viewers stop showing a story at its expiry time, the hub stops listing it, and its leases end then, so providers delete what nothing else keeps. Section 17 says what expiry promises and what it cannot.

The hub also stores a blurhash, a dominant colour and a small preview for each post, so the feed works when a provider is slow or offline. Those are hub data, outside this protocol, except that a preview MAY be listed as an object in a manifest or derivation.

## 3. Roles and trust

The protocol has four roles. One party can hold several roles. Whitespace runs the hub and the hosted storage provider, for example.

### Creator

An account that publishes media. An account has one root signing key and one signing key per device. The root key certifies the device keys with device certificates, which the identity protocol defines and the key directory distributes. Device keys sign manifests, and posts as the posts protocol, `docs/protocol/posts.md`, defines. Root keys never sign storage structures.

A creator is trusted for one thing: the choice of the original bytes of their own post. A manifest signed by a device key of an account means that the holder of that key chose exactly those bytes for that account.

### Hub

The central server. It runs the accounts, stores posts and manifests, issues upload grants, scans media, makes derived objects and can delist any content id. It holds two signing keys for this protocol:

- The hub grant key signs upload grants, leases and delist pages.
- The hub media key signs derivations. It also signs the publication records of the posts protocol (its section 12.4), which carry the hub's receipt time of a post's manifest, the comment records of the comments protocol (its section 7) and the figures records of the collaborations protocol (its section 11).

The two keys are separate so that a leak of the grant key, which an online service uses all the time, does not let anyone sign derived media.

The hub is trusted for:

- authorising uploads, and so for what reaches providers that follow its grants;
- how long providers that follow its leases keep objects;
- making derived objects that faithfully show the original;
- availability of posts, manifests and derivations;
- delisting;
- running the key directory, within the limits of the directory protocol, `docs/protocol/directory.md`.

The hub is not trusted to alter a creator's originals, the creator's list of objects or a story's expiry time: it cannot do that without the creator's device key.

### Storage provider

A server that stores objects by content id and serves them. It has an identity key whose key id is its provider id. The identity key signs connection statements (section 6.7). It names the provider in grants and manifests, and the directory maps it to the provider's current addresses.

A storage provider is untrusted for integrity: viewers check every byte against a content id, so a provider cannot change content without being caught. It is partly trusted for availability: it can refuse to store or serve, and viewers then fall back to other locations or to the hub's preview. It is trusted to delete: it keeps each object only as long as leases and the upload hold say, and nothing can check that it deleted (section 10.4). It is trusted to answer leases truthfully: the hub publishes a post only when the providers say they hold its objects (section 10.5), and nothing can check that answer either. It sees who fetches what, see section 4.

### Viewer

Anyone whose app displays a post, including the creator. A viewer trusts its own app and the key directory, and checks everything else.

## 4. Threats

This section states what each kind of attacker can and cannot do when every party follows this document. Where the protection rests on the key directory, it says so.

### A malicious storage provider

It cannot:

- serve altered bytes without detection. The viewer computes BLAKE3 over what it received and compares it with the signed content id.
- get bytes shown to viewers that the hub has not checked. Viewers display only objects listed in a manifest the hub published or in a verified hub-signed derivation of one (section 11). Before it publishes a manifest, the hub fetches every object the manifest lists, whatever its role, checks it against its content id and size, and scans it (section 8). That fetch proves that a provider serves exactly those bytes. It does not prove that an upload grant authorised them.
- use a grant at another provider, or to upload other bytes. Each grant names one provider, one content id and one size.
- forge a manifest, a derivation or a grant.

It can:

- refuse to store, refuse to serve, delete objects, or serve slowly. Viewers fall back to other locations and to the hub's preview. This protocol does not guarantee availability.
- serve wrong bytes. The viewer detects this only when the whole object has arrived, see section 5.4, so it wastes the bandwidth of one object and then tries another location.
- see the IP address of every viewer and uploader, the time of each request, and which content ids each address fetched. Content ids are listed in manifests, so a provider that can read the posts can tell which post a viewer looked at.
- keep serving an object after the creator deleted the post or the hub delisted it, to anyone who knows its content id.
- refuse grants, or accept uploads and then lose them.
- keep an object after every lease on it has ended, and serve it to anyone who knows its content id. Expiry does not stop this, see section 17.5.
- delete an object before its leases end.
- answer a lease with present for an object it does not hold. The hub then publishes, and viewers fail to fetch the object from that provider, as if the provider had deleted it later.
- store and serve bytes that no grant authorised. A creator can list them in a manifest. They reach viewers only after the hub has fetched, checked and scanned them like any other object.

### A malicious hub

It cannot:

- change a creator's originals or the list of objects in a signed manifest.
- make a provider accept bytes other than the exact bytes named in a grant.
- make a viewer that follows this document show a story after its expiry time plus the clock skew, by the viewer's clock. The creator signs the expiry time, and a derivation stops verifying when its manifest expires. A viewer never shows a story again once it has seen it expire, whatever its clock does later (section 13). How this maps to real time depends on the viewer's clock, see "Clocks" below.

It can:

- withhold, delay or delist any post, manifest, derivation or object, and refuse grants.
- serve a manifest the creator later deleted. This protocol has no way to revoke a manifest, see section 20.
- sign derivations whose objects do not faithfully show the original, for example a "resized" image with different content. Viewers that display derived objects trust the hub for this. A viewer can compare against the creator-signed original, which this protocol does not require.
- issue grants for any bytes to any provider that trusts its grant key.
- sign leases that keep any object on such a provider for as long as it likes, also a story's objects after the story expired. Providers cannot check a lease against the creator's manifest.
- withhold leases, so that providers delete objects early.
- see everything about posts and uploads that passes through it.
- impersonate a creator if it can add a device key to that creator's account in the directory. Section 12 lists what the directory must do to prevent this. The directory protocol meets it by pinning, for verifiers that pinned the creator's root key, and not on first contact or against a split view (directory section 4).

### A network attacker

The protocol makes no security property depend on TLS. An attacker who can read and change all traffic between any parties cannot:

- change an object, manifest, derivation or grant without detection;
- forge any signed structure;
- use a stolen grant for anything but uploading the exact bytes the grant names, to the provider it names, before it expires. That is the upload the creator wanted anyway.
- forge a delisting, or make a provider apply a delist page meant for another provider or for another cursor (section 16.2).
- make a provider believe that nothing was delisted for longer than a delist page stays fresh. A replay can verify before the provider clock reaches `issued_at + 900`; a provider clock that lags the hub extends the elapsed replay window by the amount it lags. After that, every page it can offer fails verification, and the provider sees that it gets no fresh page (section 16.3).

It can:

- see which objects each address fetches, and read media in transit, published or not, unless the transport hides it. Media is public once published, and nothing in this protocol keeps unpublished media confidential: the upload, its grant and the registration show the content ids, and a provider serves the bytes to anyone who presents a content id.
- block, delay or drop any message, and replay old manifests and derivations to a viewer. A replayed story stops verifying at its expiry time like the original, and a viewer that has seen it expire refuses it also after its clock went back.
- drop or delay leases, so that a provider deletes objects when the last lease it accepted ends. It cannot make a provider keep an object longer: a replayed lease sets no later time than the hub signed, and a provider refuses a lease after its delivery window.
- record traffic now and read it later if the transport encryption is broken later. For public media that reveals who looked at what.
- race a legitimate upload with a stolen grant. The provider accepts one upload per grant id, and both uploads carry the same bytes, so the race changes nothing that is stored.
- forge or change a lease acknowledgement, which is not signed (section 10.5). A false present makes the hub publish a post whose bytes a provider does not hold. That is a loss of availability, which the attacker can cause anyway by blocking the fetches. A false absent makes the app upload again.
- withhold or delay delist pages, so that a provider applies delistings late and serves delisted objects meanwhile. A replayed page is an earlier answer to the provider's own request, so it delays and nothing more, the same as blocking the request. A provider that verifies no fresh page for 1800 seconds SHOULD alert its operator (section 16.3).
- forge error answers to a provider's requests for delist pages, which are not signed. The provider treats each as a failed poll, retries the same cursor and never moves its cursor back because of one (HTTP binding, section 7.1), so a forged error delays like blocking does.
- read the delist pages, which are signed but not encrypted, and learn the delisted content ids associated with a provider, including ids that were granted but never published. Anyone who knows the provider id can fetch the pages anyway (HTTP binding, section 7.4).

### Clocks

The time bounds above hold by the clock of the party that checks. They match real time only under these assumptions:

- A viewer shows a story until at most its expiry time plus 300 seconds of real time only if the viewer's clock is not more than 300 seconds behind real time when it checks. A viewer whose clock is behind shows a story longer, by the amount its clock is behind (section 13). Its time floor does not help before it has seen the expiry: a floor only stops the clock from going back, it cannot tell that the clock is behind.
- Once a viewer has found a manifest expired, it never accepts the manifest or its derivations again, also after its clock went back, because the time floor it keeps never goes back (section 13). A viewer that loses its stored floor, for example after a reinstall, starts again from its system time and can accept a replayed story while that time is before the story's expiry time plus the skew.
- The hub stops listing a story at its expiry time by the hub's clock. The hub's clock is assumed correct.
- A provider deletes an object at its retain until plus 300 seconds by its provider clock, which never goes back. If the system time is behind real time when the provider first runs, the provider keeps objects longer, by that amount.
- The creator's clock decides created at and expires at. The hub refuses a story whose created at is too far from the hub's clock in either direction (section 8), which bounds how far a wrong creator clock can move a story in real time.

### What this design does not protect

- Confidentiality of media. Posts are public once published. An observer who can read the application messages can learn content ids from grant requests and uploads and the signed manifest envelope from registration. A provider serves any available object to a requester who knows its content id. The gate controls what the hub serves. Confidentiality of unpublished media is outside this version's application-layer guarantees. Private media are future work.
- Viewer privacy from providers and from the network. The app plans a proxy option, outside this protocol.
- Availability. A provider or the hub can make content unavailable.
- Freshness. A replayed old manifest verifies until its expiry time, if it has one. Deletion and delisting are enforced by the hub and by honest providers, not by cryptography.
- That no copy of an expired story exists. See section 17.1.
- Expiry by real time on a viewer whose clock is behind, until it has seen the story expire. See "Clocks" above.
- Faithful derivation. Viewers trust the hub for derived objects.
- Creator authenticity against a hub that controls the directory without the safeguards of section 12.
- Timely delisting at a provider whose requests to the hub are blocked or delayed. The provider notices, but it cannot get the delistings any other way (section 16.3).
- Secrecy of delisted content ids. Anyone who knows a provider id can read its delist list. The feed exposes the content ids and delisting status of objects associated with the provider, including objects for which the hub issued a grant but never published a manifest. Anyone who learns an id can try to fetch the object from a provider that still serves it (HTTP binding, section 7.4).

## 5. Content addressing

### 5.1 Content id

An object is named by its content id. The binary form is 33 bytes:

| Field     | Type       | Value                           |
|-----------|------------|---------------------------------|
| algorithm | `u8`       | `0x01` for BLAKE3               |
| digest    | `bytes[32]`| BLAKE3 of the object's bytes    |

The text form is the hex of the binary form: exactly 66 lowercase hex digits, starting with `01`. Parsers MUST reject uppercase digits, any other length and any other character, so that each content id has one text form. The text form is safe to use in file names and URL paths.

A parser that meets an algorithm byte other than `0x01` MUST reject the content id with `unsupported_algorithm`.

A content id names bytes only. The same bytes with a different media type or role have the same content id.

### 5.2 Why BLAKE3

The plan fixes BLAKE3 for content hashing. Its 256-bit output keeps collision resistance at the level the rest of the protocol targets, also against quantum attackers. It is fast on phones, and it is a tree hash, which leaves room for verified streaming later (section 5.4).

### 5.3 Verifying a whole object

A viewer, a provider or the hub that receives the bytes of an object MUST:

1. Know the expected content id and size from a verified manifest, derivation or grant.
2. Stop and discard everything as soon as more bytes arrive than the expected size. This bounds what a hostile sender can make the receiver read.
3. When the transfer ends, check that the number of bytes equals the expected size, and that BLAKE3 over all bytes equals the digest.
4. Use no byte of the object, for display, playback, storage as a final copy or passing on, before step 3 succeeds.

Size mismatch gives `size_mismatch`, digest mismatch `hash_mismatch`.

### 5.4 Large files and partial reads

Decision: version 1 verifies whole objects only. A receiver MAY fetch an object in several range requests, for example to resume an interrupted download, and feed the ranges in order into one running hash. It MUST NOT use any byte before the whole object has verified.

Large media is split into separate objects where it matters. Video reaches viewers as HLS: each segment and each playlist is its own object with its own content id, listed in a derivation. A viewer that seeks in a video fetches the segment it needs and verifies that segment. No viewer ever needs part of an object.

Cost:

- A tampering provider is caught only at the end of an object. The viewer wastes up to one object of bandwidth per bad location: at most 32 MiB for an HLS segment, 64 KiB for a preview, 1 GiB for a rendition. Originals reach viewers only when they ask for the original.
- A viewer must hold or spool a whole object before it shows it. For images and HLS segments that is normal anyway.
- A single large rendition, such as a progressive MP4, cannot be played while it downloads. Producers SHOULD use HLS for video so that this never matters.

Rejected alternatives:

- Bao-style verified streaming, where the provider also serves the inner nodes of the BLAKE3 tree so that every 1 KiB chunk can be checked on arrival. It needs an extra encoded or "outboard" file on every provider and a second serving path, and the Bao format is a specification of its own with little support outside Rust. A Bao root hash equals the plain BLAKE3 hash, so a later version can add Bao for large objects without changing any content id.
- A list of chunk hashes in the manifest. It makes manifests grow with file size and adds a second way to name content. HLS already chunks the one media type that needs it.

## 6. Encoding and signatures

### 6.1 Decision: sign the exact bytes, in a fixed binary layout

Every signed structure travels in an envelope. The signature covers the exact header and payload bytes as transmitted. A verifier checks the signature over the bytes it received, and only then parses the payload. Nothing is ever re-encoded before verification, so no canonical form is needed for signing.

The payload itself uses a small fixed binary layout: fields in a fixed order, fixed-width integers, explicit counts and lengths, and no optional fields except the extension list. Combined with the parsing rules below (exact lengths, no trailing bytes, sorted extension types, no duplicates), each value has exactly one encoding. So two implementations that parse the same bytes get the same value, and an implementation that encodes a value gets the bytes another one signed.

Why this and not a general format:

- Deterministic CBOR needs a CBOR library that enforces the deterministic rules when decoding, not just when encoding. Most libraries do not, and CBOR's maps, integer widths, tags and floats give many ways for two parsers to disagree. A fixed layout has none of these.
- JSON with a canonicalisation scheme has the same problem with numbers, escapes and Unicode, and is larger.
- The fixed layout is a few hundred lines in any language, needs no dependency, and lets a parser check every limit as soon as it reads the length that the limit applies to.

### 6.2 Envelope

| Offset   | Field           | Type              | Rule                                           |
|----------|-----------------|-------------------|------------------------------------------------|
| 0        | magic           | `bytes[4]`        | ASCII `wssp`, `77 73 73 70`                    |
| 4        | version         | `u8`              | 1                                              |
| 5        | structure type  | `u8`              | see section 6.5                                |
| 6        | signer key id   | `bytes[32]`       | see section 6.4                                |
| 38       | payload length  | `u32`             | `P`, from 1 to 524288                          |
| 42       | payload         | `bytes[P]`        | the structure, sections 8 to 10 and 16         |
| 42 + `P` | signature       | rest of the bytes | tag byte, then the FIPS 204 signature          |

The signature runs to the end of the envelope. Its first byte is a tag that names the parameter set:

| Tag    | Signature  | Signature length, tag included |
|--------|------------|-------------------------------|
| `0x32` | ML-DSA-65  | 3310                          |
| `0x42` | ML-DSA-87  | 4628                          |

These tags come from the encoding of `crates/ws-crypto`. The same encoding gives verifying keys a tag: `0x31` followed by the 1952-byte FIPS 204 public key for ML-DSA-65, and `0x41` followed by 2592 bytes for ML-DSA-87.

The signed message is bytes `0` to `42 + P - 1`: the whole header and the payload. The signature is ML-DSA over that message with the context string of the structure type.

Parsing an envelope. A parser MUST perform these checks in this order and stop at the first failure:

1. Total length above 540672 bytes: `over_limit`.
2. Total length below 42: `malformed`.
3. Magic is not `wssp`: `malformed`.
4. Version is not 1: `unknown_version`.
5. Payload length above 524288: `over_limit`.
6. Payload length 0: `malformed`.
7. Fewer than `P` bytes after the header: `malformed`.
8. No bytes after the payload: `malformed`.
9. Signature tag `0x32` or `0x42` with the wrong length: `malformed`.
10. Any other signature tag: `unsupported_algorithm`.

The parser does not interpret the structure type at this point, and it accepts both ML-DSA tags, so the layout does not depend on which parameter sets a signer may use.

Verifying an envelope. The verifier knows which structure type it expects from the operation it performs, never from the message. It is given the expected signer's verifying key and the current time. It MUST perform these checks in this order:

1. The structure type is not the expected one: `wrong_structure_type`.
2. The expected key or the signature is not of the parameter set that section 6.5 gives for the expected structure type: `unsupported_algorithm`.
3. The signer key id is not the key id of the expected key: `wrong_signer`.
4. ML-DSA verification of the signed message with the expected key and the context string of the expected structure type fails: `bad_signature`.
5. Parse the payload by the rules of its structure. Its errors are listed there.
6. The checks that need outside input, listed with each structure.

### 6.3 Parameter sets

Every signer of a storage structure uses ML-DSA-65: creator device keys, the hub grant key, the hub media key and provider identity keys. Verifiers MUST reject any other parameter set, for the key and for the signature, with `unsupported_algorithm`.

Each structure type fixes the one parameter set of its signer, in the table of section 6.5. ML-DSA-87 is for account root keys, which sign the device certificates and revocations of the identity protocol and never sign storage structures. ML-DSA-65 gives NIST security category 3, the level the plan sets for signatures, with signatures of 3310 bytes instead of 4628.

Signers SHOULD sign in the hedged mode of FIPS 204, with fresh randomness. The test vectors use the deterministic mode so that they can be reproduced. Verifiers cannot tell the two apart and MUST accept both.

### 6.4 Key ids

The key id of a verifying key is BLAKE3 over its encoding: the tag byte followed by the FIPS 204 public key. It is 32 bytes. The tag inside the hash means that the key id also commits to the parameter set.

The envelope carries the signer's key id so that a verifier with several candidate keys, such as all device keys of an account, can pick the right one. The key id is a lookup hint and nothing more. A verifier MUST get the key itself from the directory or from its own configuration, MUST decide from the directory that the key may sign this structure, and MUST then check that the key id matches (step 3 above).

Rejected alternatives: embedding the whole public key (1953 bytes) in each envelope makes it larger and proves nothing, because the verifier still needs the directory to trust the key. Leaving the key id out means trying every key of an account.

### 6.5 Structure types and context strings

Each structure type has its own type code and its own ML-DSA context string. The type code sits in the signed header, so changing it breaks the signature. The context string separates the signatures at the ML-DSA level as well. Either one alone would stop a grant from verifying as a manifest. Both together also cover an implementation that forgets one check.

| Type code | Structure       | Signer           | Parameter set | Context string (ASCII)                   |
|-----------|-----------------|------------------|---------------|------------------------------------------|
| 1         | media manifest  | creator device key | ML-DSA-65   | `whitespace/storage/v1/media-manifest` |
| 2         | upload grant    | hub grant key    | ML-DSA-65     | `whitespace/storage/v1/upload-grant`     |
| 3         | derivation      | hub media key    | ML-DSA-65     | `whitespace/storage/v1/derivation`       |
| 4         | lease           | hub grant key    | ML-DSA-65     | `whitespace/storage/v1/lease`            |
| 5         | delist page     | hub grant key    | ML-DSA-65     | `whitespace/storage/v1/delist-page`      |
| 6         | connection statement | provider identity key | ML-DSA-65 | `whitespace/storage/v1/connection-statement` |

The identity protocol assigns codes 16 to 22, reserves its remaining codes through 31, and lists the parameter sets and contexts in section 7.3. The posts protocol, `docs/protocol/posts.md`, assigns codes 32 and 33, reserves codes up to 47, and lists them in its section 6.2. The directory protocol, `docs/protocol/directory.md`, assigns codes 48 to 51, reserves codes up to 63, and lists them in its section 5.2. The comments protocol, `docs/protocol/comments.md`, assigns codes 64 and 65, reserves codes up to 79, and lists them in its section 6.2. The collaborations protocol, `docs/protocol/collaborations.md`, assigns code 80, reserves codes up to 95, and lists them in its section 7. Codes 0, 7 to 15 and 96 to 255 are not assigned. No other protocol may use a context string that starts with `whitespace/storage/`.

### 6.6 Shared payload elements

Extension list. Every structure and every object entry ends with an extension list:

| Field   | Type      | Rule                                |
|---------|-----------|-------------------------------------|
| count   | `u8`      | 0 to 8                              |
| entries | see below | `count` entries, types strictly ascending |

Each entry:

| Field  | Type          | Rule        |
|--------|---------------|-------------|
| type   | `u16`         |             |
| length | `u16`         | 0 to 1024   |
| value  | `bytes[length]` |           |

An even type is critical, an odd type is optional. A type number belongs to the structure its list is on, or to the object entry. Version 1 defines one type, for an object entry (section 7.4). Parsing an extension list, in this order for each entry:

1. Count above 8: `over_limit` (checked once, before the first entry).
2. Type less than or equal to the type before it: `malformed`.
3. Even type that the parser does not know: `unknown_critical_extension`. In version 1 that is every even type.
4. Length above 1024: `over_limit`.
5. Fewer than `length` bytes left: `malformed`.

A parser MUST keep optional extensions it does not know. They are covered by the signature like everything else.

Payload rules for every structure:

- Fields are read in the order of the tables below. The first check that fails decides the error code.
- Running out of bytes in the middle of a field is `malformed`.
- Bytes left after the final extension list are `malformed`.

### 6.7 Connection statement

A connection statement is the node's proof that its operator agrees to serve an account on a hub. Structure type 6, signed by the provider's identity key (ML-DSA-65), whose key id is the provider id.

| Field          | Type        | Rule                                             |
|----------------|-------------|--------------------------------------------------|
| version        | `u8`        | 1                                                |
| hub root key id| `bytes[32]` | the key id of the hub root key                   |
| account        | `bytes[16]` | the account the node serves                      |
| url length     | `u8`        | 1 to 255                                         |
| base url       | `bytes[url length]` | the node's base URL                      |
| issued at      | `u64`       | seconds since the Unix epoch, node's clock        |
| extensions     | extension list | section 6.6                                    |

The base URL is 1 to 255 bytes and must satisfy the base URL syntax of directory section 9.3 (`https://` or `http://`, a DNS name or IP address, an optional port and an optional path). The hub's fetcher rules (HTTPS only, a DNS name, port 443, global addresses) are applied separately before any request.

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. URL length 0: `malformed`.
3. The base URL does not satisfy the base URL syntax of directory section 9.3: `malformed`.
4. The extension list, then no trailing bytes.

Checks after parsing. The verifier knows the expected account, the expected hub root key id, its current time and the issued at of the last statement it accepted for this provider id, if any. It MUST, in this order:

1. The account differs from the expected account: `wrong_account`.
2. The hub root key id differs from the expected one: `wrong_audience`.
3. Issued at more than 300 seconds after the verifier's time: `not_yet_valid`.
4. Issued at more than 3,600 seconds before the verifier's time: `expired`.
5. Issued at not strictly after the last accepted issued at for this provider id: `expired`.

Steps 3 and 4 together give the acceptance window `[now - 3600, now + 300]`. Step 5 refuses a replay after a disconnect and an older statement that would roll an address back. The hub answers one repeat with success in its place: the statement by which the account is connected at that moment, with the same issued at and base URL, so that a client whose answer was lost can send it again.

**The connect code.** A signed connection statement with the identity verifying key appended, in a form a person can paste. The layout is the envelope bytes followed by the 1953-byte ML-DSA-65 verifying key. The key is always 1953 bytes, so the split is unambiguous from the end. The text form is base64url without padding (RFC 4648 section 5). A decoder bounds the raw text first, then strips ASCII space, tab, carriage return and line feed, then decodes. With a 24-byte URL the code is 5388 bytes (7184 characters). It does not fit a QR code (at most 2953 bytes), so the code is pasted, not scanned.

## 7. Object entries

Manifests and derivations list objects with the same entry layout.

| Field          | Type        | Rule                                   |
|----------------|-------------|----------------------------------------|
| content id     | `bytes[33]` | section 5.1                            |
| size           | `u64`       | exact size in bytes, 1 or more, at most the role's limit |
| media type     | `u16`       | not 0                                  |
| role           | `u8`        | not 0                                  |
| location count | `u8`        | 0 to 4                                 |
| locations      | `bytes[32]` each | provider ids, no duplicates       |
| extensions     | extension list | section 6.6                         |

Parsing, in this order:

1. Content id algorithm byte other than `0x01`: `unsupported_algorithm`.
2. Media type 0: `malformed`.
3. Role 0: `malformed`.
4. Size 0: `malformed`.
5. Size above the limit of the role: `over_limit`.
6. Location count above 4: `over_limit`.
7. A provider id listed twice: `malformed`.
8. The extension list.

### 7.1 Media types

The media type is a code, not a string, so that no protocol structure can make a provider serve a type such as `text/html`.

| Code | Media type                      |
|------|---------------------------------|
| 1    | `image/jpeg`                    |
| 2    | `image/png`                     |
| 3    | `image/webp`                    |
| 4    | `image/avif`                    |
| 5    | `image/heic`                    |
| 16   | `video/mp4`, also fragmented MP4 HLS segments |
| 17   | `video/quicktime`               |
| 18   | `video/mp2t`, MPEG-TS HLS segments |
| 19   | `application/vnd.apple.mpegurl`, HLS playlists |
| 20   | `audio/mp4`, a file of sound alone, also its fragmented MP4 HLS segments |
| 32   | `application/octet-stream`, the sealed attachment of a private message ([messaging section 10](messaging.md)). Only a grant names it; a hub refuses a manifest that lists it |

Code 0 is invalid. Other codes are unknown in version 1. A parser MUST accept an unknown code in a manifest or derivation and keep it. A viewer MUST NOT display an object with an unknown media type. A viewer MUST decode an object as the media type the signed entry gives, never as the type a provider claims.

Decision: sound without pictures has a code of its own, so a viewer knows from the signed entry whether it needs a video player, and an original that a post names as audio can be told from a video. Rejected: code 16 for both, where only the bytes would say.

### 7.2 Roles

| Code | Role         | Size limit | Meaning                                    |
|------|--------------|------------|--------------------------------------------|
| 1    | original     | 4 GiB      | a file the creator uploaded                |
| 2    | rendition    | 1 GiB      | a resized image or a re-encoded video      |
| 3    | preview      | 64 KiB     | a small image shown while media loads      |
| 4    | HLS playlist | 1 MiB      | an HLS playlist                            |
| 5    | HLS segment  | 32 MiB     | one HLS media segment                      |

Code 0 is invalid. Other codes are unknown in version 1, with a size limit of 4 GiB. A parser MUST accept and keep them. A viewer MUST skip objects whose role it does not know.

### 7.3 Locations

A location is the provider id of a storage provider that holds the object, in order of preference. The directory maps a provider id to the provider's current addresses. Locations are hints: integrity comes from the content id, so a viewer MAY fetch an object from any source, including one the hub suggests later, such as a proxy or a new provider after a creator moved their storage. An entry with no locations means that the viewer asks the hub where to fetch it.

### 7.4 Pixel size

Extension type 1 of an object entry with role rendition and an image media type (codes 1 to 5) states the pixels of the image as it is shown:

| Field  | Type  | Rule      |
|--------|-------|-----------|
| width  | `u16` | 1 or more |
| height | `u16` | 1 or more |

A value of another length or with a side of 0 states no size, and so does this extension on any other entry. Neither is an error, and a parser keeps both, as it keeps every optional extension: a parser that does not know the type cannot see the fault, and the two would disagree on whether the structure is valid.

## 8. Media manifest

A media manifest lists the objects of one post, signed by one device key of the creator. Structure type 1.

| Field        | Type        | Rule                                  |
|--------------|-------------|---------------------------------------|
| version      | `u8`        | 1                                     |
| account      | `bytes[16]` | the creator's account id              |
| created at   | `u64`       | seconds since the Unix epoch, creator's clock |
| expires at   | `u64`       | seconds since the Unix epoch, creator's clock; after created at and at most 86400 seconds after it, or the largest `u64` for never |
| object count | `u16`       | 1 to 64                               |
| objects      | entries     | section 7, no content id twice        |
| extensions   | extension list | section 6.6                        |

A manifest whose expires at is not the largest `u64` is a story. Section 8.1 gives the reasons for this field, and section 17 what expiry does.

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. Expires at not the largest `u64`, and not after created at: `malformed`.
3. Expires at not the largest `u64`, and more than 86400 seconds after created at: `over_limit`.
4. Object count 0: `malformed`.
5. Object count above 64: `over_limit`.
6. Each entry by section 7. After each entry, a content id equal to an earlier entry's: `malformed`.
7. The extension list, then no trailing bytes.

Checks after parsing:

1. Created at more than 300 seconds after the verifier's current time: `not_yet_valid`.
2. Expires at not the largest `u64`, and the verifier's current time at or after expires at plus 300 seconds: `expired`.

The two checks cannot both fail, because expires at is after created at. A verifier that keeps a verified manifest MUST run check 2 again before each use of it, see section 11. The current time of a viewer is the time from its storage time floor, which never goes back (section 13). When it checks the manifest of a post as part of verifying the post, it uses the one reading of its directory time floor that posts section 11 requires instead.

A retained copy. The creator's private archive keeps an expired story (section 17.3). Only for it, a verifier performs every check of this section except check 2. The result is a retained manifest, not a verified one: no derivation verifies against it (section 9.2), and a viewer MUST NOT display it anywhere but in that archive.

The verifier MUST also check, through the directory, that the signing key is a device key of the account the manifest names, and was valid when the hub received the manifest. A manifest is not bound to a post id and names no post. The post names its manifest by manifest id, signed by the creator, see section 10 of the posts protocol.

What a viewer may conclude from a valid manifest: the holder of that device key chose exactly these bytes, with these media types and roles, for this account, suggested these locations, and, for a story, chose when it ends. Nothing more. It says nothing about whether the post still exists.

The manifest id is the content id of the whole envelope, signature included. Derivations use it to refer to the manifest. Signing the same manifest twice gives two different envelopes and two manifest ids, because hedged signatures differ. The hub keeps the exact envelope it published.

A creator SHOULD list every original. A creator MAY also list objects it made on its own device, such as a preview or renditions.

The publish gate. The hub MUST NOT publish a manifest before it has done all of the following for every object entry the manifest lists, whatever its role, including a role it does not know:

1. Fetched the object: from one of its locations, from the provider named in the grant of its upload, or, for an entry with no locations, from the source it will name to viewers.
2. Verified it by section 5.3 against the entry's content id and size.
3. Scanned it.
4. Sent each provider listed as a location of the entry a lease that lists the object and keeps it at least until the manifest's expiry time, or, for a manifest that does not expire, without end or until a time the hub renews while it keeps the manifest (section 10.4), and received from that provider an acknowledgement of that lease that reports the object present (section 10.5).

Steps 1 to 3 MAY happen before the manifest exists: when the app reports that an upload completed, the hub fetches the object from the provider the grant names, verifies it against the grant's content id and size, and scans it. A content id names exact bytes, so the result holds for every entry with that content id and size. This needs no new format: the grant already names the content id, the size and the provider. Nothing that the hub checks this way is shown to anyone. A viewer still shows only objects of a published manifest or of a verified derivation of one (section 11). Step 4 needs the manifest id, so it always comes after the manifest.

What the gate governs. An observer who can read the application messages can learn content ids from grant requests and uploads and the signed manifest envelope from registration. A provider serves any available object to a requester who knows its content id. The gate controls what the hub serves. Confidentiality of unpublished media is outside this version's application-layer guarantees. See section 4, "What this design does not protect".

Step 4 comes after steps 1 to 3 for each object. So an acknowledgement of present tells the hub that the provider holds the bytes it checked, under a lease that keeps them long enough, decided after any deletion that happened while the hub fetched and scanned. If the provider deleted the object in the meantime, its answer is absent.

A missing object. If an acknowledgement reports an object absent, the hub MUST NOT publish the manifest. It tells the app which objects are missing at which providers. The app asks for a new grant for each and uploads the object again. Then the hub runs steps 1 to 4 again for that object, with a lease it signs anew if the delivery window of the earlier one has passed. For a story, if the age bound below has passed by then, the app signs a new manifest and the hub starts again with it.

The age of a story. The hub MUST NOT publish a story whose expiry time has passed by its own clock, or whose created at lies 300 seconds or more before the hub's clock. These checks use no clock skew in the hub's favour. The verification of section 8 already refuses a created at more than 300 seconds ahead.

The hub reads its clock for these checks in the step that publishes, after every acknowledgement has arrived, not before. If any object fails one of the steps of the gate, the hub MUST NOT publish the manifest. A preview or rendition that the creator made is checked like an original. The fetch proves that a provider serves exactly the bytes the entry names. It does not prove that an upload grant authorised them, see section 4.

A viewer MUST NOT display an object unless it is listed in a manifest the hub published, or in a derivation of such a manifest that the viewer verified by section 9. See section 11.

### 8.1 Decision: the creator signs the expiry time

A story's expiry time is a field of the manifest, so the creator's device key signs it. Since the stories protocol (`docs/protocol/stories.md`, section 8), this time bounds the story's media only: the story ends 24 hours after the publication time the hub signs, and where the two differ, the stories protocol says when a hub stops listing a story and a viewer stops showing it.

Why:

- The hub cannot change it. A hub that serves a story after its expiry time cannot make a viewer that follows this document show it, because the viewer checks the signed time itself.
- Every viewer checks it offline, from the manifest alone, with the clock skew rules that every other time check uses (section 13).
- Derivations need no expiry of their own. A derivation verifies only against a manifest that has not expired (section 9.2).

Why these rules:

- A fixed field, not an extension. Every verifier must apply expiry. A field cannot be left out by mistake, and version 1 is not deployed, so changing its layout costs nothing now.
- The largest `u64` means never. Zero would read as a time long past. The value stays a plain time for the comparison, and section 13 makes it never pass.
- At most 86400 seconds after created at. A story lives 24 hours, and the limit keeps expiry from turning into a general retention setting. A later revision can raise it.
- Measured from created at, not from publication, with created at close to publication. The creator's device cannot know when the hub publishes. So the slow work comes before the manifest: the app uploads each object, and the hub fetches, checks and scans it (the publish gate). Only then does the app sign the manifest, with created at set to its clock at that moment and expires at to created at plus 86400 seconds. The hub refuses a story whose created at is 300 seconds or more in the past by its clock, and the verification refuses one more than 300 seconds in the future.

What a story's lifetime is as a result. The plan gives a story 24 hours after it is posted, and posting means publication by the hub. A story the hub publishes at time P, by its clock, has a created at after P minus 300 seconds and at most P plus 300 seconds. The hub lists it until its expiry time. So, for a manifest whose expires at is created at plus 86400 seconds, the hub lists the story for more than 86100 seconds, 23 hours and 55 minutes, and at most 86700 seconds, by the hub's clock. Viewers show it until the expiry time plus the skew by their own clocks.

Why 300 seconds. It covers sending the manifest, the directory lookup and one round of leases and acknowledgements, which are all that remain after the slow work. It equals the clock skew, so a creator clock that is behind by less than the skew still leaves the hub time to publish. A creator clock that is behind eats into the 300 seconds, and one that is behind by 300 seconds or more cannot post stories until it is fixed. Section 13 asks the app to warn about this. Meeting the 24 hours exactly would need the hub to set the expiry time, which the reasons above rule out.

Rejected alternatives:

- Expiry only in the hub's database. Viewers would have to trust the hub to stop serving, and the hub could extend a story without the creator.
- Expiry in a hub-signed statement next to the manifest. The same problem: the hub would set the time, not the creator.
- A new structure type for stories. A story's objects, locations, derivations and checks are those of a post. One field covers the difference.

## 9. Derivation

### 9.1 Decision: the hub signs what it derives

The hub or a provider often makes renditions after upload: resized images, transcoded video, HLS playlists and segments. The creator cannot sign bytes they never saw. Version 1 lets the hub vouch for derived objects with its own signature, in a separate structure that names the manifest and the original it derives from.

A viewer that checks both signatures can conclude:

- from the creator's manifest: the creator chose this original;
- from the hub's derivation: the hub states that these objects come from that original, and it scanned them.

The viewer cannot check that a derived image faithfully shows the original. That trust in the hub is explicit, see section 4.

Rejected alternatives:

- The creator re-signs after transcoding. The phone would have to download every rendition and segment to sign them honestly, which costs data and battery, and the creator still could not judge a transcode better than "it looks right". The post would also wait for the creator's device to come back online.
- The provider signs derived objects. Providers are the least trusted role. Viewers would have to trust every provider's key for content, which undoes the rule that providers are untrusted for integrity.

If a provider such as `ws-node` makes the derived objects, the hub fetches them, verifies them against the hashes the provider reports, scans them and then signs the derivation. The signature is always the hub's.

### 9.2 Layout

Structure type 3, signed by the hub media key.

| Field        | Type        | Rule                                    |
|--------------|-------------|-----------------------------------------|
| version      | `u8`        | 1                                       |
| manifest     | `bytes[33]` | the manifest id, a content id           |
| source       | `bytes[33]` | content id of the original              |
| created at   | `u64`       | seconds since the Unix epoch, hub clock |
| object count | `u16`       | 1 to 2048                               |
| objects      | entries     | section 7, no content id twice, no role original |
| extensions   | extension list | section 6.6                          |

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. Manifest id or source with an algorithm byte other than `0x01`: `unsupported_algorithm`.
3. Object count 0: `malformed`.
4. Object count above 2048: `over_limit`.
5. Each entry by section 7. After each entry, a content id equal to an earlier entry's: `malformed`.
6. After the last entry and before the extension list, any entry with role original: `malformed`.
7. The extension list, then no trailing bytes.

Checks after parsing. The verifier has a manifest it has already verified:

1. The manifest field differs from that manifest's id: `manifest_mismatch`.
2. The source is not the content id of an entry with role original in that manifest: `unknown_source`.
3. Created at more than 300 seconds after the current time: `not_yet_valid`.
4. That manifest has expired at the current time, by check 2 of section 8: `expired`.

A post, a story or a draft of a collaboration names the manifest and the original, and its signature is checked with them. Nobody signs a draft that the members of an organisation share. Its viewer verifies the manifest by section 8 and by section 10.3 of the [posts protocol](posts.md), for the organisation's account and for the video or the recording that the draft names. It plays nothing else of that manifest. Which file of its own the organisation put into the draft is then the hub's word, as the words of the draft are.

No publication record stands beside a shared draft, so only the hub says when it received the manifest. The verifier takes that time from the hub's unsigned answer, against the rule of section 12. This matters once a voice key of the organisation was stolen and revoked. If the hub then states a time before the revocation, a manifest that the thief signs later verifies. So the hub and the thief together can bring in a file that the organisation never listed, and the device of an editor who saves the draft with other files, or posts it, signs for that file with the voice key of today. Neither can do it alone. An app MUST NOT say that a verified file is one that the organisation added. Rejected alternative: refusing every manifest whose signer is revoked. When an owner replaces a voice key and revokes the old one, no draft from before would play or could be posted.

Check 4 runs against the current time, also when the verifier verified the manifest earlier. So a derivation never outlives its manifest. A derivation has no expiry time of its own, and the hub MUST NOT sign a derivation for a manifest whose expiry time has passed by its own clock. A retained manifest (section 8) is not a verified manifest, so no derivation verifies against it.

Before serving a derivation, the hub MUST fetch, verify and scan each listed object and receive a present acknowledgement from each listed provider for a lease covering that object at least until the manifest expires. For a manifest without an expiry time, that lease may have no end or an end the hub renews while it serves the derivation. If an object is reported absent, the hub stores it at that provider again under a new grant, or signs a new derivation without that location, and runs the steps again. An object that the hub itself wrote from an original it scanned, and stored at a provider it runs, which verified the bytes against the content id and size, counts as fetched, verified and scanned.

A derivation verifies only while the hub media key that signed it is usable: while that key's certificate validity holds and the verifier has learned no revocation of it (section 12, directory section 6.4). The hub keeps the derivations of a retired media key verifiable by renewing the key's certificate or by signing them again with a current key.

Rejected alternative: an expiry time in the derivation. It would repeat the manifest's time and could disagree with it, and the hub, not the creator, would set when derived media ends.

One derivation covers one original. A post with three photos has up to three derivations. The limit of 2048 objects covers about ten minutes of video in three renditions with six-second segments, plus playlists. The payload limit of 512 KiB also applies, and holds 2048 entries with up to four locations each.

### 9.3 HLS

A video or a sound recording reaches viewers as HLS playlists and segments, each an object in a derivation. A playlist names other resources by URI, and a player fetches whatever a playlist names. So a viewer checks every URI in a playlist before the player sees the playlist.

One derivation per playback. A viewer plays it from one verified manifest M and one original S that M lists. For that playback it uses exactly one derivation D that it verified by section 9.2 against M and whose source is S. Every playlist and segment of the playback MUST resolve to an entry of D. An entry of another derivation does not count, even one of the same manifest. If the hub serves more than one derivation for M and S, the viewer picks one and uses no other for that playback.

URIs. The hub MUST write every URI in a playlist as the text form of a content id (section 5.1), with no scheme, host, path, query or fragment. A viewer resolves such a URI only to the entry of D with that content id.

Tags that carry URIs. In HLS, URIs appear on the URI line of a media segment, on the URI line after `EXT-X-STREAM-INF`, and in the `URI` attribute of `EXT-X-MAP`, `EXT-X-MEDIA`, `EXT-X-I-FRAME-STREAM-INF`, `EXT-X-KEY`, `EXT-X-SESSION-KEY`, `EXT-X-SESSION-DATA`, `EXT-X-PART`, `EXT-X-PRELOAD-HINT` and `EXT-X-RENDITION-REPORT`. `EXT-X-CONTENT-STEERING` carries one in `SERVER-URI`, `EXT-X-DATERANGE` can carry them in client attributes, and `EXT-X-DEFINE` can build them from variables. Later HLS revisions may add more. Version 1 allows only these:

| Playlist     | Where the URI is                            | The entry it names must have          |
|--------------|---------------------------------------------|---------------------------------------|
| multivariant | the URI line after `EXT-X-STREAM-INF`       | role HLS playlist, media type 19      |
| multivariant | `URI` of `EXT-X-MEDIA`                      | role HLS playlist, media type 19      |
| multivariant | `URI` of `EXT-X-I-FRAME-STREAM-INF`         | role HLS playlist, media type 19      |
| media        | a media segment URI line                    | role HLS segment, media type 16 or 18 |
| media        | `URI` of `EXT-X-MAP`                        | role HLS segment, media type 16       |

If the entry of S has media type 20, the table takes 20 in both media rows in place of 16 and 18. So every segment of a recording is sound, and no playlist of a video names one of media type 20. Rejected: 20 as one more type in both rows, which would let a playlist mix the two.

Tags without URIs that a viewer accepts: `EXTM3U`, `EXT-X-VERSION`, `EXT-X-INDEPENDENT-SEGMENTS`, `EXT-X-START`, `EXT-X-TARGETDURATION`, `EXT-X-MEDIA-SEQUENCE`, `EXT-X-DISCONTINUITY-SEQUENCE`, `EXT-X-PLAYLIST-TYPE`, `EXT-X-ENDLIST`, `EXT-X-I-FRAMES-ONLY`, `EXTINF`, `EXT-X-BYTERANGE`, `EXT-X-DISCONTINUITY`, `EXT-X-PROGRAM-DATE-TIME`, `EXT-X-GAP` and `EXT-X-BITRATE`. Media is public in this version, so nothing is encrypted: `EXT-X-KEY` and `EXT-X-SESSION-KEY` are accepted only with `METHOD=NONE` and no `URI`.

Before it hands a playlist to the player, the viewer MUST:

1. Verify the playlist by section 5.3 against an entry of D with role HLS playlist and media type 19.
2. Reject the playlist if any line that starts with `#EXT` is a tag the two lists above do not allow. This rejects every other tag that carries a URI, known or unknown.
3. Reject the playlist if any URI is not the text form of a content id, names no entry of D, or names an entry whose role and media type differ from what the table and the rule below it allow.

Order. The multivariant playlist is the last entry of D with role HLS playlist, and the version of S itself is the last one it names. The others were made of S by another program. So a viewer that must show what the creator signed, such as a moderator's, plays the last one.

A rejected playlist is not played at all. If it is the playlist of one version, a viewer may play the others. The viewer applies the same checks to each playlist a multivariant playlist names, before the player gets it, and verifies each segment by section 5.3 before the player gets its bytes. The player MUST get every playlist and segment through these checks, for example through a local resource loader, and never fetch from the network itself.

### 9.4 Smaller versions of an image

A derivation whose source is an image lists smaller versions of it: entries with role rendition and an image media type, each with its pixel size (section 7.4). A viewer MAY show one of them where it would show the original, after it verified the derivation by section 9.2 and the bytes by section 5.3. It chooses by the stated size and MUST NOT use an entry that states none. If a version cannot be had or does not verify, the viewer shows the original. Unlike the objects of a playback, each version stands alone, so a viewer may use entries of several derivations of the same original.

The size is signed because a viewer needs it before it loads anything. It is the hub's word, as the version itself is: the frame a viewer reserves comes from the block the creator signed, not from this size.

Rejected alternative: the size beside the derivation, as the hub sends its display hints. Nobody could check it, and whoever changes an answer on its way could make a viewer load the largest version in place of the smallest.

## 10. Upload grants and leases

### 10.1 Decision: bind the exact content

A grant authorises one upload of exactly one object, named by content id and size, to exactly one provider. The creator's app hashes the file before it asks for a grant.

Why the exact hash and not only a size limit:

- The provider can check the upload completely: anything else is rejected and never stored.
- A stolen or replayed grant can only upload the bytes the creator meant to upload, to the provider the hub chose.
- The hub can refuse a grant for a delisted content id before any byte moves.

Cost: the app reads each file one extra time to hash it before the upload. BLAKE3 is fast, and an upload reads the file anyway, so this adds local work and no network traffic.

Size. An upload grant's encoded extension list, including its count byte and each extension's type and length, MUST be at most 2252 bytes. A larger list gives `over_limit`. The hub MUST NOT sign a grant with a larger list, and a verifier checks the limit when it parses the grant (section 10.2). So the largest grant envelope is 42 + 156 + 3310 + 2252 = 5760 bytes: the envelope header, the fixed payload, the signature and the extension list. That is exactly what the `Whitespace-Grant` header of the HTTP binding carries (its section 5.2), so every grant that verifies also fits the header. The general extension list of section 6.6 can reach 8225 bytes, which would not fit. The signature is 3310 bytes for every grant, because the hub grant key signs with ML-DSA-65, the one parameter set that section 6.3 allows it, and section 15 allows no other parameter set in version 1. A revision that allows another parameter set for the hub grant key MUST set this limit again so that the sum stays at most 5760 bytes.

Rejected alternative: a grant with a maximum size and no hash, checked after upload. It lets a grant holder store any bytes up to the limit on the provider, and it lets the grant be used for content the hub never saw.

### 10.2 Layout

Structure type 2, signed by the hub grant key. The payload is 156 bytes plus the extension list.

| Field       | Type        | Rule                                           |
|-------------|-------------|------------------------------------------------|
| version     | `u8`        | 1                                              |
| grant id    | `bytes[16]` | unique, from a secure random source            |
| account     | `bytes[16]` | the account the upload is for                  |
| device key  | `bytes[32]` | key id of the device key that asked for the grant, or of the hub grant key when the account is an organisation's or the hub uploads itself |
| provider    | `bytes[32]` | provider id of the only provider that may accept it |
| content id  | `bytes[33]` | section 5.1                                    |
| size        | `u64`       | 1 to 4 GiB                                     |
| media type  | `u16`       | a known code from section 7.1                  |
| issued at   | `u64`       | seconds since the Unix epoch, hub clock        |
| expires at  | `u64`       | after issued at, at most 3600 seconds after it |
| extensions  | extension list | section 6.6                                 |

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. Content id algorithm byte other than `0x01`: `unsupported_algorithm`.
3. Size 0: `malformed`.
4. Size above 4 GiB: `over_limit`.
5. Media type 0: `malformed`.
6. Media type not in section 7.1: `unknown_media_type`.
7. Expires at not after issued at: `malformed`.
8. Expires at more than 3600 seconds after issued at: `over_limit`.
9. The extension list.
10. An encoded extension list above 2252 bytes, count byte, types and lengths included: `over_limit` (section 10.1).
11. No trailing bytes.

Checks after parsing. The verifier is a provider that knows its own provider id:

1. Provider differs from the verifier's own provider id: `wrong_provider`.
2. Current time plus 300 seconds is before issued at: `not_yet_valid`.
3. Current time is at or after expires at plus 300 seconds: `expired`.

So a grant is valid while `issued_at - 300 <= now < expires_at + 300`.

The hub SHOULD issue grants valid for 15 minutes or less. The 3600-second limit leaves room for slow networks.

### 10.3 What a provider does

A provider keeps a grant record for each grant id it has reserved. A record is either reserved or completed, and holds the grant's expires at. A reserved record also holds an upload id: a value the provider picks for the upload that made the reservation and never uses again, such as a random 128-bit value. It tells that upload apart from any later upload of the same grant id. A reserved record also names the storage generation in which that upload stages its bytes (section 10.4), so that a restart or a removal can discard it by its generation id.

A provider also keeps a provider clock. The provider clock is the larger of the system time and the largest provider clock value the provider has stored durably. Before the provider acts on a provider clock reading, it stores that reading durably, in the same atomic step that acts on it. A step acts on a reading when it changes stored state because of the reading, or refuses a request because of it. A step that serves an object that is live by the reading need not store it: every earlier reading permits the same, so a clock that later goes back cannot undo anything. A step that stops serving an object because it is no longer live by the reading MUST store the reading, so that the object never becomes servable again when the system time goes back. A step that reads the system time and the stored value one after the other, without a lock on the stored value, reads the system time first. The stored value only grows, so the reading is then never earlier than the provider clock at the moment the system time was read. In the other order, another step can store a later reading after the stored value was read, and the system time can go back before it is read. So no reading that a step acts on is ever earlier than one acted on before it, and the provider clock never goes back, whatever the system time does, in small steps or large ones, and across restarts. A provider that runs as several processes shares one provider clock, for example by keeping it in the database that holds the grant records. The provider uses the same clock for leases and deletion (section 10.4).

Locks and the clock. Every step in this section and in section 10.4 that reads the provider clock and then creates, changes or removes a grant record, a retain until or a storage generation MUST first take the lock of what it changes, and read the provider clock only while it holds that lock. A step that reads the clock first and waits for the lock afterwards holds a stale reading: while it waited, another step can have changed the record on the strength of a later reading, for example removed it as expired. The locks are the lock of a grant id, for its grant record, and the lock of a content id, for its retain until and its attached storage generation (section 10.4). A step that needs several content id locks takes them in ascending order of content id. No step holds a grant id lock and a content id lock at the same time. Step 2 and the discard of a staged generation on restart read and change the grant record after they took the content id lock, and lock the record for that, but no step that holds a grant record waits for a content id lock. One way to have these locks is a database transaction that locks the rows by key. The lock of a grant id MUST exist whether or not a record for it exists, so that step 4 and a release, a removal or the staging step of the same grant id are ordered even before step 4 is durable. The row of the record cannot be that lock, because it does not exist before step 4 commits. A lock keyed by the grant id, such as a transaction-scoped advisory lock of a database, can. The same holds for the provider clock itself. A provider whose clock is a shared stored value, such as a row that several processes update, has a lock for that value. A step that acts on a reading takes that lock after its other locks, and samples the system time only after it holds it. A system time sampled before a wait for that lock is as stale as a reading taken before a wait for the lock of a grant id or a content id.

The completion deadline. An upload MUST complete before the provider clock reaches its grant's expires at plus 300 seconds, the end of the grant's validity by rule 3 of section 10.2. The provider checks this twice: when it completes the reservation, in step 1 below, and again when it starts the upload hold, in step 2, under the lock of the content id. So an upload starts its upload hold no later than the end of its grant's validity, however late it reserved the grant id and however slowly its bytes arrived. The hub picks each grant's lifetime, up to 3600 seconds, to fit the size of the object.

Before it accepts the first byte of an upload, a provider MUST, in this order:

1. Verify the grant envelope by section 6.2, with the hub grant key from the directory, and the checks of section 10.2.
2. If the transport states the length of the upload in advance, check that it equals the grant's size. The HTTP binding always states it (its section 5.2).
3. If the provider holds the hub's delist list, check that the content id is not on it. A provider learns the list from the delist pages of section 16, which it fetches as section 7.1 of the HTTP binding says.
4. Reserve the grant id. In one atomic step, the provider takes the lock of the grant id. If a record for the grant id already exists, reserved or completed, it refuses with `grant_in_use`. Otherwise, it reads the provider clock under the grant id lock. It refuses with `wrong_signer` if a retired hub grant key signed the grant and the reading has reached that key's cut-off for grants (section 12), and with `expired` if the deadline has passed, that is if the grant has expired by rule 3 of section 10.2. A provider that limits what one account uploads or stores (section 10 of the HTTP binding) checks those limits next, in the same atomic step and at the same reading, so that a grant that is no longer valid is refused as such and never for a limit. A refusal for a limit creates no record, so the grant stays usable; the HTTP binding answers it with `rate_limited`. If nothing refuses, it creates a reserved record with a new upload id and the generation id of a new storage generation (section 18 lists the codes). So only one upload at a time can hold a reservation for a grant id, a grant id with a completed record lets no further upload pass, and an upload that passed step 1 and then waited cannot reserve a grant id after its record was removed for expiry.

Before the first byte, the provider creates the storage generation that the reserved record names (section 10.4), in one atomic step: it takes the lock of the grant id and checks that a reserved record for the grant id holds this upload's upload id. If none does, it creates nothing and refuses with `reservation_lost`. Otherwise it creates the generation, and releases the lock only once the generation exists. So a step that removes the record and records its generation on the list of generations to delete either comes first, and nothing is staged, or comes after the generation exists, and the cleanup of section 10.4 finds its bytes. A provider can lose a lock while a step still runs, for example when a database ends the connection that held it, and a removal can then take the grant id lock before the creation ran. So the provider also keeps a fence for each storage generation: a lock kept with the bytes, apart from the grant id lock and the records, that the creation and every deletion of that generation take. The staging step takes the fence after the grant id lock, confirms that it still holds the grant id lock, and creates the generation while it holds the fence. A step that removes a reserved record while its upload may still create the generation, after a failed upload or for expiry, takes the fence before its change is durable, and holds it until then. On restart no upload runs, so the restart removal needs no fence. The cleanup takes the fence before it deletes the bytes. A step that holds a fence waits for no other lock while it holds it, so the fence adds no deadlock. No new staged file may be created after the generation is listed, and cleanup MUST remove any final copy published from the existing staged file before it forgets the generation.

While receiving, the provider stages the bytes in that storage generation, which no content id has attached. It MUST stop and discard the upload as soon as it has received more bytes than the grant's size. It MUST NOT serve the received bytes before they are verified.

When the transfer ends, it MUST verify the bytes by section 5.3 against the grant's content id and size. If that fails, or the transfer ends early, it discards the staged generation: in one atomic step, holding the lock of the grant id, it deletes the reserved record if the record still holds this upload's upload id, and records the staged generation on the durable list of generations to delete (section 10.4). The cleanup of section 10.4 then deletes the bytes, also if the first try fails. The grant then stays usable until it expires, so the app can retry.

A transport may let a transfer go on in a later request, as section 5.8 of the HTTP binding does. The transfer has not ended early while the provider waits for that request: the reserved record, its upload id and the staged generation stay, and it is still one upload. The provider MUST bound the wait. When it is over, the transfer ended early. A restart removes the record as any reserved one.

If the bytes verify, the provider MUST take these steps in this order, and make each one durable before the next:

1. Complete the reservation. In one atomic step, the provider takes the lock of the grant id, checks that a reserved record for the grant id exists and holds this upload's upload id, then reads its provider clock and checks that the reading is before the completion deadline. If both checks pass, it marks the record completed, and the record keeps naming the staged generation. If either check fails, it changes no record and reports failure to the uploader, with `reservation_lost` or `expired` (section 18). The upload has then failed, and the provider discards the staged generation as after any failed upload, above. If no reserved record holds this upload's upload id any more, the step that removed the record has recorded the generation on the list already. The app then asks for a new grant if this one has expired, or retries with it.
2. Make the object servable under its content id, with the media type that the rule below gives, and start its upload hold. This MUST be one atomic step: the provider takes the lock of the content id, then checks that the grant record still names the staged generation as undecided, that is, as still pending. If it does not, because another step decided the staged generation first or the record is gone, the step changes nothing. Otherwise the provider reads its provider clock, and checks again that the reading is before the completion deadline, and that the content id is not on its delist list (section 16). If the deadline has passed or the content id is delisted, it attaches nothing, changes no retain until, discards the staged generation and reports failure to the uploader, with `expired` or `delisted`. The record stays completed. After a passed deadline the app asks for a new grant; for a delisted content id the hub issues none. Otherwise, if a storage generation is attached to the content id, the provider checks in this step, under the lock of the content id, that it holds that generation's bytes at their recorded length. If it does not, it detaches that generation and records it on the list of generations to delete, keeping the retain until, as for any bytes it finds missing (section 10.4), and goes on as if none were attached. So a step that finds the object attached never discards a verified upload in favour of bytes that are gone. Then, if the object is no longer live by the reading, the provider first deletes it in this step, as the deletion decision of section 10.4 does, so that the upload hold never brings back bytes that ended. Then, if no storage generation is attached to the content id, it attaches the staged generation and stores the media type with it. A provider that limits the bytes stored per account MAY refuse the attachment here, if it would give an account a charge over its limit (section 10.4, "Accepting a lease"): it attaches nothing, changes no retain until, discards the staged generation and reports failure to the uploader, with `rate_limited` of the HTTP binding. The record stays completed, so the grant is closed and a new upload needs a new grant. If a generation is still attached, the provider attaches nothing and discards the staged generation. When it attached the staged generation or found one attached, it raises the content id's retain until to the provider clock plus the upload hold of 21600 seconds (section 10.4) if it is earlier, creating the retain until if none exists. In the same atomic step, the provider records that the staged generation has been decided. A successful step keeps an existing live generation whose bytes pass the check, or attaches the staged generation if admission succeeds. Each decision applies its own validity and file-presence checks, and an attachment also its quota check. So two uploads of the same bytes that finish at the same time are decided one after the other. When the first attaches its generation, and the second passes its own checks and finds those bytes present, the second keeps them, and both succeed. Both can be refused for a limit when attaching would give an account other than their uploaders a charge over its limit. One that reaches this step at or after its own grant's deadline fails, even though the other has attached the same bytes. And two sequences that handle the same completed record, such as restart handling and a record removal that run at the same time, decide its staged generation once: none attaches a generation whose bytes another one has discarded.
3. Report success to the uploader.

The upload id check in step 1 covers a reserved record that was deleted while its upload still ran, for example by a restart of another process of the same provider, and then reserved again by another upload. The old upload cannot complete the new reservation. The deadline check covers an upload that reserved the grant id just before the grant expired and then sent its bytes slowly. Without it, the upload hold could start long after the grant, and keep a story's bytes long after the story should be gone. Step 2 checks the deadline again because an upload can pass step 1 just before the deadline and then wait for the lock of the content id. Only a check made under that lock, in the same step that raises the retain until, keeps a hold from starting after the grant's validity ended. Step 2 checks the delist list again because a delisting can come after step 3 before the first byte, while the bytes arrive. A provider records a delisting under the same lock (section 16), so a delisting and step 2 are ordered. A delisting that comes first makes step 2 fail. One that comes after detaches what step 2 attached.

A provider can crash between any two steps. On restart, before it accepts uploads, it MUST:

- Delete every reserved record and record the staged generation that each one names on the durable list of generations to delete, in the same atomic step. No object was made servable under such a grant, so the app can retry with the same grant.
- For every completed record whose staged generation is undecided: verify the staged bytes again by section 5.3. If they verify, make them servable with the same atomic step as in step 2, with its deadline and delist checks, its check of an attached generation's bytes and its limit check under the lock of the content id, and its upload hold. If they do not verify, or that step finds the deadline passed or the content id delisted, or refuses the attachment for a limit, discard the staged generation. A discard here is one atomic step like step 2: the provider takes the lock of the content id, changes nothing if the record no longer names the staged generation as undecided, and otherwise lists the generation for deletion and records that it has been decided. A provider MAY skip the verification and discard the staged generation when its provider clock has already reached the deadline. The record stays completed. The deadline matters for the same reason as in step 2: an old record never starts an upload hold after its grant's validity ended, and so never brings back an object that was deleted after that.

Because the record is completed before the object is servable, no grant id lets through a second upload, whatever the point of the crash. The cost: a crash after step 1 and before step 3 can lose one upload. The app got no success report, asks for a new grant and uploads again.

Removing a record. A provider MUST keep each record until its provider clock is at or after the grant's expires at plus 300 seconds. To remove a record, it takes the lock of the grant id, then reads its provider clock, and removes the record only if that reading is at or after the grant's expires at plus 300 seconds. A completed record whose staged generation is undecided is first handled as on restart. When it removes a reserved record, it records the staged generation the record names on the durable list of generations to delete, in the same atomic step, and the cleanup of section 10.4 deletes it. An upload that still runs under that record fails when it creates its storage generation or at step 1, because no reserved record holds its upload id. The only other removal is that of a reserved record after a failed upload or on restart, as above. It frees the grant id on purpose, so that the app can retry while the grant is valid. Step 4 and step 1 read the same provider clock under the same lock, and the provider clock never goes back. Once a record may be removed, every later step 4 refuses the grant according to the checks in that step, every later step 1 fails because the reservation is missing or the deadline has passed, and every later step 2 either finds no pending staged generation or finds the deadline passed.

Media type. The signed object entry in a manifest or derivation is the only authority for an object's media type, see section 11. What a provider serves with an object is a hint for other software and never decides how a viewer decodes it. The provider stores a media type with each attached generation, using the grant under which that generation was uploaded. A later upload that reuses a live generation leaves its media type unchanged. If step 2 attaches the staged generation, the provider stores the staged upload's grant media type with it. So every provider follows the same rule, and no grant holder can change the media type stored with a live generation.

The account and device key fields let a provider account for storage and audit uploads. The HTTP binding does not require the upload request to be signed by that device key, for the reasons in its section 5.7. The format does not depend on it: because the grant binds exact bytes, a grant that leaks lets nobody upload anything new.

### 10.4 Leases and deletion

Decision: a provider keeps each object until a time that hub-signed leases set, plus the clock skew, and then deletes it.

A provider stores bytes by content id, and one object can serve several manifests: a story's photo can also be a post. The provider sees grants and bytes, not manifests. So it needs to learn how long each object must stay, in a form it can check without the manifests.

A lease is the hub's signed statement "provider P keeps these content ids until time T". For each content id, the provider keeps one retain until time: the latest of every lease it accepted for that content id and of the upload hold. It stops serving the object when its provider clock reaches that time plus the clock skew, and deletes the bytes within one hour of that point. A lease can only move that time later. No message of version 1 moves it earlier. A provider that ends an account it stores for MAY move it earlier, but never before the latest retain until of a hold it keeps for another account; with no such hold, to a time that has passed with the clock skew, so that it stops serving the object at once. The hosted provider of the reference hub does so when the hub deletes the account (item 11 of section 13 of the HTTP binding). A provider the hub runs MAY also end or shorten, by the same rule, the hold of an account on one object once the account deleted the manifest that names it, or once the hub withholds the content that shows it from everybody but its moderators, as far as no other manifest of the account keeps it. It MAY then keep the bytes, and serves them to nobody, for as long as the hub needs them for its moderators. A provider the hub does not run learns nothing of a deletion in version 1 and keeps such objects until their leases end.

Why:

- Expiry needs no message. A story's lease ends at the story's expiry time, and the provider deletes the bytes by its own clock. Dropping, delaying or replaying messages cannot keep them longer than the latest lease the hub signed for them.
- Shared bytes need no counting. A story photo that is also a post has the post's lease, which lasts while the hub keeps the post, so the story's expiry does not touch it.
- Every failure has a direction. A lease that is lost or late leaves the object to be deleted when its earlier lease or upload hold ends: failures go toward deletion. Initial lease acknowledgements protect publication against failed initial delivery. For a finite lease, missed renewals can still make an already published object unavailable.
- Replays are harmless. A lease sets no later time than the hub signed, and raising a time to a value it already has changes nothing.
- The state is one time per content id, changed in one atomic step.

Rejected alternatives:

- A retention time only in the upload grant. The hub issues the grant before the manifest exists, so it does not know the story's expiry time. Every extension, such as pinning a story as a highlight, would need the app to upload the same bytes again. Version 1 keeps one part of the idea: a completed upload holds its object for a fixed time, the upload hold, so that the object survives until the hub's lease arrives, and abandoned uploads go away.
- Reference counting by the provider, with hub messages that add and remove references. A story's deletion would then depend on a remove message arriving, and a lost message would keep the bytes forever: the wrong direction for a story. A remove must not overtake its add, and a replayed add after a remove brings the reference back unless the provider remembers every removed reference forever. The provider would mirror the hub's state of every post.
- Leases signed by the creator. The creator's device is often offline when a lease is needed, and providers would need the directory chain of every creator. The hub acts on creator-signed statements instead, and each lease names the manifest it serves, so that it can be traced to one.

The hub grant key signs leases. Providers already trust that key for what they store. A separate key would add a directory entry and protect little: whoever holds the grant key can already make providers store bytes. The type code and the context string keep leases and grants apart.

Layout. Structure type 4, signed by the hub grant key.

| Field        | Type        | Rule                                           |
|--------------|-------------|------------------------------------------------|
| version      | `u8`        | 1                                              |
| account      | `bytes[16]` | the account whose objects the lease keeps, for accounting |
| provider     | `bytes[32]` | provider id of the only provider the lease is for |
| reference    | `bytes[33]` | the manifest id of the manifest the lease serves; for the attachment of a private message, which has no manifest, its content id |
| issued at    | `u64`       | seconds since the Unix epoch, hub clock        |
| retain until | `u64`       | after issued at; the largest `u64` for no end  |
| object count | `u16`       | 1 to 2048                                      |
| objects      | `bytes[33]` each | content ids, no content id twice          |
| extensions   | extension list | section 6.6                                 |

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. Reference with an algorithm byte other than `0x01`: `unsupported_algorithm`.
3. Retain until not after issued at: `malformed`.
4. Object count 0: `malformed`.
5. Object count above 2048: `over_limit`.
6. Each content id: an algorithm byte other than `0x01` gives `unsupported_algorithm`, and a content id equal to an earlier one gives `malformed`.
7. The extension list, then no trailing bytes.

Checks after parsing. The verifier is a provider that knows its own provider id:

1. Provider differs from the verifier's own provider id: `wrong_provider`.
2. Current time plus 300 seconds is before issued at: `not_yet_valid`.
3. Current time is at or after issued at plus 3600 seconds plus 300 seconds: `expired`. This is the delivery window.
4. Retain until is not the largest `u64`, and the current time is at or after retain until plus 300 seconds: `expired`.

So a provider accepts a lease while `issued_at - 300 <= now < issued_at + 3900` and, for a lease with an end, `now < retain_until + 300`. Step 2 of accepting a lease below can still refuse it: for a retired signing key, for an account over its byte limit, or for an account the provider ended. A provider that stores only for some accounts refuses a lease of any other between steps 1 and 2.

The delivery window limits how long a captured lease is of use. Providers refuse leases signed by a retired hub grant key at or after T plus 3900 seconds by their provider clock, where T is the key's retirement time (section 12). The delivery window also leaves room for a later statement that ends a lease early, which needs to know that no old lease can still arrive (section 20). The hub signs a new lease for one it could not deliver in time.

The reference is for tracing, not for the provider. A provider does not check it. With the manifests, anyone who holds the leases can see which manifest each one serves, and whether a story's lease outlives the story (section 17.5).

What a provider keeps. For each content id it has accepted a lease for or completed an upload of, one retain until time, and at most one attached storage generation. The object with that content id is live while the provider clock is before its retain until plus 300 seconds. A retain until of the largest `u64`, which only a lease without end sets (section 13), never passes.

Storage generations. A provider stores the bytes of each object as a storage generation: one stored copy, named by a generation id that the provider never uses again, such as a random 128-bit value or a sequence number. The provider stores the bytes under a key made from the generation id, never under a key made from the content id alone. An upload stages its bytes in a new generation (section 10.3). A content id has at most one attached generation, and the provider serves an object only from the generation attached to its content id. Attaching and detaching happen only under the lock of the content id. Once detached, a generation is never attached again, and every later step deletes it only by its generation id. So bytes of the same content id that arrive later, in a new generation, are never deleted by a cleanup that was meant for older bytes.

Accepting a lease. A provider MUST, in this order:

1. Verify the lease envelope by section 6.2, with the hub grant key from the directory, and the checks above.
2. In one atomic step: take the locks of all content ids the lease lists, in ascending order of content id, then read the provider clock. If a retired hub grant key signed the lease and the reading has reached that key's cut-off for leases (section 12), refuse with `wrong_signer`. Check the lease again by checks 3 and 4. For each content id whose object is no longer live by the reading, delete the object first, as the deletion decision below does, even if no decision has run for it yet. Then, for each content id the lease lists, raise its retain until to the lease's retain until if it is earlier, creating the retain until if none exists. This covers content ids the provider does not hold yet, so that a later upload is covered too. After the raise, in the same step, decide the state of each content id for the acknowledgement: present if a storage generation is attached to the content id and the provider serves it, absent otherwise. So an object whose retain until has passed but that is still live by the clock skew is present, and the lease keeps it. An object that was no longer live is absent: a lease never brings back an object that ended. An object that is delisted (section 16) is absent. The step MUST be durable before the next one.
3. After step 2 is durable, the provider may recheck the file of each generation it decided was present. If that check finds the file missing or of the wrong length, the provider reconciles that generation and reports the object absent. Send the acknowledgement of section 10.5 with the resulting states.

A provider that limits the bytes it stores per account MAY refuse a lease in step 2, under the same locks and before it raises anything, if the lease would give the lease's account new holds over that limit. The refusal changes nothing, like the other refusals of step 2, and its code is `storage_full` of the HTTP binding (sections 9 and 10). A provider MUST NOT report an object absent instead. Such a provider counts an object as present for this admission only if it holds the attached generation's bytes at their recorded length, checked under the same locks before the admission. An object whose bytes are gone is absent for the admission and for the state of step 2: its holds that already charge a size keep it, and a new hold has none. A lease that the provider accepts detaches the generation in the same step. A lease that it refuses for a charge on another object changes nothing, so the generation stays attached until a later step finds it. So a lease that renews other objects is never refused for a charge on bytes the provider no longer has. A lease on an absent object can record retention before the provider knows the object's size. Such a provider MAY then refuse step 2 of section 10.3 when attaching the bytes would give an account a charge over its limit, the uploader's or that of a live hold recorded while the object was absent. It decides in the same atomic step, attaches nothing and changes no retention, so the object remains absent, and it answers the upload with `rate_limited` of the HTTP binding (section 10).

A provider that stores only for some accounts, such as a self-hosted one that serves the accounts its operator chose, MAY refuse a lease of any other account after step 1 and before step 2. The refusal changes nothing, and its code is `account_not_served` of the HTTP binding (section 9). A provider MUST NOT refuse so when it could not find out whether it serves the account: that is a failure of its own storage, and the hub sends the lease again.

A provider that ends an account it stores for MAY refuse in step 2, under the same locks and before it raises anything, every lease of that account, for as long as a lease the hub signed before the ending can still pass the checks above. The refusal changes nothing, and its code is `account_not_served` of the HTTP binding (section 9). Without it, a lease that the hub signed before it deleted the account and that arrives after the ending would give the ended account a hold again. The hosted provider of the reference hub refuses so (item 11 of section 13 of the HTTP binding).

Because the states are decided under the same locks and at the same clock reading as the raise, an object reported present cannot be deleted for retention between the decision and the raise: a deletion either came before, or this step took it, and the object is absent, or it comes after, and finds the object live until the lease's retain until. Because the answer is sent only after step 2 is durable, no crash can lose a raise that a present answer relied on. A crash before step 2 completes changes nothing, and the hub sends the lease again. A crash after it changes nothing that a repeat would not. A repeated lease gets a new acknowledgement, with the states decided at the repeat.

The upload hold. When an upload completes, step 2 of section 10.3 raises the object's retain until to the provider clock plus 21600 seconds. Six hours cover the time from upload to publication. A post that waits longer, such as a collaboration draft that waits for the other side's approval, needs a lease from the hub with the draft's manifest as its reference.

Deleting. Once an object is no longer live, a provider MUST stop serving it at once, and MUST delete its bytes, with every copy in caches and replicas it controls, within one hour. The decision is one atomic step: the provider takes the lock of the content id, then reads the provider clock, checks that the object is not live, removes the retain until, detaches the attached generation and records the detached generation id in a durable list of generations to delete. From then on the content id has no attached generation and the provider does not serve it. Lease acceptance and upload completion take the same lock before they read the clock. So a lease or an upload either raises the retain until while the object is live, and the object stays, or comes after the object ended and finds no object, as for any new content id. If no decision has run yet, the lease or the upload takes it itself, in its own step, before it raises the retain until. So neither ever brings back an object that ended, and the provider never again serves the generation that was attached when it ended. A later upload stages its bytes in a new generation and completes by steps 1 and 2 of section 10.3 like any other upload: step 2 attaches the new generation if the upload passes its checks and no generation is attached to the content id at that moment. The upload need not wait for the cleanup below.

After the decision, a cleanup deletes the bytes of each generation on the list, by its generation id, and then removes the id from the list. A cleanup MUST NOT delete bytes by content id, and MUST NOT delete a generation that is attached.

The same rule holds for every copy:

- Caches and replicas. Each copy carries the generation id of the bytes it holds. A cache or replica serves a copy only while that generation is the one attached to the content id, and deletes only the copies of the generations on the list. A copy of a newer generation of the same content id stays.
- Restart. On restart, before it serves objects, the provider deletes the bytes of every generation on the list, and of every generation that is neither attached nor the undecided staged generation of a completed record, which the restart rules of section 10.3 handle. It never deletes by content id. Then it decides again, with the atomic step above, for every object that is no longer live.

A provider in the hub's own process can read which manifests the hub still renews leases for. It MAY keep an object of such a manifest, if the lease is at this provider, after the object ended, and let a later lease or an upload of the same bytes keep it as if it had not ended. Until then it MUST NOT serve the object. So a hub that was away for longer than its leases last loses no photo. The same holds for an object of a manifest that the hub keeps for a moderation case, and for one of a story for at most two days after its expiry time, in which the hub learns whether a case needs it. Every other provider deletes by the rules above.

A provider SHOULD publish how long its backups keep the bytes of deleted objects.

Removing a retain until without an object. A retain until for a content id with no attached generation can be removed once the provider clock reaches it plus 300 seconds. The removal is one atomic step: the provider takes the lock of the content id, then reads the provider clock, checks again that no generation is attached, reads the retain until it holds now, and checks that the clock reading is at or after that retain until plus 300 seconds. Only then does it remove the retain until. So a lease or an upload hold that raised the retain until after the provider picked the content id for removal keeps it, and a generation attached in the meantime keeps it too.

Delisting comes first. A provider that records a delisting MUST stop serving the object and detach its generation in the same atomic step under the content id lock. A provider that chooses to delete the bytes when it records the delisting lists the detached generation for deletion in that same step, and any copy it leaves behind is subject to the restart rule above. It does so whatever the object's leases say, and without the check that the object is not live. It reports a delisted object absent in every acknowledgement.

What the hub does:

- For each manifest it publishes, and for each provider listed as a location of an entry of the manifest or of a derivation of it, the hub sends leases that keep those objects: until the expiry time for a story. For a manifest that does not expire, until a time that it renews while it keeps the manifest, or without end. Deleting the manifest stops renewals. An applied finite lease continues to keep the objects through its deadline plus provider clock skew, unless they are delisted or the provider ends the account's hold (above), and other leases and upload holds can keep them longer. A lease without an end has no retention deadline (question 4 of section 20). A lease lists at most 2048 objects, so one manifest can need several leases.
- It publishes the manifest only after each provider has acknowledged every object of these leases present (sections 8 and 10.5). It serves a derivation only after the same holds for the derived objects (section 9.2). For an object reported absent it follows section 8.
- For a story, it MUST NOT send a lease that ends after the story's expiry time, except the leases of section 17.3.
- It renews a lease with an end before that end, if the object must stay longer. A renewal that extends retention uses a new lease with a later retain until. The hub can also send a new lease to recheck a lost object, even when the new deadline does not extend the stored one. The hub SHOULD send it at least a day before the old one ends, so that a lost renewal can be sent again.

### 10.5 Lease acknowledgements

A provider answers each lease it accepts with a lease acknowledgement: for each content id the lease lists, whether it holds the object. The provider decides the initial states in the atomic step that applies the lease and sends the acknowledgement only after that step is durable. A file check after commit can change a present decision to absent, as described in section 10.4. The hub uses it in the publish gate of section 8 and before it serves a derivation (section 9.2). It travels in the answer to a lease batch, section 6 of the HTTP binding. This section defines its bytes.

Layout. The acknowledgement is not an envelope and has no signature. Its bytes are:

| Field        | Type        | Rule                                           |
|--------------|-------------|------------------------------------------------|
| version      | `u8`        | 1                                              |
| lease        | `bytes[33]` | the lease id: the content id of the whole lease envelope, signature included |
| object count | `u16`       | 1 to 2048, the object count of the lease        |
| states       | `u8` each   | one per object of the lease, in the lease's order: 1 present, 2 absent |
| extensions   | extension list | section 6.6                                 |

Present means that a storage generation was attached and served after the provider raised the retain until, and any file check after commit confirmed that generation's file. Absent means the object was unavailable at the decision in step 2 or the file check after commit found the decided generation's file missing or of the wrong length.

Parsing, in this order, with the payload rules of section 6.6:

1. Version other than 1: `unknown_version`.
2. Lease id with an algorithm byte other than `0x01`: `unsupported_algorithm`.
3. Object count 0: `malformed`.
4. Object count above 2048: `over_limit`.
5. Each state: a value other than 1 or 2 gives `malformed`.
6. The extension list, then no trailing bytes.

Checks after parsing. The verifier is the hub, which holds the lease it sent:

1. The lease id differs from the content id of that lease's envelope: `lease_mismatch`.
2. The object count differs from the lease's object count: `lease_mismatch`.

The result is, for each content id of the lease, present or absent. The hub treats an acknowledgement that fails to parse or fails a check like no answer: it does not publish, and it sends the lease again or signs a new one.

What present tells the hub. An honest provider that reports an object present holds the exact bytes of that content id, because it verified them on upload, and keeps them live at least until the lease's retain until plus the skew, because it raised the retain until in the same step. It can still stop serving the object after a delisting, or once it ended the account's hold (section 10.4).

Decision: the acknowledgement is not signed. A signature by the provider identity key would protect it against a network attacker, and would give the hub evidence against a provider that later loses the object. Neither is worth an ML-DSA signature per lease and a directory lookup of the provider's key now:

- A false present makes the hub publish a post whose bytes that provider does not serve. Viewers fall back to other locations and the hub's preview. A network attacker can cause the same loss by blocking the fetches, and a provider can cause it by deleting the object after a true present. A signature stops neither.
- A false absent makes the app upload again, which costs one upload.
- No false answer gets bytes shown that the hub did not check: the hub fetched and scanned the bytes by content id, and viewers check every object against its content id.

A signed acknowledgement is the provider receipt of section 20. A later version can add it as a structure type without changing this layout's meaning.

Rejected alternative: a separate request in which the hub asks a provider which objects it holds. Its answer would come from another moment than the lease, so a deletion between the two would pass unseen, which is the gap this answer closes.

## 11. Downloads

A viewer that wants to display an object:

1. Gets the manifest envelope of a published post from the hub, looks up the signer key id in the directory, checks that the key is a device key of the manifest's account and was not revoked at or before the hub's signed receipt time of the manifest (section 12), and verifies the manifest by section 8 at its current time. The current time is the time from its time floor (section 13), here and in every later step. For the manifest of a post, the viewer verifies the manifest and the signer's standing with the one reading of its directory time floor that posts section 11 requires, not with the floor of section 13.
2. For derived objects, gets the derivation envelopes from the hub and verifies each one by section 9 with the hub media key and the verified manifest, at its current time.
3. Takes the object only from an entry of the manifest verified in step 1 or of a derivation verified in step 2. It MUST NOT display any other object, whatever a provider, a link or a playlist offers. For HLS, section 9.3 narrows this to one derivation per playback.
4. Skips objects with an unknown role or media type.
5. Fetches the object from one of its locations, or from a source the hub names, and verifies it by section 5.3. On failure it tries the next source.
6. Uses the bytes only after verification succeeds, and decodes them as the media type of the signed entry. It MUST ignore any media type that a provider sends with the bytes, such as an HTTP `Content-Type`.

For a post, the posts protocol narrows step 3: a viewer shows only originals that an image block of the post names, and their derived objects (its section 10.3).

A viewer MUST NOT display an object that the hub has marked as delisted, see section 16. Section 7.2 of the HTTP binding says how the hub marks it.

A viewer that keeps a verified manifest, its derivations or cached objects MUST run check 2 of section 8 again before each display. Once the manifest has expired, the viewer MUST stop displaying its objects and the objects of its derivations, and MUST delete its cached copies of them, except copies that another manifest it holds and that has not expired lists. While the floor used for a check remains nondecreasing, a manifest that has expired at that check stays expired at every later check using that floor, including after a system clock rollback: the viewer refuses it and its derivations, also when the hub or a network attacker sends them again. A storage floor that the app lowers under section 13 gives no such guarantee from the lowered value on. A check that uses the other floor of section 13 can find the manifest unexpired until that floor reaches the deadline.

## 12. Keys and the directory

Verifiers need to know which keys belong to whom. That is the job of the key directory, which has its own document, `docs/protocol/directory.md`. This section states the minimum the storage protocol needs from it, and the directory protocol says how it meets each point. The signed statements the directory passes on, device certificates and revocations, are defined in the identity protocol, `docs/protocol/identity.md`, and so is how the hub assigns account ids (its section 5). A directory that does not meet these requirements breaks the claims in section 4.

The directory MUST answer these questions:

1. Given a key id, which verifying key has it, and what is the key for: a device key of an account (and which account), the hub grant key, the hub media key, or a provider identity key (and which provider id).
2. Since when the key is valid, and whether and since when it is revoked.
3. Given a provider id, the provider's identity key and current addresses, which are the base URLs of section 3.1 of the HTTP binding.
4. The currently usable hub grant and media verification keys.

The directory MUST provide the currently usable hub grant and media verification keys. During rotation, version 1 may expose more than one active key per role and does not identify which one the hub uses for new signatures.

The directory MUST meet these requirements:

- Every answer is authenticated by signatures that a verifier checks, not by TLS.
- Device keys are certified by the account's ML-DSA-87 root key. A verifier can check the chain itself, by section 8 of the identity protocol.
- Viewers learn an account's root key in a way the hub cannot silently replace: for example key transparency, or pinning the root key of accounts a viewer follows. Without this, the hub can add a device key and sign manifests in a creator's name.
- The hub keys are certified by a hub root key that ships with the app and that a `ws-node` learns by the key id its operator gives it, so a key rotation needs no app update and nothing from the operator.
- Answers carry a time, so a verifier can bound how stale its knowledge of a revocation is.

Rotation and revocation, as this protocol needs them:

- A creator can add a device key at any time, and manifests signed by it verify once the directory lists it.
- A manifest signed by a device key that was revoked at time R stays valid only if the hub recorded receiving the manifest before R. R is the time the hub recorded receiving the revocation, see section 9.4 of the identity protocol. The created at field cannot decide this, because the holder of a stolen key can set it to any time. A verifier MUST therefore take the hub's receipt time of a manifest from a statement signed by the hub or the directory, never from an unsigned answer. For the manifest of a post, the publication record of the posts protocol carries this time, signed by the hub media key (its section 12.4). Two kinds of drafts have no such statement, and the hub's word stands in its place: a draft of a part (collaborations protocol, section 10) and a draft that the members of an organisation share (section 9.2).
- After a rotation of the hub grant key, providers MUST apply each grant's own validity window and MUST refuse grants and leases signed by the old key at or after T plus 3900 seconds and delist pages signed by it at or after T plus 900 seconds, where T is the retirement time. The hub signs nothing with the old key after T, so a grant it signed has an issued at no later than T and, by section 10.2, a validity that ends no later than T plus 3900 seconds; a lease's delivery window ends at its issued at plus 3900 seconds (section 10.4), and a delist page's age bound at its issued at plus 900 seconds (section 16.3). So the cut-offs refuse nothing the old key signed before T that was still valid by its own rule. Leases a provider accepted and delistings it recorded before stay in force. The provider takes T from the hub key certificates of the old key, by section 6.4 of the directory protocol. Each cut-off is a provider clock value, and a reading equal to a cut-off is refused. The provider checks the key and its cut-off when it verifies the envelope, and again in the atomic step that accepts, under that step's locks: for a grant in step 4 before the first byte, under the grant id lock (section 10.3), and for a lease in step 2 of accepting a lease, under the content id locks (section 10.4). The second check uses the clock reading that step acts on and what the provider knows of the key at that moment, so a rotation that the provider learns of while a grant or lease waits for its locks counts. A grant or lease that passed the first verification before the cut-off and reaches that step at or after it is refused with `wrong_signer`, as the first verification would refuse it at that reading. A delist page is checked against its cut-off only when the provider verifies it, and section 16.3 says why once is enough. The steps after the bytes of an upload verify do not check the grant cut-off again: the provider accepted the grant at step 4, and the completion deadline bounds the rest of the upload. After a rotation of the hub media key, derivations and publication records signed by the old key remain verifiable while its certificate validity holds and the verifier has learned no revocation of that key. Before the last certificate of a retired media key expires, the hub MUST renew its certificate or replace every derivation and publication record it still serves under that key with an equivalent record signed by a currently certified media key. Section 6.4 of the directory protocol says how a certificate of a retired key is renewed.

## 13. Time

All times are `u64` seconds since 1970-01-01 00:00:00 UTC, not counting leap seconds, as in Unix time.

Every time check allows a clock skew of 300 seconds:

- A time that should not lie in the future (the created at of a manifest or derivation, the issued at of a grant or lease) fails with `not_yet_valid` only if it is more than 300 seconds after the verifier's current time.
- A grant fails with `expired` only when the verifier's current time is at or after expires at plus 300 seconds.
- A manifest, and so each derivation of it, fails with `expired` only when the verifier's current time is at or after its expires at plus 300 seconds.
- A lease fails with `expired` only when the verifier's current time is at or after its issued at plus 3600 seconds plus 300 seconds, or at or after its retain until plus 300 seconds.
- A delist page fails with `expired` only when the verifier's current time is at or after its issued at plus 600 seconds plus 300 seconds.
- A provider keeps an object live until its provider clock is at or after the object's retain until plus 300 seconds.

Implementations MUST compute these bounds without overflow: a sum that would exceed the largest `u64` stays at the largest value.

The time floor. A viewer MUST durably keep a storage time floor equal to the largest current time used for checks under sections 8, 9.2 and 11 outside post verification, subject to the clock correction below. For those checks it uses the larger of system time and that floor. A check performed as part of posts section 11 uses the directory time floor specified there. Before acting on a check's result, persist the reading in the floor used for that check. Within checks using one floor, expiry remains in force while that floor is nondecreasing. When the floors differ, the two checks can reach an expiry deadline at different times. An app that uses one floor for both kinds of check removes that difference. Providers follow the same rule with the provider clock, and section 10.3 says which steps act on a reading. The reference implementation has a type for it, `TimeFloor`.

Why a floor and not a list of expired manifest ids. Expiry depends only on the manifest and the current time, so a current time that never goes back is enough. A list would have to hold the id of every story the viewer ever saw expire, forever, and would still not cover a story the viewer verified but never checked again before its clock went back. The floor is one number.

What the floor costs. A viewer whose clock jumped ahead keeps the later time after the clock is fixed, and hides stories early until real time catches up with the floor. The app SHOULD warn the user when its clock differs much from the time in the hub's responses. The app MAY lower the floor to the system time when the user confirms that the system clock is now right. That gives up nothing for manifests that really expired, because their expiry is in the past of the corrected clock too. This holds for the floor of this section only. The floor a verifier uses for the key directory never goes down (directory section 1), because a lower floor would let a directory answer or hub key certificate that the verifier already found expired count again. An app that keeps one floor for both does not lower it. Post verification takes its time from the directory floor alone (posts section 11), so lowering the floor of this section never changes it.

What the floor does not do. It does not correct a clock that is behind. A viewer whose clock is behind shows a story longer until it has observed the expiry once (section 4, "Clocks"). A viewer that loses its stored floor, for example after a reinstall, starts again from its system time.

The largest `u64` means no end only for a manifest's expires at and a lease's retain until. Grant expiry and delivery deadlines use the saturated bounds above. A time that means no end never passes, also when the current time is the largest `u64`, where the saturated sum alone would let it pass. Implementations MUST test for it before they compare. So a grant whose expires at is the largest `u64` expires when the current time reaches the largest `u64`. A provider's upload hold always ends: its end, the provider clock plus 21600 seconds, saturates at the largest `u64` minus 1, so a hold never takes the no-end value of a lease.

Clocks SHOULD be kept in sync, for example with NTP. Effects of a wrong clock:

- A provider whose clock is behind accepts grants longer than intended. It still accepts each grant only once, because it keeps each grant record until its provider clock reaches expires at plus 300 seconds, and that clock never goes back (section 10.3). A grant only ever lets through bytes the hub approved, so the harm is small.
- A provider whose clock is ahead rejects valid grants. The app asks for a new grant and fails again until the clock is fixed.
- A viewer whose clock is more than 300 seconds behind rejects new manifests and derivations until real time catches up. The app SHOULD warn the user when its clock differs much from the time in the hub's responses.
- A viewer whose clock is ahead hides stories early, by as much as its clock is ahead minus 300 seconds. Manifests without an expiry time and their derivations are not affected.
- A viewer whose clock is behind shows a story longer, by as much as its clock is behind plus 300 seconds. The hub stops listing the story at its expiry time by the hub's clock, so a viewer that asks the hub again no longer finds it. A viewer whose clock goes back after it has seen a story expire does not show it again, because of its time floor.
- A creator whose clock is behind the hub's by 300 seconds or more cannot post stories: the hub finds every story manifest too old to publish (section 8). One whose clock is ahead by more than 300 seconds cannot post at all, because the hub refuses the manifest as `not_yet_valid`.
- A provider whose clock is ahead deletes objects early. Its provider clock never goes back, so a jump forward deletes them for good, except those that a provider in the hub's own process keeps (section 10.4). A provider whose clock is behind keeps objects longer.

## 14. Limits

A parser MUST check each limit as soon as it has read the value the limit applies to, before it reads or allocates for what follows.

| Item                              | Limit                     |
|-----------------------------------|---------------------------|
| envelope length                   | 540672 bytes (528 KiB)    |
| payload length                    | 1 to 524288 bytes (512 KiB) |
| objects in a manifest             | 1 to 64                   |
| objects in a derivation           | 1 to 2048                 |
| locations per object              | 0 to 4                    |
| extensions per list               | 0 to 8                    |
| extension value                   | 0 to 1024 bytes           |
| extension list of an upload grant | at most 2252 bytes, count byte, types and lengths included (section 10.1) |
| object size, original or unknown role | 1 byte to 4 GiB       |
| object size, rendition            | 1 byte to 1 GiB           |
| object size, preview              | 1 byte to 64 KiB          |
| object size, HLS playlist         | 1 byte to 1 MiB           |
| object size, HLS segment          | 1 byte to 32 MiB          |
| grant lifetime                    | 1 to 3600 seconds         |
| manifest lifetime, created at to expires at | 1 to 86400 seconds, or never |
| objects in a lease                | 1 to 2048                 |
| lease delivery window             | 3600 seconds after issued at |
| upload hold                       | 21600 seconds             |
| upload completion deadline        | the grant's expires at plus 300 seconds |
| age of a story the hub publishes  | below 300 seconds after created at, by the hub's clock |
| states in a lease acknowledgement | 1 to 2048, the lease's object count |
| content ids in a delist page      | 0 to 1024                 |
| age of a delist page              | 600 seconds after issued at |
| clock skew                        | 300 seconds               |
| base URL in a connection statement | 1 to 255 bytes            |
| age of a connection statement     | 3600 seconds after issued at |

Everything else in the formats has a fixed length. The upload hold, the completion deadline and the age of a story are not parser limits. Sections 10.3, 10.4 and 8 use them.

## 15. Versioning and extension

Versions live in two places:

- The envelope version, byte 4, covers the envelope layout, the list of structure types, the context strings and the allowed signature parameter sets. The context strings contain `v1`.
- Each payload starts with its own version byte, which covers the layout of that structure.

An implementation MUST reject an envelope or payload version it does not know, with `unknown_version`. Versions do not negotiate: there is no field that lets a message ask for an older or weaker rule.

Unknown values inside a known version:

- Unknown media types and roles: keep them, and viewers skip the object (section 7).
- Unknown optional extensions (odd type): keep them.
- Unknown critical extensions (even type): reject the structure with `unknown_critical_extension`.
- Unknown structure types: a verifier only ever asks for a type it knows, so an envelope of an unknown type fails with `wrong_structure_type`.

Adding algorithms:

- A new hash algorithm gets a new algorithm byte in the content id. Its digest may have another length, so it comes with new payload versions. Older parsers reject it with `unsupported_algorithm` or `unknown_version`, and never misread it.
- A new signature algorithm or parameter set gets a new tag in the `ws-crypto` encoding and is allowed by a new revision of this document, per signer. Older verifiers reject it with `unsupported_algorithm`.
- A verifier decides which algorithms it accepts from its own code and configuration, never from the message. So an attacker cannot downgrade a verifier to a weaker algorithm.

## 16. Delisting

The hub can delist any content id, for example after a scan or a legal request. Delisting is a decision of the hub, enforced by the hub and by honest providers. It is not a cryptographic revocation: a delisted object still matches its content id.

When the hub delists a content id:

- The hub MUST NOT issue grants for it.
- The hub MUST tell viewers that the object is delisted wherever it serves a manifest or derivation that lists it, as section 7.2 of the HTTP binding says. It MAY stop serving the whole post.
- The hub's own hosted provider MUST stop serving the object and SHOULD delete it, whatever its leases.
- The hub SHOULD tell every provider listed as a location, through the delist pages of section 16.2. A provider run by Whitespace MUST then stop serving the object. A provider run by someone else SHOULD stop serving it. The hub cannot force that provider, but it can stop listing it as a location and refuse it future grants.

A provider applies a delisting only from a delist page it has verified by section 16.2, or, for the hub's own hosted provider, from inside the hub. It MUST NOT apply a delisting from anything else, such as a page that failed verification, an error answer or a request that no signature covers.

A provider records a delisting in one atomic step under the lock of the content id: it puts the content id on its delist list and detaches the attached generation (section 10.4). Step 2 of an upload checks the delist list under the same lock (section 10.3), so a delisting and step 2 are ordered against each other, also for a completed record handled on restart.

A viewer's app MUST NOT display a delisted object, even if it holds a verified copy, and MUST delete cached copies once it learns of the delisting.

What remains: anyone who knows the content id can still fetch the object from a provider that ignores the delisting. This protocol cannot prevent that.

Version 1 has no relisting: an entry, once in a provider's list, stays, and a provider keeps each content id on its delist list for good and never stores those bytes again.

### 16.1 Decision: the hub signs each delist page

The hub keeps a delist list for each provider and hands it out in pages, which the provider fetches (HTTP binding, section 7.1). Each page is a signed structure of type 5, signed by the hub grant key.

Why:

- A delisting makes a provider delete an object for good, for every viewer. Without a signature, anyone who can change the traffic between the hub and a provider could delete any object there, or hide delistings. The plan's rule is that no security property depends on TLS.
- Providers already hold the hub grant key, check it for every grant and lease, and trust it for what they store and for how long. A key that can make a provider store any bytes is the natural key to make it stop serving them.
- One signature covers a page of up to 1024 delistings.
- The page names the provider and the cursor it answers, so it cannot be replayed to another provider or as the answer to another request, and its issued at bounds how long a replayed page can pass for a fresh one (section 16.3).

Rejected alternatives:

- Authenticating the list by TLS alone. It breaks the plan's rule, and a provider is exactly the party that may sit behind proxies its operator does not control.
- Pages that are advisory, which a provider's operator confirms by hand. A `ws-node` would then act on no delisting without its operator, and the plan expects content to come down within an hour of an order (plan, "Illegal content").
- A signature per delisting. Each content id would carry a 3310-byte signature, and a provider would still need a signed cursor to know that it has seen every entry.
- A separate hub delisting key. It would add a third hub key to the directory and to rotation. The hub delists around the clock, after scans, so that key would be online on the same servers as the grant key and fall with the same breach.
- A signed append-only log with a signed head, as in certificate transparency, which would also let providers detect a hub that shows them different lists. It needs a Merkle tree and proofs. The hub is trusted for delisting (section 3), and a hub that withholds an entry from one provider gains nothing that withholding the whole page would not give it.

### 16.2 Layout

Structure type 5, signed by the hub grant key. The payload is 60 bytes, then 33 bytes per content id, then the extension list.

| Field       | Type        | Rule                                           |
|-------------|-------------|------------------------------------------------|
| version     | `u8`        | 1                                              |
| provider    | `bytes[32]` | provider id of the only provider the page is for |
| after       | `u64`       | the cursor the page answers                    |
| next        | `u64`       | the cursor to ask with next: the sequence number of the last entry on the page, or after for an empty page |
| issued at   | `u64`       | seconds since the Unix epoch, hub clock        |
| more        | `u8`        | 1 if more entries follow this page, 0 otherwise |
| count       | `u16`       | 0 to 1024                                      |
| content ids | `bytes[33]` each | the delisted content ids, in the order of their sequence numbers, no content id twice |
| extensions  | extension list | section 6.6                                 |

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. More other than 0 or 1: `malformed`.
3. Count above 1024: `over_limit`.
4. Count 0 with more set: `malformed`.
5. Count 0 and next other than after, or count above 0 and next below after plus count: `malformed`. Each entry on a page has its own sequence number above after, and next is the last of them, so a page with entries moves the cursor on by at least their number, and an empty page leaves it where it was. A sum above the largest `u64` counts as above every next.
6. Each content id: an algorithm byte other than `0x01` gives `unsupported_algorithm`, and a content id equal to an earlier one gives `malformed`.
7. The extension list, then no trailing bytes.

Size. The largest page, with 1024 content ids and the largest extension list, has a payload of 60 + 1024 × 33 + 8225 = 42077 bytes, far below the payload limit of 524288 bytes, and an envelope of 42 + 42077 + 3310 = 45429 bytes. The page size is set by how much one answer should carry, not by the envelope.

Checks after parsing. The verifier is a provider that knows its own provider id and the cursor it asked with:

1. Provider differs from the verifier's own provider id: `wrong_provider`.
2. After differs from the cursor the provider asked with: `cursor_mismatch`.
3. Current time plus 300 seconds is before issued at: `not_yet_valid`.
4. Current time is at or after issued at plus 600 seconds plus 300 seconds: `expired`.

So a provider accepts a page while `issued_at - 300 <= now < issued_at + 900`. The current time is the provider clock (section 10.3).

What the hub does:

- It keeps a list for each provider: every content id it delisted for which it issued a grant to that provider, sent that provider a lease, or saw that provider as a location of an entry it serves. Each entry has a sequence number in that list, which only grows. A sequence number MUST never be reused for a different entry. After data loss, the hub MUST restore the original entries and their sequence numbers before it answers that provider's cursors again (HTTP binding, section 7.1).
- It MUST make entries visible in sequence order, and MUST answer a cursor with the first entries after it, without skipping any. So two pages that answer the same cursor at different times agree on every entry the earlier one lists. It answers only cursor 0 and the sequence numbers of entries of the list (HTTP binding, section 7.1).
- It sets issued at to its clock when it signs. It MAY answer the same request with the same signed page for up to 60 seconds, so that a burst of requests costs one signature.

### 16.3 What a provider does with a page

A provider applies the content ids of a page only after the page verified by section 6.2, with the hub grant key, and passed the checks of section 16.2 against its own request. It records each delisting as above, stores next durably only after every delisting of the page is durable, and asks again with next. Section 7.1 of the HTTP binding gives the requests.

Replayed pages. An attacker who recorded earlier pages can send one again in place of the hub's answer. A page that verifies names this provider and answers this provider's cursor, so it is an earlier answer to the same request. The hub only appends entries, in sequence order, so an earlier answer lists the first entries of a fresh answer, or nothing. The provider records true delistings, stores an earlier next than a fresh page would give, and asks again. The attacker gains delay, which blocking the request gives it as well.

Decision: a provider refuses a page older than 600 seconds plus the skew, with `expired`, and asks again. Why 600 seconds:

- A provider asks at least every 300 seconds (HTTP binding, section 7.1), and the hub may reuse a page for 60 seconds. Ten minutes is two poll intervals, so a page fetched on time is not refused for its age, also after a retry.
- It bounds how long a replayed page passes for the hub's current answer to ten minutes plus the skew. A replay can verify before the provider clock reaches `issued_at + 900`; a provider clock that lags the hub extends the elapsed replay window by the amount it lags. After that the provider sees that it gets no fresh page, instead of believing that nothing was delisted.

Rejected alternatives: no age bound, which lets a replayed empty page keep a provider quiet forever without it noticing; and a bound of a minute or less, which would make the hub sign a new page for nearly every request and refuse pages that a slow link delivered late.

A provider that has verified no fresh page for 1800 seconds by its provider clock SHOULD alert its operator, and keeps asking. Why 1800 seconds: six poll intervals ride out a restart of the hub or a short outage without false alarms, and it leaves the operator half of the hour within which the plan expects content to come down after an order.

Retired keys. A provider refuses pages signed by a retired hub grant key at or after T plus 900 seconds by its provider clock, where T is the key's retirement time (section 12): the longest that a page signed just before T stays fresh, the age bound plus the skew. A page signed by the retired key and verified at or after the cut-off fails with `wrong_signer`. It is the rule of leases, whose cut-off is their delivery window plus the skew. The provider checks the cut-off when it verifies the page and not again for each content id. It records the delistings of a page right after it verified it, and a delisting that reaches its atomic step just after the cut-off is one that the old key could have signed seconds before it.

## 17. Expiry

A story is a manifest with an expiry time (section 8). Expiry ends that manifest as a reference to its objects. It does not end the objects themselves: the same content id can also be listed by a post, a highlight or another story, and stays as long as one of them needs it.

### 17.1 What expiry promises and what it cannot

When the viewer's app, the hub and the provider follow this document, with the expiry time of the manifest as the latest moment; the story itself ends earlier, by the stories protocol (`docs/protocol/stories.md`, section 8):

- The viewer's app stops showing the story at its expiry time plus at most the clock skew, and deletes its cached copies, unless another manifest that has not expired lists the same objects.
- The hub stops listing the story at its expiry time, refuses access to it except through the archive (section 17.3), and deletes the preview and renditions it holds for it, unless another live reference uses the same bytes.
- Each provider deletes each object of the story once no lease and no upload hold keeps it. For a story that nothing else keeps, the provider stops serving the object when its provider clock reaches the later of the story's expiry time and the upload hold's end, plus 300 seconds. It deletes the bytes within one hour of that point, but for what the hub's own provider keeps without serving it (section 10.4). The upload hold ends at most 21600 seconds after the end of the grant's validity (section 10.3) and can outlast a story with a shorter signed lifetime.
- The hub cannot make the viewer's app show the story longer. The creator signs the expiry time, and the viewer's time floor keeps an expired story expired.
- The hub publishes a story whose manifest has an expires at of created at plus 86400 seconds with more than 86100 seconds left by its clock, 24 hours minus the 300-second age bound of section 8. The format allows a shorter signed lifetime, and such a story has that much less.

What expiry cannot promise:

- Anyone who saw a story can have kept a copy: a screenshot, a screen recording, or the bytes an app that ignores this document cached.
- A provider that ignores this document can keep the bytes and serve them to anyone who knows the content ids. Every viewer of a story learned its content ids from its manifest.
- The hub, or anyone who holds the hub grant key, can keep objects on providers longer with leases. A provider cannot check a lease against the creator's manifest.
- A provider's backups can hold the bytes after it deleted them.

The app says this plainly the first time someone posts a story. Expiry means: apps that follow this document stop showing the story, and providers that follow it delete what nothing else keeps. It does not mean that no copy exists.

### 17.2 Who checks what

| Party    | Checks | By which clock |
|----------|--------|----------------|
| viewer   | the manifest's expiry, with every verification and again before each display; each derivation against a manifest that has not expired (sections 8, 9.2, 11) | its own, with the skew, through its storage time floor (section 13), or inside post verification through its directory time floor (posts section 11) |
| hub      | refuses to publish an expired story, and one whose created at is 300 seconds or more in the past; stops listing it and serving its manifest and derivations at its expiry time; deletes the preview and renditions it held for it; signs no derivation for it after that time; sends no lease past that time, except those of section 17.3 | its own, without the skew |
| provider | never sees manifests; accepts leases and answers whether it holds each object (sections 10.4, 10.5); for an object with a finite retain until, stops serving it when the provider clock reaches its retain until plus 300 seconds, and deletes the bytes within one hour of that point | its provider clock, with the skew |

The skew is for a verifier whose clock differs from the signer's. The hub decides by its own clock and applies no skew in its own favour, so it stops listing a story exactly at the expiry time.

### 17.3 Keeping a story

The plan names three things that keep a story's reference alive. Each maps onto a lease with its own end and its own reference.

| Keeps the story | The creator's statement | Lease | Access rule in the plan |
|-----------------|-------------------------|-------|-------------------------|
| a highlight | a new manifest without an expiry time, for the same originals, signed by the creator's device key | no end, or an end the hub renews while it keeps the highlight; reference: the new manifest | public |
| the private archive | the archive setting, sent as a signed request (identity section 10) | an end the hub sets and renews; reference: the story's manifest | the creator only |
| a collaboration record | the manifest of the draft the other side approved, without an expiry time and for the same originals, signed by the creator's device key | an end the hub sets and renews; reference: the draft's manifest | the two sides of the collaboration |

A highlight is an ordinary post. The hub publishes its manifest through the publish gate of section 8, can sign derivations for it, and those may list the same derived bytes as the story's. Nothing in this protocol differs from a post.

The archive keeps the story's own manifest, expired. It does not get a new manifest without an expiry time, because such a manifest would verify forever: a hub could serve it as a post, and every viewer would show it. An expired manifest verifies only as a retained copy (section 8), which no feed and no derivation accepts. The creator's app verifies it that way and shows it only in the archive. Its lease lists the originals only. Renditions, HLS and previews end with the story.

A collaboration record keeps the draft the other side approved (collaborations section 10), and not the story that ran. That side has days to answer, so the manifest of the draft has no expiry time. It verifies for as long as anybody has it, and the hub gives it to the two sides alone. The stories protocol refuses it in a published story. The hub keeps the draft for 191 days after the story ran, or for 60 days after the last day of the part if it did not run, and its lease lists the originals.

The hub SHOULD give archive and collaboration leases an end, such as 30 days, and renew them while the archive setting or the record needs them. Version 1 has no statement that ends a lease early (section 20). A lease without an end would keep the bytes after the creator turns the archive off.

What version 1 does for the access rules:

- Highlight: public, as the plan says. Nothing is missing.
- Archive and collaboration record: the hub serves the retained manifest only to the creator, and the draft with its manifest only to the two sides of the collaboration, after it has authenticated the request (identity section 10). That is all. A provider serves each object it holds to anyone who asks for its content id, and every viewer of the story learned the content ids. So while an archive or collaboration lease keeps the bytes, anyone who saw the story and kept its manifest can fetch them from a provider that follows this document.

So the plan's rule "readable only by the creator", and "readable only by the members of that collaboration's project", is not met against former viewers. Version 1 states the gap and does not try to close it with a partial scheme. Closing it needs one of these, each a later revision:

- A retained copy the viewers never saw. When the story expires, the creator's app uploads the originals again, encrypted with a key only the creator holds, or for a record also the other side. The encrypted copy has a new content id that no viewer knows, and the story's own objects expire as usual. This needs encryption of stored media.
- Signed download authorisation: after the story's expiry time, a provider serves the objects only to a request the hub or the creator authorised. This needs a provider to know which objects are private, which leases cannot express today.
- An archive kept only on the creator's phone. This needs nothing from the protocol, and a collaboration record would still need one of the two above.

Until one of these exists, the archive and collaboration records keep bytes that former viewers can fetch.

### 17.4 Collaborations

The plan asks the platform to check that a published story shows what the other side approved. The manifest gives this for the photo or the video, by content hash, and this version adds nothing for it.

The other side approves a draft: a signed story whose manifest has no expiry time (collaborations section 10). When the part runs, the creator signs another story, with a manifest of its own that expires, so neither the story id nor the manifest id is the draft's. The block of each names its original by the content id. The hub compares the two blocks, and with them what no manifest covers: the text, the words, the language, the paid-partnership label and the mentioned account. A text story is compared in the same way. That side can check the story against the draft itself, apart from the mention, for as long as the story stands.

For a post, the creator signs the text and the label in the post, and the other side approves the post by its post id (posts protocol, section 13).

### 17.5 Threats to expiry

| Attack | By | Result |
|--------|----|--------|
| keep the bytes after every lease ended | a malicious or lazy provider | named. The conformance suite checks deletion on providers that claim to follow this document. The hub can stop listing such a provider as a location and refuse it grants and leases. |
| delete the bytes early | a provider, also by a clock that runs ahead | named. Viewers see a failed fetch and fall back to the hub's preview, as for any lost object. |
| keep a copy | a viewer | named, section 17.1. |
| show a story after its expiry time to viewers that follow this document | the hub, or a network attacker that replays it | prevented, by the viewer's clock. The creator signs the expiry time, derivations end with their manifest, and a retained copy verifies only as such. |
| show an expired story again after the viewer's clock went back | the hub, or a network attacker that replays it | prevented once the viewer has seen the story expire: its time floor never goes back (section 13). Named for a viewer whose clock was behind before it saw the expiry, or that lost its floor (section 4, "Clocks"). |
| publish a story with little of its 24 hours left | the hub, or a slow publication | prevented. The hub refuses a story whose created at is 300 seconds or more in the past, so a published story whose manifest has an expires at of created at plus 86400 seconds is listed for more than 23 hours and 55 minutes. A creator can sign a shorter lifetime, and the story then has that much less. |
| make the hub publish a post whose bytes a provider has deleted | a race with retention cleanup | prevented for providers that follow this document. A provider reports each object present or absent in the step that applies the lease (section 10.5). Named for a provider that answers falsely, or a network attacker that changes the unsigned answer: the result is a lost object, as when a provider deletes it later. |
| keep a story's bytes alive by uploading late | a grant holder | prevented. An upload must complete before its grant's validity ends, so its upload hold starts no later (section 10.3). |
| change a story's expiry time | anyone but the creator | prevented by the creator's signature. |
| give a story a life longer than 24 hours | the creator | prevented by the limit of section 8. |
| keep a story's bytes on providers after it expired, without the creator | the hub, or anyone who holds the hub grant key | named, and detectable by audit. Each lease names its reference, so anyone who holds the leases and the manifests can see a story's lease that outlives the story. Only the archive or a collaboration record explains such a lease. The creator signed the draft's manifest that the lease of a record names. The hub's record of the archive is not signed by the creator in this version. Providers cannot check it. |
| keep bytes longer by replaying an old lease | a network attacker | prevented. A lease raises a time to no later than the hub signed, and is refused after its delivery window. |
| make bytes go early by dropping or delaying leases | a network attacker, or a hub that withholds them | A lost initial lease prevents publication until the provider acknowledges the objects present. The hub should send renewals at least a day before the old lease ends. If a finite lease ends without a successful renewal, the object becomes unavailable unless another hold keeps it. |
| shorten how long bytes live through retention | anyone, the hub included | prevented for retention: no lease, upload or message moves a retain until earlier. The exception is delisting: a provider stops serving a delisted object and may delete it whatever its leases say (sections 10.4 and 16), and the end of an account's own holds after a deletion or a moderator's removal, which never shortens another account's (section 10.4). |
| read an archived story or a collaboration record | anyone who saw the story | not prevented in this version, section 17.3. |

## 18. Error codes

Implementations report failures with these codes. The test vectors use them. An implementation MUST agree with the vectors on whether each case is accepted. It SHOULD report the same code, which it does if it performs the checks in the order this document gives.

| Code                         | Meaning                                                   |
|------------------------------|-----------------------------------------------------------|
| `malformed`                  | the bytes break the format: truncated, trailing bytes, bad magic, a forbidden zero, a duplicate, wrong order, or a value the rules forbid |
| `over_limit`                 | a length, count, size or lifetime above its limit         |
| `unknown_version`            | an envelope or payload version the implementation does not know |
| `unknown_critical_extension` | a critical extension of unknown type                      |
| `unsupported_algorithm`      | a hash algorithm, signature algorithm or key parameter set this version does not allow |
| `unknown_media_type`         | a grant with a media type the implementation does not know |
| `wrong_structure_type`       | the envelope holds another structure type than expected   |
| `wrong_signer`               | the envelope names another key than the expected one      |
| `bad_signature`              | the signature does not verify                             |
| `not_yet_valid`              | a time lies more than the allowed skew in the future      |
| `expired`                    | a grant or a manifest has expired, a derivation's manifest has expired, a lease's delivery window or retain until has passed, or a delist page is older than its age bound, each after the allowed skew; a connection statement is older than 3,600 seconds or not strictly newer than the last accepted (no skew); or, for the hub, a story is too old to publish (section 8) |
| `wrong_provider`             | a grant, a lease or a delist page names another provider  |
| `wrong_account`              | a connection statement names another account than the verifier expects |
| `wrong_audience`             | a connection statement names another hub root key id than the verifier's own |
| `manifest_mismatch`          | a derivation names another manifest                       |
| `unknown_source`             | a derivation's source is not an original of its manifest  |
| `lease_mismatch`             | a lease acknowledgement names another lease, or has another number of states than the lease has objects |
| `cursor_mismatch`            | a delist page answers another cursor than the one the provider asked with |
| `size_mismatch`              | object bytes of another size than declared                |
| `hash_mismatch`              | object bytes with another hash than declared              |

A provider also refuses requests for reasons outside format verification. It reports these codes, with the step that gives each. The test vectors do not cover them. The HTTP binding maps provider HTTP refusals to statuses and identifies verification results that are never sent over HTTP (its section 9).

| Code                    | Given by                                                  |
|-------------------------|-----------------------------------------------------------|
| `grant_in_use`          | step 4 before the first byte (section 10.3): a record, reserved or completed, exists for the grant id |
| `reservation_lost`      | while setting up staging before the first byte or in step 1 after the bytes verify (section 10.3): no reserved record holds this upload's upload id |
| `delisted`              | step 3 before the first byte, or step 2 after the bytes verify (section 10.3): the content id is on the delist list |
| `not_found`             | a download: no live object that is not delisted has a storage generation attached under the content id (sections 10.4, 11) |
| `storage_full`          | step 2 of accepting a lease (section 10.4): the lease would give its account new holds over the provider's byte limit for that account |
| `account_not_served`    | step 4 before the first byte or step 2 after the bytes verify (section 10.3), or accepting a lease, before or in step 2 (section 10.4): the provider does not store for the account, or ended it (HTTP binding, sections 9 and 13) |
| `range_not_satisfiable` | a download: the requested byte range is empty or reaches past the end of the object. Over HTTP, a range that ends past the end is first shortened, so only a range that starts at or after the end, or a suffix range of 0 bytes at a provider that implements suffix ranges, gives this code. A `HEAD` request never gives it, and a `GET` gives it only after the provider has found the object servable (HTTP binding, section 8.2) |

## 19. Test vectors

The file `crates/ws-protocol/tests/vectors/storage-v1.json` holds machine-readable test vectors. The vectors decide when this document and the reference implementation disagree. The reference implementation's tests check every vector on each change, and regenerate the file to check that it is up to date.

The file is JSON with these members:

- `keys`: the signing keys, by name. Each has its `algorithm`, the 32-byte FIPS 204 key generation `seed`, the encoded `verifying_key` (tag byte included, section 6.2) and its `key_id`. An implementation can use the verifying keys directly, or derive them from the seeds with FIPS 204 `ML-DSA.KeyGen_internal` to test its own key handling.
- `content_ids`: inputs and their content ids in text form, plus text forms that MUST fail with the given code. An input is named by `input_pattern_len`: the byte string of that length whose byte `i` is `i mod 251`.
- `objects`: an input of `data_pattern_len` bytes in the same pattern, an expected content id and size, and the outcome of verifying the input against them.
- `envelopes`: the main cases. Each case has:
  - `envelope`: the envelope bytes in hex. If `pad_with_zeros_to_len` is present, append zero bytes until the input has that length.
  - `verify_as`: the structure type to verify as: `media-manifest`, `upload-grant`, `derivation` or `lease`, or `retained-media-manifest` for a manifest verified as a retained copy, without the expiry check (section 8).
  - `key`: the name of the expected signer's key in `keys`.
  - `now`: the current time to use.
  - `provider`, for grants and leases: the name of the key whose key id is the verifying provider's own id.
  - `manifest`, for derivations: the name of the envelope case that holds the manifest to check against. That case is valid at its own `now`. Verify the manifest at that time, then the derivation at the derivation case's `now`.
  - `expected`: either `{"result": "error", "code": ...}`, or `{"result": "ok", "id": ..., "contents": ...}` with the content id of the envelope and every parsed field. Byte fields are hex, content ids are in text form, media types and roles are codes, and extensions are lists of `type` and `value`. An object entry that states a pixel size (section 7.4) has it as `pixel_size`, width before height. An `expires_at` or `retain_until` of never, the largest `u64`, is `null`, so that every number in the file fits in 53 bits.

- `lease_acknowledgements`: the cases of section 10.5. Each has the `acknowledgement` bytes in hex, the name of the envelope case of the `lease` it answers, and `expected`: either an error code, or `{"result": "ok", "contents": ..., "absent": ...}` with the parsed lease id, the states as `present` or `absent`, the extensions, and the content ids reported absent. Verify the named lease case at its own `now` with its own provider, then parse the acknowledgement and check it against that lease.

The cases for delist pages, structure type 5, are in the test vectors of the HTTP binding, `crates/ws-protocol/tests/vectors/storage-http-v1.json`, member `delist_pages`, because each needs the cursor of a request. They use the key `hub-grant` of this file. Section 12 of the HTTP binding describes them.

The cases for connection statements, structure type 6, are in `crates/ws-protocol/tests/vectors/connection-v1.json`. Each envelope case has the `envelope` in hex, the `key`, `account`, `hub_root` and `now` for verification, an optional `last_accepted`, and `expected`. The `connect_code` case has the base64url text, the `account`, `hub_root` and `now` for verification, and `expected`.

To test an implementation, run every case and compare the outcome with `expected`. The signatures were made in the deterministic mode of FIPS 204, with the context strings of section 6.5, so an implementation can also reproduce every envelope byte for byte from the seeds.

The command that regenerates the file is in its `regenerate` member:

```sh
WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test vectors
```

Regenerating is only for deliberate changes to the format. A change that alters the vectors is a change to the protocol, and this document changes with it.

## 20. Open questions

These are undecided. None of them blocks version 1 of the formats.

1. The HTTP API between app, hub and providers. Answered by the HTTP binding, `docs/protocol/storage-http.md`. Its own open questions are in its section 14.
2. The key directory, section 12. Answered by the directory protocol, `docs/protocol/directory.md`, which pins root keys and leaves key transparency to a later version. For a story's manifest, the story's publication record carries the receipt time (stories protocol, section 6.2). For a manifest that nothing names, a verifier refuses it if its signer is revoked (directory section 12). For the manifest of a post, the publication record of the posts protocol carries it (its section 12.4). The directory's own open questions are in its section 18.
3. A signed delisting notice from the hub, so that `ws-node` can act on delisting without trusting the transport. Answered: the delist page of section 16, structure type 5, signed by the hub grant key. What stays open is relisting, question 2 of the HTTP binding's section 14.
4. Deleting a post, removing a highlight, and turning the archive off. A manifest without an expiry time has no revocation, and a lease cannot be ended early, apart from the ending of a deleted account, or of what a deleted manifest named, at a provider that does so (section 10.4). Ending a lease needs a hub-signed release that names the lease, which a provider acts on only if no other lease keeps the object. That changes the provider's state from one time per content id to one record per lease. The delivery window of section 10.4 already bounds how long a provider must remember a released lease to refuse a replay of it. If the hub gives these leases an end and stops renewing them at deletion, the last such lease ends at the greatest deadline of the applied leases. Other leases and upload holds can retain the same bytes, and provider skew and cleanup still apply.
5. Access control for retained stories. The archive and collaboration records do not meet the plan's access rules against former viewers, section 17.3. Encrypted retained copies, signed download authorisation or a phone-only archive close the gap.
6. Signed creator consent for archive leases. Today the hub's record of the archive setting explains such a lease, and an auditor has to trust it. A creator-signed statement that names the story and the reason would make every lease traceable to the creator.
7. Provider receipts. A provider could sign a receipt for each completed upload, and its lease acknowledgements, with its identity key, so that a lost object can be shown to be the provider's fault. The identity key signs connection statements (section 6.7); receipts would be its second use. Section 10.5 says why the acknowledgement of version 1 is not signed.
8. Derivations made by providers. Version 1 has only the hub sign derivations. If `ws-node` transcodes, the hub fetches and checks its output and signs. Whether providers should ever sign derived media themselves.
9. Spot checks of derivations. Whether the app should sometimes compare a rendition with the original to detect a hub that alters derived media.
10. Signed post metadata. The posts protocol, `docs/protocol/posts.md`, settles this for posts: the creator signs the text, the aspect ratio and alt text of each image, and the paid-partnership label in the post, Blurhash and dominant colour are hub data, and a preview is creator-signed when it is an entry in the creator's manifest (its section 10.4). The manifest stays as it is. For stories, the stories protocol settles it the same way: the creator signs the text card, the alt text and the label in the story (its section 7). A mention over an image, and how the other side approves a story, stay open there (its section 14).
11. Verified streaming. Whether a later version adds Bao outboard verification for large single objects, section 5.4.
12. Private media. Encryption of media for non-public posts is future work and changes the threat model.
13. Cargo-fuzz targets for the lease, derivation and delist page parsers, which this version only covers with property tests. The manifest and grant parsers have one.
14. The concrete limits. The numbers in section 14 are a first choice, made to fit the expected media, and need checking against real posts before version 1 is frozen. This includes the manifest lifetime of 24 hours, the lease delivery window and the upload hold of six hours.
