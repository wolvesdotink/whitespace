# Whitespace stories protocol, version 1

Status: draft, 2026-12-20. The reference implementation is the `story` module of `crates/ws-protocol`.

This document defines what a story is on the wire: what the creator signs, how it is encoded, the record the hub signs when it publishes a story, when a story ends, and how a viewer verifies a story and refuses it once it has ended. It is written so that anyone can build a composer, a viewer or a hub from this text alone, under any licence, without our code.

It does not cover the HTTP API that moves stories between the app and the hub, beyond what section 15 says the hub answers for the story row, nor view counts, likes of stories, the archive or highlights. The posts protocol, `docs/protocol/posts.md`, defines the blocks, text rules, media checks and publication record that a story reuses, and this document refers to its sections as "posts section N", and to the other protocol documents the same way.

## Contents

1. Conventions
2. Overview
3. Roles and trust
4. Threats
5. Identity of a story
6. Encoding, signatures and the record
7. Story
8. Expiry
9. Verifying a story
10. Publishing
11. Versioning and extension
12. Error codes
13. Test vectors
14. Open questions
15. The story row

## 1. Conventions

The conventions of posts section 1 apply: the key words MUST, SHOULD and MAY, unsigned big-endian integers, `bytes[n]`, BLAKE3, ML-DSA in pure mode with a context string, UTF-8, grapheme clusters and NFC. Times are those of storage section 13: `u64` seconds since the Unix epoch, a clock skew of 300 seconds, and sums that saturate at the largest `u64`.

## 2. Overview

A story is one image or video in the 9:16 frame, or one text card, that fills the screen and disappears 24 hours after it is posted (plan, "Stories"). An image or a video can carry a few words, and every story can mention one account.

1. For an image, the composer crops the photo to 9:16 and uploads it, and signs a media manifest that lists it and expires, as storage sections 8 and 17 describe.
2. The composer signs the story. An image story names the manifest by manifest id and the photo by content id, as an image block of a post does.
3. The app asks the hub to publish the story in a signed request. The hub verifies it, publishes it, and signs a publication record for it with the hub media key (posts section 12.4), which states when the hub received and published it.
4. A viewer gets the record, the story and, for an image, the manifest. It verifies them by section 9, and shows the story until 24 hours after the publication time in the record, less the clock skew (section 8).

## 3. Roles and trust

The roles of posts section 3, with one change: the hub's publication time decides when a story ends, so the hub is trusted for that time as it is trusted for the order of feeds. The creator is trusted for the content, the language and the paid-partnership label, and for nothing about time.

## 4. Threats

A malicious hub, or a thief of the hub media key, can withhold a story, sign its record with a publication time of its choice within the bounds of section 8, and serve a story after it ended. It cannot:

- change what a story shows, its language or its label, or show it as another account's. The creator's device key signs them, and a viewer checks the record against the story (section 9).
- make a viewer that follows this document show a story after it ended. The viewer reads the end from the signed record and compares it with its own clock (section 8).
- keep a story live by signing its record again with a later publication time. A viewer refuses a record published 300 seconds or more after the story's created at (section 8.3), and an image story also ends with its manifest, whose expiry time the creator signed (storage section 8.1).
- put other words on a picture, take them away or move them, or name another account than the creator mentioned (sections 7.5 and 7.6). It can hide a mention, and it can then not change whom the story mentioned.
- show a post as a story or a story as a post. Each has its own structure type, and a viewer asks only for the one it expects.

A thief of a device key can sign stories until the hub records the revocation. A story the hub received at or after that time never verifies (section 9, step 5).

A network attacker can block and replay, as posts section 4 says. A replayed story that ended is refused by the viewer's clock.

### What expiry cannot promise

The plan says it plainly, and so does this protocol: expiry means viewers that follow this document stop showing a story and the hub stops serving it. It does not mean no copy exists.

- Anyone who saw a story can have kept a screenshot, or the bytes.
- A storage provider that ignores the protocol can keep the bytes (storage section 17.5).
- A viewer whose clock is behind by more than the skew, or that lost its time floor, can show a story it already holds after its end (section 8.4).
- A dishonest hub can date the publication up to 300 seconds later than the story's created at, and so extend the story by up to 300 seconds. If the creator's device clock also runs ahead, so that its created at lies up to 300 seconds after a viewer's clock, such a hub can extend the story by up to 600 seconds. By a viewer's clock, no viewer shows a story at or after its created at plus 86400 seconds.

## 5. Identity of a story

