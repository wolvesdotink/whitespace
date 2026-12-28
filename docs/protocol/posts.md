# Whitespace posts protocol, version 1

Status: draft, 2026-12-12. The reference implementation is the `post` module of `crates/ws-protocol`.

This document defines what a post is on the wire: what the creator signs, how it is encoded, what the hub checks before it publishes it, the record the hub signs when it does, and how a viewer verifies a post together with that record and its media. It is written so that anyone can build a composer, a viewer or a hub from this text alone, under any licence, without our code.

It does not cover the HTTP API that moves posts between the app and the hub, feeds, comments, likes or stories. Stories have their own document, `docs/protocol/stories.md`, see section 14. The storage protocol, `docs/protocol/storage.md`, defines the media manifest that a post names, and the identity protocol, `docs/protocol/identity.md`, defines which device keys act for an account. This document reuses their conventions, envelope and error codes, and refers to their sections as "storage section N" and "identity section N".

## Contents

1. Conventions
2. Overview
3. Roles and trust
4. Threats
5. Identity of a post
6. Encoding and signatures
7. Post
8. Blocks
9. Text
10. Media
11. Verifying a post
12. Publishing
13. The paid-partnership label
14. Stories
15. Revocation and time
16. Limits
17. Versioning and extension
18. Error codes
19. Test vectors
20. Open questions

## 1. Conventions

The key words MUST, MUST NOT, SHOULD, SHOULD NOT and MAY have the meanings of storage section 1, and so do the other conventions there: unsigned big-endian integers, `bytes[n]`, lowercase hex, BLAKE3 with 256-bit output, and ML-DSA in pure mode with a context string. ASCII means the bytes of the given characters, with no terminator, as in identity section 1.

Also:

- UTF-8 is the encoding of RFC 3629. Valid UTF-8 has no overlong forms, no encoded surrogates and no code point above U+10FFFF.
- A grapheme cluster is an extended grapheme cluster of Unicode Standard Annex 29, found by its default algorithm (section 9.1).
- NFC is Normalization Form C of Unicode Standard Annex 15.
- The viewer is the app that shows a post. The composer is the part of the creator's app that makes and signs one.

## 2. Overview

A post is an ordered list of typed blocks. Version 1 has four block types: text, image, video and audio. The creator's device key signs the whole list in one envelope, together with the account, a creation time, the language of the text, the paid-partnership label, and the id of the media manifest when the post has media.

A post with images is made in these steps.

1. The composer crops each photo to one of the fixed aspect ratios, uploads it, and the hub checks and scans it, as storage section 2 describes.
2. The composer signs a media manifest that lists the photos as originals (storage section 8).
3. The composer signs the post. Each image block names one original of the manifest by content id. The post names the manifest by its manifest id.
4. The app sends both to the hub, and asks it to publish the post in a signed request. The hub verifies both, runs the publish gate of storage section 8 for the manifest, checks the rules of section 12, publishes the post, and signs a publication record for it with the hub media key (section 12.4).
5. A viewer gets the publication record, the post, the manifest and the derivations from the hub. It verifies the record, then the post, then the manifest against both, by section 11, and shows each image only through its block.

A post with a video or a recording is made the same way. The composer uploads a clean copy of the file and, for a video, a poster image; both are originals of the manifest, and the block names both. A recording may have a cover image in the same way. A viewer plays the HLS objects of a derivation that the hub signed for the original (storage section 9). The hub publishes these posts by the checks of section 12.1. The web app has a composer for them, behind a switch of its build.

A post with text only has no manifest. The composer signs it, the hub checks and publishes it and signs its record, and a viewer verifies both by section 11.

The signature binds the post and its media in one direction: the post names the manifest, and the manifest stays as the storage protocol defines it. Neither the hub nor a storage provider can change a block, reorder blocks, swap an image or attach another manifest without breaking a signature.

The publication record binds the hub's part: that it published this exact post id for this account, when it first received the post and its manifest, and when it published the post. Those times decide whether a post signed by a revoked key counts, and the order of feeds. The creator cannot sign them, because only the hub knows them.

## 3. Roles and trust

The roles are those of storage section 3 and identity section 3. What each is trusted for, as far as posts go:

### Creator

The account that publishes the post, through one of its device keys. A creator is trusted for one thing: the choice of the post's blocks, their order, its language, its label and its media. A post signed by a device key of an account means that the holder of that key chose exactly that post for that account.

### Hub

The central server. It stores posts, checks them before it publishes them, orders feeds, and can delist or delete any post. It is trusted for:

- availability: which posts it serves and to whom;
- the order of feeds, by the published rules of the plan;
- the receipt and publication times it signs in each publication record (section 12.4), which decide revocation (section 15) and the order of feeds;
- publishing a post, and signing its record, only when the post's account asked for it (section 12.1);
- derived media and display hints, as storage section 9 and section 10.4 say;
- recording deletions and delistings, and acting on them.

The hub is not trusted to change what a creator signed, to attribute a post to another account, or to add media to a post.

### Storage provider

Holds and serves the media. It never sees a post. It is untrusted for integrity, as storage section 3 says.

### Viewer

Trusts its own app and the key directory, and checks everything else.

## 4. Threats

This section states what each kind of attacker can and cannot do when every party follows this document. Where the protection rests on the key directory, it says so.

### A malicious hub

It cannot:

- change a block, the order of blocks, the language, the label, the account or the creation time of a post. The device key signs all of them.
- show a post as another account's. The account is signed, and a viewer checks that the signing key is a device key of that account (section 11), through the directory.
- attach other media to a post. The post names its manifest by manifest id, the content id of the exact manifest envelope (section 10).
- reuse a creator's manifest under another post. Only a post signed by a device key of the same account can name it, and a post of another account that names it fails with `wrong_account`.
- splice blocks from one post into another. Each post is one signature over all its blocks.
- move a publication record to another post or another account. The record names the exact post id, and a viewer checks that the post's signer is a device key of the account the record names (section 11).
- hide the paid-partnership label from a viewer that follows this document. The viewer reads the label from the signed post (section 13).
- show an original of the manifest that no block names, to a viewer that follows this document (section 10.3).

It can:

- withhold, delay, delist or delete any post, and order feeds against the published rules. Viewers cannot check the order of a feed. Withholding a post's publication record keeps every viewer from showing the post.
- serve a post the creator deleted, or one it delisted, again, with its publication record. This protocol has no signed deletion (section 5.3). A viewer cannot tell a deleted post from one that exists.
- sign a publication record with a later or earlier receipt or publication time than the true one. The publication time decides the place of a post in feeds. The receipt time decides whether a post signed by a revoked key still counts (section 15), so a hub that dates a receipt back can make a thief's post count. Signing the times binds the hub to them, so a viewer that keeps a record can show what the hub stated, but nothing can check that the times are true.
- sign a publication record for a post its account did not ask to publish, for example a draft sent for an organisation's approval, against the rule of section 12.1. The post's signature shows what the creator signed, and the record shows that the hub published it, not that the creator asked for that.
- show misleading display hints, such as a wrong blurhash or dominant colour, until the viewer has the verified image (section 10.4). It can sign derivations that do not show the original faithfully, as storage section 4 says.
- show the name of an organisation next to the label that the creator did not intend, because that name is hub data (section 13).
- impersonate a creator if it can add a device key to that creator's account in the directory. Storage section 12 lists what the directory must do to prevent this.

### A malicious storage provider

It holds media only. Everything storage section 4 says holds. It cannot change a post, which never passes through it. Every object a viewer shows is checked against the content id of its own signed entry: an original against the entry its block names in the creator's manifest, and a rendition against its entry in a hub-signed derivation of that original, which the viewer verifies by storage section 9 against the post's exact manifest (section 10.3). A provider can still withhold objects, and a viewer then withholds the block or the post (section 10.3).

### A compromised device key

Whoever holds a stolen device key can sign posts for the account until the hub records a revocation of the key (identity section 9). They cannot:

- make their posts count after the revocation. The hub refuses a post it receives at or after the revocation time R, and a viewer counts a post only if the receipt time in its publication record, signed by the hub media key, is before R (section 15).
- make a post count by dating it back. The creation time is the signer's claim. What decides is the receipt time in the publication record, which only the hub can sign.

A stolen device key cannot edit an existing post and can delete one through the hub only while the key is active and authorized for deletion.

### A network attacker

It cannot change a post, its manifest or its publication record without detection, and cannot forge any of them. It cannot make a viewer show a post the hub has not published, such as a captured collaboration draft, because a viewer shows a post only with a publication record signed by the hub media key that names its exact post id. A network attacker cannot alter a record's times, but can choose which previously signed record to replay if eligible media keys signed conflicting records for the same post id. It can block, delay or replay posts and records, as for any signed structure. A replayed post with its record is the post the creator signed, with the times a hub media key signed (section 12.5).

### What this design does not protect

- Freshness. A post and its record have no expiry time. A replay can still verify after deletion or delisting while the record's media key remains eligible and the current key-standing checks pass. Version 1 supplies no signed deletion notice. Deletion and delisting are enforced by the hub, not by cryptography.
- The order of feeds, and the truth of the times the hub signs.
- That the creator asked for a post to be published. The hub checks a signed request (section 12.1), but the request is not passed on, so a viewer relies on the hub for it.
- Faithful derived media and honest display hints.
- Creator authenticity against a hub that controls the directory without the safeguards of storage section 12.
- Confidentiality. Posts are public in this version.

## 5. Identity of a post

### 5.1 Decision: the post id is the content id of the envelope

The post id is the content id (storage section 5.1) of the whole post envelope, signature included. Comments, likes, collaboration records and links name a post by this id.

Why:

- The id names exact bytes. Whoever holds a post and an id can check that they belong together, without the hub.
- It matches the manifest id of storage section 8, and the same code computes both.
- The hub cannot mint a second id for a post. Signing the same post twice gives two envelopes with two ids, because hedged signatures differ, but only the holder of the device key can sign. ML-DSA is designed to be strongly unforgeable, so nobody else can turn one valid signature into another for the same message.

Cost: a post id is 33 bytes, 66 characters in text form. The hub MAY give a post a shorter alias for links, as long as it resolves to one post id and never to another one later.

Rejected alternatives:

- An id the hub assigns. The hub could point an id at another post, and every reference to a post would rest on the hub's records. Making the id safe would mean signing it, so the creator would need the id before signing, and the hub would have to hand ids out first, as it does for accounts (identity section 5).
- The hash of the signed part without the signature. It would give one id for every signature of the same post. Then the id would not name one byte string, and the hub could store one envelope and serve another under the same id. The storage protocol names manifests by the whole envelope, and posts follow it.

### 5.2 Decision: version 1 has no edits

A post never changes. "The same post" means the same post id, so the same bytes. To change a post, the creator deletes it and publishes a new one, which gets a new id.

Why:

- Comments, likes and an organisation's approval refer to what a post said. With edits, a comment could end up under text it never answered, and an organisation could see its approved post change after payment.
- An edit needs rules this version does not have yet: which key may sign it, what happens to a post edited by a key that is later revoked, and how a viewer learns of the latest version without trusting the hub to serve it.

How a later version adds edits: a post of the same account that names the post id it replaces, in a new field, with a critical extension or a new payload version so that an older viewer never shows the new post as unrelated to the old one. A viewer can then check the chain of versions. The hub decides which version it serves, as it decides availability now.

Rejected alternative: edits that the hub applies to its own copy, outside the signature. Then the signature would no longer say what the post says.

### 5.3 Decision: deletion is a signed request to the hub, not a signed statement

The hub deletes a post when a device of the account asks for it in a signed request (identity section 10). The signed deletion request binds the target post id, in its path, query or body, all of which the signature covers. The hub acts on it only after the request passes the acceptance step of identity section 11, which refuses a replay and a request from a revoked key, and after it checks that the post's publication record names the account the request acts for. The request proves to the hub who asked. It is not a statement other parties can check, and the hub does not pass it on. Version 1 defines no deletion structure. The hub never publishes a deleted post id again (section 12.1).

A post of an organisation (section 20 of the identity protocol) is deleted for the organisation by a member who is at least an editor when the hub deletes it. They sign the request with their own device key and name the organisation in its query. Who published the post has no further right to it: without that role they cannot delete it.

A deletion statement that viewers and caches could verify would need:

- a structure type and context of its own. Type code 35 and the context `whitespace/posts/v1/post-deletion` are reserved for it (section 6.2);
- the account, the post id and a signed-at time, signed by a device key of the account;
- the receipt time rule of section 15, so that a thief cannot date a deletion back;
- a rule for who may delete: any device key of the account, or only the root key. A stolen device key that may delete could wipe the account's posts, and a deletion cannot be undone the way a revocation is followed by a new certificate.

That last question has no good answer yet, see section 20. The media of a deleted post is a matter of storage section 20, question 4: its manifest has no expiry time, and version 1 of the storage protocol cannot end its leases early.

A hub may also withhold a post that a moderator decided is no longer shown. It then answers for the post as for a deleted one wherever it serves posts to everyone, also when its author asks there: a read and every list leave it out, a deletion request answers as for a post deleted before, and a publication of its id is refused with `post_deleted`. The hub keeps the post and its record, so that a later decision can lift the first. It serves both to the author alone, at an address of its own, by a request a device key of the author's account signs, with the id of the decision's case, so that the author can see which post the statement of reasons ([moderation](moderation.md) section 6) names. The author's device verifies them by section 11, as any post.

While a moderation case needs a post, the hub MAY keep it after its author deleted it, for its moderators alone ([moderation](moderation.md) section 3). It answers for it as for any deleted post, to its author too.

## 6. Encoding and signatures

### 6.1 Decision: a post is its own envelope structure, signed by a device key

A post travels in the envelope of storage section 6.2, as structure type 32, signed by a device key of the creator's account. A device key, not the root key, because the root key signs only certificates and revocations (identity section 6), and a post is made on the device the creator holds.

Why its own type and not part of the manifest:

- A post without media has no manifest.
- The manifest is a storage structure that the hub, providers and leases already handle, and storage protocol version 1 is fixed. A post field inside the manifest would change what every storage verifier reads.
- A viewer checks the post signer before checking the structure type, in the order of section 11, and accepts only type 32 as a post. So a manifest never passes as a post, and the reverse.

Rejected alternatives: the hub signs the post on the creator's behalf, which would let the hub write posts; a JSON body without a signature, which the plan rules out ("Creators sign their posts and media manifests").

### 6.2 Structure types and context strings

| Type code | Structure | Signer | Parameter set | Context string (ASCII) |
|---|---|---|---|---|
| 32 | post | device key | ML-DSA-65 | `whitespace/posts/v1/post` |
| 33 | publication record | hub media key | ML-DSA-65 | `whitespace/posts/v1/publication` |
| 34 | story, defined by `docs/protocol/stories.md` | device key | ML-DSA-65 | `whitespace/posts/v1/story` |
| 35 | reserved: post deletion | device key | ML-DSA-65 | `whitespace/posts/v1/post-deletion` |

Codes 32 to 47 are for this document. Version 1 defines codes 32 and 33, the stories protocol defines 34, and 35 is reserved. No other protocol may use a context string that starts with `whitespace/posts/`. Storage section 6.5, identity section 7.3, directory section 5.2, comments section 6.2 and collaborations section 7 list the other codes.

The signed message, the parsing of the envelope and the order of its checks are those of storage section 6.2. The verifier knows that it expects type 32, 33 or 34 from what it does, never from the message. Signers SHOULD sign in the hedged mode of FIPS 204, and verifiers MUST accept both modes (storage section 6.3).

A device key signs ten kinds of message: manifests, posts, stories, comments, terms of collaborations, sign-outs, MLS key certificates, receiving keys, backup indexes and requests. The hub media key signs four: derivations (storage section 9), publication records, comment records (comments section 7) and figures records (collaborations section 11). Each has its own context, and each envelope type its own type code, so no signature of one kind verifies as another.

### 6.3 Payload rules

Payloads follow the rules of storage section 6.6: fields in the order of the tables, `malformed` for running out of bytes, an extension list at the end, and `malformed` for bytes after it. The extension list of the post itself is the strict one of storage section 6.6: an unknown critical extension refuses the post. Blocks use a variant, section 8.2.

## 7. Post

Structure type 32, signed by a device key of the account.

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| account | `bytes[16]` | the creator's account id |
| created at | `u64` | seconds since the Unix epoch, creator's clock |
| language length | `u8` | 0 to 35; 0 means no language |
| language | `bytes[language length]` | a language tag, section 9.4 |
| paid partnership | `u8` | 0 without the label, 1 with it, section 13 |
| manifest flag | `u8` | 0 for a post without media, 1 with |
| manifest | `bytes[33]`, only if the flag is 1 | the manifest id of the post's media manifest, a content id |
| block count | `u8` | 1 to 32 |
| blocks | see section 8 | `block count` blocks, in order |
| extensions | extension list | storage section 6.6 |

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. Language length above 35: `over_limit`.
3. A language that breaks the rule of section 9.4: `malformed`.
4. Paid partnership other than 0 or 1: `malformed`.
5. Manifest flag other than 0 or 1: `malformed`.
6. A manifest id with an algorithm byte other than `0x01`: `unsupported_algorithm`.
7. Block count 0: `malformed`.
8. Block count above 32: `over_limit`.
9. Each block by section 8. After each block, for each original it names, in the order of its fields: `malformed` if the manifest flag is 0, and `malformed` if an earlier block, or an earlier field of the same block, names the same original, unless both are the cover of a recording (section 7.1). An image block names one original, a video block its video and its poster, an audio block its recording and its cover if it has one. A text block and an unsupported block (section 8.2) name none.
10. The extension list, then no trailing bytes.

A post with a manifest and no block that names an original is valid here, because a block this version does not know may show the manifest's media. The hub refuses such a post if no block uses the media (section 12).

The whole payload, blocks included, fits the envelope's limit of 524288 bytes (storage section 14). That is the limit of bytes per post.

What a viewer may conclude from a valid post: the holder of that device key signed exactly these blocks in this order, for this account, with the media of exactly this manifest, in this language, with or without the label, and claims to have done so at the creation time by its clock. Nothing about whether or when the hub received or published it, how it ranks, or whether it still exists. The publication record states when the hub received and published it (section 12.4).

A post carries no counts, no reference to likes, comments, views or followers, and nothing about engagement. It carries no styling either: no font, size, colour or layout. The viewer lays out each block from its type and content alone, for example a short text in display type and a long one as an article card. A later version MUST NOT add a field that holds engagement or styling.

### 7.1 Decision: a post names each original once

An original has one place in a post. It is reused, and the post `malformed`, when two fields of the post's supported blocks hold the same content id, whatever each field shows it as: two image blocks, an image block and a poster, an image block and a cover, or the video and the poster of one block.

One exception: several recordings may name the same cover. The recordings of an album have one cover, and each block shows it with its own alt text. A delisted cover then goes from each of them.

Rejected alternative: no exception. An album would then carry its cover on one recording, or a copy with other bytes on each, and a later version could not allow it: readers already installed would refuse the post. Also rejected: let any fields share. A post has no use for the same picture twice, and the format never allowed it for images.

## 8. Blocks

### 8.1 Decision: every block carries its type and length

Each block starts with a type code and the length of its body. A reader that does not know the type skips the body and keeps it. The signature covers the block like every other byte, so an older viewer still verifies a post it cannot fully show.

Layout of a block:

| Field | Type | Rule |
|---|---|---|
| type | `u16` | not 0 |
| length | `u32` | the length of the body in bytes |
| body | `bytes[length]` | by type |

Parsing, in this order:

1. Type 0: `malformed`.
2. Fewer than `length` bytes left in the payload: `malformed`.
3. The body by its type: section 8.3 for text, 8.4 for image, 8.6 for video, 8.7 for audio. A body of any other type is not read. The block is unsupported.

Block types:

| Code | Block | Defined in |
|---|---|---|
| 0 | invalid | |
| 1 | text | section 8.3 |
| 2 | image | section 8.4 |
| 3 | video | section 8.6 |
| 4 | audio | section 8.7 |

Other codes are unassigned.

Rejected alternatives:

- A post version that names every block type it uses. An older viewer would refuse the whole post for one new block, which the plan rules out: "an unknown block type renders a neutral fallback card, so old app versions survive new content types".
- Blocks without a length, one layout per type. A reader could not skip a type it does not know.

### 8.2 Unknown values and the fallback card

A block is unsupported when this version cannot show it:

- its type is not 1 to 4;
- it is a block of a known type whose extension list holds an even, critical, type that this version does not know. Version 1 defines no block extension types, so that is every even type;
- it is an image block with an aspect ratio code this version does not know.

The body of a block of a known type is still read by its layout, also when the block turns out to be unsupported. A body that breaks the layout makes the whole post `malformed`. The layout of a block type never changes. New values only take codes that were unknown before, and new fields only come as extensions, so a well-formed body stays well-formed for every later version.

The extension list of a block is the one of storage section 6.6, with one difference: a critical type that the reader does not know does not refuse the post. It makes the block unsupported. Optional, odd, types are kept and ignored. The other rules hold: count at most 8, `over_limit`; types strictly ascending, `malformed`; length at most 1024, `over_limit`; enough bytes, `malformed`. So a later revision can add a field to a block that older viewers must not ignore, and they show the fallback card for that block instead of refusing the post.

An unsupported block is not interpreted any further. Its content is not checked against the manifest, and the rules of section 7 for the originals a block names do not apply to it.

What a viewer does with each block, in order:

1. A supported block: show it, by section 8.3, 8.4, 8.6 or 8.7. A viewer that has no player for a video or a recording yet runs every check of this document and then shows the fallback card, without the poster, the cover, the title or the alt text.
2. An unsupported block: show a neutral fallback card in its place. The card shows nothing of the body. It says that this part of the post needs a newer version of the app. A viewer MAY show one card for several unsupported blocks in a row. It MUST keep the order of the blocks around them.

