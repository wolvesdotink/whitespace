# ws-organisations

The organisations module: organisations, their members and invitations, in the Postgres schema `organisations`. An organisation is any company, studio, label, association or other group. Its page is private until it is verified; before that only its members see it. The module knows an account only by the `AccountId` of a signed request. It depends on no other module crate and reads no other module's tables. It asks the identity module whether an account was deleted through `AccountStanding` of ws-core, and whether a block stands between two accounts through `BlockCheck` of ws-core.

The crate docs (`cargo doc -p ws-organisations --open`) hold the full rules. This file is the short version.

## Routes

Every route is signed. The account that acts or reads is always the signer, and every answer carries `Cache-Control: no-store`.

| Route | Does | Answers |
|---|---|---|
| `POST /organisations` | The caller creates an organisation and becomes its owner. A retry with the same `creation_key` returns the existing one with the caller's current role and compares nothing of the body. A caller who is no longer a member gets 404 | 201 created, 200 already exists, 400, 401, 404, 409, 410, 413 |
| `GET /organisations/{id}` | One organisation the caller is a member of | 200, 400, 401, 404, 410, 413 |
| `GET /organisations` | The organisations the caller is a member of, newest membership first, in pages | 200, 400, 401, 410, 413 |
| `POST /organisations/{id}/invitations` | An admin or owner invites an account with a role up to their own. A repeat while the invitation is open returns it unchanged | 201 created, 200 already open, 400, 401, 403, 404, 409, 410, 413, 422 |
| `GET /organisations/{id}/invitations` | The open invitations of the organisation (admin or owner) | 200, 400, 401, 403, 404, 410, 413 |
| `DELETE /organisations/{id}/invitations/{invitation_id}` | The invited person declines, or an admin or owner withdraws. A non-member always gets 204, a member below admin 403 | 204, 400, 401, 403, 410, 413 |
| `GET /organisations/{id}/members` | The members of the organisation (any member) | 200, 400, 401, 404, 410, 413 |
| `GET /organisations/invitations` | The caller's own open invitations, in pages. Invitations whose inviter blocks the caller or vice versa are left out before the page is chosen, so neither a short page nor a cursor tells of one | 200, 400, 401, 410, 413 |
| `POST /organisations/{id}/invitations/{invitation_id}/accept` | The caller accepts an invitation and becomes a member. A repeat of an accept that already held answers 200 with the membership | 200, 400, 401, 404, 410, 413 |
| `PUT /organisations/{id}/members/{account}` | An admin or owner sets a member's role, or a member lowers their own. Setting the role they already have returns the membership unchanged | 200, 400, 401, 403, 404, 409, 410, 413, 422 |
| `DELETE /organisations/{id}/members/{account}` | An admin or owner removes a member. A non-member caller always gets 204, a member below admin 403 | 204, 400, 401, 403, 409, 410, 413 |
| `POST /organisations/{id}/leave` | The caller ends their own membership. A non-member gets 204 | 204, 400, 401, 409, 410, 413 |

Rate limit classes of `ws-api`: `POST /organisations` is `organisation_write` (10 per account per 10 minutes). `POST .../invitations` (invite), `DELETE .../invitations/...` (decline or withdraw), `POST .../accept`, `PUT .../members/...` (set role), `DELETE .../members/...` (remove) and `POST .../leave` are `invitation_write` (60 per account per 10 minutes). All reads are `account_read`. See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers and the reasons.

Bodies:

- `POST /organisations`: `{"name": "...", "description": "...", "creation_key": "<32 hex digits>"}`. A 201 also has `Location: /organisations/{id}`.
- `GET /organisations/{id}`: `{"id": "<32 hex digits>", "name": "...", "description": "...", "created_at": <epoch>, "verified": false, "role": "owner"}`.
- `GET /organisations`: `{"organisations": [{"id": "...", "name": "...", "role": "..."}], "next_cursor": "..."|null}`. Pages take a `cursor` and a `limit` of 1 to 100, 50 by default.
- `POST /organisations/{id}/invitations`: `{"account": "<32 hex digits>", "role": "member"|"editor"|"admin"|"owner"}`. Answers `{"id", "organisation", "name", "role", "invited_by"|null, "invited_at"}`.
- `GET /organisations/{id}/invitations`: `{"invitations": [{"id", "account", "role", "invited_by"|null, "invited_at"}], "next_cursor": "..."|null}`.
- `GET /organisations/{id}/members`: `{"members": [{"account", "role", "joined_at"}], "next_cursor": "..."|null}`.
- `GET /organisations/invitations`: `{"invitations": [{"id", "organisation", "name", "role", "invited_by"|null, "invited_at"}], "next_cursor": "..."|null}`.
- `POST /organisations/{id}/invitations/{invitation_id}/accept`: `{"organisation", "name", "role", "joined_at"}`.
- `PUT /organisations/{id}/members/{account}`: `{"role": "member"|"editor"|"admin"|"owner"}`. Answers `{"account", "role", "joined_at"}`.
- `DELETE /organisations/{id}/members/{account}`: no body. Answers 204.
- `POST /organisations/{id}/leave`: no body. Answers 204.

A retry with the same `creation_key` and a different name or description answers 200 with the stored organisation and compares nothing.

A `GET` with a body is refused (413). A deleted account gets 410 `account_deleted` on every route.

Error codes: `malformed`, `invalid_cursor`, `invalid_limit`, `name_too_short`, `name_too_long`, `name_bad_characters`, `description_too_long`, `description_bad_characters`, `too_many_line_breaks`, `organisation_limit_reached`, `not_found`, `account_deleted`, `forbidden`, `cannot_invite_account`, `already_a_member`, `invitation_limit_reached`, `invitation_not_found`, `invalid_role`, `last_owner`.

## Who sees what

A member sees the organisations it belongs to. For anyone else, and for an id that does not exist, the same 404 with the same body and headers, so the route tells nobody whether an organisation exists. No count of members anywhere.

The members list is visible to every member. The invitations list is visible to admins and owners. A member below admin gets 403 `forbidden` on the invitations list, because the existing reads already tell them the organisation exists.

The caller's own invitation list leaves out invitations whose inviter blocks the caller or vice versa. The row stays in the database and counts against the limit, so the organisation learns nothing from the vanished invitation. The organisation's own list of open invitations shows it unchanged.

## Roles

Stored as an integer: 0 = member, 1 = editor, 2 = admin, 3 = owner. Each includes the rights of the roles below it. An admin or owner may invite anyone with any role up to their own, and may set any role up to their own on a member whose current role is not above theirs. Only an owner may invite or change an owner. A member may lower their own role, and an owner only when another owner remains.

## Storage

Four tables in the `organisations` schema: `organisations` with the id, name, description and creation time; `creation_keys` with the account, the client key and the organisation it made, keyed by `(account, client_key)`; `members` with the organisation, account, role and join time; and `invitations` with the id, organisation, invited account, role, inviter account (nullable) and creation time, unique on `(organisation, account)`. An organisation holds at most 100 open invitations.

### Lock order

1. Account standings (shared, through `AccountStanding::lock_standing`).
2. Organisation rows: `FOR UPDATE` in invite, set-role, remove, leave and erasure, `FOR SHARE` in accept.
3. Invitation rows: `FOR UPDATE` in accept, through the unique constraint in invite, through delete in decline and withdraw.

Someone who is neither a member nor invited never waits for an organisation's row: a late answer would tell that it exists. The writes read the caller's role after they hold the lock.

The erasure handler takes organisation rows in ascending id order, so two concurrent erasures never deadlock.

## Deleted accounts

When an account is deleted, its memberships go. If the account was the last owner and no admin exists, the organisation closes: its rows go. The erasure handler promotes the longest-serving admin to owner when the last owner leaves. A tie between admins is broken by `joined_at ASC, account ASC`. The erasure reads organisations `ORDER BY organisation` and locks them `ORDER BY id FOR UPDATE` before deleting memberships and counting owners, so two concurrent erasures take the same locks in the same order and cannot deadlock. After all batches, the account's creation keys are deleted in a separate transaction that holds no organisation lock. It locks them in the order of their organisations first, the order in which another erasure's cascade takes them when it closes several organisations, so it can wait for such a cascade but cannot deadlock with it.