The story id is the content id (storage section 5) of the whole story envelope, signature included, as for posts (posts section 5.1). A story never changes: a new story is a new envelope with a new id. The creator deletes a story through a signed request to the hub, as for posts (posts section 5.3), and no signed statement of deletion exists. While a moderation case needs a deleted story, the hub MAY keep it with its media for its moderators alone, as it may keep a post.

## 6. Encoding, signatures and the record

### 6.1 Structure types and context strings

| Type code | Structure | Signer | Parameter set | Context string (ASCII) |
|---|---|---|---|---|
| 34 | story | device key | ML-DSA-65 | `whitespace/posts/v1/story` |
| 33 | publication record | hub media key | ML-DSA-65 | `whitespace/posts/v1/publication` |

Type 34 is the code posts section 6.2 set aside for stories. A story travels in the envelope of storage section 6.2, signed by a device key of the creator's account. The signed message, the parsing of the envelope and the order of its checks are those of storage section 6.2.

### 6.2 Decision: the publication record of posts is the story's record

The hub signs the publication record of posts section 12.4 for a story, unchanged: its post field holds the story id, and its manifest fields name the story's manifest and when the hub received it. It states when the hub received the story, which decides whether a story of a revoked key counts, and when it published it, which decides when the story ends.

Why: a story needs the same statement as a post, with the same fields and the same rules for rotation and conflicting records (posts section 12.5). The record cannot make a story pass as a post: it names an envelope by its content id, a story's envelope has type 34, and a viewer that asks for a post refuses it with `wrong_structure_type`, as one that asks for a story refuses a post.

Rejected alternative: a story record of its own type and context. It would hold the same fields, need a second parser and verifier, and prevent no attack the structure type does not already prevent.

## 7. Story

Structure type 34, signed by a device key of the account.

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| account | `bytes[16]` | the creator's account id |
| created at | `u64` | seconds since the Unix epoch, creator's clock |
| language length | `u8` | 0 to 35; 0 means no language |
| language | `bytes[language length]` | a language tag, posts section 9.4 |
| paid partnership | `u8` | 0 without the label, 1 with it, posts section 13 |
| manifest flag | `u8` | 0 for a text story, 1 for an image or a video |
| manifest | `bytes[33]`, only if the flag is 1 | the manifest id of the story's media manifest, a content id |
| block | posts section 8.1 | one block: a text block, or an image or a video block in the 9:16 frame |
| extensions | extension list | storage section 6.6, strict |

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. Language length above 35: `over_limit`. A language that breaks posts section 9.4: `malformed`.
3. Paid partnership other than 0 or 1: `malformed`.
4. Manifest flag other than 0 or 1: `malformed`. A manifest id with an algorithm byte other than `0x01`: `unsupported_algorithm`.
5. The block by posts section 8, with its errors.
6. A block that is not a text, image or video block this version can show: another type, an audio block among them, an image with an aspect ratio this version does not know, or a block with a critical extension this version does not know: `unsupported_block`.
7. An image block in another aspect ratio than 9:16 (code 4), a video block whose size is not 9:16 up to the rounding of one side to whole pixels (posts section 8.6), an image or a video block with manifest flag 0, or a text block with manifest flag 1: `malformed`.
8. The extension list, strict: an unknown critical extension is `unknown_critical_extension`. Then the value of each extension this version knows, in the order of the list, by the table below: a value that breaks its rule is `malformed`. Then no trailing bytes.

The extensions of a story:

| Type | Name | Value | Rule |
|---|---|---|---|
| 2 | sound over an image | | reserved, critical (section 11) |
| 4 | words | `u8` place, then the text to the end of the value | critical; only with an image or a video block; place 1 top, 2 middle or 3 bottom; the text has 1 to 1023 bytes and follows the format rule of posts section 9.1 |
| 5 | mention | `bytes[32]` commitment | optional; exactly 32 bytes (section 7.6) |

A short read anywhere is `malformed`.

The text of a text card and the alt text of an image or a video follow the format rule of posts section 9.1, and a viewer shows them by posts sections 8.3 and 8.4: plain text, no links, each bidi paragraph isolated, the alt text passed to the screen reader. A viewer lays out a text card in the typographic layouts of text posts, full screen.

What a viewer may conclude from a valid story: the holder of that device key chose exactly this content for this account, with these words at this place and this mention, in this language, with or without the label, and claims to have done so at the creation time by its clock. When the story ends is not the creator's to say (section 8).

A story carries no counts, no styling and nothing that asks for engagement: no poll, no question, no countdown, no reference to likes, views or followers. A later version MUST NOT add a field that holds one.

