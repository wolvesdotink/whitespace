# Whitespace collaborations protocol, version 1

Status: draft, 2026-12-23. The reference implementation is the `terms` module of `crates/ws-protocol`, for section 10 its `directory` module, and for section 11 its `figures` module.

This document defines what two sides sign when they agree on a collaboration: the terms, how they are encoded, the signature of a side under them, and how the other side verifies it. It also defines how the two sides verify a draft of a part, and the likes and views of a part that went live. It is written so that anyone can build an app or a hub from this text alone, under any licence, without our code.

It does not cover requests, how a draft is approved, the project or how money moves. [Decision 0011](../decisions/0011-collaborations.md) describes how these work together. This document reuses the envelope of the storage protocol, `docs/protocol/storage.md`, and the text rules and error codes of the posts protocol, `docs/protocol/posts.md`, and refers to their sections as "storage section N" and "posts section N".

## Contents

1. Conventions
2. Overview
3. Roles and trust
4. Threats
5. Terms
6. What the sides may agree on
7. Signature
8. Verifying a signature
9. Changing terms
10. Verifying a draft
11. Figures
12. Versioning and extension
13. Error codes
14. Test vectors

## 1. Conventions

The conventions of posts section 1 apply. A **string** is a `u16` with a length in bytes, then as many bytes of UTF-8 by the format rule of posts section 9.1. A **day** is a `u32`, the number of days since 1970-01-01, in UTC.

## 2. Overview

Two sides agree on up to ten parts. A part is a post or a story that one of them delivers by a day. Either side writes a version of the terms. The hub keeps it and shows it to the other. A side that agrees signs these exact bytes on a device of the person who acts. When both sides have signed the same version, it holds, until both sign a later one.

Terms can also be a **partnership**: one side pays a fee for each month in advance, and the parts say what the other delivers in each month (section 5.7).

A side is a person or an organisation. An organisation has no key that signs terms: a member signs for it, with a device key of their own account. The organisation's own account never signs.

## 3. Roles and trust

- **Signer**: a person with a device key (identity section 6), who acts for themselves or for an organisation.
- **Hub**: stores versions and signatures, passes them on, and knows who may act for an organisation. It holds no device key of a person. Section 4 says when it can still agree in the name of a side.
- **Verifier**: the app of the other side, or anybody who was given a signature. It trusts the answers of the key directory about device keys, and the hub about who may act for an organisation.

## 4. Threats

A malicious hub can withhold a version or a signature. It cannot change what was signed, take a signature under one version for another, or turn the signature of one side into that of the other.

Whether it can agree in the name of a side depends on the verifier:

- **A person whose root key the verifier has pinned:** it cannot. The certificate of the device key is checked with that root key (directory section 11.3).
- **A person whose root key the verifier takes from the hub for the first time:** it can. It can give a root key of its own choice, and device keys with it (directory sections 4 and 8.4).
- **An organisation:** it can. It says who may act for the organisation, so it can name a member who may not, or an account of its own. A verifier shows the name of the person who signed for an organisation, so the other side can ask.

A malicious hub can also accept a signature under a version that was replaced. If one side signed version 1, wrote version 2 instead, and the other side then signs version 1, an honest hub refuses that signature (section 9). A malicious one takes it, and version 1 holds, although the first side no longer wanted it. A signature cannot be taken back.

A thief of a device key can sign terms until the hub records the revocation. The hub states when it received a signature, and nothing else does. So a hub that lies about the time, together with the thief of a revoked key, can make a signature count that was made after the revocation, as in comments section 9.1.

### 4.1 Decision: the parties sign, not the hub

Rejected alternative: relying on the signed request that carries the consent. Only the hub sees it, so the hub would be the only witness of an agreement it is not a party to.

## 5. Terms

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| request | `bytes[16]` | the id of the request the terms follow |
| number | `u32` | the number of this version of the terms, from 1 |
| first side | `bytes[16]` | an account id |
| second side | `bytes[16]` | another account id |
| owner | `u8` | the side that owns the project: 1 first, 2 second |
| days to answer | `u8` | in how many days the other side answers a draft |
| rounds of changes | `u8` | how often it may ask for changes |
| days public | `u16` | how many days a part that is a post stays public at least, from its publication |
| figures | `u8` | 1 if the side that delivers a part shares its likes and views, 0 if not |
| title | string | not empty |
| agreed | string | what else they agree on, may be empty |
| part count | `u8` | 1 to 10 |
| parts | as many as part count | see below |
| extensions | extension list | storage section 6.6 |

