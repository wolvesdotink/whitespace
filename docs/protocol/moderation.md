# Whitespace moderation requests, version 1

What a client sends to report content, and what staff who moderate read and decide. A report is an account's request, signed as section 10 of [the identity protocol](identity.md) says. The staff routes are staff requests, signed as [staff requests](staff.md) says, and require the permission `moderate`. Ids are lowercase hex: account ids and report and case ids 32 digits, post ids 66. Times are seconds since the Unix epoch.

## 1. Reporting a post

`POST /moderation/reports`, signed by the reporter's account:

```json
{"post_id": "01a4...9e", "category": "hate", "ground": "illegal",
 "explanation": "Calls for violence against a group.",
 "good_faith": true, "name": "A. Reporter", "email": "reporter@example.org"}
```

- `category` is one of `violence_or_threat`, `harassment`, `hate`, `sexual_content`, `child_sexual_abuse`, `self_harm`, `fraud`, `intellectual_property`, `privacy`, `spam`, `other`.
- `ground` is `illegal` or `guideline`.
- `explanation` is 1 to 2000 characters, not only white space, with no control character but line feed and tab.
- `good_faith` is sent with the ground `illegal` only, and is then true: the reporter believes the report accurate and complete, in good faith.
- `name`, 1 to 200 characters on one line, not only white space, with no control character and no line or paragraph separator (U+2028, U+2029), and `email`, at most 254 characters with one `@` and text on both sides, are sent with the ground `illegal` outside the category `child_sexual_abuse` only, and are then required.

The answer, 201 for a new report and 200 when the account reported this post in its open case before (the first report, unchanged):

```json
{"report_id": "3f0c...a1", "received_at": 1767225600}
```

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The body is not JSON of this shape, has another member, names an unknown category or ground, or the post id does not parse |
| `post_not_found` | 404 | No published post has this id |
| `account_deleted` | 410 | The hub deleted the reporter's account |
| `invalid_report` | 422 | A member breaks a rule of the list above; `pointer` names it: `/explanation`, `/good_faith`, `/name` or `/email` |

## 2. The queue

`GET /moderation/cases`, with the optional query `cursor`, the `next_cursor` of the page before. Open cases, 50 a page, those with an `illegal` report first, then oldest first:

```json
{"cases": [{"case_id": "9a3e...0c",
            "content": {"kind": "post", "author": "5f0c...21", "post_id": "01a4...9e"},
            "opened_at": 1767225600, "report_count": 2, "illegal": true}],
 "next_cursor": null}
```

`invalid_cursor` (400) refuses a cursor that does not parse, `malformed` (400) more than one.

## 3. One case

`GET /moderation/cases/{case_id}`. The reports in the order received; `contact` is null but for an `illegal` report outside `child_sexual_abuse`. No answer names a reporter's account.

```json
{"case_id": "9a3e...0c",
 "content": {"kind": "post", "author": "5f0c...21", "post_id": "01a4...9e"},
 "state": "open", "opened_at": 1767225600,
 "reports": [{"report_id": "3f0c...a1", "received_at": 1767225600, "category": "hate",
              "ground": "illegal", "explanation": "Calls for violence against a group.",
              "contact": {"name": "A. Reporter", "email": "reporter@example.org"}}],
 "decision": null}
```

`state` is `open` or `closed`. A closed case holds its `decision`, as section 4 answers it; an open one null.

`malformed` (400) refuses a case id that does not parse, `case_not_found` (404) one no case has. Each read writes an entry `case_read` to the staff log. The staff routes also answer the refusals of section 4 of [staff requests](staff.md); `not_staff` also when the signer lost `moderate` or was revoked before the read's entry was written.

## 4. Deciding a case

`POST /moderation/cases/{case_id}/decision`. The body holds the facts of a statement of reasons that the moderator gives (article 17(3) of the Digital Services Act):

```json
{"outcome": "removed", "ground": "illegal", "law": "Section 130 of the Criminal Code",
 "delist_media": true, "explanation": "The post calls for violence against a group."}
```

