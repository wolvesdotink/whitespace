# ws-profiles

The profiles module: the public face of an account. An account has at most one profile, with a unique handle, a display name and an optional bio. The module knows an account only by the `AccountId` that `ws_core::SignedRequest` hands it. It depends on no other module crate and reads no other module's tables.

The crate docs (`cargo doc -p ws-profiles --open`) hold the full rules. This file is the short version.

## Routes

| Route | Signed | Answers |
|---|---|---|
| `PUT /profiles/me` | yes | 201 created, 200 replaced or unchanged, 400, 401, 409, 413, 422 |
| `GET /profiles/me` | yes | 200, 400, 401, 404 |
| `DELETE /profiles/me` | yes | 204, 400, 401, 404 |
| `GET /profiles/{handle}` | no | 200, 404 |
| `GET /profiles/by-account/{account}` | no | 200, 400, 404 |

The account of a signed route is the one that signed it. No body or path names it, and a body with members other than `handle`, `display_name` and `bio` is refused.

## Fields

- **Handle.** ASCII only: `a` to `z`, digits, `_` and `.`. 3 to 30 characters, starts and ends with a letter or digit, no two full stops in a row. Case-insensitive, stored in lowercase. The database makes it unique. The reserved list is in `src/reserved.rs` and nowhere else.
- **Display name.** The characters are checked as sent, then plain spaces (U+0020) are trimmed at both ends and nothing else, then NFC. 1 to 60 grapheme clusters, at least one of them a letter, number, punctuation or symbol (emoji are symbols). A tab, line break or other separator at an edge is refused, not trimmed.
- **Bio.** Optional. CR LF and CR become LF. The characters are checked, then spaces and LF are trimmed at both ends, then NFC. Up to 300 grapheme clusters and 5 line breaks. Empty means no bio.
- **Characters** of a display name and a bio:

  | Character | Display name | Bio |
  |---|---|---|
  | `Bidi_Control`: U+061C, U+200E, U+200F, U+202A to U+202E, U+2066 to U+2069 | refused | refused |
  | Controls (`Cc`) | refused | refused, except LF |
  | `White_Space` other than U+0020, such as tab, no-break space, ideographic space, U+2028 | refused | refused, except LF (CR becomes LF) |
  | U+200D zero width joiner | only between two emoji of a sequence, or after a virama | same |
  | U+200C zero width non-joiner | only after a virama, or between joining letters (RFC 5892, A.1), as Persian needs | same |
  | U+FE0E, U+FE0F variation selectors | only directly after an emoji character | same |
  | Tag characters U+E0020 to U+E007F | only in an emoji tag sequence, such as the flag of Wales | same |
  | U+E0100 to U+E01EF ideographic variation selectors | only directly after a unified ideograph, as some Japanese names need | same |
  | U+180B, U+180C, U+180D, U+180F Mongolian free variation selectors | only directly after a Mongolian letter | same |
  | Any other `Default_Ignorable_Code_Point` or format character (`Cf`), such as U+200B, U+2060, U+FEFF | refused | refused |
  | Prepended concatenation marks, such as U+0600 | allowed | allowed |
  | Blanks: U+00AD, U+115F, U+1160, U+3164, U+FFA0, U+2800 | refused | refused |
  | Everything else | allowed | allowed |

  A refused character answers `invalid_characters`. A display name without a visible character answers `too_short`. `src/fields.rs` gives the sources of each context.
