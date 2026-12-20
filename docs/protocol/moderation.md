# Whitespace moderation requests, version 1

What a client sends to report content, and what staff who moderate read. A report is an account's request, signed as section 10 of [the identity protocol](identity.md) says. The staff routes are staff requests, signed as [staff requests](staff.md) says, and require the permission `moderate`. Ids are lowercase hex: account ids and report and case ids 32 digits, post ids 66. Times are seconds since the Unix epoch.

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
              "contact": {"name": "A. Reporter", "email": "reporter@example.org"}}]}
```

`malformed` (400) refuses a case id that does not parse, `case_not_found` (404) one no case has. Each read writes an entry `case_read` to the staff log. The staff routes also answer the refusals of section 4 of [staff requests](staff.md); `not_staff` also when the signer lost `moderate` or was revoked before the read's entry was written.