### 7.1 Decision: one block, refused whole when a viewer cannot show it

A story shows one thing full screen, so it holds exactly one block. A viewer that cannot show the block refuses the story with `unsupported_block`, and a viewer that meets a critical extension it does not know refuses it with `unknown_critical_extension`. So an old viewer never shows a story in part: a story with video, or a photo with sound, is not shown as a still or a silent clip. A viewer from before section 7.4 refuses every video story this way.

Rejected alternative: the fallback card of posts section 8.2. A post shows its other blocks around the card; a story has nothing else to show, and a card that fills the screen for a few seconds tells the viewer nothing a skipped story does not.

### 7.2 Decision: the frame is 9:16

An image story is in the 9:16 frame of a full screen, the aspect ratio code 4 of posts section 8.4, and so is a video as it is shown, after its rotation. A viewer refuses any other frame with `malformed`, and the hub checks that the size of the files matches (section 10).

Rejected alternative: any aspect ratio of posts, letterboxed. Every story would then need a decision about the bars, and the composer crops to 9:16 anyway.

### 7.3 Decision: a story with media names an expiring manifest

The manifest of an image or a video story MUST have an expiry time, so that the storage protocol's expiry, leases and deletion apply to the story's media as they are (storage section 17). A viewer refuses a story whose manifest has none with `lasting_manifest`, the mirror of `expiring_manifest` for posts. The creator signs that expiry time in the manifest, as created at plus at most 86400 seconds (storage section 8.1), and the composer SHOULD set it to created at plus 86400 seconds; the manifest then outlives the story for every viewer, because the hub publishes a story only with a manifest as fresh as the story (sections 8.2 and 10).

Rejected alternative: any manifest, as for a post. A story could then name media that never expire at the providers, and the plan's promise that a story's bytes go once nothing refers to them would rest on the hub alone.

### 7.4 Decision: a video story keeps payload version 1

The video block of posts section 8.6 is a block type, and section 11 always said that a viewer from before it refuses such a story. So the payload version stays 1, and the refusal is the `unsupported_block` a viewer already counts and names as a story it cannot show.

A viewer plays a video from the derivations beside the story, by posts section 10.3, and plays no longer than it shows the story. It starts silent, and MUST NOT start another account's story when the video ends.

Rejected alternative: payload version 2. An old viewer would refuse the same stories, with `unknown_version`, and every new viewer would read two versions of one layout.

### 7.5 Decision: the words on a picture are text in the story

The words are an extension of the story with their text and one of three places. A viewer lays them over the image or the video in its own type, for as long as it shows the story, by these rules:

- It shows them as posts section 8.3 shows a text block: plain text, no links, each bidi paragraph isolated. An `@` in them is a character and mentions nobody.
- It MUST keep them readable on every picture, on a ground of its own, and at the text size the person set. Words that do not fit are shortened with an explicit indicator, and the person can open them whole.
- A screen reader gets the words as text, after the alt text. The alt text describes the picture and does not repeat them.
- A person can hide them to see the picture alone.

The words are content of the story as the text of a card and an alt text are: the story's language is theirs, the hub checks them by the publish rule (section 10, step 3), and the reviewer of comments reads none of the three. A moderator reads them with the story (section 9).

The type is critical. A viewer from before it refuses the story with `unknown_critical_extension`, as it refuses a video it cannot play, and counts it as a story it cannot show. The picture without its words could say the opposite.

There is one text at one place, and no size, font, colour, angle or free position: the design is monochrome and users choose none of these for a post either. A place this version does not know is `malformed`. A later version adds one with a new critical type.

Rejected alternatives:

- Painting the words into the photo. It needs no change here, but no screen reader, no larger text and no translation reaches them, and a video would have to be encoded again.
- An optional extension. An older viewer would show the picture as if nothing were missing.
- A second block, a text block after the image. A story has one block, every version 1 reader refuses more bytes there as `malformed`, and that code says that the story is broken, not that the app is old.
- The alt text shown on the picture. It is a description for people who do not see it, and a different text.

### 7.6 Decision: a mention the mentioned person can take away

A story can mention one account. The people it can name did not write the story, so the mentioned person can take their name out of it, and then nobody reads it there any more, the hub included. A signed story never changes, so the story holds a commitment and not the account id:

```text
commitment = BLAKE3_keyed(opening key, account id)
```

