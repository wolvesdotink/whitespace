# Whitespace comments protocol, version 1

Status: draft, 2026-12-20. The reference implementation is the `comment` module of `crates/ws-protocol`.

This document defines what a comment is on the wire: what the writer signs, how it is encoded, what the hub checks when it receives a comment, the record the hub signs for it, what the hub adds without a signature, and how a viewer verifies a published comment. It is written so that anyone can build a writer, a viewer or a hub from this text alone, under any licence, without our code.

It does not cover the HTTP API that moves comments between the app and the hub, which `crates/modules/comments/README.md` describes, nor the reviewer that decides whether a comment is published. The posts protocol, `docs/protocol/posts.md`, defines the post a comment answers, and this document reuses its envelope, text rules, language tag and error codes. It refers to its sections as "posts section N", and to the other protocol documents the same way.

## Contents

1. Conventions
2. Overview
3. Roles and trust
4. Threats
5. Identity of a comment
6. Comment
7. Comment record
8. Text and limits
9. Verifying a published comment
10. Receiving a comment
11. What the hub adds
12. Revocation and time
13. Versioning and extension
14. Error codes
15. Test vectors
16. Open questions

## 1. Conventions

The conventions of posts section 1 apply: the key words MUST, SHOULD and MAY, unsigned big-endian integers, `bytes[n]`, BLAKE3, ML-DSA in pure mode with a context string, UTF-8, grapheme clusters and NFC.

## 2. Overview

A writer answers a post with a short text. The writer's device signs the comment with a device key and sends it to the hub in a signed request. The hub checks it, records when it received it, signs a comment record with its media key, and keeps both. A reviewer then judges the manner of the text. A comment that passes is published: the hub serves it with its record, in the order it published comments under that post. A comment the reviewer sends back or holds stays visible to its writer only, with a reason.

A viewer shows a comment only with a verified record, and only under the post the record and the comment both name.

## 3. Roles and trust

- Writer: an account with a device key (identity section 6). It signs comments and nothing else here.
- Hub: receives comments, records their receipt time, signs records with the hub media key (storage section 3, posts section 12.5), runs the review and serves published comments. It holds no device key, so it cannot write a comment in a writer's name.
- Post's author: the account of the post. It may hide comments under the post, show them again and accept no more of them. For a post of an organisation, whoever may publish in its voice does this, with a request that their own device key signs. An organisation writes no comment: its voice key signs none, and a comment by a member is that person's own.
- Reviewer: a service the hub hands the text and language of a waiting comment. It sees nothing that names the writer, and answers with a verdict from a closed set (section 11). It is trusted by the hub, not by viewers: nothing a viewer checks depends on it.
- Viewer: anyone who reads the comments of a post. It trusts the directory's answers for device keys and the hub media key (directory protocol), and nothing else the hub says about what a comment says.

## 4. Threats

A malicious hub, or a thief of the hub media key, can withhold comments, publish a comment the reviewer never passed, date a receipt back so that a comment of a revoked key counts, and order comments as it likes. It cannot change what a comment says, move a comment to another post, or make a comment of one account count for another: each is checked against the writer's signed bytes (section 9).

A thief of a writer's device key can sign comments until the hub records the revocation. Comments the hub received at or after that time never verify (section 12).

A network attacker without a key can block and replay, as posts section 4 says, and nothing more.

What this design does not protect: who reads which comments. The hub serves published comments without a signed request, and so can learn no more than any web server learns from a request (plan, principle 3). The review result of a comment that was not published stays between the writer and the hub.

## 5. Identity of a comment

### 5.1 Decision: the comment id is the content id of the envelope

A comment is named by the content id (storage section 5) of its exact envelope bytes, as posts are (posts section 5.1). The writer knows the id before it sends the comment, so a retried send names the same comment, and the hub can make the send idempotent without a second identifier.

Rejected alternative: an id the hub assigns. A retry after a lost answer would make a second comment.

### 5.2 Decision: no edits, a rephrased comment is a new comment

A comment cannot change after it is signed. When the reviewer sends a comment back, the writer signs a new comment with the new text and asks the hub to let it replace the one sent back. The hub links the two in its own data, unsigned (section 11), and deletes the old one.