The author, the label and the supported blocks of a post with unsupported blocks are shown as usual. The viewer MUST show the paid-partnership label of such a post, also when every block is unsupported (section 13).

### 8.3 Text block

Type 1. Plain text.

| Field | Type | Rule |
|---|---|---|
| text length | `u16` | 1 to 65535 |
| text | `bytes[text length]` | section 9 |
| extensions | extension list | section 8.2 |

Parsing, in this order:

1. Text length 0: `malformed`.
2. A text that breaks the format rule of section 9.1: `malformed`.
3. The extension list by section 8.2.
4. Bytes left in the body after the extension list: `malformed`.

A viewer shows the text as it is: no markup, no mentions and no links. It MUST NOT make any part of the text tappable. In particular, `@` followed by a handle is plain text: a handle can change owner (the profiles module holds a released handle for 30 days and then frees it), so a mention found by handle at display time could point at someone the creator never meant. A viewer SHOULD NOT turn web addresses into links either. Section 9.3 says what comes later.

A viewer MUST isolate each Unicode bidi paragraph of post text and alt text from surrounding UI text, including paragraphs separated by U+2029. It MUST bound shaping and layout work and clip post text to its own display area. It MAY truncate the presentation with an explicit indicator while preserving the original signed bytes.

The format rule refuses U+2029 and every other paragraph separator but LF (section 9.1.1), so in a post that passes it the bidi paragraphs are the LF-delimited lines. The first sentence above still names U+2029, so that a viewer whose text engine finds paragraphs itself stays safe if it ever meets one. In plain text, one way to isolate is U+2068 FIRST STRONG ISOLATE before each paragraph and U+2069 POP DIRECTIONAL ISOLATE after it. The text never holds these characters (section 9.1), so adding them needs no check.

### 8.4 Image block

Type 2. One image, which is an original of the post's media manifest.

| Field | Type | Rule |
|---|---|---|
| original | `bytes[33]` | content id of an entry with role original in the manifest |
| aspect ratio | `u8` | a code from the table below, not 0 |
| alt text length | `u16` | 0 to 65535; 0 means no alt text |
| alt text | `bytes[alt text length]` | section 9 |
| extensions | extension list | section 8.2 |

Parsing, in this order:

1. An original with an algorithm byte other than `0x01`: `unsupported_algorithm`.
2. Aspect ratio 0: `malformed`. An aspect ratio this version does not know makes the block unsupported.
3. An alt text that breaks the format rule of section 9.1: `malformed`.
4. The extension list by section 8.2.
5. Bytes left in the body after the extension list: `malformed`.

Aspect ratios, width to height:

| Code | Ratio | |
|---|---|---|
| 1 | 1:1 | square |
| 2 | 4:5 | portrait |
| 3 | 3:4 | portrait |
| 4 | 9:16 | portrait, full screen |
| 5 | 4:3 | landscape |
| 6 | 16:9 | landscape |

The composer crops every photo to one of these before it uploads it (section 10.5). The viewer reserves a box of the block's aspect ratio before the image arrives, so the layout does not move, and fits the verified image into it, cropping if the image does not match exactly.

The alt text describes the image for people who cannot see it. A viewer MUST pass it to the platform's screen reader as the description of the image, and MAY show it on request.

Section 10 says how a viewer checks an image block against the manifest and when it shows the image.

### 8.5 Order and layout

The blocks are shown in their order. How the viewer arranges them on screen, for example several image blocks in a row as a set the reader swipes through, is the viewer's choice and is the same for every post. It is not part of the post.

### 8.6 Video block

Type 3. One video with an optional poster, originals of the post's media manifest.

| Field | Type | Rule |
|---|---|---|
| original | `bytes[33]` | content id of an entry with role original in the manifest, a video |
| width | `u16` | pixels, not 0, section 8.6.2 |
| height | `u16` | pixels, not 0, section 8.6.2 |
| duration | `u32` | milliseconds, not 0, section 8.6.1 |
| poster flag | `u8` | 0 without a poster, 1 with, section 8.6.3 |
| poster | `bytes[33]`, only if the flag is 1 | content id of another entry with role original in the manifest, an image |
| alt text length | `u16` | 0 to 65535; 0 means no alt text |
| alt text | `bytes[alt text length]` | section 9 |
| extensions | extension list | section 8.2 |

Parsing, in this order:

1. An original with an algorithm byte other than `0x01`: `unsupported_algorithm`.
2. Width or height 0: `malformed`.
3. Duration 0: `malformed`.
4. Poster flag other than 0 or 1: `malformed`.
5. A poster with an algorithm byte other than `0x01`: `unsupported_algorithm`.
6. An alt text that breaks the format rule of section 9.1: `malformed`.
7. The extension list by section 8.2.
8. Bytes left in the body after the extension list: `malformed`.

The viewer reserves a box of the ratio of width to height before the file arrives, and shows the whole video in it. It gives a video narrower than 9:16 a box of 9:16 and one wider than 16:9 a box of 16:9, with empty space beside or above the video, so that no post is taller or flatter than an image can be. It shows the verified poster in the box until the person starts the video, cropping if it does not match, and a plain box without a poster. The alt text describes the video, and the viewer passes it to the screen reader as the description of the whole block, poster included. The poster is what the creator chose to show: nothing states that it is a frame of the video.

#### 8.6.1 Decision: the duration is signed in milliseconds, and the file decides

The duration of a video or audio block is how long its original plays, in whole milliseconds, rounded to the nearest and at least 1. The `u32` holds up to 49 days, and a reader applies no other limit. How long a video a hub publishes is the hub's rule, not part of the format: installed viewers refuse a `malformed` post for good, so a limit in the format could never be raised.

A viewer shows the signed duration before the file is loaded. Once the player knows the file's own time, the viewer uses that for the position and the end. When the two disagree, it MUST NOT refuse the post, withhold the block or stop the file at the signed duration. The signature covers the file by its content id, so a wrong duration shows a wrong number, never another file.

Rejected alternatives:

- Whole seconds. A clip of less than a second would have duration 0, and a hub could compare the field with the file only to the second.
- Ticks and a timescale, as the file holds them. Every reader would divide by a number a stranger wrote, for a precision nobody sees.
- Refusing a block whose file plays for another time. Players measure the ends of the first and last frame differently, so the same post would show on one phone and not on another.
- No duration. The viewer would have to load a playlist to say how long a video is.

#### 8.6.2 Decision: the size as shown is signed, in pixels

Width and height are those a player shows: after the rotation the file states, and with the width stretched by the shape of its pixels, rounded down. They are the size the hub's scan reads from the file, so a hub compares the fields with it directly. A video of any ratio is well-formed. Which ratios a hub publishes is the hub's rule (section 12.1), so it can change without a new version of the format. When the file shows another size, the viewer keeps the box and shows the whole video in it.

Rejected alternatives:

- The six ratio codes of an image. Phones and cameras also record 3:2 or 16:10, and the app cannot crop a video in version 1, so such a video could not be posted. An installed viewer shows the fallback card for a code added later.
- A ratio in lowest terms. It says less than the size, and a reader would have to refuse 2:4 or accept two ways to write one ratio.

#### 8.6.3 Decision: a video may come without a poster

The flag lets a later hub make the poster itself and put it into the derivation, or show a frame of the video, for a creator who chose none. The first hub that publishes videos asks for a poster (section 12.1), since it cannot make one. Rejected: a poster in every video block, as the first app will send it. Installed viewers would then refuse a video without one for good.

### 8.7 Audio block

Type 4. One sound recording with its title and an optional cover image, originals of the post's media manifest.

| Field | Type | Rule |
|---|---|---|
| original | `bytes[33]` | content id of an entry with role original in the manifest, a recording |
| duration | `u32` | milliseconds, not 0, section 8.6.1 |
| title length | `u16` | 1 to 65535 |
| title | `bytes[title length]` | section 9 |
| cover flag | `u8` | 0 without a cover, 1 with |
| cover | `bytes[33]`, only if the flag is 1 | content id of another entry with role original in the manifest, an image |
| alt text length | `u16`, only if the flag is 1 | 0 to 65535; 0 means no alt text |
| alt text | `bytes[alt text length]`, only if the flag is 1 | section 9 |
| extensions | extension list | section 8.2 |

Parsing, in this order:

1. An original with an algorithm byte other than `0x01`: `unsupported_algorithm`.
2. Duration 0: `malformed`.
3. Title length 0: `malformed`.
4. A title that breaks the format rule of section 9.1: `malformed`.
5. Cover flag other than 0 or 1: `malformed`.
6. With a cover: an algorithm byte other than `0x01`, `unsupported_algorithm`; then an alt text that breaks the format rule, `malformed`.
7. The extension list by section 8.2.
8. Bytes left in the body after the extension list: `malformed`.

The viewer shows the title as plain text by section 8.3, and the verified cover in a square, cropping if it is not one. It passes the alt text to the screen reader as the description of the cover.

#### 8.7.1 Decision: a recording has a title, and only a cover has an alt text

The title is never empty. A recording has no picture of its own, so without a title neither a person who looks nor one who uses a screen reader can tell what the play button starts. Rejected: an empty title that the viewer replaces with a word such as "Audio", which hides from the creator that the post says nothing.

The alt text describes the cover, so the format has no place for one without a cover. Rejected: an alt text beside every recording. Without a picture it would be a text that only some people get, and a description or a transcript of the sound helps everyone when it stands in a text block.

### 8.8 Later block types

A new block type needs a code and a body layout in a revision of this document. Nothing else changes: the post version stays 1, older viewers show the fallback card, and the hub refuses the type until it knows it (section 12).

A reader built before a type was defined does not read the body of such a block. It shows the fallback card also for a body that breaks the layout, where a later reader refuses the post as `malformed`. No hub publishes such a post.

## 9. Text

The text of a text block, the title of an audio block and every alt text follow two rules: the format rule, which every reader checks, and the publish rule, which the hub and the composer check.

### 9.1 Decision: a fixed format rule for readers, a full publish rule for the hub

The format rule:

- The text is valid UTF-8.
- It holds none of these code points: U+0000 to U+0009, U+000B to U+001F, U+007F to U+009F, U+061C, U+200E, U+200F, U+2028 to U+202E and U+2066 to U+2069.

So the only control character is LF (U+000A), and LF is the only line break. CR is refused: a line break is LF alone, and the composer turns CR LF, CR, U+2028 LINE SEPARATOR and U+2029 PARAGRAPH SEPARATOR into LF before it signs (section 9.1.1). The bidirectional controls are refused because they can make text show as something other than what it holds, or reorder the text around it. A text that breaks the format rule makes the post `malformed`.

The publish rule, in this order:

1. Characters: the rule of section 9.2. Otherwise `invalid_characters`.
2. Normalisation: the text is in NFC. Otherwise `not_normalized`. The hub cannot normalise a signed text, so the composer normalises before it signs.
3. Form: no U+0020 SPACE, U+00A0 NO-BREAK SPACE, U+202F NARROW NO-BREAK SPACE or LF at the start or the end, and at most 2 LF in a row, so at most one empty line between paragraphs. Otherwise `invalid_format`.
4. Clusters: no grapheme cluster holds more than 16 code points, so one character cannot stack hundreds of marks over the lines around it. Otherwise `cluster_too_long`.

The hub uses the default extended grapheme cluster algorithm in Unicode Standard Annex #29 with the Unicode version selected by its publish policy, and that policy decides acceptance when the composer uses another version.

The hub checks the publish rule before it publishes (section 12). A viewer MUST NOT refuse a post, or a block, because its text breaks the publish rule.

Why two rules:

- The format rule uses a fixed list of code points, so it never changes. The controls (general category `Cc`) are fixed by the Unicode stability policy, and the twelve bidirectional controls and the two separators U+2028 and U+2029 are listed by value. A viewer built today accepts every text a hub accepts years from now.
- The publish rule depends on the Unicode version: the character properties, NFC and grapheme clusters grow with each version. If viewers applied it, a post with a character assigned in a later version would fail on an older viewer, and the signature would not help, because the post would be refused before it is shown. The hub applies it with its current Unicode data, once, and the post then stays valid.
- The hub needs the full rule anyway, for the same reasons as display names and bios: no invisible characters that hide or spoof text, no stacked marks, one normal form.

Rejected alternatives:

- One strict rule for every reader, the publish rule included. It ties every viewer to one Unicode version, see above.
- No rule in the format. A post could carry a right-to-left override that makes a viewer show text other than what the creator's words were, and the signature would vouch for it.

### 9.1.1 Decision: the format rule refuses U+2028 and U+2029

U+2029 PARAGRAPH SEPARATOR ends a bidi paragraph (Unicode Standard Annex 9, bidi class B), and U+2028 LINE SEPARATOR breaks a line in some text engines and not in others. Neither is needed: LF is the only line break the composer produces, and it turns both into LF before it signs. With both refused, and with CR, U+001C to U+001E and U+0085 refused as controls, LF is the only bidi paragraph separator a post's text can hold. So a viewer that isolates each LF-delimited line isolates each bidi paragraph, and a hostile hub cannot serve a text in which a U+2029 escapes that isolation, because every viewer refuses such a post as `malformed`.

Both are fixed code points, so the format rule stays independent of the Unicode version. Section 8.3 still asks a viewer to isolate paragraphs separated by U+2029, as a defence for viewers whose text engine finds paragraphs itself.

Rejected alternative: refuse them only in the publish rule, as other white space. Viewers do not apply the publish rule, so a hostile hub could still serve them, and every viewer would depend on handling U+2029 correctly when it isolates text.

### 9.2 Characters

The character rule of the publish rule is the rule for bios of profiles, with LF, U+00A0 NO-BREAK SPACE and U+202F NARROW NO-BREAK SPACE allowed. French typography puts U+202F before `!`, `?`, `;` and `:`, and a no-break space inside guillemets, as in `« Bonjour ! »`. Other languages use U+00A0 to keep a number with its unit. The bio rule of the profiles module refuses both, so the two rules now differ (section 20). Its goals are those of that rule: nothing sets the direction of text by hand, nothing hides, and checking is cheap. Telling two texts apart that look alike is not a goal.

| Character | In a post's text |
|---|---|
| `Bidi_Control`: U+061C, U+200E, U+200F, U+202A to U+202E, U+2066 to U+2069 | refused, by the format rule already |
| Controls (`Cc`) | refused, except LF |
| `White_Space`, such as tab, ideographic space or thin space | U+0020, LF, U+00A0 and U+202F are allowed. All other `White_Space` code points are refused |
| Blanks: U+00AD, U+115F, U+1160, U+3164, U+FFA0, U+2800, U+1D159 | refused |
| Variation selectors (`Variation_Selector`): U+180B to U+180D, U+180F, U+FE00 to U+FE0F, U+E0100 to U+E01EF | one directly after a base. A base is an allowed character that is not one of the three allowed spaces, a line break, selector, joiner, tag character, or nonspacing or enclosing mark (`Mn`, `Me`). A spacing mark is a base |
| U+200D zero width joiner | after a virama (canonical combining class 9), or between two emoji elements: one `Extended_Pictographic` character, at most one emoji modifier if it is an `Emoji_Modifier_Base`, and at most one U+FE0F before it, and an `Extended_Pictographic` character after it |
| U+200C zero width non-joiner | after a virama, or between joining letters (RFC 5892, appendix A.1): a letter of `Joining_Type` L or D before it and one of R or D after it, with at most 4 transparent marks between each letter and the non-joiner |
| Tag characters U+E0001, U+E0020 to U+E007F | only in a subdivision flag: U+1F3F4, 1 to 6 tag digits or tag small letters (U+E0030 to U+E0039, U+E0061 to U+E007A), U+E007F |
| Any other `Default_Ignorable_Code_Point` or format character (`Cf`), such as U+200B, U+2060, U+FEFF | refused |
| Prepended concatenation marks, such as U+0600 | allowed: they are format characters that are shown |
| Everything else | allowed |

Every check is one pass over the text with a fixed amount of work per character, and looks at most 7 characters ahead: the tags of a subdivision flag and the cancel tag. The format rule bounds each text to 65535 bytes before the pass starts.

Texts in right-to-left scripts are valid, and the rule does not isolate them. Section 8.3 says how a viewer shows such a text inside other text.

### 9.3 Decision: plain text only in version 1

A text block holds plain text. Version 1 has no markup, no mentions and no links. The UI is monochrome and users choose nothing about fonts or colours, so there is nothing for markup to set.

Mentions and links need data that the text alone cannot carry safely:

- A mention must name an account by account id, which never changes, not by handle, which can (section 8.3).
- A link must say what it points to, so that the viewer shows the real target and not text that only looks like an address.

A later revision adds both as an optional extension of the text block: a list of byte ranges of the text, each with an account id or a target address. An older viewer ignores the extension and shows plain text, which is still correct. The creator signs the extension like the rest of the block, so the hub cannot point a mention at another account.

Rejected alternatives:

- Markup inside the text, such as `@[name](account)`. An older viewer would show the raw markup, and every reader would need a parser whose rules can differ.
- Mentions by handle, resolved at display time. The hub's handle table would decide whom a post mentions, and a freed handle could make an old post mention a stranger.

### 9.4 Decision: one language tag per post

A post may carry one language tag for all its text, alt texts included. The composer sets it from the creator's choice or the device's detection. A screen reader uses it to pronounce the text, and Explore MAY use it for browsing by language, which needs nothing personal.

A nonempty language tag MUST be a well-formed RFC 5646 language tag of at most 35 ASCII bytes, encoded in lowercase. Registry validation is optional.

Well-formed means the syntax of RFC 5646 section 2.1, in full: a `langtag` of a language subtag (2 or 3 letters with up to three extended language subtags of 3 letters, or 4 to 8 letters), then optionally a script (4 letters), a region (2 letters or 3 digits), variants (5 to 8 letters or digits, or a digit and 3 letters or digits), extensions (a singleton other than `x`, followed by at least one subtag of 2 to 8 letters or digits) and a private use part (`x` followed by at least one subtag of 1 to 8 letters or digits). A tag of only a private use part, such as `x-example`, is well-formed, and so are the grandfathered tags the RFC lists: the regular ones, such as `zh-min-nan`, follow the `langtag` syntax anyway, and the seventeen irregular ones, such as `i-klingon` and `en-gb-oed`, are accepted from the RFC's fixed list. Examples: `en`, `de`, `pt-br`, `zh-hant-tw`, `es-419`, `de-ch-1901`, `en-u-ca-gregory`.

A variant or an extension singleton that appears twice, as in `de-1996-1996`, does not break well-formedness. RFC 5646 section 2.2.9 makes such a tag invalid, which is a validity rule like registration, so a reader does not check it. A composer SHOULD NOT produce one, and SHOULD use the preferred value of a grandfathered or deprecated tag.

Language tags are not case-sensitive, so the lowercase form gives each tag one encoding. A viewer MAY change the case for display.

Rejected alternatives:

- A tag per block. The composer cannot tell the language of each block reliably, and a wrong tag per block is worse than one tag for the post.
- No tag. Screen readers would guess, and read a German caption with English rules.
- A simplified syntax, such as subtags of letters and digits after a language of 2 or 3 letters. It accepts tags RFC 5646 calls malformed, such as `en-u` with a singleton and nothing after it, and refuses well-formed ones, such as `x-example`, so a screen reader or an index could get a tag it cannot read.
- Refusing the irregular grandfathered tags. They are deprecated, but they are part of the RFC's well-formed syntax, and a fixed list of seventeen strings costs nothing.

### 9.5 Lengths

Lengths of the publish rule count grapheme clusters, as the profiles rules do, so an emoji sequence or a letter with its marks counts as one, the way a reader counts:

- All text blocks of a post together: at most 5000 grapheme clusters. A short post renders in display type and a long one as an article card with an excerpt, by the design system's rules. Otherwise `too_long`.
- Each alt text: at most 1500 grapheme clusters. Otherwise `too_long`.
- The title of an audio block: at most 200 grapheme clusters, otherwise `too_long`, and no LF, otherwise `invalid_format`.

The format rule counts bytes, because grapheme clusters depend on the Unicode version: each text, title and alt text has at most 65535 bytes of UTF-8. A text within the cluster limit but above the byte limit, which takes clusters of 13 bytes or more on average, cannot be signed. The composer refuses it before it signs.

## 10. Media

### 10.1 Decision: the post names its manifest by manifest id

A post with media holds the manifest id of its media manifest (storage section 8): the content id of the exact manifest envelope. Each image, video and audio block names one or two originals of that manifest by content id. The manifest itself does not change and does not name the post.

What this gives:

- Storage protocol version 1 stays as it is. The hub, providers, leases and derivations handle the manifest exactly as before, and leases still name the manifest as their reference.
- A viewer verifies the post and its media together: the post's signature covers the manifest id, the manifest id covers the manifest's bytes and signature, and the manifest covers each original's content id and size.
- The hub cannot attach other media. Another manifest has another manifest id, and a viewer refuses the pair with `manifest_mismatch`.
- The hub cannot reuse a manifest under another post. A post of another account that names the manifest fails with `wrong_account`. A post of the same account that names it is the creator's own choice, signed by the creator.

What remains possible: a manifest is still a valid storage structure on its own, and the hub can serve it without a post, as it always could. A viewer that follows this document shows an original only through a block of a post that names the manifest (section 10.3), so such a manifest shows nothing. The one exception is the video or the recording of a draft that the members of an organisation share (storage section 9.2): nobody signs that draft, and its page says that the hub could read it. The creator can name one manifest in several posts; each is a post the creator signed.