- **Grapheme clusters** may hold at most 16 code points each, so one "character" cannot stack hundreds of marks. The longest emoji sequences have 10.
- **Times.** `created_at` and `updated_at`. No avatar yet: it arrives with hosted storage as a new nullable column and a new member of the views.
- **No counts.** No table, type, event or response of this module has a follower, following, like or post count. `tests/no_counts.rs` checks every name, and the SQL in the source for count aggregates and count-like aliases. A count whose result never leaves the module needs an `internal count:` comment with the reason, and an entry in the test's allowed list, which is empty today.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A lookup of a held handle | 404, the same status, body and headers as a handle never used | A redirect hint to the new handle: it would tell anyone which handles an account had before, which a person who renamed may want to leave behind, and it would show that a handle is held |
| How long a held handle stays held | 30 days, for the account that gave it up, which can take it back | |
| How often a handle can change | Once per 14 days, checked at the change, also for taking back a held handle and for creating a profile again after deleting it | No limit: one account could then hold many handles. A limit on renames only: deleting and creating again would get around it |
| The first handle | Not a change, so a typo can be fixed at once | Counting it: a new account would wait 14 days to fix a typo |
| Deleting a profile | Holds its handle like a change | Freeing the handle at once: someone could take it and pose as the person who just left |
| Status codes | 400 for a body that does not parse, 422 for a field that breaks a rule or a reserved handle, 409 for a handle taken, held or changed too soon, 404 for no profile | 429 for a change too soon: it would read as a rate limit that clients may retry automatically |
| When a change can happen again | `Retry-After` as an HTTP-date on the 409, and `next_handle_change_at` in `GET /profiles/me` | A custom member in the problem |
| Field errors | `pointer` member in the problem, a JSON Pointer such as `/handle`, added to `ws_core::Problem` | A module-local problem type |
| Caching | `public, max-age=60` for public reads that find a profile, find none or get a malformed account id. `no-store` for every signed answer and for public errors that may pass, such as 503. Answers that `ws-api` builds before or after the module, such as 413 over the server's body limit and 503 at the timeout, get `no-store` from its outermost layer, which sets it on every response without `Cache-Control` | No caching: every lookup would reach the database. Longer caching: a deleted profile would stay visible longer |
| Body limit | 96 KiB, above the largest valid profile with every character written as a `\u` escape | The server's 1 MiB: a profile never needs that much |
| Time | One module clock, the larger of the system time and the largest value stored. A write locks the clock row last, samples the system time only then, and uses that one reading for every decision and for its answer. A read uses the larger of the system time and the stored value and stores nothing | The raw system time: if it went back, recorded times would go back too. A sample taken before waiting for a lock: a hold could end during the wait and the write would not see it |
| Public view | Account, handle, display name, bio, `created_at` | Also `updated_at`: it would show anyone when a person last edited their profile |

## Concurrency

Every write runs at `READ COMMITTED` and locks, in this order: the account's row, a transaction-scoped advisory lock for each handle whose row it creates, releases or deletes (in the order of their keys, so one handle has one writer at a time), the handle rows it changes in sorted order, rows of ended holds for cleanup (it only tries their advisory locks and uses `SKIP LOCKED`, so it never waits), and last the clock row. The system time is sampled once the clock row is locked, and every time check and the answer use that one reading. A statement that waits for a lock reads only the row it locks. `src/store.rs` explains each step, and `src/tests/concurrency.rs` tests the races with hooks and observed lock waits.

## Events

Each change publishes exactly one event through the outbox, in the same transaction as the change. A refused, failed or empty change publishes nothing. The module subscribes to nothing: the identity module publishes no account deletion event yet.

The payloads are the contract with subscribers. They carry no more than the public routes show at the moment of the change:

| Topic | Payload | Example |
|---|---|---|
| `profiles.profile_created` | `account`, `handle`, `changed` | `{"account": "8f14…2543", "handle": "quill.fern", "changed": ["handle", "display_name"]}` |
| `profiles.profile_updated` | `account`, `handle`, `changed` | `{"account": "8f14…2543", "handle": "fern.quill", "changed": ["handle", "bio"]}` |
| `profiles.profile_deleted` | `account` | `{"account": "8f14…2543"}` |

- `account` is 32 lowercase hex digits.
- `handle` is the profile's handle after the change. It is public.
- `changed` names the fields that changed, in the order `handle`, `display_name`, `bio`. For a created profile it names every field the profile has.
- The topic is the kind of change.

No payload names a handle the account gave up, and the deletion event names no handle: a held handle answers 404 to everyone, and an event must not keep the link between an account and a handle the profile no longer shows. No payload carries the new display name or bio, or a time. A subscriber that needs a value reads the public routes, and the outbox records when the event happened.

## Not here yet

- Rate limiting. It belongs in a shared layer of `ws-api`: per account in front of `PUT /profiles/me`, so that nobody can probe which handles are taken or held, and per client in front of the public lookups, so that nobody can walk the handle space quickly. Like the view limit in the plan, it keeps its state in memory and never writes a client address to disk.
- Removing the profile when an account is deleted. That needs an account deletion event from the identity module.
- Avatars, following, search, verification and blocking.