A part:

| Field | Type | Rule |
|---|---|---|
| kind | `u8` | 1 post, 2 story |
| by | `u8` | the side that delivers it: 1 first, 2 second |
| last day | day | the last day on which it goes live |
| shows | string | what it shows, not empty |

What an app must tell a person, because the fields alone do not:

- **Last day.** It ends when the day ends in UTC. An app shows the local time at which that is.
- **Days public.** They say nothing about a story, which ends after 24 hours. An app does not offer them for terms that list only stories.
- **Days to answer.** If they pass without an answer, the hub takes the silence as a yes, after a reminder a day before. The signed bytes hold only the number, so an app MUST say this before a person signs.

Any other value of a code, the number 0, two sides that are one account, no part, an empty title or part, a text that breaks the format rule, a short read and trailing bytes are `malformed`. More than ten parts and terms longer than a payload may be (storage section 14) are `over_limit`. A version other than 1 is `unknown_version`. The extension list is strict: an unknown critical extension is `unknown_critical_extension`.

These rules give every version of the terms one encoding only. The **terms id** is the content id (storage section 5) of its bytes.

### 5.1 Decision: an unknown kind of part refuses the terms

Posts skip a block they do not know. Terms do not: nobody should sign for a part that their app cannot show them. A new kind needs a new version.

### 5.2 Decision: the number is signed

Two versions with the same words would otherwise have the same id, and a signature under a version that was withdrawn could be shown under a later one.

### 5.3 Decision: the terms name the request

So a signature belongs to one collaboration. Two sides that agree on the same words twice sign twice.

### 5.4 Prices

Terms with a paid part have the extension type 2. Terms without one do not have it. Its value:

| Field | Type | Rule |
|---|---|---|
| payer | `u8` | the side that pays for all paid parts: 1 first, 2 second |
| commission | `u16` | what the platform keeps of each price, any VAT included, in hundredths of a percent, at most 10,000 |
| prices | one `u32` for each part | in the order of the parts, in euro cents, 0 for a part without a price |

Any other payer, a commission above 10,000, prices that are all 0, a price for a part that the payer delivers, a short read and trailing bytes are `malformed`. The whole extension list is read before this value, so beside an unknown critical extension the answer is `unknown_critical_extension`.

The commission on a price is rounded down to a whole cent. The side that delivers gets the rest, less the fee of the payment provider. The terms cannot name that fee, because it depends on how the payment is made.

Before a person signs, an app MUST show who pays, each price, the commission, and what is left of each price after it. It MUST say that any VAT on the commission is in it, that the provider's fee comes off what is left, and that the project becomes public when the first paid part goes live.

### 5.5 Decision: prices are a critical extension

The type is even, so an app that does not know it refuses such terms with `unknown_critical_extension`, and never shows paid work as unpaid.

Rejected alternative: version 2 of the terms. Every app would refuse it too, but each reader would then keep two formats for the same words.

### 5.6 Decision: the commission stands beside the prices

Both sides sign what the platform keeps. Rejected alternative: only the prices, and the commission from the hub on the day of the payment. The side that delivers would agree to work without knowing what arrives, and nothing it holds would show a change.

Any VAT that the platform owes on its commission is in the commission, so nothing else comes off the price for it. Rejected alternative: VAT on top. It depends on the country and the business of the side that delivers, so what both sides sign would not say what arrives.

### 5.7 Partnerships

Terms that are a partnership have the extension type 4. Its value:

| Field | Type | Rule |
|---|---|---|
| payer | `u8` | the side that pays: 1 first, 2 second |
| commission | `u16` | what the platform keeps of each fee, any VAT included, in hundredths of a percent, at most 10,000 |
| fee | `u32` | what the payer pays for one month, in euro cents, not 0 |
| last start | day | the last day on which a month begins, 0 for a partnership without an end |

The parts are what the other side delivers in each month. The rest of the terms has no use for a partnership, so each field has one value: every last day, the days to answer and the rounds of changes are 0, and the owner is the payer. Any other value there, a part that the payer delivers, a fee of 0, a commission above 10,000, the extension type 2 beside this one, a short read and trailing bytes are `malformed`.

The last month runs on to its end after the last start. The commission on a fee is rounded down to a whole cent, as in section 5.4.

