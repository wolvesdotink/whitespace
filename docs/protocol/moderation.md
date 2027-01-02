# Whitespace moderation requests, version 1

What a client sends to report content, what staff who moderate read and decide, what the author of removed content reads, what the reporter reads of the decision, how either complains about it, and how a moderator decides the complaint. A report, a read of the statements, a read of one's own reports and a complaint are an account's request, signed as section 10 of [the identity protocol](identity.md) says. The staff routes are staff requests, signed as [staff requests](staff.md) says, and require the permission `moderate`. Ids are lowercase hex: account ids and report, case, complaint, organisation, project and request ids 32 digits, post, comment and story ids 66. Times are seconds since the Unix epoch.

## 1. Reporting a post, a comment, a story, a profile, an organisation, a project, a request or messages

`POST /moderation/reports`, signed by the reporter's account:

```json
{"post_id": "01a4...9e", "category": "hate", "ground": "illegal",
 "explanation": "Calls for violence against a group.",
 "good_faith": true, "name": "A. Reporter", "email": "reporter@example.org"}
```

- `comment_id` is sent for a report of a comment only: the comment, which stands under the post `post_id` names. A client finds a comment through `GET /comments/by-post/{post_id}`, so it knows both. Without `comment_id` the report is of the post.
- `story_id` is sent for a report of a story only, and then without `post_id` and `comment_id`: `{"story_id": "01b3...7d", "category": "hate", ...}`. `post_id` is required for a post and a comment.
- `account` is sent for a report of a profile only, and then without another id: `{"account": "6a1d...0f", "category": "harassment", ...}`, the account whose profile it is.
- `organisation_id` is sent for a report of an organisation only, and then without another id: `{"organisation_id": "c4d2...90", "category": "fraud", ...}`.
- `project_id` is sent for a report of a project only, and then without another id: `{"project_id": "b3e1...47", "category": "fraud", ...}`.
- `collaboration_request_id` is sent for a report of a request to work together only, and then without another id: `{"collaboration_request_id": "5e90...b2", "category": "harassment", ...}`.
- `group_id` and `messages` are sent, with `account`, for a report of messages only (section 1.3).
- `category` is one of `violence_or_threat`, `harassment`, `hate`, `sexual_content`, `child_sexual_abuse`, `self_harm`, `fraud`, `intellectual_property`, `privacy`, `spam`, `unlabelled_ad`, `other`. `unlabelled_ad` says that an advertisement lacks its author's label (section 13 of [posts](posts.md)). A client offers it for a post and a story only, and only for one without the label.
- `ground` is `illegal` or `guideline`.
- `explanation` is 1 to 2000 characters, not only white space, with no control character but line feed and tab.
- `good_faith` is sent with the ground `illegal` only, and is then true: the reporter believes the report accurate and complete, in good faith.
- `name`, 1 to 200 characters on one line, not only white space, with no control character and no line or paragraph separator (U+2028, U+2029), and `email`, at most 254 characters with one `@` and text on both sides, are sent with the ground `illegal` outside the category `child_sexual_abuse` only, and are then required.

The hub takes a report of a comment that anyone can see under the post: a published comment, not hidden by the post's author, under a published post, of a writer and a post's author whose accounts the hub has not deleted. One exception: the hub does not check the comment's signing key here, as it does not check a reported post's. It takes a published comment that the post's list leaves out because of its key: a key revoked at or before the comment's receipt, a key of another account, or a hub key. Every member and rule above holds for a report of a comment as for a post.

The hub takes a report of a story that is live when the report arrives: published less than 86400 seconds before by the hub clock, neither deleted nor withheld, of an account the hub has not deleted. It checks neither the story's signing key nor its manifest's expiry time.

The hub takes a report of a profile that everyone can read when the report arrives. The report is about the words the profile has at that moment, its handle, display name, bio, links, title, legal notice and picture, and what the person collects money for if they let others see it: a profile is not signed, and its owner can change it at any time. The hub keeps these words with the case, so a change after the report takes nothing from it. A report after a change is about other words and opens a case of its own, also by an account whose report of the earlier words is still open.

The hub takes a report of an organisation whose page everyone with an account can read when the report arrives, a verified one. As for a profile, the report is about the words the page has at that moment, its name, description, links, website, legal notice, picture and the words of a goal that others may see. The hub keeps them with the case, and a report after a change opens a case of its own.

The hub takes a report of a project that is public. A project has a name, a description, links and a picture, and neither a website nor a legal notice. Apart from that this document means a project too where it speaks of an organisation without a voice key, under the names that section 3.6 lists.

The hub takes a report of a request to work together from one of its two sides, whatever became of the request and also behind a block. The report is about what the other side wrote: the title and the brief, if that side sent the request, and the newest version of the terms it wrote, with the note. The hub keeps these words with the case, and a report after a change opens a case of its own. A request has one other side, so whoever is reported can tell who reported them: a client MUST say so before it sends the report. The hub does not answer the request: a client offers to decline it or to block the account beside the report.

The answer, 201 for a new report and 200 when the account reported this content in its open case before (the first report, unchanged):

```json
{"report_id": "3f0c...a1", "received_at": 1767225600}
```

Section 7 gives what became of the report.

A person without an account sends the same body to `POST /moderation/open-reports`, see section 1.2.

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The body is not JSON of this shape, has another member, names an unknown category or ground, names no content or more than one, or an id does not parse |
| `post_not_found` | 404 | No published post has this id, or the hub deleted or closed its author's account |
| `comment_not_found` | 404 | For a report of a comment: no comment that the hub takes a report of (see above) has this id under this post. A comment the hub never received, one that waits for review, was sent back or held, one the post's author hid, one its writer deleted, one under another post, under a post the hub does not serve, or of a deleted or closed account all get this same answer |
| `story_not_found` | 404 | For a report of a story: no live story has this id. One that ended, was deleted, is withheld, or is of a deleted or closed account all get this same answer |
| `profile_not_found` | 404 | For a report of a profile: the hub shows no profile of this account. An account without a profile, one whose profile a moderator removed, a deleted or closed account and an id no account has all get this same answer |
| `organisation_not_found` | 404 | For a report of an organisation: no organisation with this id has a public page. An unverified one, one whose page a moderator removed, one that closed and an id no organisation has all get this same answer |
| `project_not_found` | 404 | For a report of a project: no project with this id has a public page. One that is not public, one whose page a moderator removed and an id no project has all get this same answer |
| `request_not_found` | 404 | For a report of a request to work together: the signer is no side of a request with this id, the other side wrote nothing in it, or a moderator removed it. An id no request has gets this same answer, and so does every such report without an account |
| `conversation_not_found` | 404 | For a report of messages: the reporter is not a member of a conversation with this id, by section 1.3, or the hub deleted or closed the account that is reported. One answer for all of them |
| `reports_set_aside` | 403 | The hub sets the reports of this account aside until the member `until`, in seconds since the Unix epoch (section 4.3), and `category` is not `child_sexual_abuse`, `violence_or_threat` or `self_harm`. A client MUST say that a report in these categories still goes through. A repeat of a report whose case is still open answers it as before |
| `account_deleted` | 410 | The hub deleted the reporter's account |
| `invalid_report` | 422 | A member breaks a rule of the list above; `pointer` names it: `/explanation`, `/good_faith`, `/name` or `/email`, and for a report of messages also `/account`, `/messages` or one of them, `/messages/3` |

### 1.1 Appealing what the review decided of a comment

`POST /moderation/appeals`, signed by the writer's account:

```json
{"comment_id": "01d6...0c"}
```

The writer of a comment in `held`, `rephrase` or `unreviewable` state asks that a person decides about it. The hub opens an appeal case that names the comment, with `started_by: "appeal"`. The appeal carries no text: the comment and the reviewer's reason, if it gave one, are what the moderator reads. A repeat by the same writer for the same comment, also after a rejection, answers 200 with the first case unchanged.

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The body is not JSON of this shape, or the comment id is not 66 lowercase hex digits |
| `comment_not_found` | 404 | The caller has no comment of this id that the review did not publish |
| `account_deleted` | 410 | The hub deleted the caller's account |

### 1.2 Reporting without an account

`POST /moderation/open-reports`, not signed: the body of section 1 by the same rules, with one member more, which `POST /moderation/reports` refuses as `malformed`:

```json
{"post_id": "01a4...9e", "category": "hate", "ground": "guideline",
 "explanation": "Mocks a group.", "request_id": "6b1e...f2"}
```

- `request_id` is 64 lowercase hex digits: 32 bytes the client draws for this report from a cryptographically secure random source. The client MUST keep it secret, MUST send it again with a repeat after a lost answer, and MUST NOT use it for another report.

The answer, 201 for a new report and 200 when the hub took a report with this `request_id` before (that report, unchanged, whatever the new body says and whatever became of the content):

```json
{"report_id": "3f0c...a1", "received_at": 1767225600, "code": "c07d...5b"}
```

`code` is 32 lowercase hex digits: the first 16 bytes of the BLAKE3 key derivation with the context `whitespace/moderation/v1/report-code` over the 32 bytes. The hub stores the code's BLAKE3 digest and nothing else of it, so nobody can give it again. A client MUST take the code from the answer and not derive it: the answer is what says that the hub took the report. It MUST tell the person to keep the code, and that no email comes. The refusals are those of section 1 but `account_deleted`, and `malformed` also when `request_id` is missing or does not parse.

`POST /moderation/open-reports/state`, not signed, with `{"code": "c07d...5b"}` reads what became of the report: the answer of section 7 with this one report in the list of its kind, and `next_cursor` null. `report_not_found` (404) says that no report has this code, `malformed` (400) that the body or the code does not parse. Section 8.1 gives the complaint with the code. A report of messages is `malformed` here: only a member of the conversation sends one. These routes take a secret in the body, so that no address or log holds it, and answer 413 to a body larger than any valid one: 30472 bytes for a report or a complaint, 256 for a code.

### 1.3 Reporting messages

A member of a conversation reports messages that one other account sent there. The hub cannot read a conversation, so the reporter hands over the messages, each with the evidence that their device kept (section 12.2 of [messaging](messaging.md)):

```json
{"account": "6a1d...0f", "group_id": "77c2...e1",
 "messages": [{"device": "b90e...44", "epoch": 4, "received_at": 1767225000,
               "tag": "0c4f...8a", "opening_key": "e2d1...37", "plaintext": "AdK3..."}],
 "category": "violence_or_threat", "ground": "guideline",
 "explanation": "Threatens to come to my house."}
```

- `account` is the account that sent every one of the messages, not the reporter's own. `group_id` is the conversation, 64 digits.
- `messages` are 1 to 20. `device`, `tag` and `opening_key` have 64 digits, `epoch` and `received_at` are the numbers the device kept, and `plaintext` is the exact plaintext in base64url without padding.
- Every other member follows section 1.
- A hub takes a body of up to 2 MiB, unless it is set otherwise, and answers a larger one with 413. Twenty texts fit, and a photo adds no more than its reference. Twenty messages that a changed client padded may not: the reporter then sends them in several reports.

The hub takes the report only if the reporter's account is in the conversation or in one that replaces it (section 8.10 of messaging), or is one of the two of a direct chat, also after it left. It asks that first, and answers everybody else `conversation_not_found`, whether the messages are genuine or not. Then it checks each message by section 12.4 of messaging and believes nothing that it cannot check. A message that its tag does not prove, that holds neither a text nor a photo or answer to a story, or that stands there twice refuses the whole report, and the hub stores nothing: `invalid_report` with the `pointer` of the first such message, `/messages/3`, counted from 0.

The case keeps of each message its text, its id, when the hub took it, and which message it answers: its id if the same account sent it, otherwise only that it was somebody else's, or that it was a story. It keeps neither the conversation, the sender's device, the epoch, the tag, the opening key nor the account of whoever wrote the message it answers, nor the id of the story. They have done their work once the check passed.

A message with a photo is reported like any other. Its plaintext names the photo by the content id of the sealed bytes, with their key, the size and the type, so what proves the message proves the photo too, and the reporter sends no picture. The case keeps the caption as the text, the type and, if the account that sent the message uploaded these bytes to the hub, the content id, the key and the size. Then the hub keeps the bytes too for as long as it keeps the message, for its moderators alone, also when their sender ended them or left. It keeps nothing for a message that names the bytes of somebody else, or that names a place other than the hub: the hub fetches from no address that a sender gives it, and the moderator reads that there was a photo. A message with a file of any other type is refused as one without a text.

A report of the same messages by another member joins the open case. Any other choice of messages opens a case of its own, also about the same person.

Nobody in the conversation learns of the report from the hub, and no answer, notice, statement or export says who reported. But only the members of a conversation got its messages, so between two people the other one can guess it, and in a group they can guess that it was one of its members. A client MUST say so before it sends the report. It MUST also say that the chosen messages, and no others, go to the moderators.

Once everybody has left a conversation and no other replaces it, the hub has deleted it (section 7.8 of messaging) and answers `conversation_not_found`. The same holds for a person who left a group or was taken out of it. A client SHOULD say, before a person ends a conversation or leaves a group, that they report first.

## 2. The queue

`GET /moderation/cases`, with the optional query `cursor`, the `next_cursor` of the page before or the `after_urgent` of any page. Open cases, 50 a page: first those that an order of an authority names (section 2.1), the nearest deadline first and those without one last among them; then the urgent ones, those with a report in the category `child_sexual_abuse`, `violence_or_threat` or `self_harm` and those with `known_images` (section 3); within these and within the others, those with an `illegal` report first, then oldest first:

```json
{"cases": [{"case_id": "9a3e...0c",
            "content": {"kind": "post", "author": "5f0c...21", "post_id": "01a4...9e"},
            "started_by": "report",
            "opened_at": 1767225600, "report_count": 2,
            "categories": ["violence_or_threat", "hate"], "illegal": true,
            "ordered": false, "deadline_at": null}],
 "open_count": 1, "urgent_count": 1, "after_urgent": "7fff...ff", "next_cursor": null}
```

`categories` names each category of the case's reports once, the urgent ones first; it is empty for an appeal. A client says that they are what reporters chose, not a finding. `open_count` and `urgent_count` count the whole queue, not the page. `ordered` says whether an order names the content, and `deadline_at` by when the first such order must be met, in seconds since the Unix epoch, or null. `after_urgent` is the cursor of the first page after the ordered and the urgent cases, null while there are none.

A case of a comment names the comment's writer as `author`, the post it stands under as `post_id`, and the comment as `comment_id`, which a case of a post does not have: `{"kind": "comment", "author": "6a1d...0f", "post_id": "01a4...9e", "comment_id": "01d6...0c"}`. The case does not copy the comment; staff read it at `GET /moderation/cases/{case_id}/comment` (section 3.1), and a post at `GET /moderation/cases/{case_id}/post` (section 3.4). A case of a story, of a profile and of an organisation name theirs as sections 3.2, 3.3 and 3.5 show.