The opening key is 32 random bytes that the composer draws for this story alone, and the account id is the 16 bytes of storage section 5. `BLAKE3_keyed` is the keyed mode of messaging section 12.2. The opening is the account id followed by the opening key, 48 bytes. The app sends it to the hub with the story, and the hub keeps it and serves it beside the story.

A viewer that verified a story with a mention, by section 9:

1. Computes the commitment from the opening the hub gave. If it matches, the viewer shows the name the account has now, as a link to its page, outside the words.
2. Without an opening, or with one of another length or that does not match, it shows the story without a name and says nothing about a mention. This is no error: a hub can always leave the opening out, so refusing the story would give it one more way to hide a story and protect nobody.

The hub deletes the opening when the mentioned person takes their name out, when a block between them and the story's account begins, when the mentioned account is deleted, and with the bytes of the story. Nobody learns of a mention who cannot read the story, the mentioned person included once they left its project; their own account export still lists the id of the story. The commitment that stays names nobody: without the opening key it cannot be tested against a guessed account.

**Where the hub holds it.** In one place: its own record of the story, beside the envelope. The draft of a part of a collaboration (collaborations section 10) is another story, which nobody published, and the hub holds its opening for the two sides until the part runs. Everything else that could hold it does not, so that clearing it there is enough:

- The request that carried the opening is not kept. A hub keeps the body of a signed request for a post (posts section 12.2), and MUST NOT for a story: the story envelope and the publication record prove what was published.
- No log line and no event holds the opening or the mentioned account. An event names the story, and whoever handles it asks for the opening that stands then.
- What the hub writes because of the mention, a notice to the mentioned person, goes with the opening.
- A retry of the publication brings no opening back. The hub reads the one in the request only when it publishes the story, not when it answers for a story it published before.
- A backup made before holds the opening until the backup's own end, encrypted, as it does an account that was deleted. A hub that restores one MUST apply the later deletions before it serves.

What this does not promise: whoever read the opening before can have kept it, and the creator knows whom they mentioned and finds it in an account export they made while it stood.

**A case about the story.** Its moderator gets the opening with the story, as long as it stands, and checks it as a viewer does. The mentioned person can report the story and take their name out in either order, and the opening goes at once, also while a case is open. The case does not lose what it is about: the report stays, with the account of a reporter who signed it and with their own words, and those words say that it is about the mention. An app that offers the report beside the mention SHOULD begin them so. From the commitment the moderator sees that the story mentioned somebody, and from the missing opening that the name is gone.

Rejected: the case keeps the opening until it is decided. Any report would then hold the name against the will of the person it names, one by the creator or a stranger too, and the app could not say that the name is gone.

The type is optional. A viewer from before it shows the story without the name, which is what every viewer shows after the mentioned person took it away.

Rejected alternatives:

- The account id in the story. Every reader of the signed bytes would find the name until the story ends, whatever the mentioned person chose, and the app would have to say so beside the button.
- The account id in the story, and the whole story taken down when the mentioned person objects. One person could then remove the work of another without a decision of a moderator.
- A mention the hub adds, without a signature. The hub could name anyone in anyone's story.
- Byte ranges in the text, as posts section 9.3 plans for posts. A picture without words has no text, and a name inside a sentence cannot be taken away without breaking the sentence.
- More than one mention. A list of names is a way to reach people who did not ask for it, and each would get a notice.

## 8. Expiry

### 8.1 Decision: a story lives 24 hours from the hub's publication time

A story ends at its expiry time E: the publication time P in its publication record plus 86400 seconds. The lifetime is a constant of the protocol. The story has no expiry field, and the creator sets nothing about its end.

Why:

- The plan gives a story 24 hours after it is posted, and posting is publication by the hub. Only the hub knows when that is, and it signs it in the record.
- A device's created at is a claim by a clock the device controls. Counting from it would let a device with a clock ahead give its stories more time, and one behind give them less.
- A constant cannot be set wrong. A lifetime field would turn a story into a setting, which the plan does not ask for.

Rejected alternative: an expiry time the creator signs in the story, as the storage protocol does for a story's manifest (storage section 8.1) and as posts section 14 first planned. The device cannot know when the hub publishes, so a story would lose the time between signing and publication, and a creator could choose any lifetime up to the limit. The manifest keeps its signed expiry, which bounds the story's media for a dishonest hub (section 4).

### 8.2 What a viewer checks

With now the one reading of its directory time floor that it uses for the whole verification (posts section 11, directory section 1):