Before a person signs, an app MUST show who pays, the fee, the commission, what is left after it, what is owed in each month and when the last month begins, or that there is no end. It MUST say that any VAT on the commission is in it, that each month is paid in advance, that either side ends the partnership to the end of the paid month, and that silence for seven days after a month confirms it. An app that cannot show a partnership refuses its terms with `unknown_critical_extension`.

### 5.8 Decision: a partnership is a kind of terms

It is written, signed and replaced as other terms are, so a side needs no second format, signature or check. Rejected alternative: a structure of its own, with a type code of its own. Most of its fields would be those of section 5.

### 5.9 Decision: the partnership ends with a day on which a month begins

Every month is then a whole one with the whole fee. Rejected alternative: the day on which the partnership ends. It falls into a month, and the terms would have to say what a part of a month costs.

## 6. What the sides may agree on

The hub checks these rules before it stores a version, and the app before it signs one. A reader does not apply them, so terms that were signed stay readable when a limit changes.

| Item | Limit | Code |
|---|---|---|
| days to answer | 3 to 14, but 0 in a partnership | `out_of_range` |
| rounds of changes | 0 to 5 | `out_of_range` |
| days public | 0 to 365 | `out_of_range` |
| price of a paid part | 1,000 to 200,000 cents | `out_of_range` |
| fee of a month | 1,000 to 200,000 cents | `out_of_range` |
| extensions | none but those of sections 5.4 and 5.7 | `out_of_range` |
| title | 60 grapheme clusters, no line break | `too_long`, `invalid_format` |
| agreed | 2000 grapheme clusters | `too_long` |
| what a part shows | 500 grapheme clusters | `too_long` |

The title becomes the name of a project, which has at most 60 grapheme clusters. All texts follow the publish rule of posts section 9.1 with its codes. Whether the last day of a part has passed is for the hub to check, by its clock.

## 7. Signature

| Type code | Structure | Signer | Parameter set | Context string (ASCII) |
|---|---|---|---|---|
| 80 | terms signature | device key | ML-DSA-65 | `whitespace/collaborations/v1/terms-signature` |

Codes 80 to 95 are for this document. Section 11 has code 81. No other protocol may use a context string that starts with `whitespace/collaborations/`. Storage section 6.5, identity section 7.3, posts section 6.2, directory section 5.2 and comments section 6.2 list the other codes.

The payload:

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| account | `bytes[16]` | the account of the person who signs |
| side | `u8` | the side they sign for: 1 first, 2 second |
| signed at | `u64` | the time of the device, a claim |
| terms length | `u32` | the length of the terms in bytes |
| terms | `bytes[terms length]` | section 5 |
| extensions | extension list | storage section 6.6 |

If the account is that of the side, the person signs for themselves. Otherwise the side is an organisation, and they sign for it.

An app MUST show the terms from the bytes it is about to sign, and MUST NOT sign terms that break a rule of section 6.

### 7.1 Decision: the signature carries the whole terms

The envelope keeps the words, also when the hub is gone. It shows the consent of one side, so a side that wants to show the agreement keeps the envelopes of both.

The envelope alone does not say whose key signed it. To check it without the hub, a side also keeps the key standing answer with the device key, the root key it pinned for the person, and the time of receipt. The answer is too old to count by then (directory section 10), but the certificate of the device key inside it is checked with the root key alone (identity section 8).

Rejected alternative: signing the terms id alone, which says nothing to somebody who no longer has the terms.

### 7.2 Decision: a member signs for an organisation with their own device key

Rejected alternative: the voice key of the organisation (identity section 20). Editors hold it too, who may not agree for the organisation, and nobody could tell who signed. The price is that a verifier takes from the hub that the member may act.

## 8. Verifying a signature

The verifier knows the terms it shows, the side whose signature it checks, the person who signed, and when the hub received the signature. For a side that is a person, that person MUST be the side itself. For an organisation the hub names them, and they are never the organisation's own account. The steps below cannot check either rule, because the terms do not say which side is an organisation. The hub says which one is. If it lies about a person, the app shows them as an organisation, with the name of whoever signed for it. The app MUST refuse a signature that breaks either rule. Then, in this order:

1. Looks up the signer key id in the directory, by a key standing answer that passes directory section 11.3. No device key under it, a key of another account than the person's, or a key whose revocation the hub recorded at or before the receipt: `wrong_signer`.
2. Verifies the envelope as structure type 80 with that key: `wrong_structure_type`, `unsupported_algorithm`, `bad_signature`.
3. Parses the payload by sections 7 and 5.
4. The signature names another person: `wrong_account`.
5. It covers terms with another terms id, or is for the other side: `terms_mismatch`.
6. Signed at lies more than 300 seconds after the verifier's current time: `not_yet_valid`.

The hub runs the same steps when it receives a signature, with the account of the signed request as the person and its own clock as the receipt. It also checks that this person may act for the side, and that no newer version exists.

Terms hold when a signature of each side under the same terms id verifies, and no version with a higher number is signed by both.

Once the account of a person who signed is deleted, the hub keeps none of the key standings that step 1 needs. If the directory answers `unknown_account` for the person who signed for the other side, and the signature of the reader's own side verifies, the terms hold on the word of the hub that the other side signed. The rule on who signs for a side holds for that person too. Any other answer about them, or none, is no deletion. An app MUST say that it cannot check the signature, and MUST NOT offer a new payment to a side that is gone.

The word of the hub is never enough for the reader's own side. A person who reads is not deleted, so an answer that says so fails. If somebody signed for an organisation and is deleted, the terms do not hold for a member of that organisation who reads them. The app MAY then show the version if the signature of the other side verifies, and MUST say that it cannot check its own side. It MUST NOT let the member pay, approve, publish or share figures under it. What only protects the organisation MAY go on: asking for changes, objecting, and taking money back. Both sides sign the same words as a new version to go on, and what was paid stays with its part. Rejected alternative: letting the terms hold for the organisation too. The hub could then name a person who never was, and an organisation would pay by terms that only the other side signed. Rejected alternative: showing nothing. The money of a live part would leave while the organisation looks for the other side.

If both persons who signed are deleted, no verifier can tell whether the terms hold. Rejected alternative: both signatures, always. Whoever paid could then not object to a part after the author deleted their account.

## 9. Changing terms

A version never changes. Either side writes a new one with the next number. The version with the highest number that both signed holds, until both sign a later one. The hub refuses a signature under a version that is not the newest.

## 10. Verifying a draft

A draft of a part is a signed post (posts section 6) that nobody has published. No publication record stands beside it, and only the hub says when it came. The signature proves who wrote these exact bytes, and the post id names them.

The verifier knows the post id it asked for and the account of the side that delivers the part. The hub gives it the post envelope, the media manifest that the post names, the time at which it received each, and key standing answers. Then the verifier:

1. Refuses a post envelope whose content id is not the post id it asked for: `publication_mismatch`.
2. Runs steps 4 to 11 of posts section 11, with the account of the side for the record's account, and the two times of the hub for the record's receipt times. Each signer key is looked up as in section 8.

The draft of a part that is a story is a signed story (stories section 7). With a photo or a video it names a manifest without an expiry time. So its media outlive the days the other side has to answer, and no hub publishes these bytes, since a published story names a manifest that expires. A text story names no manifest, so nothing in its bytes says that it is a draft: the hub that holds it knows. The verifier runs steps 5 to 12 of stories section 9 in place of step 2 above, with the receipt time for the publication time, and refuses a manifest that expires with `expiring_manifest`. If the draft mentions somebody, the hub gives the opening beside it (stories section 7.6).

To play a video or a recording of a draft, the verifier needs the derivation of its original beside the manifest (storage section 9). It verifies the draft again as above, refuses an original that no video or audio block of the draft names with `unknown_source`, and runs the checks of storage section 9.2 against the manifest of the draft.

When the part runs, the author signs a new story with a manifest that expires. The hub publishes it as the part only if it shows what the other side approved: the same account, block, words with their place, language and label, and a mention of the same account or none. The block names its original by the content id, so the files are the same bytes. The two may differ in optional extensions that the hub does not know: it cannot say what those show, and a viewer that does not know them either ignores them.

Rejected alternative for a story: that the other side approves the story that runs. A story has to reach the hub within 300 seconds of its signing, and its media end after a day.

A draft of a part with a price carries the paid-partnership label (posts section 13). The hub refuses any other with `missing_partnership_label`. A part of which a draft was submitted keeps its price, so an approved draft never lacks the label.

An app MUST show a draft as one, and never as a post that is public. What verifies as a draft proves nothing about a publication, and a viewer of a published post still needs its record (posts section 11).