`author` is null once the hub deleted that account: the case stays, here and in section 3, and names nobody. A client shows that the account was deleted. A case of the page of an organisation never has an author. One of a post that an organisation published in its own name has the organisation's id there, and `author_organisation` in section 3 its name.

`invalid_cursor` (400) refuses a cursor that does not parse, `malformed` (400) more than one.

### 2.1 Orders of authorities

`POST /moderation/orders`, signed by staff with `moderate`, enters an order against content as the authority's mail states it (article 9 of the Digital Services Act, article 3 of Regulation (EU) 2021/784):

```json
{"order": {"kind": "terrorist", "authority": "Bundeskriminalamt", "country": "DE",
           "cross_border": false, "reference": "AO-17/2027",
           "legal_basis": "Article 3 of Regulation (EU) 2021/784", "received_at": 1767225600,
           "territory": "All member states of the Union",
           "redress": "An action before the administrative court of Wiesbaden within a month"},
 "content": [{"post_id": "01a4...9e"}, {"account": "5f0c...21"}]}
```

- `kind` is `terrorist` or `content`. `category`, one of section 1, is required for `content` and refused for `terrorist`.
- `authority`, `reference` and `legal_basis` are 1 to 200 characters on one line, `territory` and `redress` 1 to 2000 characters of plain text for the person whose content it is. `authority` names the office, never an official. `country` is two capital letters, and `cross_border` says whether it is another than the operator's.
- `received_at` is when the mail arrived, not in the future. `deadline_at` is what a `content` order says, after `received_at` and at most 366 days after it, or null. For `terrorist` the hub sets it to 3600 seconds after `received_at`.
- `content` names 1 to 50 pieces, each by the members of a report (section 1), but neither a request to work together nor messages: nobody outside them knows their ids. A repeated one counts once. Of an order that names more, each further part adds its number to `reference`.
- `silent_until` is the time until which the authority forbids to tell the person, or null. It lies in the future: for `terrorist` at most 42 days after `received_at`, for `content` at most 184 days ahead. The same order without it keeps the time it has, and with another it is refused with `order_entered`.

The hub answers 201 with the order. When the same was entered before, by whomever, it answers 200 with the first, and each piece that had no case, or whose removal holds no longer, gets one if it is public now. A piece whose case was decided otherwise keeps that case: a profile or a page shown again with other words, or content that was `gone` and is back, needs a new order:

```json
{"order_id": "77c1...0b", "seq": 4, "staff": "77b0...4d", "entered_at": 1767225900,
 "order": {"kind": "terrorist", "deadline_at": 1767229200},
 "content": [{"named": {"post_id": "01a4...9e"}, "case_id": "9a3e...0c", "effect": "undecided"},
             {"named": {"account": "5f0c...21"}, "case_id": null, "effect": "no_case"}]}
```

`order` has every member of the request. Content that the hub would take a report of has the case the order opened or joined. Content that a removal withholds, and that still holds, has the case of that removal, and an order of the kind `terrorist` starts the keeping of section 5.1 there if it does not run, with the end it would have had. `case_id` is null for anything else that is not public, and the answer does not say why. That does not mean that nobody reads it: members of a private project read its posts, and a writer their hidden comment. Once the account of a named profile is deleted, `named` is `{}`, so the same order sent again is another one, refused with `order_entered`. The order removes nothing: a moderator decides each case (section 4), and `no_action` says why the order is not followed. `GET /moderation/orders`, with the optional query `cursor`, lists all orders, the one entered last first, 50 a page: `{"orders": [...], "next_cursor": null}`. The staff log has `order_enter` with the order id.

`effect` says what became of a piece: `no_case`; `undecided`; `removed`; `removed_before`, by our own decision, before the order was entered or after it ended; `gone`, it was gone before the removal, which withheld nothing; `shown_again`, the removal does not hold any more, because a complaint reversed it, staff took it back (section 4.4) or no order holds that it rested on; or `not_followed`, with the reason in `not_followed` (section 4). `decided_at` is when its case was decided, absent for the first two. When a complaint against `not_followed` removed the content, all three members speak of that removal. `withheld_fields` names the parts of a profile that the removal withheld, and is absent when there are none: the rest of the profile is still shown, and an answer to the authority MUST NOT say that the profile was removed.

The hub sends the authority nothing. A moderator sends the answer by mail, then says so with `POST /moderation/orders/{order_id}/answer` and the body `{"not_an_order": false}`. The hub answers 200 with the order, whose `answered_at` and `answered_by` name when it was said first and the staff id of who said it, and the staff log has `order_answer`. Both members are absent until then, and again once the same order sent again gave a piece another case.

With `{"not_an_order": true}` somebody else than who entered the order says that no authority ordered this, also after an answer. The order then has `not_an_order` true and is owed no answer, and the keeping of section 5.1 ends for each piece that a decision without `terrorist` removed, unless another `terrorist` order names it or an owner of the hub set a later end. What was removed for this order alone is shown again, as below. The hub refuses it for an order that ended.

When an authority or a court withdraws an order, or the authority of the operator's country finds that it breaks the law, staff with `moderate` send `POST /moderation/orders/{order_id}/end` with `{"ended": "withdrawn", "keep": false}`. `ended` is `withdrawn` or `violation_found`. The hub answers 200 with the order, whose `ended`, `ended_at` and `ended_by` say why, when and which member of staff said so first, and the staff log has `order_end`. Said again it changes nothing.

Each removal that rested on the order, because the order named the content when it was decided, then falls, unless another order that holds names the content, or `matched` was true. The content is shown again as after a complaint that was right (section 8.4), a suspension that came with the removal ends, and each `terrorist` copy that no other order asks for goes, unless `keep` is true: a moderator who holds the content to be against the rules says so, and reports it. The hub tells the author with a notification of kind `removal_fell` and the `case_id`, or, if the removal was silent, in place of the notification of the removal once the silence is over. A case that is still open stays open, takes its place in the queue without the order, and is decided as if the order had not come.

A removal while an order of its case is silent is one that nobody may tell of. Until the silence is over the hub sends no notice, and its author finds no statement, no entry in their export and nothing to contest: the content is not found, for them as for everybody. The members of an organisation or a project read `page_down` without a case, and a client MUST say that its page is not public now, and MUST NOT say that it is, that it becomes so on a day, or that a moderator removed it. A report of it reads as not decided. The decision that staff read has `silent` true and `untold_until`, and it cannot suspend or close the account or delist the media. Within the hour after that time the hub tells the author and the reporters by itself, and the time to contest counts from then.

For a new letter of the authority staff with `moderate` send `POST /moderation/orders/{order_id}/silence` with `{"silent_until": 1769817600, "reference": "AO-17/2027-2"}`: a later time, with the limits above, for `terrorist` once and at most 42 days after the time before; or an earlier one, today included, so that the hub speaks sooner. A time that is over ends the silence now. The hub answers 200 with the order, which keeps the reference in `silence_reference`, and the staff log has `order_silence`. An order that said nothing of silence gets one this way until one of its cases is decided. Once the silence is over it has no other end.

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The body is not JSON of its shape, names an unknown kind or category, or a piece of content is named by no id, by more than one or by one that does not parse |
| `order_entered` | 409 | Another order with this country, reference and time of receipt was entered before |
| `order_not_found` | 404 | No order has the id |
| `order_silent` | 409 | An authority forbids to tell the author, so staff cannot let them read a removal earlier (section 4) |
| `order_undecided` | 409 | A case of the order is open, so it cannot be answered yet |
| `invalid_order` | 422 | A member breaks a rule of the list above, who entered the order sends `not_an_order` true, or anybody does of one that ended, or the end is said of an order that no authority gave; `pointer` names it |

### 2.2 Orders for information

`POST /moderation/information-orders`, signed by staff with `manage_staff`, enters an order that asks for information about a person (article 10 of the Digital Services Act). A client MUST NOT ask about whom, and the hub shows nothing about any account:

```json
{"order": {"authority": "Public prosecutor of Example", "country": "DE", "reference": "StA-1",
            "legal_basis": "Section 22 of the TDDDG", "received_at": 1767225600, "deadline_at": null,
            "redress": "A complaint to the court of Example"},
 "silent_until": 1769817600}
```

The members have the limits of section 2.1, and `silent_until` is at most 184 days ahead. The hub answers 201 with the order, and 200 with the first when it holds the same one. Another order with this country, reference and time of receipt is refused with `order_entered`. The staff log has `information_enter`. `GET /moderation/information-orders`, with the optional query `cursor`, lists them, the one entered last first, at most 50 a page:

```json
{"orders": [{"order_id": "4f1a...02", "seq": 3, "staff": "9a3e...0c", "entered_at": 1767226200,
             "answered_at": 1767229800, "answered_by": "9a3e...0c", "silent_until": 1769817600,
             "order": {}, "given": [{"account": "6a1d...0f", "sections": ["identity"], "given_at": 1767228000}]}],
 "next_cursor": null}
```

`given` says what an owner wrote for the order with the command on the server: the account, or null once it is deleted, and the sections of its export. Each `POST` below answers 200 with the order. Said again, each but the letter changes nothing.

- `POST /moderation/information-orders/{order_id}/answer` with `{"not_an_order": false}` says that the authority has the answer. The command then writes nothing more for the order. `true` says that no authority ordered this: another owner than who entered it can say so, and nobody once something was given. The staff log has `information_answer`.
- `POST /moderation/information-orders/{order_id}/silence` with `{"silent_until": 1785369600, "reference": "StA-1/2"}` follows a letter of the authority, as often as it writes one: a later time, at most 184 days from now, or an earlier one, today included. The staff log has `information_silence`.
- `POST /moderation/information-orders/{order_id}/tell`, without a body, tells each account in `given`. It is refused with 409 `order_silent` while `silent_until` is ahead, and with 409 `nobody_to_tell` while the order is not answered or when `given` names no account. The staff log has `information_tell`, and `told_at` and `told_by` say when and who. Nothing else tells the person.

A person told gets the notification `data_given` and reads `GET /moderation/disclosures`, signed by the account, or with the query `organisation` for an organisation the signer is an owner or admin of. It lists the last 50, the one told last first:

```json
{"disclosures": [{"order_id": "4f1a...02", "order": {}, "sections": ["identity"],
                  "given_at": 1767228000, "told_at": 1769818000}]}
```

`order` is the order as entered, and `sections` what the authority got at most: an owner takes out what the order does not name. The answer, the notifications and the account export MUST NOT say of data that an owner did not tell of yet, and the hub MUST NOT answer the person that there is some. A client SHOULD say that the authority got at most this.

## 3. One case

`GET /moderation/cases/{case_id}`. The reports in the order received; `contact` is null but for an `illegal` report outside `child_sexual_abuse`, and null there too once the hub has cleared it, at the earliest 184 days after the last decision; `without_account` in a report or a complaint says whether it came without an account, by section 1.2 or with the code of such a report. No answer names a reporter's or a complainant's account.

```json
{"case_id": "9a3e...0c",
 "content": {"kind": "post", "author": "5f0c...21", "post_id": "01a4...9e"},
 "author_handle": "moss.eater",
 "started_by": "report", "state": "open", "opened_at": 1767225600,
 "reports": [{"report_id": "3f0c...a1", "received_at": 1767225600, "category": "hate",
              "ground": "illegal", "explanation": "Calls for violence against a group.",
              "contact": {"name": "A. Reporter", "email": "reporter@example.org"},
              "without_account": false}],
 "decision": null, "complaints": [], "orders": [],
 "read_by_other": {"staff": "77b0...4d", "read_at": 1767225900},
 "author_record": {"removals": [{"ground": "guideline", "decided_at": 1764547200}],
                   "after_illegal": null, "after_suspension": null,
                   "after_removals": null}}
```

`author_handle` is the handle the content's author has now, also one that a removal hides; null without a profile, for a case of an organisation and once the hub deleted the account.

`author_organisation` is the name of the author, if that is an organisation. The hub names no member who published for it: a client shows the organisation. `owner_removals` counts the removals of the last 184 days that stand and took something an organisation published in its own name: the one the case is about, or another that one of its owners, or the person who is the author, owned at the time of that removal. No measure rests on it, and a client SHOULD say so. Both members are absent when they say nothing.

`read_by_other` names the other member of staff who read the case or its content last and when, if in the last 30 minutes and, for a closed case, since its decision; otherwise null. A member revoked since is left out. It locks nothing.

`known_images` lists the pictures of a post, a story or a page that a list of known pictures of child abuse knows, each as `{"content_id": "01c7...3e", "list": "test list", "category": "test", "exact": true}`: the name of the list, what it calls this kind of picture in its own words, and whether the picture's fingerprint is the one on the list and not only close to it. It is absent when there is none. A case that such a match opened says `started_by: "scan"` and can have no report. The hub withholds the content while the case is open, of a page the picture alone, and `no_action` shows it again. A removal of a page with `matched` true names `picture` in `fields`, or it is refused with `invalid_decision` and the pointer `/fields`.

`crime_reports` lists what moderators told the police or another authority about the case, the first note first, and is absent when nobody noted anything: `[{"staff": "9a3e...0c", "noted_at": 1767229800, "report": {"authority": "Police of Example", "reference": null, "reported_at": 1767229200, "sent": "The link and the words of the post."}}]`. `POST /moderation/cases/{case_id}/crime-reports`, signed by staff with `moderate`, takes one `report`: `authority`, the office and no official's name, and `reference`, the number it gave or null, each 1 to 200 characters on one line; `reported_at`, not in the future; `sent`, 1 to 2000 characters that say what was sent and do not repeat it. The hub sends nothing to anybody. It answers 201 with the note, and 200 with the first when somebody noted the same before, and refuses a member with `invalid_report` (422), whose `pointer` names it. The staff log has `crime_report`. The hub MUST NOT tell anybody but staff that there is a note.

`complaints_left_to` lists the staff ids of who can decide the case's open complaints when the reader cannot, since they made its decision: the other members who hold `moderate` and have a key that is not revoked. It is absent when the reader can decide them, also as the one member who can, and without an open complaint. A change of staff changes it, so a client reads the case again after `own_decision`.

`author_record` says what earlier decisions count against the content's author in this case (section 4): `removals`, the ground and the time of each earlier removal that counts, all of the last 184 days, oldest first; and three members that are null unless the author sent this content after what they name: `after_illegal`, a removal of illegal content that stands, however long ago, on which a suspension on the ground `illegal` then rests; `after_suspension`, an earlier decision that suspended them and stands, on which a closing can rest; `after_removals`, the last of `removals`, if they are enough for a suspension. Each lists for a profile the fields sent after it, of which the removal MUST name one, and is empty for other content. A client MUST NOT say that nothing counts against the author because `removals` is empty while `after_illegal` is not null. It is null for a closed case, an appeal, an organisation and an author without an account. It names no other case.