- The story is live while now plus 300 seconds is before E. At or after that, a viewer refuses it with `expired`, even when a hub still serves it.
- A record whose P lies more than 300 seconds after now is `not_yet_valid` (posts section 12.4).
- A record whose P lies 300 seconds or more after the story's created at is `expired`, section 8.3.

A viewer that keeps a verified story checks the first rule again, with a new reading of its floor, each time before it shows the story.

For a story with media, the manifest is verified at the same now by storage section 8, which refuses it at its expiry time plus 300 seconds. The hub publishes such a story only when the manifest's created at lies after P minus 300 seconds (section 10). So a manifest whose expiry time is its created at plus 86400 seconds stays valid until after E, longer than any viewer shows the story. The format allows an earlier expiry time (storage section 17.1). A viewer that keeps a verified story with media therefore also checks the manifest again, each time before it shows the story.

### 8.3 Decision: the clock skew counts against the story

A viewer stops showing a story 300 seconds before E by its own clock. So a viewer whose clock is behind by up to the skew, the most any time check of the protocol allows, still stops by E in true time, and never shows an ended story as live because its clock is slow within that allowance.

Rejected alternatives:

- The skew in the story's favour, as for a manifest (storage section 8): shown until E plus 300 seconds. A viewer behind by the skew would show the story up to 10 minutes after its end.
- E exactly, without an allowance. A viewer behind by up to the skew would show the story past its end by that much.

The record's P must also lie less than 300 seconds after the story's created at, a check of two signed times that needs no clock. The hub publishes a story only while it is that fresh (section 10), as it does for a story's manifest (storage section 8). So a dishonest hub that signs the record again with a later P cannot keep the story live, and the composer signs a story when it runs.

Rejected alternative: no bound between created at and P. Then a hub could sign a new record for a text story every day, and every viewer would show it again.

### 8.4 Wrong clocks

What each wrong clock does, in true time:

- A viewer whose clock is right stops showing a story at E minus 300 seconds: 23 hours and 55 minutes after publication.
- A viewer whose clock is behind by up to 300 seconds stops at the latest at E.
- A viewer whose clock is behind by more than 300 seconds refuses every record published within the last stretch of its error beyond the skew as `not_yet_valid`, and every fresh directory answer as `not_yet_valid` too (directory section 10), so it shows new stories late or not at all. It can still show a story whose inputs it holds, or verifies with older answers, past E, by its error less 300 seconds. Nothing a viewer can check tells it the true time: every time the hub signs is refused beyond the skew. The app SHOULD warn the user when its clock disagrees with the times in fresh answers by more than the skew, as storage section 13 says.
- A viewer whose clock is ahead stops showing a story early, by its error.
- A viewer whose clock is set back after it saw a story end does not show it again: its floor never goes back (directory section 1). A viewer that lost its floor is a viewer whose clock is behind.
- A creator whose clock is behind by 300 seconds or more cannot post stories: the hub refuses them, as it refuses a story manifest (storage section 8.1). One whose clock is ahead by more than 300 seconds cannot post either: the hub refuses the story as `not_yet_valid`.

## 9. Verifying a story

A viewer that shows a story, in this order:

1. Verifies the publication record by posts section 12.4: the envelope as structure type 33 with the hub media key the directory lists under its signer key id, then its payload, then `not_yet_valid` if P lies more than 300 seconds after now. Errors: `wrong_structure_type`, `unsupported_algorithm`, `wrong_signer`, `bad_signature`, the parse errors of posts section 12.4, `not_yet_valid`.
2. Now plus 300 seconds at or after P plus 86400 seconds: `expired` (section 8).
3. If it asked for a story by story id, another story id in the record is `publication_mismatch`. If it asked for the stories of an account, another account in the record is `wrong_account`.
4. Computes the story id from the raw story bytes. It differs from the record's: `publication_mismatch`. Then parses the envelope by storage section 6.2, with its errors.
5. Looks up the signer key id of the story envelope in the directory. No device key under that key id, a key that acts for another account than the record's, or a key whose revocation the hub recorded at or before the record's receipt time of the story: `wrong_signer`.
6. Verifies the envelope as structure type 34 with that key: `wrong_structure_type`, `unsupported_algorithm`, `bad_signature`.
7. Parses the payload by section 7.
8. The story names another account than the record: `wrong_account`.
9. The record names another manifest than the story, names one for a text story, or names none for an image or a video: `publication_mismatch`.
10. Created at more than 300 seconds after now: `not_yet_valid`.
11. P at or after created at plus 300 seconds: `expired`.
12. For an image or a video, verifies the manifest by posts section 10.3, with the record's receipt time of the manifest, except that its step 6 is reversed: a manifest without an expiry time is `lasting_manifest`. Its other errors are those of posts section 10.3: `manifest_mismatch`, the errors of storage sections 6.2 and 8 such as `expired`, `wrong_signer`, `wrong_account`, `unknown_source` and `media_mismatch`.