- `outcome` is `no_action` or `removed`, the content is no longer shown.
- `ground` is sent with `removed` only, and is then required: `illegal` or `guideline`.
- `law` is sent with the ground `illegal` only, and is then required: the law the content breaks, 1 to 200 characters on one line, not only white space, with no control character and no line or paragraph separator.
- `rule` is sent with the ground `guideline` only, and is then required: the guideline rule the content breaks, one of the categories of section 1.
- `delist_media` is true only with the ground `illegal`, and absent or false otherwise; absent means false. True on a removal that withheld the post delists every object of the post's media (section 5).
- `explanation` is required for every outcome, written for the person who will read it, with the rule of a report's explanation: 1 to 2000 characters, not only white space, with no control character but line feed and tab.

The answer, 201 for a new decision and 200 when the same moderator sent this same decision of this case before (the first, unchanged):

```json
{"outcome": "removed", "ground": "illegal", "law": "Section 130 of the Criminal Code",
 "rule": null, "delist_media": true, "withheld": true,
 "explanation": "The post calls for violence against a group.",
 "started_by": "report", "automated": false, "reach": "platform", "ends_at": null,
 "staff": "7d21...e4", "decided_at": 1767229200}
```

The hub adds what it knows without being told: `withheld`, whether the decision withheld the post, true for a removal of a post the hub still held and false for no action and for a removal of a post its author deleted, or the hub deleted with its account, before the decision; `started_by`, what started the case, `report` for now; `automated`, false, since a person decides; `reach`, `platform`, the decision holds everywhere; `ends_at`, null, no end; `staff`, the deciding moderator's staff id; `decided_at`, when the hub recorded it. The decision closes the case, which leaves the queue. A new report of the same content opens a new case. A removed post is no longer served from the answer on: the decision withholds it as it is recorded, a report of it is refused with `post_not_found`, and its author's deletion changes nothing. A decision with `delist_media` delists the post's media from the answer on, and the hub's provider stops serving the bytes shortly after (section 5). A removal with `withheld` false still decides the case, and withholds and delists nothing.

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The case id does not parse, or the body is not JSON of this shape, has another member, or names an unknown outcome, ground or rule |
| `case_not_found` | 404 | No case has this id |
| `case_closed` | 409 | A moderator decided this case before, and this is not the same decision of the same moderator; a decision that differs only in `delist_media` is another decision |
| `invalid_decision` | 422 | A member breaks a rule of the list above; `pointer` names it: `/explanation`, `/ground`, `/law`, `/rule` or `/delist_media` |

Each decision writes an entry `case_decide` to the staff log, and one with `delist_media` that withheld the post a second entry, `media_delist`, both naming the case; a repeated decision writes none. The route also answers the refusals of section 4 of [staff requests](staff.md); `not_staff` also when the signer lost `moderate` or was revoked before the decision's entry was written, and the decision is then not recorded.

## 5. Delisting a removed post's media

A removal on the ground `illegal` with `delist_media` delists every object of the manifest the post names, as section 16 of [the storage protocol](storage.md) defines it: the hub's hosted provider stops serving the bytes and never stores them again, whatever its leases; the hub issues no grant for them; and every answer that serves a manifest naming one of them lists it as delisted (section 7.2 of [the HTTP binding](storage-http.md)): `delisted` in each post of the posts routes, and in each object of `GET /media/manifests/{manifest_id}`. A content id names bytes, not a post, so this reaches every other post that shows the same bytes, of any account. Version 1 has no relisting: lifting the decision later could bring back the post, never its media.

The hub puts the objects on its delist list as it records the decision: from the answer on it issues no grant for them and every answer that serves their manifest names them delisted. Its hosted provider stops serving the bytes when the hub delivers the decision to the media module, shortly after the answer, from the list alone, so a deletion of the author's account between the answer and the delivery changes nothing. A removal of a post deleted before the decision (`withheld` false) delists nothing: the provider keeps serving the bytes while their manifest lives. When the hub erased the author's account's manifests before the decision, but not yet the post, the decision says `withheld` and the staff log holds `media_delist`, but the manifest names no object any more and nothing is delisted: the bytes went with the account, unless another account holds them.

A removal without `delist_media` leaves the post's media at the provider, served to anyone who knows a content id, for as long as its manifest lives. Stopping the leases of a withheld post's manifest, so that its media goes when its lease ends, is a later change. So is telling a provider the hub does not run: such a provider learns delistings only from the delist feed (section 7.1 of the HTTP binding), which the hub does not serve yet.

No answer lists the content ids the hub delisted, apart from those of the manifest it serves. A provider answers for a delisted object as for an absent one.