A report has two members more where they say something. `reporter_record`, `{"reports": 4, "unfounded": 1, "measures": ["counted", "warned"]}`, stands in an open case beside each report that the decision can call manifestly unfounded (section 4.3): how many reports of the same person in other cases were decided in the last 184 days, how many of them were unfounded and still count, and what the decision can say of this one. `unfounded`, `{"measure": "warned", "until": null, "lifted_at": null}`, stands in a closed case beside a report that its decision called so. In a complaint `unfounded` is true while the decision calls the complainant's report unfounded, and absent otherwise.

`state` is `open` or `closed`. A closed case holds its `decision`, as section 4 answers it; an open one null. `complaints` lists the complaints against the decision (section 8), in the order received, each as `{"complaint_id": "c41e...07", "party": "author", "received_at": 1767312000, "explanation": "...", "without_account": false, "decision": null}`: `party` is `author` or `reporter`, `explanation` the complainant's plain text, which a client shows as text, and `decision` null while the complaint is open, then its decision as section 8.4 answers it, whose `removal_case_id` names the case of a removal the reversal made. The queue (section 2) does not list a closed case, also with a complaint: a moderator finds an open complaint in the list of section 8.3.

`malformed` (400) refuses a case id that does not parse, `case_not_found` (404) one no case has. Each read writes an entry `case_read` to the staff log. A read of the case's content (sections 3.1 to 3.5, images and pieces of a video among them) writes one too, unless the last entry `case_read` of the case is by the same signer, at most 60 seconds old and written since the case's decision: one opening of a case is one entry. The staff routes also answer the refusals of section 4 of [staff requests](staff.md); `not_staff` also when the signer lost `moderate` or was revoked before the read's entry was written.

### 3.1 The comment a case names

`GET /moderation/cases/{case_id}/comment`, for a case of a comment. The comment as the hub holds it now, whatever became of it since the report:

```json
{"writer": "6a1d...0f", "state": "withheld",
 "comment": "d3NzcAFA...", "record": "d3NzcAFB...", "published_at": 1800000004,
 "directory": {"key_standings": ["..."], "hub_key_certificates": ["..."]}}
```

- `writer` is the case's `author`, the comment's writer, null like it.
- `state` is `published`, served to everyone in the post's list; `hidden`, hidden by the post's author; `withheld`, withheld by a removal; `held`, `rephrase` or `unreviewable`, for an appeal case, still waiting for a decision, with `published_at` null and, for the first two, `reason` (a code from section 11.1 of [comments](comments.md)); `deleted`, by its writer or with its post, and kept for the case alone, as a deleted post is (section 3.4); or `gone`, deleted with no case that needs it, replaced, or gone with an account, the writer's from the moment of its deletion. The answer holds no text of a comment that is gone: `comment`, `record`, `reason` and `published_at` are then null and `directory` holds two empty lists.
- `comment`, `record`, `published_at` and `directory` are what `GET /comments/by-post/{post_id}` serves for the comment: the envelope and the record in base64url, the publication time, and the directory answers for the device key that signed the comment and the hub media key that signed the record. The hub does not vouch for the text: a client verifies it as it verifies the post's list (section 9 of [comments](comments.md)).

`malformed` (400) refuses a case id that does not parse, `case_not_found` (404) one no case has, and `comment_not_found` (404) a case of a post. None of them reads a comment or writes to the staff log. The entry `case_read` of section 3 is in the staff log before the hub asks the directory, so the log holds every opening, also one that then fails with `hub_key_unusable` or `busy` (503). The staff refusals are those of section 3.

### 3.2 The story a case names

A case of a story names it as `{"kind": "story", "author": "6a1d...0f", "story_id": "01b3...7d"}`. `GET /moderation/cases/{case_id}/story` gives staff with `moderate` the story as the hub holds it now:

```json
{"author": "6a1d...0f", "state": "ended", "story": "d3NzcAFA...", "record": "d3NzcAFB...",
 "manifest": null, "delisted": [],
 "directory": {"key_standings": ["d3NzcAFC..."], "hub_key_certificates": ["d3NzcAFD..."]}}
```

- `state` is `live`, served to everyone; `withheld`, by a removal and not ended; `ended`, 24 hours or more after its publication; `deleted`, by its author, before its end or after it, and kept for the case alone, as a deleted post is (section 3.4); or `gone`, with its author's account, or deleted or ended with no case that needs it. Of a story that is gone the answer holds nothing: `story`, `record` and `manifest` are null and the lists empty.
- `story`, `record` and `directory` are what `GET /stories/by-account/{account}` serves for a live story. `manifest` is the manifest envelope of a story with media, null for a text story, `delisted` names its delisted objects, and `derivations` is there for a video story as for a post (section 3.4), also after it ended. `mention` is there for a story with a mention while the name stands, and the client checks it by section 7.6 of [stories](stories.md); the hub holds no copy for the case once the mentioned person took their name out. The hub does not vouch for the story: a client verifies it by section 9 of [stories](stories.md), and for one that ended takes the record's publication time in place of its clock for the story's end and the manifest's times.
- The hub keeps an ended story for its cases alone: while a case about it is open, for 184 days after its decision, and while a complaint against it is open. The routes for images and previews of section 3.4 serve its photo, and the one for images also the poster and the pieces of its video.

`malformed`, `case_not_found`, the staff refusals, `hub_key_unusable`, `busy` and the entry `case_read` are those of section 3.1; a case of anything else answers `story_not_found` (404).

### 3.3 The profile a case names

A case of a profile names its account: `{"kind": "profile", "author": "6a1d...0f"}`. Two open cases can name one account, each about other words. `GET /moderation/cases/{case_id}/profile` gives staff with `moderate` the words the case is about beside what the profile says now:

```json
{"account": "6a1d...0f", "state": "shown",
 "reported": {"handle": "quill.fern", "display_name": "Quill Fern", "bio": "The reported words"},
 "now": {"handle": "quill.fern", "display_name": "Quill Fern", "bio": null},
 "withheld_fields": ["display_name"],
 "pictures": {"reported": "1e20...7c", "now": null, "removed": false}}
```

- `state` is `shown`, to everyone, with the words in `now` but for the withheld fields; `withheld`, by a removal of the handle, so that its owner alone reads `now`; or `gone`, deleted by its owner or with the account, and `now` is then null.
- `reported` holds the words the profile had when the case opened. The case and its decision are about these. A client MUST show them as the reported words, and MUST say so when `now` differs in a field that is not withheld, since a removal then withholds nothing of that field (section 4). `reported` is null once the hub deleted the account: the words go with it.
- `withheld_fields` names the fields of `now` that a removal withholds, in the order `handle`, `display_name`, `bio`, `goal`, `links`, `title`, `legal_notice`, `picture`. `links`, one to a line, `title` and `legal_notice` are there only if the profile has any. `goal` is a member of `reported` only if the person let others see it when the case opened, and of `now` only if they do so now, or hide it with the words of `reported`, which a removal then still withholds.
- `pictures` names the picture of the page by content id: `reported`, the one it showed when the case opened, which the case is about, and `now`, the one it has now, also a removed one, which `removed` says. Each is null without one. The route of section 3.4 serves the bytes of both as `application/octet-stream`. They are a JPEG file that nobody signed. Once the hub keeps a replaced picture no more the answer is `image_not_found`, and a client MUST say so.

`malformed`, `case_not_found`, the staff refusals and the entry `case_read` are those of section 3; a case of anything else answers `profile_not_found` (404).

### 3.4 The post a case is about

`GET /moderation/cases/{case_id}/post`, for a case of a post, gives staff with `moderate` the post as the hub holds it now:

```json
{"author": "5f0c...21", "state": "withheld", "post": "d3NzcAFA...", "record": "d3NzcAFB...",
 "manifest": null, "delisted": [],
 "directory": {"key_standings": ["d3NzcAFC..."], "hub_key_certificates": ["d3NzcAFD..."]}}
```

- `state` is `published`, no removal withholds it; `withheld`, by a removal; `withheld_deleted`, by a removal, and its author deleted it, so that a reversal of the removal deletes it (section 8.4); `deleted`, by its author, and kept for the case alone while the case or a complaint against its decision is open; or `gone`, deleted by its author with no case that needs it, or with their account. Of a post that is gone the answer holds nothing: `post`, `record` and `manifest` are null and the lists empty. `published` does not say that `GET /posts/{post_id}` serves the post, which also depends on its account and its keys.
- `post`, `record`, `manifest`, `delisted` and `directory` are what `GET /posts/{post_id}` serves as `post`, `publication`, `manifest`, `delisted` and `directory`. The hub does not vouch for the post: a client verifies it by section 11 of [posts](posts.md), as the post and the author the case names, and MUST show nothing of one that fails.
- `derivations` is there for a post with a video or a recording and is what `GET /posts/{post_id}` serves under that name, also after the author deleted the post. The next route serves the objects a derivation lists.
- A client MUST NOT fetch an object that `delisted` names, and MUST say so when the hub no longer holds one.
- `topic` is the topic the post has now, the hub's word and not the author's signature. It is absent for a post that has none, and for one that is withheld, deleted or gone.
- `area` is the place the post is about now, with its id and names, by the same rules.
- `marked_as_ad` is true for a post with the mark of section 4 and absent for every other. A client does not offer the mark for one that has it, nor for one whose envelope has the author's label. The answer of section 3.2 has the same member for a story.
- `paid_by` is the account id of the organisation that paid for the post as a part of a collaboration, also while its page is not public. It is absent for every other post, and once that account is deleted. The answer of section 3.2 has the same member for a story.

`GET /moderation/cases/{case_id}/images/{content_id}` answers the bytes of one image that `manifest` lists, or of one object that a derivation lists, for a case of a post or of a story, as `application/octet-stream`, whatever the state of the content, also when its storage provider serves them to nobody else. A client MUST check them against the content id and the size in the manifest or the derivation. An image that neither lists, that the hub delisted or that it does not hold is `image_not_found` (404), and so is every image for a case of other content but the pictures of sections 3.3, 3.5 and 3.6. The entry `case_read` is that of section 3.

`GET /moderation/cases/{case_id}/previews/{content_id}` answers, for a photo that the hub does not hold because its author chose another storage provider, the small WebP preview the hub made of it, in the same way. Its bytes are not those that `content_id` names, so a client cannot check them and MUST say that they are a preview. Without one the answer is `image_not_found`. The hub asks the other provider nothing for either route, and a client SHOULD NOT ask it itself: whoever runs it would learn of the case.

Both routes refuse a picture that the `known_images` of the case name (section 3) with `known_image` (409), unless the query says `known=true`. With it, each request writes an entry `match_view` to the staff log before the hub answers. A client MUST NOT load such a picture before the moderator asks for it, and SHOULD show it covered at first.

`malformed`, `case_not_found`, the staff refusals, `hub_key_unusable`, `busy` and the entry `case_read` are those of section 3.1; a case of anything else, also one of a comment under a post, answers `post_not_found` (404).

### 3.5 The organisation a case names

A case of an organisation names it as `{"kind": "organisation", "author": null, "organisation_id": "c4d2...90"}`. Two open cases can name one organisation, each about other words. `GET /moderation/cases/{case_id}/organisation` gives staff with `moderate` the words the case is about beside what the page says now:

```json
{"organisation_id": "c4d2...90", "state": "shown",
 "reported": {"name": "Fern Works", "description": "The reported words",
              "website": "https://example.org",
              "legal_notice": {"entity": "Fern Works Ltd", "address": "1 Example Street",
                               "contact": "office@example.org"}},
 "now": {"name": "Fern Works", "description": "The reported words",
         "website": "https://example.org", "legal_notice": null},
 "pictures": {"reported": null, "now": null, "removed": false}}
```

- `state` is `shown`, to everyone with an account; `unverified`, or `withheld` by a removal, so that its members alone read `now`; or `gone`, closed, and `now` is then null.
- `reported` holds the words the page had when the case opened. A client MUST show them as the reported words, and MUST say so when `now` differs; a removal then still withholds the page (section 4). They stay with the case when the organisation closes.
- `reported` and `now` have a member `goal`, what the organisation collects money for, only if others may see it, as in section 3.3. A removal withholds it with the page and never alone.
- `pictures` is that of section 3.3. The bytes go with the organisation.

`malformed`, `case_not_found`, the staff refusals and the entry `case_read` are those of section 3; a case of anything else answers `organisation_not_found` (404).

### 3.6 The project a case names

A case of a project names it as `{"kind": "project", "author": null, "project_id": "b3e1...47"}`, and `GET /moderation/cases/{case_id}/project` answers as section 3.5 says, with `project_id` in place of `organisation_id`, and `project_not_found` (404) for a case of anything else. In `reported` and `now`, `website` and `legal_notice` are null. The links of a page stand in `links`, a list that is absent when there are none, here and in the statements. `goal` is there as section 3.5 says. The goal of an archived project is for its members alone, so `now` has none, and `reported` has none if the case opened after the archiving.

- A removal withholds the page and the list of members from everyone but the members: `GET /projects/{id}` and `GET /projects/{id}/members` answer everyone else as for an unknown id. A member reads the cases there in `removed_by_cases`, and `is_private` and `page_down` are true.
- The owner alone gets a notification of kind `project_removed`. An archived project can have no owner: then nobody is told, and nobody can complain. Whoever owns the project at the time of the read finds the statement in `project_statements`, with the reported words in `project`: `{"name": "Fern Film", "description": "The reported words"}`.
- One's own reports of projects are in `project_reports`, each with `project_id`.

### 3.7 The request to work together a case names

A case of a request names the side whose words it is about as its author: `{"kind": "request", "author": "6a1d...0f", "collaboration_request_id": "5e90...b2"}`. Two open cases can name one request, each about other words or about the other side. `GET /moderation/cases/{case_id}/request` gives staff with `moderate` these words:

```json
{"collaboration_request_id": "5e90...b2", "state": "shown",
 "reported": {"title": "A walk by the harbour", "brief": "The reported words",
              "terms": {"number": 3, "title": "Harbour", "agreed": "",
                        "parts": ["Your street."], "note": "The reported note"}},
 "has_newer_terms": true}
```

- `state` is `shown`, `withheld` by a removal, or `gone`, which the hub no longer has, or whose author it deleted.
- `reported` holds the words that side had written when the case opened. `title` and `brief` are empty if the other side sent the request, and `terms` is null if this one wrote no version. It is null once the hub deleted the account.
- `has_newer_terms` says that the same side wrote another version since. A client MUST say so. The case is not about that one, and a removal still withholds the whole request.
- The answer does not name the other side, as no read of a case names a reporter.