After these steps the viewer checks the opening of a mention, if the hub gave one, by section 7.6. No outcome of that check refuses the story.

At the signer lookups of steps 1, 5 and 12, the viewer uses signature-authenticated key standing within the directory's freshness bound, as posts section 11 says, and one reading of its directory time floor for every time check. The reference implementation gives a viewer one entry point, `DirectoryState::verify_published_story`, which resolves the answers and runs these steps, and offers no call that runs part of them.

The moderator of a case about a story reads it after its end too ([moderation requests](moderation.md), section 3.2). Their client runs the same steps with P in place of now in step 2 and for the manifest in step 12, and with now for every other check. The reference implementation does this in a call of its own, `DirectoryState::verify_story_for_case`. A viewer MUST NOT show a story by this check.

Only then does the viewer show the story, as published at P, and only until E minus 300 seconds. For an image or a video it shows only the originals the block names, under the display and delisting rules of storage sections 11 and 16, and withholds the story if the manifest or the image or video is unavailable, as posts section 10.3 says for posts. A viewer that holds two verified records for one story id that conflict (posts section 12.5) withholds the story.

What the viewer may conclude: the creator's device signed this content for this account, and the holder of the hub media key states it received it at the receipt time and published it at P. Nothing about whether the story still exists, beyond its end.

## 10. Publishing

The hub MUST require a signed request of identity section 10 from the story's account that binds the exact story id, as posts section 12.1 requires for a post. A story that names an organisation as its account is signed with the organisation's voice key, and a member asks for its publication as posts section 12.1 says: at least an editor, `wrong_account` for everybody else, and `page_not_public` for a new story while the organisation's page is not public. The organisation's account then stands in place of the request's below. A viewer is never told who published it. Before it publishes a story, the hub MUST, in this order:

1. Verify the story by steps 5 to 12 of section 9, with the request's account in place of the record's, the receipt times it records for the story and its manifest, each signer key's standing as it recorded it, and its own clock as now, with P the time it is about to publish at. So it refuses a story whose created at lies 300 seconds or more before its clock with `expired`.
2. For an image or a video, have published the manifest through the publish gate of storage section 8, with its rules for a story's age, or publish it in the same step. In both cases the manifest's created at MUST lie after P minus 300 seconds, or the hub refuses the story with `expired`: an older manifest would end before the story does. The composer SHOULD send the manifest and the story together, so that the hub publishes them in one step.
3. Check the publish rule of posts section 9.1 on the text or the alt text, then on the words, and the alt text limit of posts section 9.5, with the codes of posts section 18.2. Words of more than 120 grapheme clusters: `too_long`.
4. For an image, check that the original's pixel size matches 9:16 (posts section 10.5): `aspect_mismatch`. For a video, check that it has a poster, that the scan accepted the file, that the file plays for as long and is shown at the size as the block states, and that the poster has the video's shape, with the codes of posts section 18.2 for these. The reference hub refuses the manifest of a video that plays for more than 60 seconds (`video_too_long`), so none reaches this step. For both, check that the manifest lists no original the story does not show: `unused_media`.
5. For a story with a mention, check the opening that came with it. One that is missing, has another length than 48 bytes or does not match the commitment, and one that came for a story without a mention: `malformed`. Then `mention_refused` if the account is the story's own, is no person's account, is unknown, deleted or closed, if it is not in the project whose members alone read the story, or if a block stands between it and the story's account or the person who asks. The answer is the same for each of these and does not say which it is.
6. For a story that its author publishes as the part of a collaboration, compare it with the draft that the other side approved (section 10 of `docs/protocol/collaborations.md`): `draft_not_approved` if there is no such draft, the story shows something else, or the money for the part is not there. The comparison covers the paid-partnership label. A part with a price for the project of the collaboration gets `project_opens_later` before all this while that project has to stay private, with the time in `until`, and `page_not_public` for any other project that not everybody reads. The hub takes no draft without it for a part that has a price (posts section 13).

The hub tells the mentioned person of the mention once the story is published. Everybody may mention everybody whom no block stands between. Rejected: only people who follow the creator, which also stops most honest mentions.