Rejected alternatives:

- The post embeds the manifest envelope. It puts a second signature of more than 3 KB inside every post, and the hub would still need the manifest on its own for the publish gate and leases, so two copies would have to agree.
- The manifest names the post. The manifest would need a new field, which changes storage protocol version 1, and the post id could not exist before the manifest, which the post must name to bind its media. One of the two must come first, and the post is the one that knows what it shows.
- One combined structure for post and media. It would duplicate the manifest's object entries and checks, and storage structures would no longer stand on their own.

### 10.2 What the manifest of a post must be

- It names the same account as the post. A device key of that account signed it. It need not be the same key that signed the post.
- It has no expiry time. A post's media must not end before the post, and a manifest with an expiry time is a story's (storage section 8.1). A post that names one fails with `expiring_manifest`. Stories get their own structure, section 14.
- Every original a block names is an entry with role original in it, with a media type (storage section 7.1) that fits the field:

  | Field | Media types |
  |---|---|
  | original of an image block, poster of a video block, cover of an audio block | `image/jpeg`, `image/png`, `image/webp`, `image/avif`, `image/heic` |
  | original of a video block | `video/mp4`, `video/quicktime` |
  | original of an audio block | `audio/mp4` |

  An original of another known type fails with `media_mismatch`, so an image never passes as a video, nor a video as a poster. An original of a media type the viewer does not know passes: the viewer skips the object (storage section 11) and shows the fallback card for the whole block.

The manifest MAY list objects with other roles, such as a preview the creator made. A block that names one of them, also as a poster or a cover, fails with `unknown_source`.

### 10.3 Checks

At step 11 of section 11, first check whether a manifest envelope is required and whether the content id of its raw bytes matches the post. Only then parse the envelope. For a matching envelope, verify it under storage section 8 using a device key certified for the account named by the manifest, then apply the expiry, account and media checks below.

In this order:

1. The post has a manifest id and the verifier has no manifest envelope, or the post has none and the verifier has one, or the manifest id differs from the content id of the raw bytes of the envelope: `manifest_mismatch`.
2. Parse the envelope by storage section 6.2. Its errors are those of storage section 6.2, such as `malformed`.
3. Look up the signer key id of the manifest envelope in the directory, by the freshness rule of section 11. The directory lists no device key with that key id, or the hub recorded a revocation of that key at or before the manifest's receipt time in the publication record: `wrong_signer`.
4. Verify the envelope by storage section 8 with that key, at the verifier's current time. Its errors are those of storage section 8, such as `bad_signature` or `expired`.
5. The key is not a device key of the account the manifest names: `wrong_signer`.
6. The manifest has an expiry time: `expiring_manifest`.
7. The manifest names another account than the post: `wrong_account`.
8. For each original the supported blocks name, in the order of the blocks and of the fields in each: it is not the content id of an entry with role original in the manifest, `unknown_source`; that entry's media type is known and does not fit the field by section 10.2, `media_mismatch`.

The manifest envelope is checked only here, after every check of the post itself, so a post that fails its own checks gives that error whatever its manifest is, also when the manifest envelope does not parse. The manifest's revocation is decided by its own receipt time, not the post's, because a device key revoked after it signed the manifest and before the post arrived does not make the manifest invalid (section 12.6).

For each original a supported block names, the viewer MUST apply the display procedure of storage section 11 and the delisting rules of storage section 16. It MAY display a rendition only after verifying its derivation under storage section 9 against the exact bound manifest and the block's named original. If the bound manifest is unavailable or fails verification, the viewer MUST withhold the entire post. If an individual image is unavailable or delisted, the viewer MUST withhold that image; a video or a recording can still play without its poster or cover. If the original of a video or audio block is unavailable or delisted, the viewer MUST withhold the whole block, its poster or cover included. It MUST NOT show an original of the manifest that no block names, and MUST NOT show an object of the manifest outside the post. This narrows storage section 11 for posts: there, any object of a published manifest may be shown.

### 10.4 Decision: the creator signs what a block says, the hub supplies display hints

| Item | Who supplies it | Signed by the creator |
|---|---|---|
| which original, in which block | creator | yes |
| aspect ratio | creator | yes |
| alt text | creator | yes |
| poster of a video, title and cover of a recording | creator | yes |
| size of a video | creator | yes, section 8.6.2 |
| duration of a video or a recording | creator | yes, section 8.6.1 |
| pixel width and height | hub, from the image | no |
| blurhash | hub | no |
| dominant colour and luminance | hub | no |
| peaks of a recording, for a waveform | hub | no |
| preview | hub, or the creator as a manifest entry with role preview | only if in the manifest |
| renditions and HLS | hub, in a derivation (storage section 9) | no, signed by the hub media key |

The aspect ratio and the alt text are signed because they say what the creator shows: the frame of the image and its meaning for people who cannot see it. The hub could otherwise crop a photo differently or describe it wrongly to screen reader users. The poster and the title are signed for the same reason: they are what a person sees before they decide to play.

The display hints are hub data, outside the signature. Those of a poster or a cover are the hints of that image. A viewer uses them only to draw a placeholder until the verified image is there, and to choose a scrim and text colour over the image. It MUST replace the placeholder with the verified image, and MUST NOT treat any hint as a statement about the image's content. The plan has the server extract dominant colour and luminance, which keeps that work and its fixes on the hub.

The peaks of a recording are hub data of the same kind: a viewer uses them only to decorate the control that shows the position, MUST NOT treat them as a statement about the sound, and MUST play a recording without them, or with ones it cannot read.

Rejected alternatives:

- The creator signs the hints too. A signed blurhash is still only a hint: no viewer can check that it matches the image without decoding the image, which makes the hint pointless. The hub could not fix a bad extraction without the creator signing again. And the hub already shows derived media on its own signature, a stronger position than any hint.
- Nothing about the image signed but the content id. The hub could then change the frame and the alt text, which the creator chose.

### 10.5 Decision: the composer uploads the cropped image

The composer crops each photo to the chosen aspect ratio and uploads the cropped image as the original. The block states the aspect ratio. The hub checks that the original's pixel size matches it before it publishes (section 12).

A pixel size `w` by `h` matches the ratio `a:b` when `2 × |w × b − h × a|` is at most the larger of `a` and `b`. That allows one side to be rounded to whole pixels, and nothing more.

Rejected alternative: the composer uploads the full photo and signs a crop rectangle. Every viewer would download pixels it never shows, every rendition would need the crop applied the same way, and the part the creator cut away would still be public.

## 11. Verifying a post

A viewer MUST obtain the post's receipt time from a signature-authenticated hub or directory statement that binds the exact post id to its first receipt time, and MUST refuse the post if the statement is missing or invalid. Before showing a post as published, a viewer MUST also verify an authenticated hub publication record that binds the exact post id to its publication time and matches any post id or account the viewer requested.

At the signer lookup in steps 1, 4 and 11, the viewer MUST use signature-authenticated key standing within the directory's freshness bound for that signer, including when the hub supplies the answer directly. If it cannot obtain such an answer, it MUST refuse at that step. The bound is 86400 seconds after the answer's answered at, plus the skew, and the key directory protocol, `docs/protocol/directory.md`, defines the answers and how a verifier turns them into the answers this section uses (its section 10).

In version 1 that statement and that record are one structure: the publication record of section 12.4, signed by the hub media key. It also carries the receipt time of the post's manifest. A viewer gets it from the hub with the post. A viewer that has no record for a post does not show the post, and reports `publication_mismatch`.

A viewer that verifies a post, in this order:

1. Verifies the publication record by section 12.4: the envelope as structure type 33 with the hub media key that the directory lists under the record's signer key id, then its payload, then its publication time. The directory lists no hub media key with that key id, or lists that hub media key as revoked: `wrong_signer`. Errors: `wrong_structure_type`, `unsupported_algorithm`, `wrong_signer`, `bad_signature`, the parse errors of section 12.4, `not_yet_valid`.
2. If it asked the hub for a post by post id, compares that id with the record's: another post id is `publication_mismatch`. If it asked for posts of an account, such as a creator's profile or a feed of followed accounts, compares that account with the record's: another account is `wrong_account`. The list of an organisation or a project also holds posts of its members, and so does the feed of somebody who follows one. For those the viewer takes the account from the record and shows it as the author. That the post belongs on the page is the hub's word, which it gives beside the post and which no signature covers: a reader cannot tell a post that a hub put on a page from one that its author attached. So a viewer MUST NOT show the page as the author, and MUST refuse a post of another account that the hub does not name the page for: `wrong_account`.
3. Computes the post id of the post envelope from its raw bytes (section 5.1). It differs from the record's post id: `publication_mismatch`. Then parses the envelope by storage section 6.2, with its errors.
4. Looks up the signer key id of the post envelope in the directory. If the directory lists no device key with that key id, or the key acts for another account than the record's: `wrong_signer`.
5. If the hub recorded a revocation of the key at a time R at or before the record's receipt time of the post: `wrong_signer` (section 15).
6. Verifies the envelope by storage section 6.2 as structure type 32, with that key: `wrong_structure_type`, `unsupported_algorithm` for a key or signature that is not ML-DSA-65, `wrong_signer`, `bad_signature`.
7. Parses the payload by sections 7 and 8.
8. The account of the post differs from the record's account: `wrong_account`.
9. The record names another manifest than the post, names one for a post without media, or names none for a post with media: `publication_mismatch`.
10. Created at more than 300 seconds after the verifier's current time: `not_yet_valid`.
11. Checks whether a manifest envelope is required and whether one was supplied, then verifies any required manifest in the order of section 10.3.

At step 3, hash the raw post bytes before parsing their envelope. After the id matches, parse its envelope by storage section 6.2 before step 4. At step 11, compare the raw manifest bytes' content id before parsing that envelope by storage section 6.2.

Only then does it show the post, as published at the record's publication time. A viewer MUST use one reading of its nondecreasing directory time floor (directory section 1) for signer resolution and every time check in this section.

What the viewer compares, in short: the record's signer key id with the hub media keys of the directory; the post id it asked for and the post id of the envelope with the record's post id; the account it asked for, the account of the post's signer key and the account in the post with the record's account; the revocation time of the post's signer key with the record's receipt time of the post; the manifest id in the post and the content id of the manifest envelope with the record's manifest id; the revocation time of the manifest's signer key with the record's receipt time of the manifest.

The hub runs steps 4 to 11 when it receives a post, without a record, as section 12.1 says. The reference implementation gives a viewer one entry point, `DirectoryState::verify_published_post` in its directory module: it takes the raw record, post and manifest, the viewer's directory state (its hub keyring, its root key pins and its known revocations), the signed key standing answers, what the viewer asked for, and one reading of the viewer's directory time floor. It verifies the answers and resolves the standing of every signer at that time (directory section 10.3), then runs the whole of this section with the same time. A signer without standing that counts at that time is left out, and the post then fails with `wrong_signer` at the step that looks it up. Underneath, the reference implementation offers the whole of this section as one call on the bytes, and step 1, step 2, steps 3 to 11 and steps 4 to 11 as separate calls. These take the directory's answers as one value, one answer per key, which only a constructor named for the hub's own records builds: the hub runs them on the standing it recorded, and tests use them.