A removal withholds the request for both sides, see "A removal by a moderator" in the README of the collaborations module: nobody accepts it, neither side writes or signs, and both read only the terms that both signed. The author gets a notification of kind `request_removed` and finds the statement in `request_statements`, with `reported` as `request`. One's own reports of requests are in `request_reports`, each with `collaboration_request_id`.

`malformed`, `case_not_found`, the staff refusals and the entry `case_read` are those of section 3; a case of anything else answers `request_not_found` (404).

### 3.8 The messages a case is about

A case of messages names the account that sent them: `{"kind": "messages", "author": "6a1d...0f"}`. Several open cases can name one account, each about other messages. `GET /moderation/cases/{case_id}/messages` gives staff with `moderate` the reported messages:

```json
{"account": "6a1d...0f",
 "messages": [{"message_id": "51f0...c2", "received_at": 1767225000,
               "text": "I know where you live.", "replies_to": "9ad3...11",
               "replies_to_other": false, "replies_to_story": false}]}
```

- `messages` stand in the order in which the hub took them, and those of one second in the order of the report. `replies_to` is the id of the message that one answers, if the same account sent that too, and null otherwise. `replies_to_other` is true when it answers a message of somebody else, the reporter or another member. The hub does not say which: whoever sends a message chooses its id, and could choose the id of a message in the report. `replies_to_story` is true when it answers a story. Which one, the hub does not say either: nothing proves that there is such a story, or whose it is (section 9.4 of messaging). The list is empty once the hub no longer holds them: from the deletion of the account that sent them, or 184 days after the decision while no complaint is open, as for a story.
- `received_at` is the time by the hub clock.
- `photo` is there for a message with a photo only: the MIME type its sender gave it, such as `image/webp`. `text` is then the caption, which can be empty.

`GET /moderation/cases/{case_id}/messages/{message_id}/photo` answers the photo of one of these messages as `application/octet-stream`. The hub opens the sealed bytes for this one answer with the key that the message holds and checks them against the content id and the size in it; it keeps no opened copy. No scan has seen the photo, so a client MUST check that it is an image of the type that `photo` gives before it decodes it, and SHOULD show it only when the moderator asks for it. Of an AVIF the hub checks that it is in the form of messaging section 9.5. A message without a photo, and a photo that the hub does not hold, delisted or cannot open with what the message says, or an AVIF in another form, is `image_not_found` (404).

What a moderator can conclude: this account sent exactly these texts and photos to a conversation of the reporter, at these times. The hub checked it, and the reporter could not have changed a word, a picture, a time or the sender.

What a moderator cannot conclude, and a client MUST say beside the messages:

- **What is missing.** The reporter chose the messages. Others can lie before, between and after them, and can change what they mean. The hub cannot see that.
- **What the reporter wrote.** Their own messages are never among these, and nothing here shows them. With `replies_to_other`, a message answers one that is not here, and what that said, the hub cannot know. With `replies_to_story`, it answers a story that is not here. A `replies_to` that names none of the listed messages answers one that was left out.
- **The order within one second.** It is the reporter's.
- **Who typed.** The messages came from a device of the account.

`malformed`, `case_not_found`, the staff refusals and the entry `case_read` are those of section 3; a case of anything else answers `messages_not_found` (404).

## 4. Deciding a case

`POST /moderation/cases/{case_id}/decision`. The body holds the facts of a statement of reasons that the moderator gives (article 17(3) of the Digital Services Act):

```json
{"outcome": "removed", "ground": "illegal", "law": "Section 130 of the Criminal Code",
 "delist_media": true, "explanation": "The post calls for violence against a group."}
```

- `outcome` is `no_action`, `removed`, the content is no longer shown, `topic_removed`, `area_removed` or `marked_as_ad` (all three below) for a report case; `appeal_upheld` or `appeal_rejected` for an appeal case (see section 4.1). An appeal case takes only appeal outcomes and a report case only report outcomes; the wrong family is refused with `invalid_decision`. A case of messages takes `no_action` or `warned`: the hub cannot take a message back from the devices that have it, so it tells its author that it broke the law or a rule. It refuses `removed`, and every other case `warned`, with `invalid_decision`, `/outcome`. A warning takes the members of a removal, by the same rules, but for `fields` and `terrorist`.
- `messages` is sent with `warned` only, and is then required: the messages at fault, by their places in the list of section 3.8, from 0. Their author reads these and no others in the statement of reasons, so a client MUST say that to the moderator, and SHOULD ask them to write nothing in `explanation` that tells who reported or in which conversation. `/messages` is refused for a place that has no message, also once the hub dropped the messages with their author's account: such a case ends in `no_action`.
- `fields` is sent with `removed` on a case of a profile, and is then required: one or more of `handle`, `display_name`, `bio`, `goal`, `links`, `title`, `legal_notice` and `picture`, what in the profile is at fault. All but the first two are refused when the profile of the case has none. On a case of an organisation or a project it is absent for the whole page, or `["picture"]` for the picture of the case alone, which is refused when there was none. The page then stays, and who is told gets a notification of kind `picture_removed` with the `case_id`.
- `topic` is sent with `topic_removed` and `warned` only, and is then required: the topic the moderator saw on the post.
- `area` is sent with `area_removed` only, and is then required: the id of the place the moderator saw on the post.
- `ground` is sent with `removed`, and is then required: `illegal` or `guideline`. With `topic_removed`, `area_removed` and `marked_as_ad` it is `guideline`.
- `law` is sent with the ground `illegal` only, and is then required: the law the content breaks, 1 to 200 characters on one line, not only white space, with no control character and no line or paragraph separator.
- `rule` is sent with the ground `guideline` only, and is then required: the guideline rule the content breaks, one of the categories of section 1. The categories name none for a topic, so a client sends `other` with `topic_removed`. For a place it sends `privacy` when the place says of somebody where they are, and `other` when it does not fit the post. With `marked_as_ad` it is `unlabelled_ad`.
- `delist_media` is true only with the ground `illegal` on a case of a post, a story or messages, and absent or false otherwise; absent means false. True on a removal that withheld the content delists every object of the content's media (section 5). True on a warning delists the photos of the messages it names, and is refused when the hub holds none of them. A comment, a profile, an organisation and a request have no media.
- `terrorist` is true only with `removed` and the ground `illegal`, on a case of anything a report can name but messages, and absent or false otherwise; absent means false. True says that the content is terrorist content as article 2(7) of Regulation (EU) 2021/784 defines it. The hub then keeps what it removes for 184 days (section 5.1).
- `suspend_until` is sent with `removed` and `warned` only: the decision also suspends the content's author until this time, in seconds since the Unix epoch, 1 to 184 days from now by the hub clock. Absent or null means no suspension. It is refused for a case of an organisation and of what one published in its own name.
- `close_account` is sent with `removed` and `warned` only, and never with `suspend_until`: the decision also closes the account of the content's author, without an end. Its value says what the closing rests on: `after_suspension`, an earlier decision suspended the account, or `grave`, with the ground `illegal` only, the moderator's word that the content is so grave that no warning is due. Absent or null means the account stays open. A case of an organisation, and of what one published in its own name, refuses it too: closing is for a person.
- `unfounded` is sent with `no_action` only: which reports of the case are manifestly unfounded, by report id, `{"3f0c...a1": "warned"}`, with one of the `measures` of the report's `reporter_record` (section 4.3). Absent means none.
- `not_followed` goes with `no_action` alone. It is required while an order of an authority names the content (section 2.1), and refused otherwise: `gone`, the content was gone before; `errors`, the order has errors; `unclear`, it does not say enough; `impossible`, it cannot be followed for a reason that is not ours; `owner`, an owner answers it; or `not_an_order`, no authority ordered this, since the mail was forged or the entry a mistake. Who entered one of the orders cannot say `not_an_order`: a second moderator does. One reason stands for every order that names the content.
- While an order names the content, a removal has the ground `illegal`, and `law` is the law the order rests on. With an order of the kind `terrorist`, `terrorist` is true, and `delist_media` is refused: a delisting has no way back, and content that an authority removed wrongly comes back.
- `explanation` is required for every outcome, with the rule of a report's explanation: 1 to 2000 characters, not only white space, with no control character but line feed and tab. Its reader is the author of what a removal takes down or a warning is about, or whose post loses its topic or gets the mark of an advertisement, in the statement of reasons (section 6); a client says so to the moderator. With `no_action` only staff read it. No reporter does.

The answer, 201 for a new decision and 200 when the same moderator sent this same decision of this case before (the first, unchanged):

```json
{"outcome": "removed", "ground": "illegal", "law": "Section 130 of the Criminal Code",
 "rule": null, "delist_media": true, "terrorist": false, "withheld": true,
 "explanation": "The post calls for violence against a group.",
 "started_by": "report",
 "automated": false, "reach": "platform", "ends_at": null,
 "staff": "7d21...e4", "decided_at": 1767229200}
```

The hub adds what it knows without being told: `withheld`, whether the decision withheld the content, true for a removal of content the hub still held, also of content kept for the case after its author deleted it, and of a comment kept after its post was deleted, and false for no action, for a removal of a story that had ended and for one of content that was gone before the decision; `fields` and `withheld_fields`, only in a removal of a profile, the fields the moderator named and those of them the decision withheld, the latter absent when there is none; `messages`, only in a warning, the places the moderator named; `started_by`, what started the case, `report`, `appeal`, `order` or `scan`; `automated`, false, since a person decides; `reach`, `platform`, the decision holds everywhere; `ends_at`, null, the removal has no end; `suspended_until`, only in a decision that suspends, its `suspend_until`; `counted_removals`, only in one whose suspension rests on repeated breaches, how many earlier removals counted; `account_closed`, only in a decision that closes the account, its `close_account`; `staff`, the deciding moderator's staff id; `decided_at`, when the hub recorded it. The decision closes the case, which leaves the queue. A new report of the same content opens a new case. A removed post is no longer served from the answer on: the decision withholds it as it is recorded, a report of it is refused with `post_not_found`, and its author's deletion changes nothing. A decision with `delist_media` delists the post's media from the answer on, and the hub's provider stops serving the bytes shortly after (section 5). A removal with `withheld` false still decides the case, and withholds and delists nothing.

A decision with `suspend_until` suspends the author from the answer on. The hub refuses their signed requests that publish, comment, like, follow, upload or start a conversation, and those that change their profile, organisations or projects, with 403 `account_suspended`, whose member `until` is the end in seconds since the Unix epoch. They still read, delete what they published, choose who may read it, report, block, write in the conversations they are in, complain, manage their devices, export and delete the account. The same 403 refuses a commit that brings another account into a conversation, the fetch of another account's key packages, and, in an organisation or a project, the removal of another member and of an invitation that neither names them nor came from them, and every change for an organisation with the query `organisation`, apart from a complaint. What they published stays. The suspension ends by itself when the hub clock reaches `until`, or at once when their complaint reverses the decision (section 8.4), staff take it back (section 4.4) or a moderator ends it (section 4.2). On the ground `illegal` it rests on a warning: an earlier removal of the author's content on the ground `illegal` that withheld it, stands, and was decided at or before the opening of this case and before the author sent its content. Without that, and always on the ground `guideline`, it needs repeated breaches: at least two earlier removals that count. A removal of the author's content counts on either ground when it withheld it, stands, was decided at or before the opening of this case and within the last 184 days, and when its author sent the content after the decision of the removal that counted before it, so what was up before a warning counts with it. The content of the case itself must have been sent after the last removal that counts. For a profile the hub takes the last change by its owner, and a field whose words a case with an earlier removal or suspension, opened by a decision, already shows in the same field is older than that decision. A removal of a profile then needs one newer field among its `fields`. The hub compares whole seconds, and content of the same second is not newer. A removal with an open complaint stands. A decision suspends also when it withholds nothing because the author deleted the content first.

A decision with `close_account` closes the author's account from the answer on. The hub refuses every signed request with 403 `account_closed`, which has no `until`, except these: `GET /profiles/me`, `GET /notifications/mine`, `GET /moderation/statements`, `GET /moderation/held`, `GET /moderation/disclosures`, `GET /moderation/reports`, `GET /posts/withheld/{post_id}`, `GET /comments/withheld/{comment_id}`, `POST /moderation/complaints`, the three calls for its email address under `/identity/email`, and the account's export. What the account's keys sign for themselves goes on too: a new device's certificate, a sign-out, a revocation and the deletion. No read shows its profile, posts, comments and stories to anyone, as for a deleted account, and also the comments of others under its posts are not shown. Its handle stays taken, its keys stay readable, and the closing itself deletes nothing. The closing ends only when the author's complaint reverses the decision (section 8.4) or staff take it back (section 4.4). Then the account shows again, except stories whose 24 hours are over and images the decision delisted, and unless another decision keeps it closed. With `after_suspension` it needs an earlier decision that suspended the author, stands, whose suspension no moderator ended early (section 4.2), and that was decided at or before the opening of this case and before the author sent its content, by the same rule as a suspension. `grave` asks nothing of the time.

A warning withholds nothing, and its `withheld` is false. The messages stay with everybody who has them, and the conversation goes on. For everything above a warning counts as a removal that withheld something: as the warning before a suspension on the ground `illegal`, and among the repeated breaches. What it is about was sent when the latest of the messages it names was. `author_record` (section 3) goes by the latest reported one until then, so a warning that names an older one can be refused a suspension that `author_record` allows. A suspended account still writes in the conversations it is in; only a closed one does not.

A removed comment is served to nobody but its writer, and to staff through its case (section 3.1), from the answer on: it leaves the post's list and the post's author's list of hidden comments, the post's author cannot show it again, a report of it is refused with `comment_not_found`, and every route of the comments module answers it as a deleted comment, its writer's own reads and a new send of it included. Its writer reads it, with the `case_id`, at `GET /comments/withheld/{comment_id}`, and may still delete it, which takes that read away; the hub keeps it as long as a case needs it (section 3.1). A comment that was published or hidden when the decision arrived is withheld, and so is one kept for the case after its writer or the post's author deleted it. One the hub removed with an account is not.

A removed story is served to nobody but staff through its case (section 3.2), from the answer on, and a report of it is refused with `story_not_found`. A removal of a story that had ended decides the case with `withheld` false.

A removal of a profile withholds each field in `fields` that still says what the case says, and `withheld_fields` names them. From the answer on such a value is shown to nobody but its owner, and to staff through the case (section 3.3):