After the memberships, the erasure removes the invitations the account received, in batches, locking the organisation rows in ascending id order (the same order as the membership batches). It then sets `invited_by` to null on the invitations the account sent, in the same batch-and-lock order: the inviter's identity is erased but the invitation stays, because it belongs to the organisation. An invitation whose inviter was erased answers `invited_by: null` on both lists and in the export.

## Export

The `organisations` section of the account export lists the account's memberships (organisation id, name and role) and open invitations the account received (invitation id, organisation id and name, role, who invited or null, when).

## Decisions

- **The creation key is the caller and 16 client bytes.** Two callers cannot collide because the caller's account id is part of the key. The client draws the random part, so a retry after a lost answer uses the same key and gets the existing organisation. Rejected: a server-drawn key returned in a reservation step, which adds a round trip and a table for a problem the client can solve.
- **A repeat with the same key and another body answers 200 with the stored organisation and compares nothing.** The answer shows the stored name, so it claims nothing false. The role is the caller's current one, not the owner role the creation gave. A caller who left or was removed gets 404 `not_found`, the same answer a non-member gets on every other route: the creation key stays so an old retry does not create a second organisation. Rejected: a 409 for a body that differs, which needs the body's digest stored for a case only a broken client reaches. Rejected: deleting the creation key when a member leaves, which lets a lost retry create a second organisation nobody asked for.
- **An account creates no organisation while it owns 10 or more.** An owner can do everything for an organisation, and an organisation that loses its last owner closes. Ten is enough for a person with several businesses and low enough to bound the work of closing them all when the account goes. An owner's invitation or promotion, and the deletion handler, can take it above: the account agreed to be a member. Rejected: no limit, which lets one account create many organisations and fill the database.
- **Roles are integers.** 0 = member, 1 = editor, 2 = admin, 3 = owner, each including the rights below. A new role between two existing ones is a new integer, with one migration to shift the ones above it, or a new column. The alternative, a text column, needs no shift but costs a comparison on every read and write, and a text the code has never seen is a valid role. Rejected: an enum type, which needs a migration to add a variant and cannot change the order.
- **Rate limit class `organisation_write` with 10/600 for creating.** Creating an organisation inserts rows and locks the caller's standing, the same cost as a profile write. A class of its own so creating organisations does not stop the person from editing their profile. Rejected: sharing the class with invitations, which limits an admin who invites a team.
- **Rate limit class `invitation_write` with 60/600 for member writes.** Inviting, accepting, declining, withdrawing, setting a role, removing a member and leaving share one class. 60 per 10 minutes is enough for an admin who invites a team and manages roles. Rejected: sharing the class with organisation creation, which uses a budget of 10 and would stop the team from being invited.
- **The crate is in `HOSTILE_CRATES`.** Signed requests come from anyone on the internet, and the module parses the body, the query, the path and the text itself.
- **One neutral answer for accounts that cannot be invited.** An account that does not exist, a deleted one, the caller itself, and an account that blocks the inviter or that the inviter blocks all get the same 422 `cannot_invite_account` with the same sentence, body and headers. The inviter learns nothing about the other account from the response. Rejected: a specific code for each cause, which leaks the other account's state.
- **The invite route checks the caller's right to invite before it checks the target's standing and blocks.** The order: lock both standings, then deleted caller (410), then organisation and membership (404), then role (403), then the role asked for (invalid_role), then caller is target, already a member, existing invitation, the limit, and only then the target's standing and the block check (the neutral 422 cannot_invite_account). So only an admin or owner who may send this invitation reaches the neutral refusal. Rejected: checking the target first, which tells a stranger or a member whether two accounts block each other.
- **The block check runs inside the transaction, without locking.** A new block committed between the check and the invitation's commit can race through. The window is narrow and the invited person can decline. Rejected: locking the blocks inside the transaction, which would couple the two modules' lock orders and add waiting.
- **An invitation whose inviter leaves, is removed or is demoted stays.** It is the organisation's invitation. The inviter's later departure or demotion does not revoke it. When the inviter's account is erased, `invited_by` is set to null and the lists and export answer null. Rejected: revoking invitations above the sender's new role, which silently undoes the organisation's action.
- **100 open invitations per organisation.** Enough for a large team and low enough to bound the rows. Rejected: no limit, which lets one admin fill the table.
- **A member below admin gets 403 on the admin reads.** The module's existing reads already show a member that the organisation exists, so 404 would be a lie they see through. Rejected: 404, which is inconsistent with the 200 on `GET /organisations/{id}`.
- **Accept checks that the organisation exists and converges.** It does not recheck the inviter's role: the invitation is the organisation's, not the inviter's, and the inviter's later demotion does not invalidate it. The role column's check constraint ensures only valid roles reach the table. A repeat of an accept that already held answers 200 with the membership: the caller is a member, and the response says so. Rejected: a column on `members` that remembers the invitation, which is a second copy of what the membership already says.
- **The caller's invitation list leaves out blocked invitations.** An invitation whose inviter blocks the caller or vice versa does not show on the caller's list and cannot be accepted. The row stays in the database and counts against the limit. Rejected: deleting on the block event, which is another coupling, and the organisation would learn of the block from the vanished invitation at once.
- **The export includes open invitations the account received.** The hub holds them about the account, so the export's rule (what the hub holds about the account) includes them. Rejected: leaving them out, which would miss data the account can see through the API.
- **A caller may step down but not promote themselves.** A self-change to a lower role is allowed, an equal role returns unchanged, a higher role is refused. An owner may step down only when another owner remains. Rejected: allowing self-promotion, which lets any admin become owner.
- **Removing a non-member answers 204.** A non-member caller gets 204 for every target, telling nobody whether the organisation exists, the same pattern as the invitation delete. A repeat of a removal converges. Rejected: 404, which leaks whether the organisation or target exists.
- **Leaving a non-existent organisation or one the caller does not belong to answers 204.** A repeat converges and a stranger learns nothing. Rejected: 404, which reveals whether the organisation exists.
- **The last owner gets 409 `last_owner`.** The same code for all three routes: set-role, remove and leave. An owner whose account the hub deleted does not count, also before the erasure ran: the erasure would then find no owner and could close the organisation with its members. The sentence says to make another member owner first. Rejected: separate codes per route, which adds codes for the same rule.
- **Role changes, removal and leaving use `invitation_write`.** They change the members table at the same cost as accepting or declining invitations: one lock and one write. Rejected: a class of their own, which would add a budget for a cost the invitation class already covers.