A viewer that holds two verified records for the same post id checks them against each other by section 12.5.

What the viewer may conclude is in sections 7 and 12.4. A post and its record have no expiry time. A replay can still verify after deletion or delisting while the record's media key remains eligible and the current key-standing checks pass. Version 1 supplies no signed deletion notice.

## 12. Publishing

### 12.1 What the hub checks

The hub MUST require an identity section 10 signed publication request from the post's account that binds the exact post id, and MUST preserve the first publication time across retries and refuse republication of a deleted post id.

A signed request binds the post id when its path, query or body carries the post id or the post envelope, since the signature of identity section 10.1 covers all three. Any device key of the account may sign it, not only the key that signed the post. A post that names an organisation as its account is signed with the organisation's voice key, which signs no request: a member asks for the publication with their own device key, and section 11 then runs with the organisation's account in place of the request's. The hub MUST check that the member is at least an editor of the organisation at the time it publishes. It answers everybody else `wrong_account`, before the checks below, so that the app of a member whose role ended does not take the answer for that of a replaced key. It publishes a new post only while the organisation's page is public, `page_not_public` otherwise. A viewer sees a post of the organisation, verifies it as any other, and is never told who published it. The hub accepts the request at the acceptance step of identity section 11, which refuses a replay and a request from a key revoked by then. A draft of a collaboration reaches the hub before anybody publishes it. The hub publishes it only once the other side approved it, and its receipt time stays that of the draft. A retry of a publication that the hub already performed gets the same record, and the hub keeps every deleted post id so that it never publishes one again. When the hub deletes the account (identity section 9.5), it may drop the account's deleted post ids with the rest of its data: it accepts no request of a deleted account, so none of these posts can be published again.

Before it publishes a post, the hub MUST, in this order:

1. Verify the post by steps 4 to 11 of section 11, with the account of the publication request in place of the record's account, the receipt times it records for the post and its manifest (section 12.2) in place of the record's, each signer key's standing as the hub recorded it, and its own clock as the current time.
2. For a post with media, have published the manifest through the publish gate of storage section 8, or publish it in the same step as the post.
3. Check, for each block in order: a block this version cannot show, or one that names an original of a media type the hub does not know, `unsupported_block`; for a text block, the title of an audio block and every alt text, the publish rule of section 9; an alt text of more than 1500 grapheme clusters or a title of more than 200, `too_long`; a title with a line break, `invalid_format`.
4. All text blocks together of more than 5000 grapheme clusters: `too_long`.
5. A manifest that lists an original no block names: `unused_media`. A poster and a cover count as named.
6. Check the files each block shows, for each block in order, by what the hub's scan found in them:
   - an image block: its pixel size matches the block's aspect ratio (section 10.5), `aspect_mismatch`;
   - a video block: it has a poster, `poster_missing`; a viewer can play the video, as below; the block states its duration, `duration_mismatch`, and the size it is shown at (section 8.6.2), `aspect_mismatch`; its ratio is from 9:16 to 16:9 within the rounding of section 10.5, `unsupported_ratio`; the poster has the shape of the video within the tolerance of section 10.5, `aspect_mismatch`;
   - an audio block: a viewer can play the recording, and the block states its duration, `duration_mismatch`. A cover can have any shape.

   A viewer can play a video or a recording when the hub's scan accepted it and the hub signed a derivation of it for this manifest. If the hub refused the file or delisted it, the code is `media_refused`: no post with it is ever published. In every other case, and for an image the hub holds no pixel size of, it is `media_not_scanned`: the author's device registers the manifest again, whose answer says what is missing or waits for the scan, and then sends the same post. A delisted image gets this code too, and there registering again does not help: a client whose registration succeeded and whose post gets the same answer stops.
7. For a post that is the draft of a part of a collaboration: `draft_not_approved` unless the other side approved it and the terms still agree on it (section 13). Before that, if the part has a price and the post is to show in the project of the collaboration, `project_opens_later` while that project has to stay private: the members who were there before a price was agreed have 7 days. In any other project that not everybody reads, `page_not_public`. Both hold too for its author who moves the post while the side that paid can object.

The hub refuses unsupported blocks because it cannot check what it does not know: it scans media and text before publication, and it would publish content it never looked at. Once a hub can check a block type, it accepts it.

A file seldom ends on a whole millisecond. The hub takes the whole millisecond before its end and the one after it, so a client that rounds down or up publishes too. Rejected: the nearest one alone (section 8.6.1), since a client that counts in floating point would then lose a post over a half.

Decision: a hub that cannot make a poster requires one. Without it a post with a video would show a plain box to everybody who has not started it, and a moderator would see nothing at a glance. Rejected: publish it all the same, since the format allows it (section 8.6.3).

The hub MAY keep optional extensions it does not know, at the post or block level, and publish the post with them. They are signed, and viewers ignore them.

A refusal is a problem details object (RFC 9457) with the code of section 18 in its `code` member. When one block is at fault, the problem carries its index, counted from 0, in a `block` member. The HTTP API document maps each code to a status code.

When it publishes the post, the hub signs its publication record (section 12.4) with the hub media key, in the same step, and serves the record with the post from then on.

### 12.2 What the hub records and adds

For each post it publishes, the hub records, outside the creator's signature:

- the receipt time: when it first received the post envelope, by a clock that never goes back (identity section 12). It decides revocation (section 15). A later copy of the same envelope does not change it;
- the receipt time of the manifest envelope, by the same clock, which decides revocation for the manifest (storage section 12);
- the publication time: when it published the post, at or after the receipt time and at or after the manifest's receipt time, by the same clock. Feeds order by it, see section 12.3;
- the publication record that states these three times, signed by the hub media key;
- the exact envelope it published, and the manifest envelope;
- the publication request that asked for the post, and for a post of an organisation the member who sent it. The hub names that member to the organisation's owners and admins alone, in no public answer, record or log. When the member's account is deleted, it removes both, and the post stays;
- its delisting state, and whether the post was deleted;
- the derivations and display hints of section 10.4;
- for a collaboration deliverable, the record that names the post id (section 13).

The hub serves the publication record with every post, and MAY serve the rest with it. The answer to a read of one post holds the derivations of its videos and recordings, for whoever may read the post; a list of posts leaves them out, and a viewer reads the post before it plays one. The derivations of its images, which list their smaller versions (storage section 9.4), come with the post wherever it is served, because a viewer needs them to choose before it loads anything. A viewer MUST NOT read any of them as part of what the creator signed. It takes the times only from the publication record, and relies on the hub for the order of feeds and for delisting, because nothing else can provide them. It MUST NOT rely on hub data for what the post says or shows.

### 12.3 Decision: feeds order by the hub's publication time

The following feed is newest first by the publication time in each post's publication record. The creator's created at is the device's claim and does not decide the order.

Why: a creator could date a post ahead, within the clock skew, to keep it at the top, or far back. A draft that an organisation approves can be signed days before it runs (section 13), and should appear when it runs. The publication time is a public attribute of the post, so ordering by it fits the plan's rule that ordering uses only public post attributes, the follow graph and a random seed.

Nothing in a post can carry engagement (section 7), and ordering MUST NOT use the paid-partnership label either: a sponsored post reaches people the way any other post does (plan, principle 1).

Rejected alternative: order by created at. It would be signed, but signed by the party that gains from moving it.

### 12.4 Publication record

Structure type 33, signed by the hub media key. The hub signs one when it publishes a post, and a viewer shows a post only with a valid one (section 11).

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| post | `bytes[33]` | the post id, a content id; for a story, the story id (stories section 6.2) |
| account | `bytes[16]` | the account the hub published the post for |
| received at | `u64` | when the hub first received the post envelope, hub clock |
| published at | `u64` | when the hub published the post, hub clock; at or after received at |
| manifest flag | `u8` | 0 for a post without media, 1 with |
| manifest | `bytes[33]`, only if the flag is 1 | the manifest id of the post's manifest, a content id |
| manifest received at | `u64`, only if the flag is 1 | when the hub first received the manifest envelope, hub clock; at or before published at |
| extensions | extension list | storage section 6.6 |

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. A post id with an algorithm byte other than `0x01`: `unsupported_algorithm`.
3. Published at before received at: `malformed`.
4. Manifest flag other than 0 or 1: `malformed`.
5. A manifest id with an algorithm byte other than `0x01`: `unsupported_algorithm`.
6. Manifest received at after published at: `malformed`.
7. The extension list, then no trailing bytes.

Verifying: storage section 6.2 as structure type 33, with the hub media key that the directory lists under the record's signer key id, the current one or an earlier one. At the signer check of storage section 6.2, a key id under which the directory lists no hub media key, or a hub media key it lists as revoked, fails with `wrong_signer`, by the freshness rule of section 11. Then parsing, then `not_yet_valid` if published at is more than 300 seconds after the verifier's current time. Section 11 says how a viewer then checks the record against the post, its manifest and what it asked for.

The manifest's receipt time may come before or after the post's: the composer signs the manifest first, but the app may send both in one request, or send the manifest long before the post. Both come before the publication time, because the hub publishes the manifest no later than the post (section 12.1).

What a viewer may conclude from a valid record: the holder of the hub media key states that the hub published exactly the post with this post id, for this account, at the publication time, and first received the post and its manifest at the receipt times. Nothing about whether the post still exists, and nothing that a dishonest hub could not also state, see section 12.7.

### 12.5 Decision: the hub media key signs publication records

Viewers already hold the hub media key and check it for every derivation (storage section 9), and the directory already answers for it (storage section 12). A publication record is the same kind of statement: what the hub vouches for about content it serves to viewers. So the hub media key signs both, with separate type codes and contexts, and viewers need no new key.

Rotation and revocation. After a rotation of the hub media key, records signed by the old key remain verifiable while its certificate validity holds and the verifier has learned no revocation of that key, as derivations do (storage section 12). The hub keeps them verifiable by renewing the old key's certificate or by signing them again with its current key (directory section 6.4). A record carries no time of its own signature, so a viewer cannot tell a record signed before a revocation from one a thief signed after it. A viewer therefore refuses every record signed by a revoked hub media key, with `wrong_signer` (section 11, step 1), and the hub signs a new record with its current key for every post it still serves, with the same post id, account and times.

A retired media key remains able to authenticate newly forged records until viewers learn its revocation. A viewer that has two publication records that each pass step 1 of section 11 and conflict under the definition below MUST withhold the post. A viewer that has seen only one record cannot detect the conflict. Two records conflict when they name the same post id and differ in the account, a receipt time, the publication time or the manifest. Re-signing never changes any of them, so a conflict shows a dishonest or compromised hub, or a stolen media key.

Rejected alternatives:

- A separate hub publication key. It would add a key to the directory and to every viewer, and would protect little: the media key and a publication key would sit on the same hub and sign statements about the same posts, and a thief of either can show viewers content the hub never approved, through a false derivation or a false record. Storage section 3 separates the grant key from the media key because the grant key faces providers and is used for every upload. That reason does not separate two viewer-facing statements.
- The hub grant key. Providers trust it for uploads and leases. A leak of it would then also let anyone publish posts to viewers, which undoes the separation of storage section 3.
- An unsigned answer over TLS, which the plan rules out, and which is the gap this record closes.
- A statement of the key directory. The receipt time is the hub's fact about content, not the directory's, and the directory protocol leaves receipt times to statements about content (its section 12).
- The creator signs the times. Only the hub knows when it received and published a post, and a thief with the creator's key would sign whatever time helps them.

### 12.6 Decision: two receipt times and a publication time

The record carries the post's receipt time and its publication time as two fields, because they differ. A collaboration deliverable is received when the creator sends it, and published when it runs, which can be days later. Revocation must follow the receipt: a post the owner sent before a theft stays valid when it runs after the revocation, and a post a thief sends after the revocation never counts, whatever time the hub publishes it. Feeds must follow the publication, so the deliverable appears when it runs (section 12.3). One time would get one of the two wrong.

The record also carries the manifest's own receipt time, with the manifest id. The manifest can be signed by another device key than the post, and arrive at another time. A rule that used the post's receipt time for the manifest would refuse a valid post whose manifest key was revoked between the two receipts, or would need the hub to refuse such a pair. A rule that took the manifest's receipt time from an unsigned answer is the gap this record closes. So the hub signs the manifest's receipt time like the post's.

Rejected alternative: one time for receipt and publication. The first paragraph of this section shows what goes wrong with either choice.

### 12.7 What a dishonest hub can do with the record

The record makes the hub's times and its decision to publish signed statements, not facts that anyone can check. A dishonest hub, or anyone with the hub media key, can still:

- lie about the times it attests: date a receipt back so that a post signed by a revoked key counts, or move a post in feeds by its publication time;
- withhold a record, so that no viewer shows the post;
- sign a record for a post it should refuse, such as a draft its account never asked to publish, or a post signed by a key that was revoked when it arrived;
- serve the record of a post its creator deleted.

It cannot:

- make a record name another post, another account or another manifest than the post it goes with: each is checked against the post's signed bytes;
- change what the post says or shows;
- make a post of one account count for another;
- deny a record it signed: a viewer that kept one can show it.

A network attacker without a hub media key cannot sign a record, so it cannot lie about the times or sign a record the hub should refuse. It can withhold a record by blocking it, and replay the record of a deleted post, as section 4 says. A network attacker cannot alter a record's times, but can choose which previously signed record to replay if eligible media keys signed conflicting records for the same post id.

## 13. The paid-partnership label

### 13.1 Decision: the label is a signed flag that the creator sets

The paid-partnership field of the post is 1 when the post is sponsored. The creator sets it in the composer, and the device key signs it with the rest of the post. A viewer shows the label whenever the signed field is 1, whatever the hub serves alongside.

Who may set it: only the creator, by signing. The creator SHOULD set it for any sponsored post, also for a deal made outside the platform, where the law requires the label too. The hub cannot add or remove it in the signed post.

What the hub does:

- For the part of a collaboration that has a price, the hub takes no draft without the label: `missing_partnership_label`, when the draft is submitted. So nobody approves a post that lacks it. A part of which a draft was submitted keeps its price, so no approved draft needs the label later. A part without a price needs no label, and its creator can set it. The same holds for a story.
- A post that its creator counts for a partnership is published without a yes of the other side, and the hub refuses it without the label with the same code. Which partnership that is stands in the request alone, not in the signed post. The same holds for a story.
- The organisation's name next to the label comes from the hub's collaboration record. It is hub data: `paid_by`, the account id of the organisation that paid, beside the post in every read of it. It is absent while the page of the organisation is not public. The viewer MUST NOT show it as the creator's word. Without it, the viewer shows the label without a name. The same holds for a story.
- The hub marks a post that a moderator found to be an undisclosed advertisement, by a decision `marked_as_ad` ([moderation](moderation.md), section 4). That mark is hub data beside the post, `"marked_as_ad": true` in every read of it, and the viewer MUST show it as the platform's, not as the creator's label. A post with the signed label never gets it. The creator cannot add the label to a published post. They publish it again with the label, under a new id, and delete the first. The same holds for a story.
- The app localises the label's text per country (plan, "Advertising labels"). The post carries only the flag.

The other side of a collaboration, such as an organisation, approves a deliverable by its post id, which covers the label with everything else. Collaborations section 10 (`docs/protocol/collaborations.md`) says how it verifies the draft. The hub then publishes exactly the envelope that was approved, and the approved post and the published post have the same id. The collaboration record stores the post id.

Rejected alternatives:

- The organisation's account id in the signed post. The creator alone would claim that an organisation paid, and it would have no say. Naming it in the signed part needs its signature too, which a later revision can add.
- A label only in the hub's records. The hub could hide it, and a viewer could not tell a sponsored post from another one.

## 14. Stories

Stories are defined by the stories protocol, `docs/protocol/stories.md`. What it takes from this document:

- A story is its own envelope structure, type code 34, context `whitespace/posts/v1/story`, signed by a device key. It holds one block in the layout of section 8, and its image names an original of an expiring manifest, checked by section 10.3.
- The hub's record of a story is the publication record of section 12.4, whose post field holds the story id. The story ends 86400 seconds after its publication time, a constant: the story has no expiry field.
- A post (type 32) never accepts a manifest that expires (section 10.2), and a viewer that asks for a post refuses a story: with `wrong_structure_type` if verification reaches the structure-type check of section 11, and with the error of an earlier step otherwise. So a story never shows in a feed as a post, and a post's media never expires under it.
- A highlight is a post: a new manifest without an expiry time for the same originals (storage section 17.3), and a new post that names it.

Why a separate type and not an expiry field in the post: a story differs in where it appears and how long, and a separate type keeps a verifier that expects a post from accepting a story by mistake.

## 15. Revocation and time

Revocation follows identity section 9.4 and storage section 12, applied to posts:

- A post signed by a device key that was revoked at time R stays valid only if the hub recorded receiving the post before R. R is the time the hub recorded the revocation.
- The hub MUST NOT publish a post it received at or after R. It MUST stop serving a post signed by a revoked key that it received at or after R. A post it received before R stays valid, also if the thief signed it: the owner deletes such posts through the hub.
- The created at field cannot decide this, because whoever holds the key can set it to any time.
- A viewer takes the receipt time only from the publication record of the post, signed by the hub media key (section 12.4), never from an unsigned answer, and refuses the post without one (section 11). At the signer lookup in steps 1, 4 and 11 of section 11, the viewer MUST use signature-authenticated key standing within the directory's freshness bound for that signer, including when the hub supplies the answer directly. If it cannot obtain such an answer, it MUST refuse at that step. It learns R from a key standing answer of the directory, signed by the hub directory key (directory section 7). The hub can still state a false receipt time or a false R, as section 12.7 says, but no one else can.

The manifest of a post follows the same rule on its own, by the manifest's receipt time, which the publication record also carries (storage section 12). A post whose manifest no longer counts fails to verify, with `wrong_signer` (section 10.3).

Times are those of storage section 13: `u64` seconds since the Unix epoch, a clock skew of 300 seconds, and sums that saturate at the largest `u64`.

- A post whose created at is more than 300 seconds after the verifier's current time fails with `not_yet_valid`.
- A post does not expire. Created at has no lower bound: a post signed long ago, such as an approved draft, verifies.
- The hub records the receipt and publication times by a clock that never goes back (identity section 12), and signs them in the publication record.
- A publication record whose publication time is more than 300 seconds after the verifier's current time fails with `not_yet_valid`, so a hub cannot date a post ahead to keep it at the top of feeds by more than the skew.
- A viewer uses one reading of its directory time floor (directory section 1) as its current time for every check of section 11, not the storage floor of storage section 13, which an app may lower.

Effects of a wrong clock: a creator whose clock is more than 300 seconds ahead of the hub's cannot post, because the hub refuses the post as `not_yet_valid`. A creator whose clock is behind can post, and the post shows at its publication time. A viewer whose clock is more than 300 seconds behind refuses new posts until real time catches up, and the app SHOULD warn the user, as storage section 13 says.

## 16. Limits

A parser MUST check each limit as soon as it has read the value the limit applies to, as in storage section 14.

| Item | Limit |
|---|---|
| bytes per post | the envelope's payload limit, 524288 bytes (storage section 14) |
| blocks per post | 1 to 32 |
| text of a text block | 1 to 65535 bytes |
| title of an audio block | 1 to 65535 bytes |
| alt text of an image or video block, or of a cover | 0 to 65535 bytes |
| width and height of a video block | 1 to 65535 pixels each |
| duration of a video or audio block | 1 to 4294967295 milliseconds |
| language tag | 0 to 35 bytes |
| extensions per list, extension value | as in storage section 14 |
| text of all text blocks of a post | 5000 grapheme clusters |
| title of an audio block | 200 grapheme clusters, no line break |
| alt text of an image or video block, or of a cover | 1500 grapheme clusters |
| code points in one grapheme cluster | 16 |
| line breaks in a row | 2 |
| clock skew | 300 seconds |

The limits in grapheme clusters, code points per cluster and line breaks belong to the publish rule. The hub checks them (section 12), and parsers do not. Everything else in the formats has a fixed length.

## 17. Versioning and extension

Posts follow storage section 15: the envelope version covers the envelope, the list of structure types, the context strings and the allowed parameter sets, and the post payload has its own version byte. An implementation MUST refuse a payload version it does not know with `unknown_version`.

Unknown values inside version 1:

- Unknown block types: keep the block, show the fallback card (section 8.2). The post stays valid.
- Unknown aspect ratios, and unknown critical extensions of a block: the block is unsupported, same as above.
- Unknown optional extensions, of the post or a block: keep them, ignore them.
- Unknown critical extensions of the post: refuse the post with `unknown_critical_extension`. A later revision uses one only for a change that an older viewer must not miss, such as an edit that replaces another post (section 5.2). Every other addition comes as a block type, a block extension or an optional extension, so older viewers keep showing posts.
- Unknown media types of an original: the viewer skips the object and shows the fallback card for the block (section 10.2).
- Unknown structure types: a verifier asks only for the type it expects. An envelope of another structure type fails with `wrong_structure_type` if verification reaches the structure-type check in section 11.
- Unknown critical extensions of a publication record: refuse the record, and so the post, with `unknown_critical_extension`. Optional ones are kept and ignored.

What each kind of change needs:

| Change | How |
|---|---|
| a new block type | a code and a body layout in a revision of this document |
| a new aspect ratio | a code in the table of section 8.4 |
| mentions and links | an optional extension of the text block (section 9.3) |
| a field that older viewers must not ignore in one block | a critical extension of that block |
| edits | a critical extension of the post, or a new payload version (section 5.2) |
| stories | structure type 34, `docs/protocol/stories.md` |
| a newer Unicode version | nothing in the format. The hub updates its data for the publish rule. Posts it published before stay valid |