- A removed `handle` hides the whole profile: the lookups by handle and by account and the search answer as if the account had none, and a report of it is refused with `profile_not_found`. The handle stays taken; anybody else who saves it is refused as for a handle its owner gave up (`handle_held`), so that the answer does not tell a stranger of the decision.
- A removed `display_name` is answered as the handle, and the search does not find the profile by it.
- A removed `bio` is answered as null.
- With a removed `goal`, `GET /payments/goals/{recipient}` answers no goal. Its owner reads it at `GET /payments/goal`, saves other words with `PUT /payments/goal`, and is refused the removed ones with `goal_words_removed` (409).
- Removed `links`, a removed `title`, a removed `legal_notice` and a removed `picture` are left out, as for a page that has none. The page does not take the same picture again: `PUT /media/pictures/{page}` answers `picture_removed` (409).

The account, its posts and its comments stay. The owner reads the values at `GET /profiles/me`, which names each removed one with its case in `removed_fields`, `[{"field": "bio", "case_id": "9f3c...21"}]`, and can save another at once and without asking anybody, unless their account is suspended. The words of a goal are the exception: `removed_fields` names them, and `GET /payments/goal` and `PUT /payments/goal` answer and replace them. A save that names the removed value again is refused with `handle_removed` or `value_removed` (409); a member the save leaves out keeps its value and is never refused. The hub compares the stored values exactly, so the same words with changed case or an added full stop are another value. A field its owner changed before the decision stays shown. When every field in `fields` was changed, the decision says `withheld` false and has no `withheld_fields`; a moderator who holds the new words to be wrong too needs a report of them.

The page of a removed organisation is shown to nobody but its members, and to staff through its case (section 3.5), from the answer on: `GET /organisations/{id}` answers everyone else as for an unknown id, and a report of it is refused with `organisation_not_found`. The removal applies also when the page changed since the report, and no change of its words, its website, its verification or its owners shows it again. A member reads the case ids as `removed_by_cases`, and `page_down` is true while its website is verified. An organisation that closed before the decision, also because an owner deleted it, is not withheld. Once it is gone, nobody reads the statement about it or contests the decision.

A decision `topic_removed` takes a wrong topic off a post, and nothing else. The post stays, with its place in every list, its likes and its comments, and `withheld` is false. It is in no topic's list from the answer on, and Explore draws it as a post without a topic, from the next sample on. `PUT /posts/{post_id}/topic` refuses the same topic with `topic_removed` (409) while the decision stands. Any other topic, and none, is free. The decision does not count as an earlier removal for a suspension. The hub refuses it at `/topic` when the post has another topic by now or none, or is withheld or gone, so that no decision is about a topic the moderator did not see. The case then stays open. While an order of an authority names the post it is refused at `/outcome`, since it would leave the order without an answer.

A decision `area_removed` does the same with the place that a post is about: a place that does not fit it, or one that says of somebody else where they are. Everything above holds, with `PUT /posts/{post_id}/area`, the code `area_removed` and the pointer `/area`. The hub refuses the place alone, not the ones around it or inside it. For an address in the text a moderator removes the post.

A decision `marked_as_ad` says that a post or a story is an advertisement without its author's label, and does nothing else. The content stays, with its place in every list, its likes and its comments, and `withheld` is false. From the answer on, every read of it has `"marked_as_ad": true`. That is the hub's word beside the signed content: a client that shows the content MUST show the mark as the platform's, apart from the author's label, and MUST NOT order anything by it. The decision does not count as an earlier removal for a suspension. The hub refuses it at `/outcome` for other content, for a post or story that is withheld, deleted or gone, has the mark or its author's label, for a story that ended, and while an order of an authority names the content. The case then stays open. Nobody can change the signed content, so the mark ends in three ways: a complaint reverses the decision (section 8.4), staff take it back (section 4.4), or the author deletes the content. What they publish again with the label is new content under a new id, without the mark.

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The case id does not parse, or the body is not JSON of this shape, has another member, or names an unknown outcome, ground or rule |
| `case_not_found` | 404 | No case has this id |
| `case_closed` | 409 | A moderator decided this case before, and this is not the same decision of the same moderator; a decision that differs only in `delist_media`, `suspend_until`, `close_account` or `unfounded` is another decision |
| `case_changed` | 409 | The case has other `known_images` than the decision names. Nothing is decided: read the case again |
| `busy` | 503 | Another case of the post or the story opened or ended meanwhile. Nothing is decided: ask again after `Retry-After` |
| `cannot_publish` | 409 | An `appeal_upheld` decision on a comment that cannot be published now: the post or an account is gone, the post is not public now, which can change, the comment was deleted or replaced, its writer can no longer comment there because of a block, or comments are closed for the post. The answer does not name a block. The case stays open so the moderator can reject the appeal |
| `no_repeated_breaches` | 409 | `suspend_until` on the ground `guideline` for an author without the two earlier removals described above. The case stays open, so the moderator can remove the content without a suspension |
| `no_prior_warning` | 409 | `suspend_until` on the ground `illegal` for an author without the warning and without the repeated breaches described above. The case stays open, so the moderator can remove the content without a suspension |
| `no_prior_suspension` | 409 | `close_account` with `after_suspension` for an author without the suspension described above. The case stays open |
| `invalid_decision` | 422 | A member breaks a rule of the list above; `pointer` names it: `/outcome`, for `removed` in a case of messages and `warned` in any other, `/messages`, `/explanation`, `/fields`, `/ground`, `/law`, `/rule`, `/suspend_until` or `/close_account`, both also when the author's account is gone or the case is about an organisation or what one published, `/terrorist`, `/delist_media`, which a case of a comment, a profile or an organisation refuses as true whatever its state, and a warning whose messages have no photo that the hub holds, `/not_followed`, `/topic`, `/area`, `/outcome` for `topic_removed`, `area_removed` and `marked_as_ad` while an order names the content, or for a `marked_as_ad` that this section refuses, or `/unfounded`, for any other outcome, a report that has no `reporter_record` and a measure that is not in it. An appeal case takes `appeal_upheld` or `appeal_rejected`, not a report case's outcomes, and the reverse |

Each decision writes an entry `case_decide` to the staff log, and one with `delist_media` that withheld the post an entry `media_delist`, one with `suspend_until` an entry `account_suspend`, one with `close_account` an entry `account_close`, or `account_close_grave` where it rests on `grave`, and one that withheld fields of a profile an entry `handle_remove`, `display_name_remove`, `bio_remove`, `goal_remove`, `links_remove`, `title_remove`, `legal_notice_remove` or `picture_remove` for each, the last also for the picture of another page, and one that sets reports aside an entry `reports_set_aside`, all naming the case; a repeated decision writes none. The route also answers the refusals of section 4 of [staff requests](staff.md); `not_staff` also when the signer lost `moderate` or was revoked before the decision's entry was written, and the decision is then not recorded.

A decision of a case with `known_images` (section 3) names in `known_images` the `content_id` of each that the moderator had before them, with any outcome. A client MUST NOT add one that it did not show them. A removal of such a case has one member more, `matched`: whether they are the pictures that the list knows. `invalid_decision` at `/matched` refuses such a removal without it, `true` on the ground `guideline`, and the member on any other decision. With `false` the hub serves the pictures again where other content shows them. With `true` the decision's answer has `untold_until`, 28 days after it: until then its author reads nothing of it, and the hub keeps what it removed as section 5.1 says. `POST /moderation/cases/{case_id}/notice`, signed by staff with `manage_staff`, without a body, ends that before its time and answers 204, also when repeated. `case_not_found` (404) says that no case with this id has such a removal.

### 4.1 Deciding an appeal