Rejected alternative: a signed field that names the comment it replaces. It would make the reviewer's decision about one comment visible in the signed bytes of another, which viewers keep, while a comment sent back is the writer's business alone.

### 5.3 Decision: deletion is a signed request to the hub

As for posts (posts section 5.3): the writer asks the hub to delete a comment in an identity section 10 signed request. No signed statement of deletion exists, and a viewer that kept a comment and its record can still verify them.

While a moderation case needs a comment, the hub MAY keep it after its writer or the post's author deleted it, for its moderators alone ([moderation](moderation.md) section 3.1). It answers for it as for any deleted comment, to its writer too.

## 6. Comment

### 6.1 Decision: a comment is its own envelope structure, signed by a device key

A comment travels in the envelope of storage section 6.2, as structure type 64, signed by a device key of the writer's account. Its own type, so that a comment never passes as a post or the reverse: a verifier asks only for the type it expects.

### 6.2 Structure types and context strings

| Type code | Structure | Signer | Parameter set | Context string (ASCII) |
|---|---|---|---|---|
| 64 | comment | device key | ML-DSA-65 | `whitespace/comments/v1/comment` |
| 65 | comment record | hub media key | ML-DSA-65 | `whitespace/comments/v1/record` |

Codes 64 to 79 are for this document. Version 1 defines codes 64 and 65. No other protocol may use a context string that starts with `whitespace/comments/`. Storage section 6.5, identity section 7.3, posts section 6.2, directory section 5.2 and collaborations section 7 list the other codes.

### 6.3 Payload

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| account | `bytes[16]` | the writer's account |
| post | `bytes[33]` | the post id of the post this comment answers, a content id (posts section 5.1) |
| created at | `u64` | the writer's device time, a claim |
| language length | `u8` | 0 to 35 |
| language | `bytes[language length]` | a language tag by posts section 9.4, or nothing |
| text length | `u16` | 1 to 65535 |
| text | `bytes[text length]` | by the format rule of posts section 9.1 |
| extensions | extension list | storage section 6.6 |

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. A post id with an algorithm byte other than `0x01`: `unsupported_algorithm`.
3. A language length above 35: `over_limit`. A language tag that is not well-formed: `malformed`.
4. A text length of 0, or a text that breaks the format rule: `malformed`.
5. The extension list, strict: an unknown critical extension is `unknown_critical_extension`. Then no trailing bytes.

A short read anywhere is `malformed`.

### 6.4 Decision: comments answer posts only, with room for threads

In version 1 a comment answers a post and nothing else. Threads would need rules this version does not have: who sees a reply to a comment that is later deleted, how a reviewer judges a reply without the comment it answers, how paging works across levels.

The format leaves room: extension type 2 is reserved for a later revision, as the comment id that a reply answers. It is critical (even), so a viewer of version 1 refuses a reply rather than showing it as if it answered the post.

Rejected alternatives: a reply field in version 1, unused until threads come, which would freeze a layout before its rules are known; no room at all, which would need a new payload version for threads.

### 6.5 Decision: the comment names its post by post id

The post id is the content id of the post's exact envelope, so it names one post and no other. A comment signed for one post never verifies under another: the hub's record names the post, and a viewer checks both against the post it asked for (section 9). The hub cannot move a comment, and a writer cannot sign one comment for many posts.

## 7. Comment record

### 7.1 Layout

Structure type 65, signed by the hub media key. The hub signs one when it accepts a comment.

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| comment | `bytes[33]` | the comment id, a content id |
| post | `bytes[33]` | the post id the comment answers, a content id |
| account | `bytes[16]` | the account the hub received the comment from |
| received at | `u64` | when the hub first received the comment, hub clock |
| extensions | extension list | storage section 6.6 |

Parsing, in this order: version other than 1 is `unknown_version`; a comment id or post id with an algorithm byte other than `0x01` is `unsupported_algorithm`; then the extension list, strict, and no trailing bytes.

Verifying: storage section 6.2 as structure type 65, with the hub media key that the directory lists under the record's signer key id. No hub media key under that key id, or one the directory lists as revoked: `wrong_signer`. Then parsing, then `not_yet_valid` if received at lies more than 300 seconds after the verifier's current time.

