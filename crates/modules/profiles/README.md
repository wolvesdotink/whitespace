# ws-profiles

The profiles module: the public face of an account. An account has at most one profile, with a unique handle, a display name, an optional bio, optional links, an optional title, an optional legal notice and, for a person who collects money for something, the words of that goal. The module knows an account only by the `AccountId` that `ws_core::SignedRequest` hands it. It depends on no other module crate and reads no other module's tables.

The crate docs (`cargo doc -p ws-profiles --open`) hold the full rules. This file is the short version.

## Routes

| Route | Signed | Answers |
|---|---|---|
| `PUT /profiles/me` | yes | 201 created, 200 changed or unchanged, 400, 401, 409, 410, 413, 422 |
| `GET /profiles/me` | yes | 200, 400, 401, 404 |
| `DELETE /profiles/me` | yes | 204, 400, 401, 404, 410 |
| `GET /profiles/{handle}` | no | 200, 401, 404 |
| `GET /profiles/by-account/{account}` | no | 200, 400, 401, 404 |
| `GET /profiles/by-account` | no | 200, 400, 401 |
| `GET /profiles/search` | no | 200, 400, 401 |

The reads of a profile and the search take a reading pass, since [an account can keep its content for people who are signed in](../identity/README.md#who-may-read-what-an-account-publishes). Without one, a profile answers 401 `sign_in_required` and the search leaves it out.

The list takes 1 to 32 different accounts, each in a parameter `account`, and names each in one of `profiles`, `not_found` and `sign_in_required`, as its own route answers the same reader: both routes run `store::by_accounts`, so there is one place for who may read what. It takes four statements, however many accounts it names.

Rate limit classes of `ws-api`: `PUT` and `DELETE /profiles/me` are `profile_write`, limited per client before the signature is checked and per account after it verified, which slows each account that probes which handles are taken or held. `GET /profiles/me` is `account_read`. The public lookups are `handle_lookup`, limited per client, where a list counts as one request for each account, which slows one address that walks the handle space but cannot stop probing spread across many addresses. The search is `profile_search`, a fifth of `handle_lookup`'s budget, because a search runs three statements and a common word sorts every match. Like the view limit in the plan, the limiter keeps its state in memory and never writes a client address to disk. See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers and the reasons.

### Search

`GET /profiles/search?q=<query>&sort=<sort>&cursor=<cursor>&limit=<limit>`

A profile matches when its handle starts with the query or every word of the query starts a word of the display name, without regard to case. The query is normalised to NFC, as the module normalises a display name, and split into words by Postgres's `simple` text search parser: a hyphenated word gives its parts and the whole, so `Jean-Luc` finds "Jean-Luc Picard" and not "Jean Luc"; `v2.0`, `foo.bar` and an email address stay one token; a display name of only emoji, or one that looks like a tag (`<foo>`), has no words and is found by its handle alone. A query of punctuation alone matches no name. Each word is lowercased without stemming. Case folding is what Postgres's `simple` configuration does: it lowercases with Unicode case folding but does not apply language-specific rules, so `STRASSE` does not find `Straße` and `ΌΡΟΣ` does not find `Όρος`. A lexeme of one character is left out of the name search; when no lexeme of two or more characters remains the name branch does not run (the handle branch still may). The query is 2 to 100 characters. Of the words of two or more characters that Postgres splits it into, the first 8 different ones count, so a pasted sentence is no error. A deleted account's profile is never in the results.

**Parameters:**

- `q` (required): the search query, percent-encoded, NFC-normalised.
- `sort` (optional): `newest` (default) or `handle`.
- `cursor` (optional): the cursor from a previous page.
- `limit` (optional): 1 to 50, default 20.

**How this is sorted:**

- `newest`: newest profile first, by the time the profile was created.
- `handle`: by handle, A to Z.

**Codes:** `query_too_short` (the query has fewer than 2 characters), `malformed` (`q` above 100 characters, holds a control character, is not valid text, or the query string has a parameter this endpoint does not take, one twice, or `q` is missing), `invalid_sort`, `invalid_cursor`, `invalid_limit`.

**What the query runs on:** A UNION of branches, so each can use its own index. The handle branch seeks to the prefix in a btree with `text_pattern_ops` and is skipped when the query holds a character outside the handle alphabet. The order `handle` compares bytes, which is that index's order, whatever collation the database has. The name branch first looks through the next 1,000 profiles of the order, which fills the page for a common name. Only if it does not and more profiles follow, a GIN index on `to_tsvector('simple', display_name)` gives every match, and Postgres sorts them. With 110,000 profiles, a page of 20 for a name that every tenth, three or no profiles have took under 7 ms in both orders. Rejected: leaving Postgres the choice, which walked the whole order for a rare name and took up to 300 ms, since its statistics cannot tell how rare a word is; always reading every match, which took up to 300 ms for a word in every name.

**What the request log holds:** The hub logs only the route template `/profiles/search`, not the concrete path or query string. See `bins/ws-api/src/middleware.rs`, `request_span` and `logged_path`.

**Walking the profiles:** A search lets one address page through the matching profiles, 50 per request at 10 requests a second (the `profile_search` class, 600/60). So one address reads up to 500 profiles a second. The rate limit bounds the requests per second, not how many profiles a request returns. A person rarely pages past the first few pages, so a low default (20) keeps most pages small.

**Known limits:** A one-character name cannot find itself, because the shortest query has 2 characters. A search for several words reads and sorts every name that holds them all. A search ends after 1,000 matches, also if its page is not full and more follow, see [the identity module](../identity/README.md#who-may-read-what-an-account-publishes).

### Removal by a moderator

The moderation module withholds the handle, the display name, the bio, the goal, the links, the title or the legal notice of a profile, or several of them, through `ProfileRecords`, this module's `ws_core::PublishedProfiles`. It withholds a field only while the profile still says in it what the case says, and answers which fields it withheld.

- **The handle.** Every public read, the search included, answers as if the account had no profile, until its owner saves another handle, which needs no wait of 14 days. The removed handle stays taken while the account exists: everybody else gets `handle_held`, as for a handle its owner gave up, because `handle_taken` for a handle that no read shows would tell a stranger of the decision. Somebody who asks for longer than the 30 days of a hold can still conclude it.
- **The display name.** Every public read shows the handle in its place, and the search no longer finds the profile by the removed name.
- **The bio.** Every public read shows none.
- **The goal.** Nobody but its owner sees the goal, whose amount and bar belong to the [payments module](../payments/README.md).
- **The links.** Every public read shows none, also of the harmless ones among them, which the owner can save again at once.
- **The title and the legal notice.** Every public read shows none.
- **The picture**, which the [media module](../media/README.md) keeps and the moderation module withholds there. Every public read shows none, and `removed_fields` names it.

The public answers do not say that something was removed. The owner still reads the values at `GET /profiles/me`, where `removed_fields` names each with its case, and can save another at once. A removed goal is named there too, but its words are read and replaced at `/payments/goal`. A `PUT` that names a removed value again answers 409 with the pointer of the field, `handle_removed` for a handle and `value_removed` for the others, also after the owner replaced the value or deleted the profile. A member the `PUT` leaves out keeps its value, removed or not, so a removed bio does not stop its owner from saving a name.

While [an authority forbids to tell of it](../moderation/README.md#orders-of-authorities) (`ContentCases::told`), the owner reads no value that was removed, neither at `GET /profiles/me` nor in `removed_fields` or the export, and a profile without its handle is not found. A save of the same value gets the ordinary answer, and the value stays withheld from everybody else.

When a moderator reverses the removal, each value shows again if the profile still has it and no other case removed it too. A removed handle the profile no longer has becomes a hold of its owner for 30 days.

The account of a signed route is the one that signed it. No body or path names it, and a body with members other than `handle`, `display_name`, `bio`, `links`, `title` and `legal_notice` is refused.

A write for an account that was deleted answers 410 `account_deleted`. Every read treats a deleted account's profile as missing from the moment the hub accepts the deletion, before the handler below has run.

## Fields

- **Handle.** ASCII only: `a` to `z`, digits, `_` and `.`. 3 to 30 characters, starts and ends with a letter or digit, no two full stops in a row. Case-insensitive, stored in lowercase. The database makes it unique. The reserved list is in `src/reserved.rs` and nowhere else.
- **Display name.** The size is checked first, then the characters as sent, then plain spaces (U+0020) are trimmed at both ends and nothing else, then NFC. 1 to 60 grapheme clusters, with at least one letter (`L`), number (`N`) or emoji (a character with the `Emoji` property outside ASCII). A name of punctuation, symbols, marks or spaces alone answers `too_short`. One with a check mark or a symbol that looks like a seal, by the list in `ws_core::text`, answers `check_mark`; a name saved before that rule stays until its owner saves the profile with it again. A tab, line break or other separator at an edge is refused, not trimmed.
- **Bio.** Optional. The size is checked first. CR LF and CR become LF. The characters are checked, then spaces and LF are trimmed at both ends, then NFC. Up to 300 grapheme clusters and 5 line breaks. Empty means no bio. A bio needs no letter.
- **Title.** Optional. What a person says they are, such as their work, by the rules of a display name. Empty means none. The hub does not check whether it is true, so whoever shows it says that it is the person's own word, above all beside a member on the page of an organisation.
- **Legal notice.** Optional. Up to 900 grapheme clusters and 15 line breaks by the rules of a bio, with at least one letter or digit, and no check mark. Empty means none. `GET /profiles/{handle}`, `GET /profiles/by-account/{account}` and `GET /profiles/by-account` show it, and a search leaves it out. The hub never asks for one: whether the law does, and what must stand in it, is for the person to find out.
- **Goal.** The rules of a bio, and not empty. No route of this module takes it or shows it: the payments module reads and writes it, and whether others see it, through `ProfileRecords`, which is its `ws_core::GoalWordRecords`. The organisations and the projects module keep the words of theirs. It needs a profile. A save publishes no event, since nobody waits for one.
- **Links.** Optional, at most 5, in the order of their owner. Each is an https address of at most 200 characters with a host name of letters, digits, `-` and `_` that has a full stop, and without a user name or password. The hub stores the ASCII form that a browser asks for, a repeated one once, and never asks for what a link names. Any other list answers `invalid_format` at `/links`. The rule is `ws_core::text::parse_links`, which organisations and projects follow too.
- **Size.** Before any character is looked at, a display name or a title of more than 960 code points (60 clusters of at most 16), a bio of more than 4,800 or a legal notice of more than 14,400 is refused with `too_long`. The size counts the value as sent, spaces included, and a bio's CR LF as one. No valid value is longer. Every later check is one pass with a fixed amount of work per character and looks at most 7 characters ahead, so the cost is linear in a size that is bounded first.
- **Characters** of a display name, a title and a bio. They are text that people read. The rule has three goals and no others:
  1. Nothing sets the direction of text by hand: no bidirectional control characters, which could show a value as something else than it stores, or reorder text far around it.
  2. Nothing hides: no control characters, no invisible characters except where a script or an emoji needs one, and a display name always shows something.
  3. Checking is cheap: the cost is linear in the input and bounded before any scan.

  It is not a goal to keep two display names from looking alike. Display names are not unique, two accounts may have the very same one, and the handle is what identifies an account. So a selector or joiner that changes nothing in a given font is accepted where the rule allows it. For example, `Quill` followed by U+FE0E VARIATION SELECTOR-15 looks like `Quill` in most fonts, and is accepted.

  Names and bios in right-to-left scripts are valid, and the rule does not isolate them. Like any right-to-left text, such a value changes the order in which neutral characters next to it are shown, for example digits and punctuation that follow it on the same line. That is a matter of display. Whoever shows a display name or a bio inside other text isolates it: `<bdi>` or `dir="auto"` in HTML, `unicode-bidi: isolate` in CSS, or U+2068 FIRST STRONG ISOLATE before it and U+2069 POP DIRECTIONAL ISOLATE after it in plain text. In plain text, wrap each LF-delimited line of a bio separately with U+2068 before the line and U+2069 after it. A stored value never holds these characters, so adding them needs no check.

  | Character | Display name, title and bio |
  |---|---|
  | `Bidi_Control`: U+061C, U+200E, U+200F, U+202A to U+202E, U+2066 to U+2069 | refused |
  | Controls (`Cc`) | refused, except LF in a bio |
  | `White_Space` other than U+0020, such as tab, no-break space, ideographic space, U+2028 | refused, except LF in a bio (CR becomes LF) |
  | Blanks: U+00AD, U+115F, U+1160, U+3164, U+FFA0, U+2800, U+1D159 | refused |
  | Variation selectors (`Variation_Selector`): U+180B to U+180D, U+180F, U+FE00 to U+FE0F, U+E0100 to U+E01EF | one directly after a base. A base is an allowed character that is not a space, line break, selector, joiner, tag character, or nonspacing or enclosing mark. This covers emoji, keycaps, CJK compatibility variants such as U+4FAE U+FE00, ideographic variation sequences, mathematical symbols, Mongolian and Myanmar. A spacing mark is a base, because Myanmar has a variant of U+1031 |
  | U+200D zero width joiner | after a virama, or between two emoji elements: one `Extended_Pictographic` character, at most one emoji modifier if it is an `Emoji_Modifier_Base`, and at most one U+FE0F before it, and an `Extended_Pictographic` character after it |
  | U+200C zero width non-joiner | after a virama, or between joining letters (RFC 5892, A.1) with at most 4 transparent marks on each side, as Persian needs |
  | Tag characters U+E0001, U+E0020 to U+E007F | only in a subdivision flag: U+1F3F4, 1 to 6 tag digits or small letters, U+E007F |
  | Any other `Default_Ignorable_Code_Point` or format character (`Cf`), such as U+200B, U+2060, U+FEFF | refused |
  | Prepended concatenation marks, such as U+0600 | allowed: they are format characters that are shown |
  | Everything else | allowed |

  A refused character answers `invalid_characters`. `src/fields.rs` gives the sources of each context.
- **Grapheme clusters** may hold at most 16 code points each, so one "character" cannot stack hundreds of marks. The longest emoji sequences have 10.
- **Times.** `created_at` and `updated_at`, which a change of any field moves, also of the goal or of whether others see it.
- **No counts.** No table, type, event or response of this module has a follower, following, like or post count. `tests/no_counts.rs` checks every name, and the SQL in the source for count aggregates and count-like names, with or without `AS`. The scan reads tokens and skips SQL comments and string constants. It does not parse SQL, so a count under another name, such as `sum(1)` with a neutral alias, is for review to catch. A count whose result never leaves the module needs an `internal count:` comment with the reason, and an entry in the test's allowed list. It is empty today.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A path parameter that is not UTF-8 once its percent escapes are decoded | The module's own answer for a value that can never match: 404 `profile_not_found` for a handle, the same as a handle never used, and 400 `malformed` for an account id | The plain 400 of axum's `Path` extractor: it has no `code`, and for a handle it would tell such a value apart from a handle never used |
| A lookup of a held handle | 404, the same status, body and headers as a handle never used | A redirect hint to the new handle: it would tell anyone which handles an account had before, which a person who renamed may want to leave behind, and it would show that a handle is held |
| How long a held handle stays held | 30 days, for the account that gave it up, which can take it back | |
| How often a handle can change | Once per 14 days, checked at the change, also for taking back a held handle and for creating a profile again after deleting it | No limit: one account could then hold many handles. A limit on renames only: deleting and creating again would get around it |
| The first handle | Not a change, so a typo can be fixed at once | Counting it: a new account would wait 14 days to fix a typo |
| Where a removal is recorded | A row of `removed_values` for each account, field, value and case. A field is withheld while the profile has a value with such a row | A mark on the profile and on the row of its handle: places that can disagree about one removal. One case for each value: two cases can remove the same handle, and the reversal of one would show it while the other stands |
| What a removal withholds | The fields the moderator names. A removed bio or display name leaves the handle and the rest of the profile public | The whole profile for any of them: one line in the bio would cost its owner the handle |
| What stands in place of a removed display name | The handle, which every profile has and which its owner chose | An empty name, which clients would each have to handle. A text such as "name removed", which would tell everyone of the decision and needs a language |
| When a value is the removed one | When it is the same as stored, after the normalisation described under "Fields", byte for byte. Changed case, an added full stop or a letter that looks alike makes another value, which is shown until a new report leads to its removal | A comparison that forgives small changes: it would refuse harmless values with a reason their owner cannot see. Accepting the removed value and not showing it: its owner would not learn why nobody sees it |
| A `PUT` with members left out | They keep their value; `"bio": null` removes the bio. A first profile needs a handle and a display name | Replacing the whole profile: whoever changes one field would have to send the removed value of another again, and be refused for it or lose it |
| The wait of 14 days after a removal | Does not apply while the profile has a removed handle | Applying it: a person who renamed last week could show no profile for days |
| What a link shows | Its own address, in ASCII, so a host name that only looks like another shows as `xn--` and a reader knows where it leads | A title beside the address: it could name another place than the one the link opens. A preview: the hub would ask strangers' servers for it |
| A removal of links | All of them together, as one value like the bio | One link at a time: the case would need a list of values for one field, and its owner can save the others at once anyway |
| Check marks and seals in a name or a title, for the owner to confirm | Refused by a written list, since others could take them for a verification by the hub. Letters such as `Ⓥ` stay allowed | Leaving them to reports, which come after people have believed them. A category of Unicode, which would refuse stars and hearts too |
| A legal notice, for the owner to confirm | One text, a field of the profile, which everybody with the page can read | The three texts of an organisation's notice: a removal would have to name each, and what a person must write is open. A place in the payments module, which would need reports and removals of its own |
| A legal notice in a search | Left out | Showing it as every other field: one query would list the addresses of many people |
| A picture that looks like a mark of verification | Leaving it to reports: no program tells a check mark in a picture from a drawing. The app draws nothing on a picture, and a mark of Whitespace never stands in one | Looking for such marks when a picture is set |
| A title | One for each person, a field of the profile that nobody else decides | One for each membership, which an organisation gives or confirms: a person would keep as many as they have memberships, and an organisation would answer for words the hub cannot check |
| Deleting a profile | Holds its handle like a change | Freeing the handle at once: someone could take it and pose as the person who just left |
| Status codes | 400 for a body that does not parse, 422 for a field that breaks a rule or a reserved handle, 409 for a handle taken, held or changed too soon, 404 for no profile | 429 for a change too soon: it would read as a rate limit that clients may retry automatically |
| When a change can happen again | `Retry-After` as an HTTP-date on the 409, and `next_handle_change_at` in `GET /profiles/me` | A custom member in the problem |
| Field errors | `pointer` member in the problem, a JSON Pointer such as `/handle`, added to `ws_core::Problem` | A module-local problem type |
| Caching | `public, no-cache` for public reads that find a profile, so a cache asks the hub again before each use and never serves a profile the hub stopped returning. `public, max-age=60` for public reads that find none or get a malformed account id. `no-store` for what a read with a reading pass gets, and `Vary` names the header of the pass, so a cache never answers such a read from what it kept of one without. `no-store` also for every signed answer and for public errors that may pass, such as 503. A public 400 or 404 is public only when the module built it, so an error from an extractor or another layer inside the module gets `no-store`. Answers that `ws-api` builds before or after the module, such as 413 over the server's body limit and 503 at the timeout, get `no-store` from its outermost layer, which sets it on every response without `Cache-Control` | No caching: every lookup that finds nothing would reach the database. A fresh lifetime for found profiles: a cache would keep serving a deleted profile until it expired |
| Body limit | 256 KiB, above the largest valid profile with every character written as a `\u` escape | The server's 1 MiB: a profile never needs that much |
| Time | One module clock, the larger of the system time and the largest value stored. A write locks the clock row last, samples the system time only then, and uses that one reading for every decision and for its answer. A read uses the larger of the system time and the stored value and stores nothing. So if `GET /profiles/me` sees a system time past the end of a hold or the change limit that no write has stored, and the system clock then goes back, the next `GET` can show the hold or the limit again, and a `PUT` can refuse the change. The cleanup of ended holds uses the stored value from before the write samples its own reading, so a hold that ends in between stays until a later write | The raw system time: if it went back, recorded times would go back too. A sample taken before waiting for a lock: a hold could end during the wait and the write would not see it |
| Public view | Account, handle, display name, bio, links, title, legal notice, the content id of the picture, `created_at` | Also `updated_at`: it would show anyone when a person last edited their profile |
| The authors of a page | One unsigned `GET` with their account ids in the query. The hub learns no more than from one request for each: it served the page a moment before, and single requests come together too, over one connection. That also holds for a list that the hub did not just send, such as the people of somebody's conversations, whom it knows because it delivers their messages. It logs the template of a route and never a query, and the proxy logs no request | A request for each author: 20 requests in five rounds and 80 statements for a page of Explore. The profiles in the page itself: four kinds of pages and the comments would each carry them, also those that the app has. A `POST`: no cache could keep the answer, and the single route has the id in its path already |
| An account of a list that shows nothing | Named in `not_found` or `sign_in_required`, as its own route says it | Leaving it out: the app shows "no profile" for the one and can try the other again, and the single route tells them apart anyway |
| Search minimum query length | 2 characters. A single character matches too many profiles for a useful answer. CJK and other scripts whose words are one character need 2, so a one-character name cannot find itself; this is a known limit | 1: one ASCII letter matches most profiles. 3: excludes two-letter names and handles common in some scripts |
| The search trait | Deferred to the second implementation. This step is one SQL query in the store, and a trait around one implementation adds a type, a constructor and a test without a second user | Adding `SearchIndex` now: the plan names it, but "Smallest change" says to add an abstraction with its second implementation, not before |
| Search rate limit class | `profile_search` (600/60, a fifth of `handle_lookup`), because a search runs three statements and a common word sorts every match | Sharing `handle_lookup`: search would use up the budget for opening profiles and would allow fifty searches a second |
| Search unsigned | The route is unsigned, like the two public lookups. The hub does not learn who searched. No search history, no popular searches | Signed: a search needs no account, and signing it would let the hub link a person to their queries |

## Concurrency

Every write runs at `READ COMMITTED` and locks, in this order: the account's standing in the identity module (`ws_core::AccountStanding`, a shared lock that an account deletion's exclusive lock waits for), the account's row, a transaction-scoped advisory lock for each handle whose row it creates, releases or deletes (in the order of their keys, so one handle has one writer at a time), the handle rows it changes in sorted order, rows of ended holds for cleanup (it locks them with `SKIP LOCKED` in the order of their end, then only tries their advisory locks, so it never waits, and rows that another transaction locked never fill its batch), and last the clock row. The system time is sampled once the clock row is locked, and every time check and the answer use that one reading. A statement that waits for a lock reads only the row it locks. `src/store.rs` explains each step and argues why no write lands after an account deletion. `src/tests/concurrency.rs` and `src/tests/deletion.rs` test the races with hooks and observed lock waits.

## Events

Each change publishes exactly one event through the outbox, in the same transaction as the change. A refused, failed or empty change publishes nothing. The module subscribes to one event, `identity.account_deleted`, and its handler publishes nothing.

The payloads are the contract with subscribers. They carry no more than the public routes show at the moment of the change:

| Topic | Payload | Example |
|---|---|---|
| `profiles.profile_created` | `account`, `handle`, `changed` | `{"account": "8f14…2543", "handle": "quill.fern", "changed": ["handle", "display_name"]}` |
| `profiles.profile_updated` | `account`, `handle`, `changed` | `{"account": "8f14…2543", "handle": "fern.quill", "changed": ["handle", "bio"]}` |
| `profiles.profile_deleted` | `account` | `{"account": "8f14…2543"}` |

- `account` is 32 lowercase hex digits.
- `handle` is the profile's handle after the change, or null while a decision withholds it, since the public routes show no profile then.
- `changed` names the fields that changed, in the order `handle`, `display_name`, `bio`, `links`, `title`, `legal_notice`. For a created profile it names every field the profile has.
- The topic is the kind of change.

No payload names a handle the account gave up, and the deletion event names no handle: a held handle answers 404 to everyone, and an event must not keep the link between an account and a handle the profile no longer shows. No payload carries the new display name or bio, or a time. A subscriber that needs a value reads the public routes, and the outbox records when the event happened.

## Account deletion

The handler `profiles.erase_account` of `identity.account_deleted` runs in one transaction with the module's lock order. It deletes the account's profile, its removed values, its row in `accounts` and every hold of the account that already ended. Every other handle row of the account stays as a hold for no account (`account` is `NULL`): the profile's handle until 30 days after the handler ran, a handle the account had given up until its hold ends, and a removed handle, which had no end, 30 days like the profile's own. Nobody can take such a handle before then, so no one can pass for the person right after they left. Once the hold ends, the handle is free like any other ended hold, and the cleanup of a later write removes the row.

The handler is idempotent: once the account's row in `accounts` is gone, it finds nothing to do. It publishes nothing, because the deletion event already says everything a subscriber needs.

## Account export

The module adds the section `profiles` to the account export of the identity module (bundle format in `crates/modules/identity/README.md`):

| Kind | Data |
|---|---|
| `account` (at most one) | `handle_changed_at`: when the account last changed its handle, in seconds since the Unix epoch, or `null` |
| `profile` (at most one) | `handle`, `display_name`, `bio` and `goal` (or `null`), `goal_public`, `links`, `title` and `legal_notice` (or `null`), `created_at`, `updated_at` |
| `held_handle` (one per handle held for the account, in handle order, also holds that ended but whose row is still there) | `handle`, `held_until` |
| `removed_value` (one per value and case, also of a value its owner replaced since) | `field`, `value`, `case_id` |

## Not here yet

- Search does not yet match inside a bio, transliterate across scripts, suggest while typing, or use a search engine beside Postgres. Posts, organisations and projects are searched in their own modules. The `SearchIndex` trait comes with the second search implementation.