An appeal case takes `appeal_upheld` or `appeal_rejected`, with an `explanation` for the writer and no other member. `appeal_upheld` publishes the comment now, by the same step as the review's pass: the comment gets its position and publication time, and the writer's view no longer shows an appeal. If the comment can no longer be published (the post or an account is gone, the comment was deleted or replaced, a block stands between the writer and the post's author, or comments are closed for the post), the decision is refused with 409 `cannot_publish` and the case stays open so the moderator can reject it. `appeal_rejected` leaves the comment as it is and sets the writer's appeal to `rejected`. One appeal per comment, ever: a writer who rephrases sends a new comment with a new id, and that one can be appealed once. The decision's statement has `complaint: {"state": "not_available"}`: the appeal was the complaint against the reviewer's verdict, and the platform does not take another. No complaint against an appeal's decision (`POST /moderation/complaints` refuses the case with `decision_not_found`).

### 4.2 Ending a suspension early

`POST /moderation/cases/{case_id}/suspension-end`, signed by staff with `moderate`, body `{"reasons": "..."}`, 1 to 2000 characters by the rules of `explanation`. The suspension that the case's decision made ends at once; another decision's suspension runs on. The hub answers 201 with the decision, which now has `suspension_end` with `ended_at` and `reasons`, notifies the author with the kind `suspension_ended` and writes `suspension_end` to the staff log. The same moderator sending the same reasons again gets 200 with the same decision. The refusals are 404 `case_not_found`, when no decided case has the id, 409 `suspension_not_running`, when the decision suspended nobody, the suspension is over, was ended or reversed, or the account is closed or deleted, and 422 `invalid_decision` at `/reasons`. `after_suspension` of a later case (section 4) no longer counts a suspension that ended this way.

### 4.3 Manifestly unfounded reports

A moderator who decides `no_action` can call a report manifestly unfounded: anybody can see that it has no ground. A report that was wrong in good faith is not one, and a client MUST say so to the moderator. What follows for its reporter is one of:

- `counted`: nothing yet. It counts for 184 days from the decision.
- `warned`: the hub can set their reports aside. It takes an earlier report of theirs that was unfounded and counts.
- `set_aside`: the hub refuses their reports with `reports_set_aside` (section 1) for 30 days. It takes a warning, or an earlier `set_aside`, that counts and was decided before they sent this report.

A person decides each step: the numbers allow it and never cause it. A report in the category `child_sexual_abuse`, `violence_or_threat` or `self_harm` can never be called unfounded, and always goes through. Neither can a report without an account, whose sender the hub cannot tell from another, nor any report of content that an order of an authority that holds names (section 2.1), whatever `not_followed` says. While their reports are set aside, a person does everything else as before, also complain and appeal.

The reporter reads it on their report (section 7) and contests it with a complaint about the decision (section 8). A complaint of a reporter that reverses the decision lifts it for every report of the case, and one decided as `unfounded_lifted` for the complainant alone, while the decision stands. A later removal of the same content, with the same words, lifts it too, for every earlier report of it, a silent one (section 2.1) once the hub tells of it. What is lifted holds and counts no more; a later step that rested on it stands until its own complaint.

### 4.4 Taking a decision back

`POST /moderation/cases/{case_id}/take-back`, signed by staff with `moderate`, body `{"reasons": "..."}`, 1 to 2000 characters by the rules of `explanation`. The case's decision no longer holds from then on, and its author gets back what it took, as after a complaint that was right (section 8.4). The hub answers 201 with the decision, which now has `taken_back` with `taken_back_at` and `reasons`, and `taken_back_by`, the staff id. It notifies the author with the kind `decision_taken_back` and writes `decision_take_back` to the staff log. While the decision has `untold_until`, the author reads nothing of this either, and gets that notification once they can read the decision. The same member sending the same reasons again gets 200 with the same decision.

Whoever made the decision can take it back while its author did not complain, and an owner, who holds `manage_staff`, can take back any. Only an owner can for a decision with `terrorist` or `matched` true, and for one that a complaint of its author left standing.

| Code | Status | When |
|---|---|---|
| `case_not_found` | 404 | No decided case has this id |
| `nothing_to_take_back` | 409 | The decision restricts nothing, as `no_action`, the decision of an appeal and a removal that withheld nothing, or it no longer holds |
| `complaint_open` | 409 | The author complained, and nobody decided the complaint yet |
| `order_holds` | 409 | An order of an authority names the content and holds (section 2.1) |
| `owner_only` | 403 | Only an owner can take this decision back |
| `invalid_decision` | 422 | The `reasons` break the rule; `pointer` is `/reasons` |
| `busy` | 503 | Another case of the post or the story opened or ended meanwhile. Nothing changed: ask again after `Retry-After` |

Before it sends this, a client MUST say that delisted media stays delisted, for a case with `crime_reports` that whoever was told must hear of it, and for a decision with `terrorist` or `matched` true that the hub's copy goes.

## 5. Delisting a removed post's media

A removal on the ground `illegal` with `delist_media` delists every object of the manifest the post names, and every object the hub derived from one of its originals, on whatever manifest and whenever the hub derived it, as section 16 of [the storage protocol](storage.md) defines it: the hub's hosted provider stops serving the bytes and never stores them again, whatever its leases; the hub issues no grant for them; and every answer that serves a manifest naming one of them lists it as delisted (section 7.2 of [the HTTP binding](storage-http.md)): `delisted` in each post of the posts routes, in each derivation of `GET /posts/{post_id}`, and in each object and each derivation of `GET /media/manifests/{manifest_id}`. A content id names bytes, not a post, so this reaches every other post that shows the same bytes, of any account. Version 1 has no relisting: lifting the decision later could bring back the post, never its media.

The hub puts the objects on its delist list as it records the decision: from the answer on it issues no grant for them and every answer that serves their manifest names them delisted. Its hosted provider stops serving the bytes when the hub delivers the decision to the media module, shortly after the answer, from the list alone, so a deletion of the author's account between the answer and the delivery changes nothing. A removal of a post that was gone before the decision (`withheld` false) delists nothing: the provider keeps serving the bytes while their manifest lives. When the hub erased the author's account's manifests before the decision, but not yet the post, the decision says `withheld` and the staff log holds `media_delist`, but the manifest names no object any more and nothing is delisted: the bytes went with the account, unless another account holds them.

A removal of a post or a story without `delist_media` leaves its media with the hub's hosted provider for moderators alone (section 3.4): shortly after the answer the provider serves it to nobody, unless other content of the author shows it or another account holds the same bytes, and shortly after a reversal it serves it again, that of a story until its end. It is a later change to tell a provider the hub does not run: such a provider learns delistings only from the delist feed (section 7.1 of the HTTP binding).

A warning on the ground `illegal` with `delist_media` delists the photos of the messages at fault in the same way, by the content ids of the sealed bytes: nobody in the conversation loads them from then on, and no moderator does. What a device keeps of a photo it showed is not in the hub's reach, and the same photo sealed again has another content id.

### 5.1 What a removal of terrorist content keeps

With `terrorist`, or when an authority orders the removal of what a decision without it removed as terrorist content (section 2.1), the hub copies what the decision removed as it holds it at that moment: the words, the signed envelopes and the hub's records of a post, a story or a comment with the manifest, the reported words of a profile or a page, and the author's account id and handle or an organisation's owners. The hub keeps the copy, and the bytes it holds of the media, for 184 days from the decision, also when the author deletes the content or the account, a story ends, or the media are delisted. Then both go. Article 6 of Regulation (EU) 2021/784 asks for six months; an owner of the hub can set a later day when an authority or a court asks.

- No route serves the copy, and it changes nothing about who reads the content itself: a delisted object stays delisted for everybody, moderators included. The operator hands the copy out on the hub's server, with an entry `kept_export` in the staff log.
- A reversal of the decision on the author's complaint ends the keeping at once, and so does the word that the order which started it was none (section 2.1). Content its author deleted meanwhile does not come back.
- Of media on a person's own storage node the hub keeps the manifest and its preview of an image. It never held the rest.
- Content that was gone before the decision leaves nothing to keep, a page that is gone and a profile whose account is gone included.
- The author reads `terrorist` and `kept_until` in the statement of reasons (section 6), and `kept_removal` in the account export, and can contest the decision, also when it withheld nothing. Both name the first end, 184 days after the decision, and are absent after it: they never say whether an authority or a court asked for longer. A client MUST say that it can be longer.

No answer lists the content ids the hub delisted, apart from those of the manifest it serves. A provider answers for a delisted object as for an absent one.

## 6. The statements of reasons about one's own content

`GET /moderation/statements`, signed by an account, with the optional query `cursor`, the `next_cursor` of the page before. The statement of reasons (article 17 of the Digital Services Act) of each decision that restricts content the signer wrote: a removal that withheld a post, a comment, a story or a profile (section 4, `withheld` true), suspended the signer or closed their account, a topic or a place taken off a post of theirs, the mark of an advertisement on a post or story of theirs, a warning for messages they sent, and an appeal decision on a comment of theirs (section 4.1). A removal from the signer's profile has one also when it withheld nothing. A removal of a story that had ended, or of a post or comment that was gone, withheld nothing and has none, unless it was one as terrorist content, suspended its author or closed their account. Newest first, 50 a page. The route names no account and answers only about the signer. The author reads the post itself, with its `case_id`, at `GET /posts/withheld/{post_id}` of the posts module, and the writer of a comment the comment at `GET /comments/withheld/{comment_id}` of the comments module. For a post the hub also puts a notification of kind `post_removed` with the `case_id` into the author's notifications, which the author's device reads at `GET /notifications/mine` (`crates/modules/notifications/README.md`). For a topic taken off it puts one of kind `topic_removed` with the `case_id` there, and for the mark one of kind `marked_as_ad`. For a comment it puts one of kind `comment_removed` with the `case_id` into the writer's notifications. For an appeal decision it puts one of kind `appeal_decided` with the `post_id` there, as long as the comment stands.

```json
{"statements": [{"case_id": "9a3e...0c",
                 "content": {"kind": "post", "author": "5f0c...21", "post_id": "01a4...9e"},
                 "outcome": "removed", "reach": "platform", "ends_at": null,
                 "decided_at": 1767229200, "started_by": "report", "automated": false,
                 "ground": "illegal", "law": "Section 130 of the Criminal Code", "rule": null,
                 "explanation": "The post calls for violence against a group.",
                 "media_delisted": true,
                 "complaint": {"state": "possible"}, "reversed_at": null}],
 "next_cursor": null}
```

The statements about comments are listed apart, in `comment_statements`, each with a `content` of kind `comment` that names the comment and the post it stands under, so that a client that knows only statements about posts shows none of them as one about a post: `{"statements": [...], "comment_statements": [{"case_id": "4b7d...12", "content": {"kind": "comment", "author": "6a1d...0f", "post_id": "01a4...9e", "comment_id": "01d6...0c"}, "outcome": "removed", ..., "media_delisted": false, ...}], "next_cursor": null}`. A page holds at most 50 statements in the two lists together, and its cursor follows the last of both.

The statements about stories are listed apart for the same reason, in `story_statements`, each with a `content` that names the story: `{"kind": "story", "author": "6a1d...0f", "story_id": "01b3...7d"}`, and with `published_at`, when it was published, absent when the case does not know it. They count in the same 50. No route gives the author a withheld story but their account export, so a client SHOULD say by this time which story it was. For each the hub puts a notification of kind `story_removed` with the `case_id` into the author's notifications.

The statements about the signer's profile are listed apart too, in `profile_statements`, each with the `content` `{"kind": "profile", "author": "6a1d...0f"}` and two members more: `profile`, the words the case is about, `{"handle": "quill.fern", "display_name": "Quill Fern", "bio": "The reported words"}`, with `goal` if others saw one and `links`, `title` and `legal_notice` if there were any, and `withheld_fields`, those the decision removed, `picture` among them, absent when it removed none because the profile said something else by then. The profile may say something else by the time its owner reads the statement, so a client MUST show the words of `profile` in the fields of `withheld_fields` as the removed ones, and without that member MUST say that nothing was removed. They count in the same 50. For each that removed something the hub puts a notification of kind `profile_removed` with the `case_id` into the owner's notifications.

The statements about organisations are listed apart too, in `organisation_statements`, each with the `content` `{"kind": "organisation", "author": null, "organisation_id": "c4d2...90"}` and one member more, `organisation`, the reported words: `{"name": "Fern Works", "description": "The reported words", "website": "https://example.org"}`. The hub answers them to whoever owns the organisation at the time of the read, or, once the organisation has a voice key, for the organisation alone (section 6.1). The page may say something else by then, so a client MUST show these words as the reported ones. The reported legal notice is left out, and a client SHOULD say that the moderator read it too. `withheld_fields` is `["picture"]` for a decision about the picture alone, also when `withheld_nothing` says that the page had another one by then, and a client MUST then say that the page stays. They count in the same 50. The hub puts a notification of kind `organisation_removed` with the `case_id` into the notifications of each owner at the time of the decision, or into the organisation's own.

The warnings for messages the signer sent are listed apart too, in `message_statements`, each with the `content` `{"kind": "messages", "author": "6a1d...0f"}`, the `outcome` `warned` and one member more, `messages`, those the warning is about: `[{"received_at": 1767225000, "text": "I know where you live.", "photo": false}]`. `photo` says that the message had a photo; the statement does not hold it, and `media_delisted` says whether the decision delisted the photos of these messages. It names no conversation, no other reported message and nobody who got them. `messages` is absent once the hub holds them no more (section 3.8). `message_statements` is absent when it is empty. They count in the same 50. For each the hub puts a notification of kind `messages_warned` with the `case_id` into the signer's notifications.

The statement says that a report started the decision, as for any other content, and no more. Who got a message can be guessed all the same, between two people for certain. A client MUST show the texts and the times of `messages` and which of them had a photo, MUST NOT name a conversation or a person beside them, also where the device could find them, and MUST NOT say that the messages were deleted.

A statement of a decision that suspended the signer has one member more, `suspended_until`, the end in seconds since the Unix epoch. For each the hub puts a notification of kind `account_suspended` with the `case_id` into the signer's notifications. A client that shows such a statement MUST say that the account is suspended until then, or, once `reversed_at` is not null, that it was. When a moderator ended it early (section 4.2), the statement has `suspension_end` with `ended_at` and `reasons`, and the client MUST say that it ended and give the reasons. One that rests on repeated breaches has the member `counted_removals` too, how many earlier removals counted. The client MUST say what the suspension rests on, the repeated breaches with their number or, without the member, an earlier removal of illegal content, and that it can be contested. It MUST NOT name a law for a decision on the ground `guideline`.

A statement of a decision that closed the signer's account has the member `account_closed`, `after_suspension` or `grave`, and the notification is of kind `account_closed`. A client that shows such a statement MUST say that the whole account is closed, that this does not end by itself and what it rests on, or, once `reversed_at` is not null, that it was closed.

The comments of the signer that the review did not publish are listed apart too, in `review_statements`:

```json
{"comment_id": "01d6...0c", "post_id": "01a4...9e",
 "review": {"outcome": "held", "reason": "personal_attack", "decided_at": 1767229200},
 "complaint": {"state": "possible"}}
```

- `outcome` is `held`, `rephrase`, sent back for other words, or `unreviewable`, when the reviewer gave no verdict (section 11 of [comments](comments.md)). `reason` is the code of the rule in section 11.1 of [comments](comments.md), null for `unreviewable`. A comment that waits has no entry, nor has one that the post's author hid.
- `post_id` is null once the comment went with its post.
- `complaint` is `possible` through the appeal of section 1.1, `lodged` with the case id of the open appeal as `complaint_id`, or `not_available` once the comment is gone. Once a moderator decided the appeal, the entry goes, and the statement of that decision, in `comment_statements`, has the same `review` as a member of its own.
- They count in the same 50. Each stays as long as the comment, and at least 184 days from the decision, unless the account is deleted. A comment whose review ended before the hub stored these decisions has none, and the statement about its appeal has no `review`.

A statement about content that an authority ordered removed has the member `orders`, the one entered first first:

```json
{"orders": [{"order": {"kind": "content", "category": "hate", "authority": "Example Office",
                       "country": "DE", "cross_border": false, "reference": "AO-17/2027",
                       "legal_basis": "Section 130 of the Criminal Code", "received_at": 1767225600,
                       "deadline_at": null,
                       "territory": "Germany", "redress": "An action within a month"},
             "ended": "withdrawn", "ended_at": 1767315600}]}
```

`order` is what staff entered (section 2.1). It is there for an order that came before the removal and for one that came after it, and left out for one that no authority gave, one that was over before the decision and one that is silent. `ended` and `ended_at` are absent while the order holds. A client MUST say who ordered the removal, with the reference, the legal basis, where the order holds and how to contest it there, and for a `cross_border` order of the kind `terrorist` that the author can ask the authority of the operator's country to examine it within 48 hours. It MUST say of an ended order that it no longer holds, and MUST NOT leave out an order whose `kind` it does not know without saying that there is one more.

A client MUST say of an entry that Whitespace did not publish the comment, that only its writer sees it, that this holds everywhere on the platform and has no end, that a program and no person read the text, and that no report started it. For `held` and `rephrase` it MUST name the rule, and that the program decided. For `unreviewable` it MUST say that the program could not judge the comment and that nothing was found against it. The notification `comment_not_published` announces an entry.

A statement with the outcome `topic_removed` has the member `topic`, the one that was taken off. A client that shows it MUST say that the post stays visible, that it may show less often in Explore, and that its author can choose another topic but not this one while the decision stands. It MUST NOT show the post as removed. The same holds for `area_removed`, whose member `area` names the place, with its id and its name in English and German. That member is absent for a place that left the list since.

For the outcome `marked_as_ad` a client MUST say that the content stays visible with the platform's mark, and that the author can publish it again with their label and delete this one. It MUST NOT show the content as removed.

Each member is what the decision of section 4 stores: `case_id` names the decision, and a complaint will name it; `content` the post or the comment, whose `author` is the signer; `outcome`, `reach`, `ends_at`, `decided_at`, `started_by`, `automated`, `ground`, `law`, `rule` and `explanation` as section 4 answers them; `media_delisted` true when the decision withheld the post or story and delisted its media (section 5), so the author knows the bytes cannot be uploaded again, and otherwise false; `withheld_nothing` true when the removal withheld nothing, and otherwise absent; `terrorist` true when the content was removed as terrorist content, and otherwise absent; `kept_until` the time until which the hub keeps a copy of it, or longer (section 5.1), also without `terrorist` when an authority ordered the removal as such content, absent after it and when it keeps none; `complaint` where the signer's own complaint against the decision stands (section 8.2); `orders` the orders of authorities, absent when there are none; `reversed_at` when a moderator reversed the decision on a complaint (section 8.4), staff took it back (section 4.4) or the last order it rested on fell (section 2.1), or null while it stands.

A decision that staff took back (section 4.4) has `taken_back`, with `taken_back_at` and `reasons`, and `reversed_at` with the same time. A client MUST show the reasons, as the platform's words. Its author can no longer complain about it: `complaint` is `not_available` unless they did before.

A reversed removal stays in the list with its `reversed_at`: the post or the comment is served again from then on, unless its author deleted it or another case withholds it, and `outcome` and the other members still say what the decision was. With `media_delisted` true the post's media stays delisted, so a client that shows a reversal MUST NOT say that the images are back. Nor may it say that others see the post or the story: another case can withhold it, and no read tells of one that the author may not know of yet. A client that shows a statement whose `reversed_at` is not null MUST say that the decision was reversed on that day and no longer applies, and MUST NOT show it as a decision that stands.

Which member answers which letter of article 17(3):

| Letter | What it asks | Members |
|---|---|---|
| (a) | The measure, its territorial scope and its duration | `outcome`, `topic`, `area`, `withheld_nothing`, `media_delisted`, `kept_until`, `reach`, `ends_at`, `suspended_until`, `suspension_end`, `counted_removals`, `account_closed`, `taken_back`; `content` names what it applies to and `decided_at` when |
| (b) | The facts and circumstances, whether a notice or the platform's own investigation started it, and the notifier's identity where strictly necessary | `started_by`, `explanation`; the notifier is never named, see below |
| (c) | The use of automated means, also to detect the content | `automated`; `started_by` `report` says a report, not the platform's own detection, started it, `order` that an authority ordered it, which `orders` names, `scan` that a list of known pictures knew a picture of it |
| (d) | For illegal content, the legal ground and why the content is illegal on it | `ground` `illegal`, `law`, `explanation` |
| (e) | For the terms, the contractual ground and why the content breaks it | `ground` `guideline`, `rule`, `explanation` |
| (f) | The redress: internal complaints, out-of-court dispute settlement, the courts | `complaint`, for the internal path only |

An entry of `review_statements` answers (a) with `outcome`, `comment_id` and `decided_at`; (b) and (c) by being one, since the review reads every new comment, is a program and gets the text and its language alone; (e) with `reason`, since the review finds nothing illegal; and (f) with `complaint`.

Letter (f) has no member for out-of-court settlement and the courts, which are the same for every decision. A client MUST show beside each statement that the author can turn to a certified out-of-court dispute settlement body (article 21) and to the courts. The hub sends nothing for these; the app shows them beside each statement. The internal path is `complaint` (section 8). No statement names a notifier. Nor does it name the authority behind an order: `started_by` says `order` ([decision 0009](../decisions/0009-orders-of-authorities.md), step 5). A removal recorded before the hub stored `withheld` counts as one that withheld. If its post was deleted before the hub acted on it, the author still gets a statement, although nothing of theirs was restricted; that can only happen on a hub with decisions from before that version.

A statement never holds anything of the reports: not their number, text, category or time, a reporter's account, name or email address. It never names the moderator. A decision of no action is not listed, since it restricted nothing and would tell the author that someone reported them; nor is a removal with `withheld` false that did not suspend them or close their account, which restricted nothing the author had not removed, unless it is a removal from their profile. Reading writes nothing, and no staff log entry. The account export holds the same statements, each as the kind `statement` with the same members, and an entry of `review_statements` as the kind `review_statement`.

`invalid_cursor` (400) refuses a cursor that does not parse, `malformed` (400) more than one. A request signed by a key of a deleted account is refused as section 10 of [the identity protocol](identity.md) says, so an account deletion ends the reading.

### 6.1 For an organisation

An organisation with a voice key is the author of what it published in its own name (section 20 of [the identity protocol](identity.md)), and of its page. Its owners and admins read its statements at `GET /moderation/statements?organisation=c4d2...90`, and complain for it at `POST /moderation/complaints?organisation=c4d2...90`, by the `case_id` of one of them. The query is signed as every query is. The body and the answers are those of sections 6 and 8. The hub checks the role at each request, so who left the organisation reads nothing more. A member below admin reads at the same address the statements about the posts and stories they published themselves, and complains about none.

The organisation has one complaint for each decision: whoever of them complains later gets the first one, 200, and their own text is dropped, so an admin can use up the complaint an owner meant to write. The hub keeps no record of who sent it, and staff see the party `author`. A statement never says which member published. An owner whose own account is suspended or closed reads and complains for the organisation as for themself. When the organisation ends with a complaint open, a moderator still decides it, and nobody is told.

`malformed` (400) refuses a query with more than one `organisation` or one that is no id. `organisation_not_found` (404) answers alike for an id no organisation has, one without a voice key, and a signer without the role: for the statements one who is no member, for a complaint one who is neither its owner nor its admin.

### 6.2 What waits for a check

A post, a story or the picture of a page can wait for a person's check before anybody sees it. `GET /moderation/held`, signed by an account, lists those of the signer, the last one first, at most 50:

```json
{"held": [{"post_id": "01a4...9e", "since": 1767225600},
          {"story_id": "01b3...7d", "since": 1767225500},
          {"picture": "01c7...3e", "since": 1767225400}]}
```

`since` is when it began to wait. The answer gives no reason, and a client SHOULD say only that a person looks at it first. Every route that serves posts and stories answers as if it did not exist, `GET /posts/withheld/{post_id}` too, and a repeat of its publication answers with the first one's record. Once a person decided, it is shown, or has a statement (section 6), for a removal with `matched` (section 4) at the latest 28 days later. It stays in this list until then, and a complaint against the removal is refused with `decision_not_found`. What its author deleted or replaced meanwhile and a story that ended are left out. With `organisation` it lists what waits of an organisation, for whom section 6.1 names: a member below admin reads what they published themselves. The refusals are those of section 6.1.

## 7. One's own reports and their decisions

`GET /moderation/reports`, signed by an account, with the optional query `cursor`, the `next_cursor` of the page before. Each report the signer sent, newest first, reports of the same second by report id, 50 a page, with the decision of its case. The route names no account and answers only about the signer.

```json
{"reports": [{"report_id": "3f0c...a1", "received_at": 1767225600, "category": "hate",
              "post_id": "01a4...9e",
              "decision": {"decided_at": 1767229200, "outcome": "removed", "ground": "illegal",
                           "automated": false,
                           "complaint": {"state": "lodged", "complaint_id": "c41e...07",
                                         "lodged_at": 1767312000},
                           "reversed_at": null, "replaced_by": null}}],
 "next_cursor": null}
```

The reports of comments are listed apart, in `comment_reports`, each with `comment_id` and as `post_id` the post the comment stands under, so that a client that knows only reports of posts shows none of them as a report of a post: `{"reports": [...], "comment_reports": [{"report_id": "7b2e...c4", "received_at": 1767225700, "category": "spam", "post_id": "01a4...9e", "comment_id": "01d6...0c", "decision": null}], "next_cursor": null}`. A page holds at most 50 reports in the two lists together, and its cursor follows the last of both.

The reports of stories are listed apart for the same reason, in `story_reports`, each with `story_id` in place of `post_id`. They count in the same 50.

The reports of profiles are listed apart too, in `profile_reports`, each with `account`, the account the report named, in place of `post_id`, and null once the hub deleted that account. They count in the same 50. No entry holds the words of the profile: they are the case's, and the reporter does not read the case.

The reports of organisations are listed apart too, in `organisation_reports`, each with `organisation_id` in place of `post_id`, which stays when the organisation closes. They count in the same 50. No entry holds the words of the page.

The reports of messages are listed apart too, in `message_reports`, each with `account`, whose messages the report named, in place of `post_id`, and null once the hub deleted that account. The member is absent when there is none. They count in the same 50. No entry holds the messages or the conversation. Their decision is `no_action` or `warned`, and a client MUST NOT say of `warned` that the messages are gone. The entry does not say whether the account was suspended or closed, as for other content.

`report_id` and `received_at` are what the confirmation of section 1 gave, `category` what the signer said is wrong, `post_id` the post the report named. `decision` is null while the report's case is open. Once a moderator decides it: `decided_at`, `outcome` and `automated` as section 4 answers them; `ground`, for `removed` and `warned`, whether the decision holds the content to be illegal or against the guideline, `guideline` for `topic_removed`, `area_removed` and `marked_as_ad`, and null for `no_action`; `complaint` where the signer's own complaint against the decision stands (section 8.2); `reversed_at` since when the decision no longer holds, as in a statement (section 6), or null while it stands. It never says who complained. A client that shows a decision whose `reversed_at` is not null MUST say that the decision was reversed on that day and no longer applies, and MUST NOT show it as a decision that stands.

`replaced_by` is what holds in place of a decision of no action that a reporter's complaint reversed (section 8.4): `{"outcome": "removed", "ground": "illegal", "decided_at": 1767398400, "reversed_at": null}`, the removal of the post, or for messages the warning with the outcome `warned`, on which ground and when, and `reversed_at` since when that removal no longer holds in turn. It is null while the decision stands and for a reversed removal, which nothing replaces. A client that shows it MUST say that the post was removed in its place, on that ground and that day, and with `reversed_at` not null that this removal was reversed too and no longer applies. It MUST NOT say who complained, or that the reader's own complaint led to the removal unless the reader's `complaint` says `reversed`. A client that does not know the member still says something true: the decision was reversed and no longer applies.

`unfounded` is there only when the decision called this report manifestly unfounded (section 4.3): `{"measure": "set_aside", "until": 1769817600, "lifted_at": null}`, `until` for `set_aside` alone and otherwise null, `lifted_at` when a complaint or a removal lifted it. A client MUST say what `measure` means and that it counts for 184 days from `decided_at`; for `set_aside` until when, which reports still go through and, once `until` has passed, that it is over; while `complaint` is `possible`, that a complaint about the decision contests it; and, with `lifted_at` not null, that it holds no more. The report of a person without an account never has it.

For a report on the ground `illegal`, a notice of article 16 of the Digital Services Act, this is the decision paragraph 5 asks the platform to tell the reporter, with `complaint` for the redress; `automated` answers paragraph 6, which asks for a word only where automated means were used. A report on the ground `guideline` gets the same. As for a statement, a client MUST show beside each decided report that the reporter can turn to a certified out-of-court dispute settlement body (article 21) and to the courts. When a moderator decides a case, the hub puts a notification of kind `report_decided` with the report id into the notifications of each reporter of the case whose report still names an account (`GET /notifications/mine`, `crates/modules/notifications/README.md`), whatever the decision. It says nothing of the outcome: the reporter reads it in this list. A reversal tells the reporters of the reversed decision nothing yet: they read `reversed_at` and `replaced_by` here.

A report the same account sends again while its case is open answers its first report (section 1), so each listed report has its own case. A report after a decision opens a new case, which gets a decision of its own. Every reporter of a case reads its decision on their own report.

An entry never holds the post's author or the comment's writer, another report of the case or their number, the case id, the removal's case id, the moderator, the law, the rule, the moderator's explanation, whether the media was delisted, or the report's ground, explanation, name or email address. Reading writes nothing, and no staff log entry.

`invalid_cursor` (400) refuses a cursor that does not parse, `malformed` (400) more than one. An account deletion takes the account off its reports, so nothing is left to list, and a request signed by a key of a deleted account is refused as section 10 of [the identity protocol](identity.md) says.

## 8. Complaining about a decision

The two kinds of people a decision concerns can complain about it through the platform, free of charge (article 20 of the Digital Services Act): the author of a post or the writer of a comment a decision withheld, or whom it warned, suspended or whose account it closed, all called the author below, and each reporter of the decision's case, whatever was decided. A person decides a complaint, never a model (section 8.4), and the complainant reads the outcome with the moderator's reasons (section 8.2). A reversal of the author's complaint serves the post or the comment again, and a reversal of a reporter's complaint against no action removes the post or the comment. This version cannot reverse a reporter's complaint against a removal whose ground they contest: that changes the ground of a removal, which a later version builds, and until then such a complaint stays open when the reporter is right. While the removal stands the post stays removed; a complaint against a removal that the author's complaint reversed stays open too, and there the post is served. Nor can it reverse a reporter's complaint against no action while another case's removal of the post or the comment stands, or once the removal an earlier complaint made on the same decision was reversed (section 8.4).

### 8.1 Lodging one

`POST /moderation/complaints`, signed by the complainant's account. The author names the decision by the `case_id` of its statement (section 6), a reporter by the `report_id` of their report (section 7), exactly one of the two:

```json
{"case_id": "9a3e...0c", "explanation": "The post quotes the call in order to criticise it."}
```

```json
{"report_id": "3f0c...a1", "explanation": "The post still calls for violence."}
```

- `explanation`, the complainant's reasons, has the rule of a report's explanation: 1 to 2000 characters, not only white space, with no control character but line feed and tab.
- The hub takes a complaint against a decision at any time. Article 20 asks for at least six months from the day the person is informed of the decision, and the hub cannot know that day yet, so this version sets no limit. A later version that sets one counts it from the day the person was informed.

The answer, 201 for a new complaint and 200 when the same account complained about this decision before, as the same party (the first complaint, unchanged, whatever the new text says):

```json
{"complaint_id": "c41e...07", "received_at": 1767312000}
```

An account has one complaint per decision and party. Lodging writes no staff log entry.

A reporter without an account sends `POST /moderation/open-reports/complaint`, not signed, with the code of their report (section 1.2), which stands for the decision too:

```json
{"code": "c07d...5b", "explanation": "The post still calls for violence."}
```

The rules and the answer are the same, and a code has one complaint: a repeat answers 200 with the first, whatever the new text says, so a client MAY send it again after a lost answer. The refusals are those below but `account_deleted`; `decision_not_found` says that no report has this code or that its report is not decided, and not which. No notification tells of the decision: `POST /moderation/open-reports/state` shows it.

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The body is not JSON of this shape, has another member, names both or neither of `case_id` and `report_id`, or the id does not parse |
| `decision_not_found` | 404 | The signer may not complain about a decision by this id: no case or report has it, the report's case is not decided, the case's decision withheld no post, comment or story of the signer and no page of an organisation they own now that has no voice key, was no removal from their profile and none as terrorist content of theirs, and did not warn them for messages, suspend them or close their account, or the report is another account's. All get this same answer |
| `decision_taken_back` | 409 | Staff took back the decision that its author complains about (section 4.4), so nothing is left to contest |
| `account_deleted` | 410 | The hub deleted the signer's account |
| `invalid_complaint` | 422 | The explanation breaks its rule; `pointer` is `/explanation` |

### 8.2 Its state in the reads

`complaint` in a statement (section 6) and in a decided report (section 7) is an object whose `state` is one of:

- `possible`: the signer, or whoever holds the code, lodged no complaint against this decision. A client MAY offer to complain. It MUST NOT promise when or how a complaint will be decided, and MUST NOT name a last day for it.
- `lodged`, with `complaint_id` and `lodged_at`, what the confirmation of section 8.1 gave. A client MAY say that the platform received the complaint on that day and that a person, not a model, decides complaints. It MUST NOT promise that this complaint will be decided, or when, since the platform sets no time and a reporter's complaint against a removal can stay open, and MUST NOT say anything about an outcome.
- `decided`, with `complaint_id`, `lodged_at`, `outcome`, `decided_at` and `reasons`. `outcome` is `upheld`, the decision stands, `reversed`, the decision no longer applies, or, for a reporter, `unfounded_lifted`, the decision stands, but their report was not manifestly unfounded; `decided_at` is when a moderator decided; `reasons` is the moderator's plain text, which a client shows as text. A client MUST say the outcome and show the reasons, and MUST say that the decision of the complaint is final on the platform: a person has one complaint per decision. It MUST NOT offer to complain again. A client MUST NOT say that the decision was made by automated means: a person decides every complaint.
- `not_available`: the platform does not take a complaint against this decision. Today this is the decision of an appeal case: the appeal was the complaint against the review. It is also a decision that staff took back (section 4.4) before its author complained, and what the member who published a post or a story of an organisation reads, whose owners and admins complain, and what an entry of `review_statements` says once the comment is gone. A client MUST NOT offer to complain.

For every value except `not_available` a client MUST also show that the person can turn to a certified out-of-court dispute settlement body (article 21) and to the courts, as sections 6 and 7 say; a decided complaint closes only the platform's own path.

Each read shows only the complaint of the signer, of the organisation it is read for, or of the code, as the party that read is for. The complaint about an organisation's page that an owner sent before there was a voice key counts as the organisation's from then on: its owners and admins read it with its outcome and reasons. The author's statement never says whether a reporter complained, and a reporter's entry never says whether the author or another reporter did. A complaint's text reaches staff only, in the case read (section 3). An account deletion takes the account off its complaints, which stay with their case with their text.

### 8.3 The open complaints

`GET /moderation/complaints`, a staff request with `moderate`, with the optional query `cursor`, the `next_cursor` of the page before. The complaints no moderator has decided, in the order received, 50 a page:

```json
{"complaints": [{"complaint_id": "c41e...07", "case_id": "9a3e...0c", "party": "author",
                 "content": {"kind": "post", "author": "5f0c...21", "post_id": "01a4...9e"},
                 "received_at": 1767312000}],
 "next_cursor": null}
```

`content` is what the contested decision is about, as the queue names it (section 2).

An entry never holds the complainant's account or the text: a moderator reads the text in the case (section 3), which writes `case_read` to the staff log. Listing writes nothing. `invalid_cursor` (400) refuses a cursor that does not parse, `malformed` (400) more than one. The route also answers the refusals of section 4 of [staff requests](staff.md).

### 8.4 Deciding a complaint

`POST /moderation/complaints/{complaint_id}/decision`, a staff request with `moderate`:

```json
{"outcome": "reversed", "reasons": "The post quotes the call in order to criticise it."}
```

```json
{"outcome": "reversed", "reasons": "The post does call for violence.",
 "removal": {"ground": "illegal", "law": "Section 130 of the Criminal Code",
             "delist_media": false, "explanation": "The post calls for violence against a group."}}
```

- `outcome` is `upheld`, the decision stands, `reversed`, the decision no longer applies, or, for a complaint with `unfounded` in the case (section 3), `unfounded_lifted`, the decision stands and the complainant's report was not manifestly unfounded. A reporter's complaint against a removal cannot be `reversed` in this version, nor one against no action in the cases of `reversal_not_built` below. A warning is one of these removals.
- `reasons`, for the complainant, has the rule of a decision's explanation: 1 to 2000 characters, not only white space, with no control character but line feed and tab.
- `removal` is sent with `reversed` on a reporter's complaint against no action only, and is then required, unless another complaint reversed the same decision before: the removal of the post or the comment, with the members and the rules of a removal of section 4, `ground`, `law` or `rule`, `delist_media`, `terrorist` and `explanation`, written for the author. A refusal of a member names it under `/removal`, such as `/removal/law`. Where an order of an authority joined an open case of the same content, a removal that breaks its rules (section 4) is refused at `/removal`. For messages it is a warning: `messages` is required in it, and `/removal/messages` is refused without it.

The answer, 201 for a new decision and 200 when the same moderator sent this same decision of this complaint before (the first, unchanged):

```json
{"outcome": "reversed", "reasons": "The post quotes the call in order to criticise it.",
 "staff": "7d21...e4", "same_moderator": false, "decided_at": 1767398400}
```

The hub adds `staff`, the deciding moderator's staff id; `same_moderator`, whether that moderator also made the decision the complaint contests, which the hub takes only while no other member can decide (`own_decision` below); `decided_at`; and `removal_case_id`, the case of the removal a reversal of a reporter's complaint made, or null. Each decision writes an entry `complaint_decide` to the staff log, naming the case; a repeated decision writes none. The case and its decision do not change, and every other complaint against it stays as it is and is decided on its own. When the complainant's account still stands, the hub puts a notification of kind `complaint_decided` with the `complaint_id` into the complainant's notifications (`GET /notifications/mine`, `crates/modules/notifications/README.md`), whatever the outcome. The complainant reads the outcome and the reasons in their statements (section 6) or their reports (section 7), under `complaint` (section 8.2).

A reversal of the author's complaint ends at once the suspension that the decision made, and opens the account that it closed, unless another case's decision closed it too. Against a removal it serves the post again from the answer on, where it was served before, and `GET /posts/withheld/{post_id}` answers it no more. If another case withholds the post, by a removal that stands or for a known picture until a person decided, the post passes to that case instead: it is neither served nor deleted, and `GET /posts/withheld/{post_id}` answers it for that case once the author may know of it. Media the removal delisted stays delisted (section 5). A post its author deleted while it was withheld is served nowhere and is deleted now, or with the end of the last case that withholds it. A post of a deleted account is not served either; the decision succeeds in both. A post that is back can be reported again, which opens a new case. A complaint of a deleted account can be decided like any other.

A reversal of the author's complaint against a topic taken off gives the post that topic again from the answer on, unless it has another by then or was deleted. The author can choose it again. A place that was taken off comes back in the same way. A reporter's complaint against `topic_removed` or `area_removed` can only be `upheld`, as one against a removal.

A reversal of the author's complaint against `marked_as_ad` takes the mark off from the answer on. A later case can bring it again. A reporter's complaint against it can only be `upheld`.

A reversal of the writer's complaint against the removal of a comment serves the comment again from the answer on, in the state it had before the removal: in the post's list where it stood, or among the comments the post's author hid when the author had hidden it. `GET /comments/withheld/{comment_id}` answers it no more. A comment its writer deleted while it was withheld, or that went with its post or an account, is served nowhere, and the decision succeeds.

A reversal of the author's complaint against the removal of a story serves the story again until its end, and no longer, unless another case withholds it, as for a post. After the end it corrects the record only.

A reversal of the owner's complaint against a removal from their profile shows each removed value again from the answer on while the profile still has it and no other case's removal of it stands. A value the owner replaced meanwhile stays replaced, and a removed handle the profile no longer has is held for its owner for 30 days, as a handle they gave up themselves. A reversal of a reporter's complaint against no action needs `fields` in its `removal` and withholds them as a decision of section 4 does. For a profile, `reversal_not_built` below stands only for another case's removal that withheld one of the same fields.

A reversal of an owner's complaint against the removal of an organisation's page shows the page again from the answer on, with what it says by then, unless another case's removal stands or it is not verified. Each owner has a complaint of their own, and the first reversal lifts the removal. An organisation with a voice key has one complaint for each decision (section 6.1).

A reversal of the author's complaint against a warning takes it back: it counts for nothing any more, and the statement says so in `reversed_at`. A reversal of a reporter's complaint against no action warns the author of the messages that its `removal` names, by the rules of section 4. The case of that warning holds the same messages.

A reversal of a reporter's complaint against no action removes the post from the answer on, as a decision of section 4 with the outcome `removed` and the members of `removal`: the post is withheld, a removal with `delist_media` delists its media (section 5), the author reads the removal's statement of reasons (section 6) and can complain about it by its `case_id`. The removal decides the post's open case, if one exists, or a new case closed at once; `removal_case_id` names it. The moderator may not have read the open case's reports, which can name another category or ground, and its reporters then read the removal on their reports with the ground the moderator chose; the admin app SHOULD say so before the moderator confirms. It writes `case_decide`, and `media_delist` for a delisting, before `complaint_decide`, naming the removal's case. A removal of a post that was gone withholds nothing and answers as `withheld` false in that case's decision. While another case's removal of the post stands, the hub records no removal and refuses with `reversal_not_built`: the post is withheld meanwhile, and once that removal is reversed the moderator can reverse the complaint with a removal that withholds the post and gives the author a statement. Every reporter of the contested case reads `replaced_by` (section 7). On a case of a comment the reversal removes the comment in the same way, with these rules: the removal withholds the comment, its writer reads the statement, and `delist_media` true in the removal is refused with `invalid_decision` at `/removal/delist_media`, since a comment has no media. A later reversal of another complaint against the same decision makes no removal and names none; once the author's complaint reversed that removal, a later reversal is refused with `reversal_not_built`, since the moderator who decided the author's complaint found the removal wrong and a second removal on the same decision is not built. The same outcome, reasons and removal sent again by the same moderator answer the first decision and remove nothing twice.

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The complaint id does not parse, or the body is not JSON of this shape, has another member, or names an unknown outcome |
| `complaint_not_found` | 404 | No complaint has this id |
| `complaint_decided` | 409 | A moderator decided this complaint before, and this is not the same decision of the same moderator |
| `own_decision` | 409 | The signer made the decision the complaint contests, and another member holds `moderate` with a key that is not revoked. Nothing changes; `complaints_left_to` (section 3) names those members |
| `invalid_decision` | 422 | A member breaks a rule; `pointer` names it: `/reasons`; `/outcome` for `unfounded_lifted` without anything to lift; a member of the removal by the rules of section 4, such as `/removal/law` or `/removal/fields`, or `/removal/delist_media` on a case of a comment, a profile or an organisation, or for messages of which none has a photo that the hub holds; or `/removal` when it is missing on the first reversal of a reporter's complaint against no action, or sent with anything else, a later reversal of the same decision included |
| `reversal_not_built` | 422 | `reversed` on a reporter's complaint against a removal, a topic or a place taken off or a mark: reversing it changes the ground of a removal, which this version does not build. `reversed` on a reporter's complaint against no action while another case's removal of the post or the comment stands, or once the removal an earlier complaint made on the same decision was reversed. Nothing changes and the complaint stays open |
| `busy` | 503 | The open case of the post or the comment changed on every attempt the hub made, or another case of the post or the story opened or ended meanwhile. Nothing changes; ask again after `Retry-After` |

The route also answers the refusals of section 4 of [staff requests](staff.md); `not_staff` also when the signer lost `moderate` or was revoked before the decision's entry was written, and the decision is then not recorded.

## 9. The transparency numbers

`GET /moderation/transparency`, without a signature, answers the years the operator published, newest first. A year that is missing is not published, and the answer says nothing more of it:

```json
{"years": [{"year": 2027, "published_at": 1831104000, "numbers": {
  "reports": {"total": 58, "kinds": {"guideline_spam": 40, "guideline_harassment": 18}, "median_seconds": null},
  "decisions": {"total": 51, "kinds": {"no_action": 30, "removed_guideline_spam": 21}, "median_seconds": 43200},
  "known_images": {"total": 0, "kinds": {}, "median_seconds": null},
  "measures": {"total": null, "kinds": {}, "median_seconds": null},
  "complaints": {"total": 12, "kinds": {}, "median_seconds": null},
  "complaint_decisions": {"total": 11, "kinds": {"author_stands": 6, "reporter_stands": 5}, "median_seconds": 90000},
  "appeals": {"total": 40, "kinds": {"comment": 40}, "median_seconds": null},
  "appeal_decisions": {"total": 40, "kinds": {"stands": 30, "reversed": 10}, "median_seconds": 21600},
  "reviewer": {"total": 9120, "kinds": {"published": 9000, "rephrase_mockery": 100, "held_threat": 20}, "median_seconds": null},
  "orders": {"total": 2, "kinds": {}, "median_seconds": null},
  "order_countries": {"total": 2, "kinds": {}, "median_seconds": null},
  "order_effects": {"total": 6, "kinds": {"removed": 5, "not_removed_unclear": 1}, "median_seconds": 2400},
  "order_answers": {"total": 2, "kinds": {}, "median_seconds": null},
  "orders_ended": {"total": 0, "kinds": {}, "median_seconds": null},
  "taken_back": {"total": 0, "kinds": {}, "median_seconds": null},
  "content_back": {"total": 0, "kinds": {}, "median_seconds": null},
  "crime_reports": {"total": 1, "kinds": {}, "median_seconds": null},
  "reviewer_counted_from": "2027-01-01",
  "not_counted": ["media_checks", "trusted_flaggers",
                  "out_of_court_disputes", "monthly_users", "automation_accuracy"]}}]}
```

A year is a UTC year, and each thing counts once, in the year it happened. A removal that an authority forbade to tell of (section 2.1) counts in the year in which the hub told of it: a number of the year before could tell of it. A total of `null` is left out. A kind that is not listed beside others did not happen; no kinds beside a total above zero are left out.

| Tally | Counts | Kinds |
|---|---|---|
| `reports` | Reports received | The ground and the category: `illegal_hate`, `guideline_spam` |
| `decisions` | Decisions of cases that reports opened, also those a complaint reversed later | `no_action`, `removed_illegal`, `removed_guideline_` with the rule, `topic_removed_guideline_` with the rule, `area_removed_guideline_` with the rule, `marked_as_ad_guideline_unlabelled_ad`, `warned_illegal`, `warned_guideline_` with the rule |
| `known_images` | Decisions of cases with `known_images`, also those a complaint reversed later. The total is null in a year published before the hub counted them | `confirmed`, `refuted` |
| `measures` | Suspensions and closures of accounts by removals and warnings for messages, and warnings of reporters and set aside reports (section 4.3), also those reversed, lifted or ended early later | `suspended_illegal`, `suspended_guideline`, `closed_after_suspension`, `closed_grave`, `reports_warned`, `reports_set_aside` |
| `complaints` | Complaints received | `author`, `reporter` |
| `complaint_decisions` | Complaints decided | `author_` or `reporter_` with `stands` or `reversed`: what became of the decision; `reporter_unfounded_lifted`, it stands without calling the report unfounded |
| `taken_back` | Decisions that staff took back without a complaint, in the year in which they did, or later in that in which the author could read of it. The total is null in a year published before the hub counted them | None |
| `appeals` | Appeals received about comments that the review did not publish | `comment` |
| `appeal_decisions` | Appeals decided by a moderator | `stands`, `reversed` |
| `reviewer` | Verdicts of the reviewer on comments, which no person made, from `reviewer_counted_from` on. An `unreviewable` comment got none and counts in none | `published`, `rephrase_` or `held_` with the reason |
| `orders` | Orders of authorities (sections 2.1 and 2.2), but none that no authority sent | `terrorist`, `content_` with the category, `information` |
| `order_countries` | The same orders | The country of the authority, two capital letters |
| `order_effects` | What became of each piece of content that an order names, once its case is decided, and of each order for information. What a reporter's complaint removes later is no effect of the order | `removed`, `removed_before`, `not_removed_` with the reason, or `gone` also for what nobody was shown; `given`, `nothing_to_give` |
| `order_answers` | Orders whose authority has the answer | As in `orders` |
| `orders_ended` | Orders that no longer hold | `withdrawn`, `violation_found` |
| `content_back` | Removals that fell with such an order, but none of content that its author had deleted before | None |
| `crime_reports` | Cases that moderators reported to the police, in the year of the first note, or later in that in which the silence ends that an order had put on the case by then | None |

An order against content counts in the year in which a moderator entered it. One that forbids to tell of it counts in the year in which that ends, and so does all that became of it until then, also a report of its case to the police: a small number could tell an author otherwise what the authority forbids. A page that shows the numbers SHOULD say this every year, also when there was none. An order for information counts in the year of its answer, whether or not the person was told. In `order_effects` the median is the time from the receipt of an order to the removal or to the answer that gave something, and in `order_answers` that to the answer. The totals of these seven tallies are null in a year published before the hub counted them.

The removal or the warning that a reporter's reversed complaint brings counts as `reporter_reversed`, and not in `decisions`, unless it decides a case with reports of its own. `median_seconds` is the middle time from the first report, the complaint or the appeal to the decision, and null for what is received. The share of `reversed` in `appeal_decisions` is one indicator of the reviewer's accuracy: it does not see the comments nobody appealed. `not_counted` names some of what a report also asks for and the hub does not count, `authority_orders` only in a year published before it did, and says nothing of whether it happened. The categories of illegal content removed and the action taken on each notice are missing too.

The published numbers leave out a total from 1 to 4 with its kinds and its median. A tally of which any kind counts from 1 to 4 shows its total without any kind. The published median is rounded up to whole hours. The seven tallies about orders and the police show every total, also a small one and zero, since the law asks for the number and it names nobody. Below 5 they leave out the kinds and the median. That median is rounded up to whole minutes.

`GET /moderation/transparency/{year}`, a staff request with `read_staff_log`, answers any counted year, also the running one: `exact`, every number as it is now; `public`, what everybody reads once the year is published or since; `published_at` or null.

`POST /moderation/transparency/{year}`, a staff request with `manage_staff`, publishes a year from 2 January after it, for good: 201, or 200 with the first for a year published before. The entry `transparency_publish` in the staff log commits with it.

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The year is not four digits from 2000 on |
| `year_not_counted` | 404 | The year ended before the hub began to count, or it has not begun |
| `year_not_over` | 409 | The year is not over yet |

Both also answer the refusals of section 4 of [staff requests](staff.md).