The hub names the times, and no signature covers them. A hub that lies about them, together with the thief of a revoked key, can make a draft count that was signed after the revocation, as in section 4. Whoever approves a draft approves its id, so the post that goes live is what they read, whoever signed it, and a story shows the same.

Rejected alternative: a record that the hub signs for each draft. It would prove when a draft came. The hub alone would hold the key, and the two sides already take its word for the days to answer.

## 11. Figures

| Type code | Structure | Signer | Parameter set | Context string (ASCII) |
|---|---|---|---|---|
| 81 | figures record | hub media key | ML-DSA-65 | `whitespace/collaborations/v1/figures-record` |

The hub states how often a part was liked and viewed at one time. It gives the record to the two sides alone. The payload:

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| content | content id | the id of the draft that went live. A post that is public has the same id, a story that ran had another (section 10) |
| account | `bytes[16]` | the account that published it |
| likes | `u64` | how many accounts liked it |
| views | `u64` | how often it was viewed |
| taken at | `u64` | when the hub took both numbers, by its clock |
| extensions | extension list | storage section 6.6 |

The hub takes the numbers of a part once. It MAY sign a new record with the same fields, for example after its media key changed.

### 11.1 Verifying a figures record

The verifier knows the id of the draft that was approved and the account of the side that delivered it. In this order, it:

1. Looks up the signer key id among the hub media keys (directory section 6). An unknown or a revoked one: `wrong_signer`.
2. Verifies the envelope as structure type 81 with that key, and parses the payload.
3. Refuses a record of another draft or account: `publication_mismatch`.
4. Refuses one taken more than 300 seconds after its current time: `not_yet_valid`.

The record proves what the hub said, and no more. A hub that counts wrongly, or lies, signs a wrong number. It holds no name of anybody who liked or viewed, and does not say that the post or story is still there. Devices of the two sides sign nothing here, so a device that is revoked later changes nothing about a record.

A side that wants to show the record without the hub also keeps the certificates of the media key. A kept record no longer verifies once that key is revoked, or once no certificate of it holds any more (section 4 of the [directory protocol](directory.md), "An archived copy outside the hub"). The side then asks the hub for a new one.

### 11.2 Decision: the hub media key signs

A viewer already holds the key, and its other records are of the same kind: what the hub states about a post or story, its publication for example.

Rejected alternatives: a signature of the author, who does not know the numbers but from the hub, and an unsigned answer, which the other side could show to nobody.

## 12. Versioning and extension

As posts section 17: the terms, the signature and the figures record each have a version byte, a reader keeps and ignores an unknown optional extension and refuses an unknown critical one. Nobody signs terms with an extension their app does not know (section 6), because the app cannot show it.

## 13. Error codes

The codes of posts section 18.1 with the meanings of sections 5 and 8, with `publication_mismatch` of sections 10 and 11, and two more: `terms_mismatch` of section 8, and `out_of_range` of section 6, beside the publish codes of posts section 18.2 that apply to text.

## 14. Test vectors

The file `crates/ws-protocol/tests/vectors/collaborations-v1.json` holds machine-readable test vectors. As for the posts vectors, the vectors decide when this document and the reference implementation disagree.

- `keys`: the signing keys by name: `seed`, `verifying_key` and `key_id`. `creator-ml-dsa-87` is an ML-DSA-87 key, which cannot sign terms, and `hub-media` signs figures.
- `accounts`: account ids by name, in hex.
- `signatures`: each case has `name`, `description`, `envelope` (hex), `directory` (the one key the directory knows: `key` and `account` by name, and `revoked_at` or `null`), `account` (the person who signed, by name), `terms` (the terms id the verifier shows), `side`, `received_at`, `now`, and `expected`: either `{"result": "error", "code": ...}`, or `{"result": "ok", "id": ..., "contents": ..., "agreeable": ...}` with the content id of the envelope, every parsed field, and the outcome of section 6, `ok` or a code.
- `figures`: each case has `name`, `description`, `envelope`, `directory` (the one key the directory knows: `key` by name, and `revoked_at` or `null`), `post` and `account` (the post id and the account by name that the verifier asks for), `now`, and `expected`: either `{"result": "error", "code": ...}`, or `{"result": "ok", "likes": ..., "views": ..., "taken_at": ...}`.

The signatures were made in the deterministic mode of FIPS 204, so an implementation can reproduce every envelope from the seeds. The command that regenerates the file is in its `regenerate` member. Regenerating is only for deliberate changes to the format, and this document changes with it.