### 7.2 Conflicting records

Two records conflict when they name the same comment id and differ in the post, the account or the receipt time. A viewer that holds two verified records that conflict MUST withhold the comment, as for posts (posts section 12.5). Two records that differ only in their extensions or signatures do not conflict.

### 7.3 Decision: the hub signs the record at receipt, and serves it only once published

The hub signs the record in the request that receives the comment, when it holds the hub media key. The worker that publishes the comment after review holds no key. The record says only what the hub knew at receipt: this comment, this post, this account, this time. It does not say that the comment was published, or when.

The hub MUST NOT serve the record of a comment before it publishes the comment. So a viewer that holds a record knows the hub chose to publish the comment, and a comment that waits, was sent back or was held never leaves the hub with a record.

Rejected alternatives:

- A record signed at publication with the publication time in it, as for posts. It would put the hub media key into the worker that runs the review, a second process holding the key that can sign whatever viewers accept.
- No record: a viewer would take the receipt time, and so revocation, from an unsigned answer, which the plan rules out.

## 8. Text and limits

The text follows posts section 9: the format rule for every reader, and the publish rule for the hub, with its codes. Plain text only, one language tag, no media.

| Item | Limit |
|---|---|
| text | 1 to 65535 bytes (format rule) |
| text | 2000 grapheme clusters and 10000 bytes (publish rule) |
| language tag | 0 to 35 bytes |
| extensions per list, extension value | as in storage section 14 |
| code points in one grapheme cluster, line breaks in a row | as in posts section 16 |
| clock skew | 300 seconds |

### 8.1 Decision: 2000 grapheme clusters

A comment answers a post, and a post holds 5000 (posts section 16). 2000 leaves room for a considered answer of several paragraphs and keeps a single comment from outweighing the post it answers. It also bounds what the reviewer reads per comment, which is the hub's main cost per comment.

Rejected alternatives: 5000 like posts, which invites essays under a photo and costs the reviewer more for each; 500, short enough to push people towards curt answers, the manner the review exists to discourage.

### 8.2 Decision: 10000 bytes as well

A grapheme cluster may hold up to 16 code points, so 2000 clusters alone let a text of 65535 bytes through, the most the format holds, and the reviewer would read that much for one comment. The publish rule also refuses a text of more than 10000 bytes of UTF-8 with `too_long`. A text in any script fits: 2000 clusters of 3 bytes each, as in Chinese or Japanese, are 6000 bytes, and 2000 clusters of 5 bytes on average still fit. Only texts of long clusters, such as many emoji with modifiers, meet the byte bound first.

Rejected alternative: clusters only, which lets a single comment cost the reviewer more than six times what a comment of 2000 clusters in Latin script costs.

### 8.3 Decision: no media in comments

A comment carries text only. Images in comments would need the storage flow, scanning and a review of images, for little gain in a conversation about one post.

## 9. Verifying a published comment

A viewer that shows a comment as published, in this order:

1. Verifies the record by section 7.1: `wrong_structure_type`, `unsupported_algorithm`, `wrong_signer`, `bad_signature`, the parse errors, `not_yet_valid`.
2. If it asked for the comments of a post, compares that post id with the record's: another post is `publication_mismatch`.
3. Computes the content id of the raw comment bytes. It differs from the record's comment id: `publication_mismatch`. Then parses the envelope by storage section 6.2, with its errors.
4. Looks up the signer key id of the comment envelope in the directory. No device key under that key id, a key that acts for another account than the record's, or a key whose revocation the hub recorded at or before the record's received at: `wrong_signer`.
5. Verifies the envelope as structure type 64 with that key: `wrong_structure_type`, `unsupported_algorithm`, `bad_signature`.
6. Parses the payload by section 6.3.
7. The comment names another account than the record: `wrong_account`.
8. The comment names another post than the record: `publication_mismatch`.
9. Created at more than 300 seconds after the verifier's current time: `not_yet_valid`.

At the signer lookups of steps 1 and 4, the viewer uses signature-authenticated key standing within the directory's freshness bound, as posts section 11 says, and one reading of its directory time floor for every time check. The reference implementation gives a viewer one entry point, `DirectoryState::verify_published_comment`, which resolves the answers and runs these steps.