A change to the layout of an existing block type is not allowed. It takes a new type code.

## 18. Error codes

### 18.1 Verification

Verification uses the codes of storage section 18 and identity section 16. An implementation MUST agree with the vectors on whether each case is accepted, and SHOULD report the same code, which it does if it performs the checks in the order this document gives.

| Code | Meaning for posts |
|---|---|
| `malformed` | the bytes break the format: truncated, trailing bytes, a forbidden zero, a value the rules forbid, a text that breaks the format rule, a language tag that is not well-formed, a block that names an original in a post without a manifest, the same original named twice, a duration of 0, a recording without a title, a publication record whose times are out of order |
| `over_limit` | a count or length above its limit: blocks, language tag, extensions |
| `unknown_version` | an envelope or payload version the implementation does not know |
| `unknown_critical_extension` | a critical extension of unknown type on the post or its publication record |
| `unsupported_algorithm` | a key or signature that is not ML-DSA-65, an unknown signature tag, or a content id with an unknown hash algorithm |
| `wrong_structure_type` | the envelope holds another structure type than a post, or than a publication record |
| `wrong_signer` | the envelope names another key than the expected one; the directory lists no hub media key under the record's signer key id, or lists that key as revoked; the directory lists no device key under the post's or the manifest's signer key id; the post's signer key is not a device key of the record's account, or the manifest's signer key not one of the manifest's account; or the hub recorded the revocation of the post's or the manifest's signer key at or before the record's receipt time of that envelope |
| `bad_signature` | the signature does not verify |
| `not_yet_valid` | created at, or the publication time of the record, lies more than the allowed skew in the future |
| `wrong_account` | the post names another account than its record, the record names another account than the viewer asked for, or the post's manifest names another account than the post |
| `manifest_mismatch` | the post names another manifest than the one given, or names one and none is given, or the reverse |
| `unknown_source` | a block names an object that is not an original of the manifest |
| `expiring_manifest` | the post names a manifest that has an expiry time. New in this document |
| `media_mismatch` | a block names an original of a known media type that does not fit the field, such as an image as the video or a video as the poster. New in this document |
| `publication_mismatch` | the viewer has no publication record for the post, or the record names another post id than the post or than the viewer asked for, or another manifest than the post. New in this document |

### 18.2 Publishing

The hub refuses a post that verified with these codes, in the `code` member of a problem details object (section 12.1). They are not verification errors: a viewer never reports them and never refuses a post for them.

| Code | Given by |
|---|---|
| `page_not_found` | a request to show a post on a page or to take it off: no organisation or project with this id takes that from the caller |
| `page_not_public` | the post names, or its author attaches it to, an organisation whose website is not verified, whose page a moderator removed, or none of whose owners has an open account. Or the post is a part with a price for another project than that of its collaboration, which not everybody reads |
| `project_public` | the request says that the author was told that only the members of a project read the post there, the project is public or goes public with this post, and the request shows the post where it did not show before |
| `draft_not_approved` | the post is a draft of a collaboration ([collaborations protocol](collaborations.md), section 10) that the other side did not approve, or a newer draft or newer terms took its place, or the money for its part is not there |
| `project_opens_later` | the post is a part with a price for the project of its collaboration, which goes public only from the time in `until` on |
| `partnership_not_running` | the request counts the post for a partnership ([collaborations protocol](collaborations.md), section 5.7) of which no paid month runs, or in which its author does not deliver |
| `unsupported_block` | a block the hub cannot show, or one that names an original of an unknown media type |
| `invalid_characters` | a text, title or alt text with a character the publish rule refuses (section 9.2) |
| `not_normalized` | a text, title or alt text not in NFC |
| `invalid_format` | a text, title or alt text with U+0020, U+00A0, U+202F or LF at an end, or more than 2 line breaks in a row, or a title with a line break |
| `cluster_too_long` | a grapheme cluster of more than 16 code points |
| `too_long` | the text blocks together above 5000 grapheme clusters, an alt text above 1500 or a title above 200 |
| `unused_media` | an original of the manifest that no block names |
| `aspect_mismatch` | an image whose pixel size does not match its block's aspect ratio, a video that is shown at another size than its block states, or a poster without the shape of its video |
| `media_not_scanned` | a video, a recording or an image the hub has not finished with: registering the manifest again helps, unless the image is delisted (section 12.1, step 6) |
| `media_refused` | a video or a recording the hub refused or delisted: nothing helps |
| `duration_mismatch` | a video or a recording that plays for another time than its block states |
| `unsupported_ratio` | a video narrower than 9:16 or wider than 16:9 |
| `poster_missing` | a video block without a poster |
| `missing_partnership_label` | without the label: the draft of a part with a price, a post or a story, and one of either that the request counts for a partnership. For a part it is the answer to the draft, not to a publication |

The hub also refuses a post with the verification codes of section 18.1. The hub also refuses a post with `wrong_signer` when its receipt time is at or after the key's recorded revocation time.

## 19. Test vectors

The file `crates/ws-protocol/tests/vectors/posts-v1.json` holds machine-readable test vectors. As for the storage and identity vectors, the vectors decide when this document and the reference implementation disagree, and the reference tests check every vector and regenerate the file on each change.

The file is JSON with these members:

- `keys`: the signing keys by name, as in the storage vectors: `algorithm`, `seed`, `verifying_key` and `key_id`. They are keys of the storage vectors, except `second-device`, a second device key of `account` that only these vectors use.
- `accounts`: account ids by name, in hex.
- `manifests`: media manifests by `name`, each with its `envelope` (hex), the `key` that signed it, the `key_account` the directory lists that key for, and its manifest `id` in text form. Each verifies by storage section 8 at the time of every case that uses it, except `bad-signature`, the manifest `photo` with the last byte of its signature changed, and `truncated`, the manifest `photo` without its last byte, whose envelope does not parse.
- `posts`: the checks the hub runs when it receives a post, steps 4 to 11 of section 11. Each case has `envelope` (hex), `directory` (the directory's answers, see below), `account` (the account of the publication request), `manifest` (the name of the manifest envelope given, or `null`), `receipts` (`post_received_at`, and `manifest` and `manifest_received_at`: the manifest the hub recorded receiving with the post, by name, and when, or `null`), `now`, and `expected`: either `{"result": "error", "code": ...}`, or `{"result": "ok", "id": ..., "contents": ...}` with the post id and every parsed field. No key is revoked. A block in `contents` has its `type` and its fields; an unsupported block has `"unsupported": true` and its `body` in hex. A case that verifies also has `publish`: the outcome of the checks of section 12.1 that need no decoded image and no collaboration, steps 3 to 5, as `{"result": "ok"}` or `{"result": "error", "code": ..., "block": ...}`.
- `publications`: the whole procedure of section 11 for a viewer. Each case has `record` (the publication record envelope in hex), `post` (the name of the case of `posts` whose `envelope` and `manifest` the viewer has), `directory` (the directory's answers the viewer holds, see below), `requested_post` (the name of the case of `posts` whose post id the viewer asked for, or `null`), `requested_account` (by name, or `null`), `now`, and `expected`: an error code, or `{"result": "ok", "id": ..., "contents": ...}` with the content id of the record and its parsed fields.
- `texts`: texts for the two rules of section 9, as `text` (the bytes in hex, which need not be UTF-8), `format` (the outcome of a post with one text block of these bytes) and `publish` (the outcome of the publish rule for it, or `null` when the format rule refused it).

The `directory` of each case of `posts` and `publications` holds one answer per key, each with `key` (by name), `role` (`device` or `hub-media`), `account` (for a device key, the account it acts for, by name, else `null`) and `revoked_at` (when the hub recorded the key's revocation, or `null`). A key the list does not name has no answer, and a lookup of it fails with `wrong_signer`. Each answer stands for one that meets the freshness rule of section 11.

To test an implementation, run each case of `posts` and `publications` with the inputs it lists, and compare with `expected` and `publish`. Run them on the bytes, in the order of section 11: the content id of the raw post bytes is compared with the record before the post envelope is parsed, and the content id of the raw manifest bytes with the post before the manifest envelope is parsed. Some cases fail in two ways at once, and only that order gives their expected code. The signatures were made in the deterministic mode of FIPS 204, so an implementation can reproduce every envelope byte for byte from the seeds.

The publish outcomes depend on the Unicode data of the publish rule. The texts of the vectors use characters whose properties have not changed in the Unicode versions in use, so any current implementation gets the same outcomes.

The command that regenerates the file is in its `regenerate` member:

```sh
WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test post_vectors
```

Regenerating is only for deliberate changes to the format. A change that alters the vectors is a change to the protocol, and this document changes with it.

## 20. Open questions

These are undecided. None of them blocks version 1 of the format.

1. How the other side of a collaboration approves a story. Answered by section 10 of `docs/protocol/collaborations.md`.
2. Whether a short video loops. The video block (section 8.6) does not say.
3. Mentions and links as an optional extension of the text block (section 9.3): the byte ranges, how the hub checks that a mentioned account exists, and whether a mentioned account can remove itself from a post it did not sign.
4. Edits (section 5.2). Constraints: an edit names the post id it replaces, comes from the same account, and older viewers must not show it as an unrelated post.
5. A signed deletion (section 5.3), type code 35. The open part is who may sign one: any device key, which lets a thief delete posts that cannot come back, or the root key only, which is often offline. A hub-side delay with a way to restore may answer it.
6. The organisation's name in the signed part of a sponsored post, signed by the organisation as well (section 13).
7. One implementation of the character rule for posts and for profiles. The rule of section 9.2 is the bio rule of the profiles module with LF, U+00A0 and U+202F allowed, and the reference implementation has it twice. The two already differ in those spaces: bios refuse U+00A0 and U+202F, posts allow them. The profiles module should use the one in the protocol crate, with the bio rule's own differences as parameters, so the two never drift further, and bios should probably allow the same spaces.
8. Which Unicode version the hub's publish rule uses, and how it upgrades. A post published under an older version stays valid, and the hub never re-checks published posts against newer data.
9. Whether the hub checks language tags against the registry of BCP 47, and refuses invalid tags such as a duplicate variant, before it publishes.
10. A cargo-fuzz target for the publication record parser, which this version covers with property tests. The post parser has one.
11. The concrete limits of section 16 and the aspect ratios of section 8.4 are a first choice and need checking against real posts before version 1 is frozen: 32 blocks, 5000 grapheme clusters of text, 1500 of alt text, 200 of a title, and the six ratios.
12. Whether the publication record should carry the creator's signed publication request, so that a viewer can check that the account asked for the post to be published, which section 12.7 leaves to the hub's honesty. The request is about 4.5 KB and its canonical form includes the path and query of an HTTP request, which a viewer would have to rebuild.