After these checks it signs the publication record of posts section 12.4 with P, by a clock that never goes back, and serves it with the story. A retry of a publication it performed gets the same record, whatever became of the opening of its mention, and it never publishes a deleted story id again. A story the hub refused with `expired` is not sent again: the app signs a new story, and for an image or a video a new manifest, by its clock at that moment. The hub lists a story until E by its clock, one with media only while its manifest has not expired by the same clock (storage section 17.2), and from E on refuses to serve the story, its record and its media, except for the archive and collaboration records of storage section 17.3, for the creator's own account export, which holds what the hub still keeps, and for the moderator of a case about the story, with its media ([moderation requests](moderation.md), section 3.2).

The hub's stories module, `crates/modules/stories`, implements this section for text, image and video stories; it takes a new video story only when the operator turned them on, and answers `unsupported_block` otherwise. For a story with media the manifest must already be published through `PUT /media/manifests/{id}` before the story is sent; publishing both in one request is a later change. A refusal is a problem details object with the code in its `code` member, as for posts.

## 11. Versioning and extension

As posts section 17: the payload has its own version byte, and a verifier asks only for the structure type it expects. Within version 1:

- A block of another type than text, image or video, an unknown aspect ratio, or an unknown critical extension of the block: the story is refused with `unsupported_block` (section 7.1).
- An unknown critical extension of the story: `unknown_critical_extension`. Optional extensions are kept and ignored.

What each kind of change needs:

| Change | How |
|---|---|
| video | done in version 1 with the video block, type 3, of posts section 8.6 (section 7.4); a viewer from before it refuses such a story |
| sound over an image | the critical story extension type 2, reserved for it; a version 1 viewer refuses such a story rather than show it silent |
| words over an image or a video | done in version 1 with the critical story extension type 4 (section 7.5); a viewer from before it refuses such a story |
| a mention | done in version 1 with the optional story extension type 5 (section 7.6); a viewer from before it shows the story without the name |
| a field older viewers must not miss | a critical extension, or a new payload version |

## 12. Error codes

The codes of posts section 18.1, with these meanings for stories:

| Code | Meaning for stories |
|---|---|
| `malformed` | the bytes break the format: truncated, trailing bytes, a value the rules forbid, an image or a video in another frame than 9:16, one without a manifest, a text card with one, words on a text card, at an unknown place or without text, a commitment of another length than 32 bytes |
| `over_limit` | a language tag or extension list above its limit |
| `unknown_version` | an envelope or payload version the implementation does not know |
| `unknown_critical_extension` | a critical extension of unknown type on the story or its record |
| `unsupported_algorithm` | a key or signature that is not ML-DSA-65, or a content id with an unknown hash algorithm |
| `wrong_structure_type` | the envelope holds another structure type than a story, or than a publication record |
| `wrong_signer` | as in posts section 18.1, for the story's signer and the manifest's |
| `bad_signature` | the signature does not verify |
| `not_yet_valid` | created at, or the record's publication time, more than the allowed skew in the future |
| `expired` | the story ended by the viewer's clock (section 8.2), the record's publication time lies 300 seconds or more after created at, or the manifest expired |
| `wrong_account` | the story names another account than its record, the record another account than the viewer asked for, or the manifest another account than the story |
| `publication_mismatch` | the record names another story id than the bytes or than the viewer asked for, or another manifest than the story |
| `manifest_mismatch`, `unknown_source`, `media_mismatch` | as in posts section 18.1, for the image or the video and its poster |
| `unsupported_block` | the story's block is one this version cannot show. New in this document; posts section 18.2 uses the same code for the hub's refusal of such a block in a post |
| `lasting_manifest` | a story with media names a manifest without an expiry time. New in this document |

Of the hub alone, beside the codes of posts section 18.2: `mention_refused`, the story's account may not mention this account (section 10, step 5), `project_public` as for a post, `draft_not_approved` and `project_opens_later` (step 6), and `partnership_not_running` for a story that counts for a partnership, as for a post.

## 13. Test vectors

The file `crates/ws-protocol/tests/vectors/stories-v1.json` holds machine-readable test vectors. As for the posts vectors, the vectors decide when this document and the reference implementation disagree, and the reference test checks every vector and regenerates the file on each change.

The file is JSON with these members:

- `keys`: the signing keys by name, as in the posts vectors: `algorithm`, `seed`, `verifying_key` and `key_id`.
- `accounts`: account ids by name, in hex.
- `manifests`: media manifests by name, each with its `envelope` (hex) and its manifest `id`. `story` expires 86400 seconds after its created at; `photo` is a post's manifest and never expires. `video-story` lists a video and its poster and expires as `story` does.
- `stories`: the whole procedure of section 9 for a viewer. Each case has `name`, `description`, `record` (the publication record envelope in hex), `story` (the story envelope in hex), `manifest` (the name of the manifest envelope given, or `null`), `directory` (the directory's answers, as in posts section 19), `now`, and `expected`: either `{"result": "error", "code": ...}`, or `{"result": "ok", "id": ..., "expires_at": ..., "contents": ...}` with the story id, E, and the parsed fields of the story. The viewer asked for no story id and no account.
- `mentions`: openings of mentions. Each case has `name`, `commitment`, `opening` (both in hex) and `account`, the account a viewer shows, or `null` for none.

To test an implementation, run each case on the bytes, in the order of section 9, and compare with `expected`. The signatures were made in the deterministic mode of FIPS 204, so an implementation can reproduce every envelope byte for byte from the seeds.

The command that regenerates the file is in its `regenerate` member:

```sh
WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test story_vectors
```

## 14. Open questions

1. Mentions of organisations and projects. It is open who of an organisation takes a mention out, and a project has no account.
2. A limit for the text of a text card. Until one is set, the hub applies the limits of posts section 9.5, which allow more text than a screen holds.
3. How the other side of a collaboration approves a story. Answered by section 10 of `docs/protocol/collaborations.md`: it approves a draft that names a manifest which lasts, and the hub compares the story that runs with it.
4. Who signs the story of a project. Answered: whoever posts it, a member or an organisation that is one ([decision 0007](../decisions/0007-organisation-voice.md)).
5. How an archive at the hub would show an ended story. A viewer refuses it with `expired`, so it would need a retained reading, as storage section 8 has for a manifest. The app keeps copies on the device instead, and a collaboration keeps the approved draft.

## 15. The story row

The story row above the following feed shows the accounts a person follows that have a live story, newest story first (plan, "Stories"). The hub tells the person's app which accounts these are, for a signed request of identity section 10 from the person's account.

1. A story is live for the hub, at one reading of its clock, when the hub would serve it in an account's stories: it is neither deleted nor withheld by a moderator's removal, its account is neither deleted nor closed by a moderator, nor an organisation whose page is not public, the clock is before E (section 8.1) and, for a story with media, before its manifest's expiry time (section 10), its signing key acts for the story's account and has no revocation recorded at or before the story's receipt time, and no hub key certificate names that key (section 10). An account has a live story when the hub would serve at least one of its stories.
2. The answer lists each account the requester follows that has a live story, with the story id of its newest live story: the one with the latest P, and of those in one second the one with the highest story id. Each entry says whether it is a person, an organisation or a project. It holds nothing else: no story, no record, no count and no time.
3. The accounts are sorted by that newest story, newest first by P, then by story id, highest first. The answer names this rule `newest_first`, the name of the order of one account's stories. Nothing else counts: not how often the person opened an account's stories, and not what anyone else did.
4. The requester's own account is in the answer only if the requester follows it, which the reference hub does not allow.
5. A hub MAY cap the answer at a number of accounts, keeping the newest. The reference hub keeps 500.
6. The answer is a hint. Nothing in it is signed, and a viewer shows nothing from it alone. When the person opens an account, the viewer reads the account's stories and verifies each by section 9. A story can end, be deleted or be withheld between the two answers; then the viewer shows the account's other live stories, or none.
7. The story id lets the app tell, from what it remembers on the device, whether the person has opened the account's newest story, to draw the ring and to put accounts with an unopened story first. The hub never learns which stories a person opened. It keeps nothing of the request: no record, and no log line or metric that names the requester together with an account or a story.
8. A hub MAY show a story on the page of a project instead of its account's. Then the project stands in the answer in place of that account, and a viewer that opens it checks each story against the account the story names. The requester's own stories in a project do not count, nor those of an account that one of the two blocks. Which project it is, the hub says, and nobody signed it.

### 15.1 Decision: the newest story id, and not the stories

The answer names one story per account. The app reads an account's stories when the person opens them, with the directory answers that verify them.

Rejected alternatives:

- The stories, their records and the directory answers of every followed account, in one answer. It would grow with the stories of every account the person follows, while a person opens a few, and the hub would read and sign directory answers for stories nobody opens.
- No story id, only the accounts. The app could not tell an account whose newest story the person has opened from one with a new story, and would have to read every account to draw the ring.
- A time or a count of stories in place of the id. Neither tells the app whether the person opened the newest story.