A viewer need not verify the post a comment answers to verify the comment. It shows comments under a post it verified, and step 2 ties each comment to that post.

A viewer checks the text by the format rule of section 6.3 only, not by the publish rule of section 8, which is the hub's. So it accepts a published comment of more than 10000 bytes, up to the 65535 the format holds, that an older hub with another publish rule published.

What a viewer may conclude: the writer's device signed this text as an answer to this post, and the holder of the hub media key states it received it from this account at this time and chose to publish it. Nothing about whether the comment still exists, nor about the reviewer's verdict beyond the hub's choice.

### 9.1 Decision: the writer verifies its own comments without a record

A writer reads its comments that are not published, and those a moderator removed, on any device of its account. The hub serves each envelope with the receipt time it recorded, unsigned, and beside them the directory's answers for the keys that signed them. The writer's client runs steps 4 to 9 of section 9 but step 8, with its own account and that receipt time in place of the record's.

The client MUST hold its account's root key from its own store or the recovery phrase, not from the hub's statement. Then only a device key that root key certified counts, and the hub cannot show a person words as their own that no device of theirs signed.

A comment of a key that was revoked since still verifies, if the hub received it before the revocation: it was the writer's own when it was sent, and the writer can rewrite, appeal or delete it from any device. The receipt time is unsigned here, unlike in the record, and nothing else says when the hub received the comment. Two things follow that the record rules out. A hub that lies about the time leaves no signed proof of it. And whoever holds a stolen, revoked device key of the account and can change the hub's answers on their way, without the hub media key, can make a comment they sign after the revocation verify. This protocol trusts no transport to prevent that.

We accept both. Only the account's own clients read these answers, so such a comment shows to its owner alone, as one others do not see, and the owner can delete it. Section 9 still refuses it for every other reader.

Rejected alternatives: serving the record with the comment, which section 7.3 rules out before publication; checking against the key of the reading device alone, which hides the writer's comments from their next device.

## 10. Receiving a comment

The hub MUST require an identity section 10 signed request from the writer's account that carries the comment envelope, and in it, in this order:

1. The post the comment answers is published, not deleted, and its author's account is not deleted: otherwise `post_not_found`.
2. The writer's account is not deleted: otherwise `account_deleted`.
3. The hub's key configuration is usable, as for posts.
4. Verifies the comment by steps 4 to 9 of section 9, with the request's account in place of the record's, the receipt time it records now, the key standing it recorded, and its own clock: the codes of those steps. A comment that names another account than the request is `wrong_account`.
5. The comment carries no extension: otherwise `unreviewed_extension`. The reviewer reads the text and its language and nothing else, so the hub publishes nothing else. An optional extension of any type is refused here; a reply, extension type 2, is refused earlier, at parsing in step 4, with `unknown_critical_extension`, and a later hub that parses replies refuses them here until its review reads them.
6. The publish rule of posts section 9.1 on the text, then the limits of section 8: `invalid_characters`, `not_normalized`, `invalid_format`, `cluster_too_long`, `too_long`.
7. The writer has fewer comments waiting for review than the hub allows, 20 for the reference hub: otherwise `too_many_waiting`. The bound is the hub's, and keeps one writer's comments from filling the review. Before it, no block stands between the writer and the post's author, in either direction: otherwise `comment_not_allowed`, which does not name a block. Before that, the post takes comments of the writer, as its author set it: otherwise `comments_closed`, or `followers_only` where it takes those of followers.
8. Signs the record of section 7 with the hub media key, and stores the comment as waiting for review.

After step 4, a comment the hub already holds is answered with what the hub holds, not received again: step 4 uses the first receipt time, and it stays. A comment the writer deleted stays deleted: the hub refuses to receive the same comment id again with `comment_deleted`.

A refusal is a problem details object (RFC 9457) with the code in its `code` member. The HTTP API maps each code to a status.

## 11. What the hub adds

For each comment, the hub keeps outside the writer's signature:

- the receipt time, which the record states;
- the review state: waiting, published, sent back, held, unreviewable (the hub could not get a verdict about it, which is no judgement of its manner), hidden (the post's author took it out of the post's list, by itself or by blocking its writer, which is no judgement of its manner either), withheld (a moderator's decision removed it, see [moderation requests](moderation.md)), or deleted;
- for a comment sent back or held, the reason, a code from a closed set;
- for a published, hidden or withheld comment, the publication time and its position among the comments of its post;
- for a comment that replaced one sent back, the id of the one it replaced;
- whether the post's author pinned it;
- the private project the post stood in when the writer sent it, if it did. Then only the members of that project read the comment, also once the project is public.

None of these are signed, and a viewer MUST NOT read them as part of what the writer signed. The publication time and the order are the hub's word, like the order of feeds (posts section 12.3).

### 11.1 Decision: reasons come from a closed set

A reason is a code about the manner of a comment, not its opinion. Each describes what a reviewer can see in the text alone:

| Code | Meaning |
|---|---|
| `personal_attack` | attacks a person instead of answering what they said or showed |
| `mockery` | mocks or belittles |
| `demeaning_language` | demeaning words about a person or a group |
| `threat` | threatens harm |
| `sexual_remark` | a sexual remark about a person |

The client shows each code in the writer's language, as a sentence that describes the comment and does not accuse its writer. These are the sentences for English and German; a client may word them differently in the same spirit:

| Code | English | German |
|---|---|---|
| `personal_attack` | This comment reads as an attack on a person rather than an answer to what they said or showed. | Dieser Kommentar liest sich wie ein Angriff auf eine Person statt wie eine Antwort auf das, was sie gesagt oder gezeigt hat. |
| `mockery` | This comment reads as mocking or belittling. | Dieser Kommentar liest sich spöttisch oder herabsetzend. |
| `demeaning_language` | This comment uses words that demean a person or a group. | Dieser Kommentar enthält Wörter, die eine Person oder eine Gruppe herabwürdigen. |
| `threat` | This comment reads as a threat. | Dieser Kommentar liest sich wie eine Drohung. |
| `sexual_remark` | This comment contains a sexual remark about a person. | Dieser Kommentar enthält eine sexuelle Bemerkung über eine Person. |

The hub never passes text that a model wrote to the writer: the reviewer answers with a code, and an answer outside the set is a failed review, not a verdict.

Rejected alternative: the reviewer's own words. They would come in one language, could say anything, and could repeat or quote what the review refused.

### 11.2 Decision: no reason for promotion or repetition

Whether a comment promotes something, or repeats what its writer already said elsewhere, is a question of purpose and of the writer's other comments, not of the manner of one text. A reviewer that reads one comment's text is the wrong judge of it. Rate limits bound repetition today, and reporting will handle promotion when it comes.

Rejected alternative: a reason `off_topic_promotion` in the closed set. It would ask the reviewer about the writer's intent, which it cannot see, and would send back comments that only mention a product or a link in good faith.

## 12. Revocation and time

Revocation follows posts section 15, by the comment's receipt time in its record:

- A comment signed by a device key revoked at time R counts only if the hub received it before R. The hub refuses a comment it receives at or after R with `wrong_signer`.
- Created at cannot decide this, and does not decide the order either. It has no lower bound, and fails with `not_yet_valid` more than 300 seconds ahead of the verifier's clock.
- A record whose received at lies more than 300 seconds ahead fails with `not_yet_valid`.

## 13. Versioning and extension

As posts section 17: the payload has its own version byte, unknown optional extensions are kept and ignored by a viewer, unknown critical extensions refuse the comment or the record with `unknown_critical_extension`.

A hub publishes only what its reviewer read (section 10, step 5). So a new extension of the comment, optional or critical, also needs a hub whose review reads it: until then the hub refuses every comment that carries it with `unreviewed_extension`, and a writer's app must not send it.

| Change | How |
|---|---|
| replies to comments | the critical extension type 2 (section 6.4), and a hub whose review reads the comment answered |
| mentions and links | an optional extension, and a hub whose review reads it |
| a new field older viewers must not miss | a critical extension, or a new payload version |

## 14. Error codes

### 14.1 Verification

The codes of posts section 18.1, with these meanings for comments:

| Code | Meaning for comments |
|---|---|
| `malformed` | the bytes break the format: truncated, trailing bytes, an empty text, a text that breaks the format rule, a language tag that is not well-formed |
| `over_limit` | a language tag or extension list above its limit, a text above 65535 bytes |
| `unknown_version` | an envelope or payload version the implementation does not know |
| `unknown_critical_extension` | a critical extension of unknown type on the comment or its record, such as a reply in version 1 |
| `unsupported_algorithm` | a key or signature that is not ML-DSA-65, or a content id with an unknown hash algorithm |
| `wrong_structure_type` | the envelope holds another structure type than a comment, or than a comment record |
| `wrong_signer` | no hub media key under the record's signer key id, or one listed as revoked; no device key under the comment's signer key id; a device key of another account; a key revoked at or before the receipt |
| `bad_signature` | the signature does not verify |
| `not_yet_valid` | created at, or the record's received at, more than the allowed skew in the future |
| `wrong_account` | the comment names another account than its record, or than the request that sent it |
| `publication_mismatch` | the record names another post than the viewer asked for, or another comment id than the bytes, or the comment answers another post than its record names |

### 14.2 Receiving

The publish codes of posts section 18.2 that apply to text, with `too_long` for a text above 2000 grapheme clusters or 10000 bytes, and the hub codes of section 10, among them `unreviewed_extension` for a comment with an extension and `too_many_waiting` for a writer with as many comments waiting for review as the hub allows.

## 15. Test vectors

The file `crates/ws-protocol/tests/vectors/comments-v1.json` holds machine-readable test vectors. As for the posts vectors, the vectors decide when this document and the reference implementation disagree, and the reference tests check every vector and regenerate the file on each change.

The file is JSON with these members:

- `keys`: the signing keys by name, as in the posts vectors: `algorithm`, `seed`, `verifying_key` and `key_id`. `creator-ml-dsa-87` is an ML-DSA-87 key of `account`, which a comment cannot use: its case fails with `unsupported_algorithm`.
- `accounts`: account ids by name, in hex.
- `posts`: the posts comments answer, by name, each with its envelope `bytes` (hex) and its post `id` in text form. The vectors only need their ids.
- `comments`: the checks the hub runs when it receives a comment, step 4 of section 10 (steps 4 to 9 of section 9) and then steps 5 and 6. Each case has `name`, `description`, `envelope` (hex), `directory` (the directory's answers, see below), `account` (the account of the request, by name), `received_at` (the receipt time the hub records), `now`, and `expected`: either `{"result": "error", "code": ...}`, or `{"result": "ok", "id": ..., "contents": ...}` with the comment id and every parsed field. A case that verifies also has `receive`: the outcome of steps 5 and 6, as `{"result": "ok"}` or `{"result": "error", "code": ...}`.
- `records`: the whole procedure of section 9 for a viewer. Each case has `name`, `description`, `record` (the comment record envelope in hex), `comment` (the name of the case of `comments` whose `envelope` the viewer has), `directory`, `requested_post` (the name of the post whose comments the viewer asked for, or `null`), `now`, and `expected`: an error code, or `{"result": "ok", "id": ..., "contents": ..., "comment": ...}` with the content id of the record, its parsed fields, and the parsed fields of the comment.

The `directory` of each case holds one answer per key, each with `key` (by name), `role` (`device` or `hub-media`), `account` (for a device key, the account it acts for, by name, else `null`) and `revoked_at` (when the hub recorded the key's revocation, or `null`). A key the list does not name has no answer, and a lookup of it fails with `wrong_signer`. Each answer stands for one that meets the freshness rule of posts section 11.

To test an implementation, run each case with the inputs it lists, on the bytes, in the order of sections 9 and 10, and compare with `expected` and `receive`. Some cases fail in two ways at once, and only that order gives their expected code. The signatures were made in the deterministic mode of FIPS 204, so an implementation can reproduce every envelope byte for byte from the seeds. The publish outcomes depend on Unicode data, as posts section 19 says for its texts.

The command that regenerates the file is in its `regenerate` member:

```sh
WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test comment_vectors
```

Regenerating is only for deliberate changes to the format. A change that alters the vectors is a change to the protocol, and this document changes with it.

## 16. Open questions

None at present.