## Tests

`tests/organisations.rs`: creating makes the owner; a repeat makes no second; a non-member and a missing id get the same 404; a member reads its organisation; the list holds exactly the caller's; the ownership limit; deletion of the owner closes the organisation; the export; concurrent creations; list pagination; a deleted caller gets 410; a GET with a body is refused; two owners erased at once; an erased creator leaves no byte of its id; text validation; refused cursors; promotion of the longest-serving admin and close without admin.

`tests/invitations.rs`: who may invite whom with which role (a table over the roles); the check order of the invite route; the neutral refusal for each cause; the guards that keep one account out of another's actions; the limit; accept makes a member with the role and converges on repeat; decline and withdraw; the lists and who may read them; the block check on read and accept; accept after a withdrawal and after the org closed; erasure of the invited and of the inviter (sets invited_by to null); the export.

`tests/membership.rs`: who may set which role on whom (a table over caller role, target role and new role); self-change only downward; setting the same role is a no-op; the last owner in each of the three routes; two owners stepping down at once; who may remove whom; removing an absent member converges; a non-member caller learns nothing; leaving and its repeat; a removed admin's next invite is refused; an invitation a removed member sent stays open; a replayed creation request answers the caller's role as it is now, and 404 once they are no member.

## Not here yet

A member's title; hiding a membership; editing the name and description; a picture, links, a handle or any public page; verification by website; posts and stories in the organisation's voice and its signing key; attaching posts; following; projects; money; invitations by link or by email; a notification of an invitation or of removal; the phone app. An index on `members (organisation, role)` for counting owners by organisation without a scan. Deduplicating the four lists' two-branch queries and their cursor tails, and the erasure's two loops for received and sent invitations.
