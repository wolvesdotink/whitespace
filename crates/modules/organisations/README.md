# ws-organisations

The organisations module: organisations and their members, in the Postgres schema `organisations`. An organisation is any company, studio, label, association or other group. Its page is private until it is verified; before that only its members see it. The module knows an account only by the `AccountId` of a signed request. It depends on no other module crate and reads no other module's tables. It asks the identity module whether an account was deleted through `AccountStanding` of ws-core.

The crate docs (`cargo doc -p ws-organisations --open`) hold the full rules. This file is the short version.

## Routes

Every route is signed. The account that acts or reads is always the signer, and every answer carries `Cache-Control: no-store`.

| Route | Does | Answers |
|---|---|---|
| `POST /organisations` | The caller creates an organisation and becomes its owner. A retry with the same `creation_key` returns the existing one and compares nothing of the body: the answer shows the stored name, so it claims nothing false | 201 created, 200 already exists, 400, 401, 409, 410, 413 |
| `GET /organisations/{id}` | One organisation the caller is a member of | 200, 400, 401, 404, 410, 413 |
| `GET /organisations` | The organisations the caller is a member of, newest membership first, in pages | 200, 400, 401, 410, 413 |

Rate limit classes of `ws-api`: `POST` is `organisation_write` (a write to the caller's own records, 10 per account per 10 minutes, a class of its own so creating organisations does not stop the person from editing their profile). The two reads are `account_read` (cheap reads of one's own records). See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers and the reasons.

Bodies:

- `POST /organisations`: `{"name": "...", "description": "...", "creation_key": "<32 hex digits>"}`. A 201 also has `Location: /organisations/{id}`.
- `GET /organisations/{id}`: `{"id": "<32 hex digits>", "name": "...", "description": "...", "created_at": <epoch>, "verified": false, "role": "owner"}`.
- `GET /organisations`: `{"organisations": [{"id": "...", "name": "...", "role": "..."}], "next_cursor": "..."|null}`. Pages take a `cursor` and a `limit` of 1 to 100, 50 by default.

A retry with the same `creation_key` and a different name or description answers 200 with the stored organisation and compares nothing.

A `GET` with a body is refused (413). A deleted account gets 410 `account_deleted` on every route.

## Who sees what

A member sees the organisations it belongs to. For anyone else, and for an id that does not exist, the same 404 with the same body and headers, so the route tells nobody whether an organisation exists. No count of members anywhere.

## Roles

Stored as an integer: 0 = member, 1 = editor, 2 = admin, 3 = owner. Each includes the rights of the roles below it. Only `owner` is written today. Adding a role needs a migration to widen the `CHECK` constraint on `role`.

## Storage

Three tables in the `organisations` schema: `organisations` with the id, name, description and creation time; `creation_keys` with the account, the client key and the organisation it made, keyed by `(account, client_key)`; and `members` with the organisation, account, role and join time. A retry with the same key returns the existing organisation. The key is the caller's account id as one part and 16 random bytes the client chose as the other, each in its own column, so two callers cannot collide and an erasure deletes the account's rows without touching the organisation.

## Deleted accounts

When an account is deleted, its memberships go. If the account was the last owner and no admin exists, the organisation closes: its rows go. The erasure handler already promotes the longest-serving admin to owner when the last owner leaves; when the application adds a way to give the admin role, the handler works without changes. A tie between admins is broken by `joined_at ASC, account ASC`. The erasure reads organisations `ORDER BY organisation` and locks them `ORDER BY id FOR UPDATE` before deleting memberships and counting owners, so two concurrent erasures take the same locks in the same order and cannot deadlock. After all batches, the account's creation keys are deleted in a separate transaction that holds no organisation lock. It locks them in the order of their organisations first, the order in which another erasure's cascade takes them when it closes several organisations, so it can wait for such a cascade but cannot deadlock with it.

## Export

The `organisations` section of the account export lists the account's memberships: the organisation's id, name and the role.

## Decisions

- **The creation key is the caller and 16 client bytes.** Two callers cannot collide because the caller's account id is part of the key. The client draws the random part, so a retry after a lost answer uses the same key and gets the existing organisation. Rejected: a server-drawn key returned in a reservation step, which adds a round trip and a table for a problem the client can solve.
- **A repeat with the same key and another body answers 200 with the stored organisation and compares nothing.** The answer shows the stored name, so it claims nothing false. Rejected: a 409 for a body that differs, which needs the body's digest stored for a case only a broken client reaches.
- **An account creates no organisation while it owns 10 or more.** An owner can do everything for an organisation, and an organisation that loses its last owner closes. Ten is enough for a person with several businesses and low enough to bound the work of closing them all when the account goes. A promotion by the deletion handler can take it above. Rejected: no limit, which lets one account create many organisations and fill the database.
- **Roles are integers.** 0 = member, 1 = editor, 2 = admin, 3 = owner, each including the rights below. A new role between two existing ones is a new integer, with one migration to shift the ones above it, or a new column. The alternative, a text column, needs no shift but costs a comparison on every read and write, and a text the code has never seen is a valid role. Rejected: an enum type, which needs a migration to add a variant and cannot change the order.
- **Rate limit class `organisation_write` with 10/600.** Creating an organisation inserts rows and locks the caller's standing, the same cost as a profile write. A class of its own so creating organisations does not stop the person from editing their profile. Rejected: sharing `profile_write`, which ties two unrelated actions together.
- **The crate is in `HOSTILE_CRATES`.** Signed requests come from anyone on the internet, and the module parses the body, the query, the path and the text itself.

## Tests

One test file in `tests/organisations.rs` with one test per behaviour: creating makes the owner; a repeat makes no second (with created_at on both); a non-member and a missing id get the same 404; a member reads its organisation (with created_at from creation); the list holds exactly the caller's; the ownership limit; deletion of the owner closes the organisation; the export; concurrent creations (exact status counts); list pagination; a deleted caller gets 410; a GET with a body is refused; two owners erased at once close the organisation; an erased creator leaves no byte of its id; text validation; refused cursors; promotion of the longest-serving admin and close without admin.

## Not here yet

Invitations and accepting; changing roles; a member's title; hiding a membership; editing the name and description; a picture, links, a handle or any public page; verification by website; posts and stories in the organisation's voice and its signing key; attaching posts; following; projects; money; the phone app.
