# ws-organisations

The organisations module: organisations and their members, in the Postgres schema `organisations`. An organisation is any company, studio, label, association or other group. Its page is private until it is verified; before that only its members see it. The module knows an account only by the `AccountId` of a signed request. It depends on no other module crate and reads no other module's tables. It asks the identity module whether an account was deleted through `AccountStanding` of ws-core.

The crate docs (`cargo doc -p ws-organisations --open`) hold the full rules. This file is the short version.

## Routes

Every route is signed. The account that acts or reads is always the signer, and every answer carries `Cache-Control: no-store`.

| Route | Does | Answers |
|---|---|---|
| `POST /organisations` | The caller creates an organisation and becomes its owner. A retry with the same `creation_key` returns the existing one | 201 created, 200 already exists, 400, 401, 409, 413 |
| `GET /organisations/{id}` | One organisation the caller is a member of | 200, 400, 401, 404, 413 |
| `GET /organisations` | The organisations the caller is a member of, newest membership first, in pages | 200, 400, 401, 413 |

Rate limit classes of `ws-api`: `POST` is `profile_write` (a write to the caller's own records, with an account budget that bounds how often one account creates). The two reads are `account_read` (cheap reads of one's own records). See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers and the reasons.

Bodies:

- `POST /organisations`: `{"name": "...", "description": "...", "creation_key": "<32 hex digits>"}`. A 201 also has `Location: /organisations/{id}`.
- `GET /organisations/{id}`: `{"id": "<32 hex digits>", "name": "...", "description": "...", "created_at": <epoch>, "verified": false, "role": "owner"}`.
- `GET /organisations`: `{"organisations": [{"id": "...", "name": "...", "role": "..."}], "next_cursor": "..."|null}`. Pages take a `cursor` and a `limit` of 1 to 100, 50 by default.

## Who sees what

A member sees the organisations it belongs to. For anyone else, and for an id that does not exist, the same 404 with the same body and headers, so the route tells nobody whether an organisation exists. No count of members anywhere.

## Roles

Stored as an integer: 0 = member, 1 = editor, 2 = admin, 3 = owner. Each includes the rights of the roles below it. Only `owner` is written today. Adding a role needs no migration of the existing rows.

## Storage

Two tables in the `organisations` schema: `organisations` with the id, name, description, creation time and creation key, and `members` with the organisation, account, role and join time. The `creation_key` column makes creation idempotent: a retry with the same key returns the existing organisation. The key is the caller's account id concatenated with 16 random bytes the client chose, so two callers cannot collide.

## Deleted accounts

When an account is deleted, its memberships go. If the account was the last owner and no admin exists, the organisation closes: its rows go. The rule that promotes the longest-serving admin to owner is in the erasure handler; a later change that adds the admin role changes one place there.

## Export

The `organisations` section of the account export lists the account's memberships: the organisation's id, name and the role.

## Decisions

- **The creation key is the caller and 16 client bytes.** Two callers cannot collide because the caller's account id is part of the key. The client draws the random part, so a retry after a lost answer uses the same key and gets the existing organisation. Rejected: a server-drawn key returned in a reservation step, which adds a round trip and a table for a problem the client can solve.
- **The ownership limit is 10.** An owner can do everything for an organisation, and an organisation that loses its last owner closes. Ten is enough for a person with several businesses and low enough to bound the work of closing them all when the account goes. Rejected: no limit, which lets one account create many organisations and fill the database.
- **Roles are integers.** 0 = member, 1 = editor, 2 = admin, 3 = owner, each including the rights below. A new role between two existing ones is a new integer, with one migration to shift the ones above it, or a new column. The alternative, a text column, needs no shift but costs a comparison on every read and write, and a text the code has never seen is a valid role. Rejected: an enum type, which needs a migration to add a variant and cannot change the order.
- **Rate limit classes reuse `profile_write` and `account_read`.** Creating an organisation is a write to the caller's own records, like writing a profile: the same budget (10 per account per 10 minutes) bounds how fast one account creates. Reading is a cheap signed read of the caller's own records, like reading one's profile or counts. Rejected: a new class for each, which adds a row to the README table and a default to the settings for the same budgets.
- **The crate is not in `HOSTILE_CRATES`.** It reads no bytes from strangers: its input is a JSON body the framework parsed, and an account id from a path. The signed request middleware already refused anything that did not verify.

## Tests

One test file in `tests/organisations.rs` with one test per behaviour: creating makes the owner; a repeat makes no second; a non-member and a missing id get the same 404; a member reads its organisation; the list holds exactly the caller's; the ownership limit; deletion of the owner closes the organisation; the export.

## Not here yet

Invitations and accepting; changing roles; a member's title; hiding a membership; editing the name and description; a picture, links, a handle or any public page; verification by website; posts and stories in the organisation's voice and its signing key; attaching posts; following; projects; money; the phone app.
