# ws-projects

The projects module: projects and their members, in the Postgres schema `projects`. A project is work that people and organisations do together. A new project is private: only its members see its page, its members and its posts. The module knows an account only by the `AccountId` of a signed request. It depends on no other module crate and reads no other module's tables. It asks the identity module whether an account was deleted through `AccountStanding` of ws-core, and the social module whether a block stands between two accounts through `BlockCheck`. It answers `ws_core::ProjectPlaces` with `PlaceRecords`: which invitations of an account are open and which projects it owns.

The crate docs (`cargo doc -p ws-projects --open`) hold the full rules. This file is the short version.

## Routes

Every route is signed. The account that acts or reads is always the signer, and every answer carries `Cache-Control: no-store`.

| Route | Does | Answers |
|---|---|---|
| `POST /projects` | The caller creates a project and becomes its owner. A retry with the same `creation_key` returns the existing one and compares nothing of the body: the answer shows the stored name, so it claims nothing false. A caller who is no longer a member gets 404, also when the project is gone | 201 created, 200 already exists, 400, 401, 404, 409, 410, 413 |
| `GET /projects/{id}` | One project the caller is a member of | 200, 400, 401, 404, 410, 413 |
| `PUT /projects/{id}` | The owner or an admin changes the name and the description | 200, 400, 401, 403, 404, 409, 410, 413 |
| `GET /projects` | The projects the caller is a member of, newest membership first, in pages | 200, 400, 401, 410, 413 |
| `GET /projects/{id}/members` | The members of the project (any member), newest first, in pages | 200, 400, 401, 404, 410, 413 |
| `POST /projects/{id}/invitations` | The owner or an admin invites a person as contributor or admin. A repeat while the invitation is open returns it unchanged | 201 created, 200 already open, 400, 401, 403, 404, 409, 410, 413, 422 |
| `GET /projects/{id}/invitations` | The open invitations of the project (admin or owner), newest first, in pages | 200, 400, 401, 403, 404, 410, 413 |
| `DELETE /projects/{id}/invitations/{invitation_id}` | The invited person declines, or the owner or an admin withdraws. A caller who is not a member always gets 204, a contributor 403 | 204, 400, 401, 403, 410, 413 |
| `POST /projects/{id}/invitations/{invitation_id}/accept` | The caller accepts an invitation and becomes a member. A repeat answers with the membership | 200, 400, 401, 404, 410, 413 |
| `GET /projects/invitations` | The caller's own open invitations, newest first, in pages. Leaves out those with a block between the caller and the inviter before it chooses the page, so neither a short page nor a cursor tells of one | 200, 400, 401, 410, 413 |
| `PUT /projects/{id}/members/{account}` | The owner or an admin sets a member's role, or a member lowers their own. The owner hands the project over by setting another member's role to `owner`, and becomes an admin. Setting the role a member already has returns the membership unchanged | 200, 400, 401, 403, 404, 409, 410, 413, 422 |
| `DELETE /projects/{id}/members/{account}` | The owner or an admin removes a member. A caller who is not a member always gets 204, a contributor 403 | 204, 400, 401, 403, 409, 410, 413 |
| `POST /projects/{id}/leave` | The caller ends their own membership. A caller who is not a member gets 204 | 204, 400, 401, 409, 410, 413 |
| `POST /projects/{id}/archive` | The owner archives the project for good. A repeat gets 204 | 204, 400, 401, 403, 404, 410, 413 |

Rate limit classes of `ws-api`: `POST /projects` is `project_write` (a write to the caller's own records, 10 per account per 10 minutes, a class of its own so creating projects does not stop the person from creating organisations or editing their profile), and so are `PUT /projects/{id}` and `POST /projects/{id}/archive`. Inviting, accepting, declining or withdrawing, setting a role, removing a member and leaving are `invitation_write` (60 per account per 10 minutes). The reads are `account_read` (cheap reads of one's own records). See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers and the reasons.

Bodies:

- `POST /projects`: `{"name": "...", "description": "...", "creation_key": "<32 hex digits>"}`. A 201 also has `Location: /projects/{id}`.
- `GET /projects/{id}`: `{"id": "<32 hex digits>", "name": "...", "description": "...", "created_at": <epoch>, "is_private": true, "archived_at": <epoch>|null, "role": "owner"}`.
- `PUT /projects/{id}`: `{"name": "...", "description": "...", "replaces": {"name": "...", "description": "..."}}`, the new words by the rules of a new project, and those the caller read. If neither pair stands, 409 `words_changed`. Answers as `GET /projects/{id}`.
- `GET /projects`: `{"projects": [{"id": "...", "name": "...", "archived_at": <epoch>|null, "role": "..."}], "next_cursor": "..."|null}`.
- `POST /projects/{id}/invitations`: `{"account": "<32 hex digits>", "role": "contributor"|"admin"}`. Answers an invitation: `{"id", "project", "name", "account", "role", "invited_by"|null, "invited_at"}`. A 201 also has its path in `Location`.
- `GET /projects/{id}/invitations` and `GET /projects/invitations`: `{"invitations": [<an invitation>], "next_cursor": "..."|null}`.
- `POST /projects/{id}/invitations/{invitation_id}/accept`: no body. Answers `{"project", "name", "role", "joined_at"}`.
- `GET /projects/{id}/members`: `{"members": [{"account", "role", "joined_at"}], "next_cursor": "..."|null}`.
- `PUT /projects/{id}/members/{account}`: `{"role": "contributor"|"admin"|"owner"}`. Answers `{"account", "role", "joined_at"}`.
- `DELETE /projects/{id}/members/{account}`, `POST /projects/{id}/leave` and `POST /projects/{id}/archive`: no body in either direction.

Every list takes a `cursor` and a `limit` of 1 to 100, 50 by default.

A `GET` with a body is refused (413). A deleted account gets 410 `account_deleted` on every route.

The codes of the invitation and member routes: `forbidden` (403, the caller's role does not allow this), `invitation_not_found` (404), `already_a_member`, `invitation_limit_reached`, `last_owner` and `project_archived` (409), `invalid_role` and `cannot_invite_account` (422). `src/error.rs` lists every code.

## Who sees what

A member sees the projects it belongs to. For anyone else, and for an id that does not exist, the same 404 with the same body and headers, so the route tells nobody whether a project exists. No count of members anywhere.

Every member sees the members. Only the owner and admins see the open invitations. An invited person sees their invitation, with the project's name and id, the role and who invited, and nothing else of the project until they accept. Someone who is neither gets from every route the answer a project that does not exist gives, and never waits for a project's lock, which would tell of it by a late answer.

## Roles

Stored as an integer: 0 = contributor, 1 = admin, 2 = owner. Each includes the rights of the roles below it. Creating a project gives `owner`, and an invitation gives `contributor` or `admin`. The owner and admins change the name and the description, invite with either, set either on every member but the owner, other admins included, and remove every member but the owner. A member may lower their own role. The owner neither steps down, is removed nor leaves until they made another member the owner; they are an admin from then on, and may leave.

## Archiving

The owner archives a project, and so does the deletion of the owner's account when no admin is there to follow. Whoever could read the project still can. It takes no invitation, no removal and no change of roles or of its name and description: these answer 409 `project_archived` to a member. Its open invitations go. Every member may leave, the owner too, and the last one takes the project with them. No route brings an archived project back. A project that is not archived always has an owner.

## Storage

Four tables in the `projects` schema: `projects` with the id, name, description, `is_private` flag, creation time and when it was archived (nullable); `creation_keys` with the account, the client key and the project it made, keyed by `(account, client_key)`; `members` with the project, `member_kind` (0 person, 1 organisation), `member` (the id), role and join time, keyed by `(project, member_kind, member)`; and `invitations` with the id, project, invited account, role, inviter (nullable) and creation time, unique on `(project, account)`. Only persons are written today. A partial unique index on `members (project) WHERE role = 2` enforces one owner per project. The `is_private` boolean defaults to true; publishing later sets it to false.

Locks are taken in this order: account standings (shared), project rows (`FOR UPDATE` to set the name and the description, to invite, to change or end a membership, to archive and to erase, `FOR SHARE` to accept), invitation rows. A write reads the caller's role after it holds the project's lock, but for a withdrawal of an invitation, which takes no project lock: one that crosses with the caller's demotion counts as made before it. An erasure takes project rows in ascending id order, so two never deadlock.

## Deleted accounts

When an account is deleted, its memberships go. When the owner goes and others remain, the longest-serving admin becomes the owner in the same transaction, even above the 25 projects an account may own to create another; one whose account a moderator closed follows only when no other admin is there. With no admin the project is archived. In a project that is archived already nobody follows the owner. A project with no member left goes.

Then the invitations the account received go, and `invited_by` becomes null on those it sent: they belong to the project and stand. An invitation answers `invited_by: null` from the moment the hub deletes the inviter's account.

## Closed accounts

An owner whose account a moderator closed stays the owner, and can act for the project again once a complaint reverses that. Until then the admins go on: they change the name and the description, invite, set roles and remove members. What a reversal could not undo waits, handing over and archiving. In a project with no admin the contributors read on and may leave. If the closed account is deleted, the project passes on as above.

## Export

The `projects` section of the account export lists the account's memberships: the project's id, name and the role; and the open invitations it received: the invitation's id, the project's id and name, the role, who invited or null, and when. It leaves out the invitations that the account's own list leaves out: beside that list they would tell of a block.

## Decisions

- **The creation key is the caller and 16 client bytes.** Same as the organisations module, for the same reasons. Rejected: a server-drawn key in a reservation step, which adds a round trip.
- **A repeat with the same key and another body answers 200 with the stored project and compares nothing.** The answer shows the stored name, so it claims nothing false. Rejected: a 409 for a body that differs, which needs the body's digest stored for a case only a broken client reaches.
- **An account creates no project while it owns 25 or more.** A person may run more projects than organisations (which allows 10): a photographer, a musician or a studio may have many at once. 25 is generous without being unbounded. Rejected: 10, which is too low for a person with many small projects; no limit, which lets one account fill the database.
- **Roles are integers.** 0 = contributor, 1 = admin, 2 = owner. Three roles, not four: a project has no editor role because the plan names only contributor, admin and owner. Each includes the rights below. Rejected: the organisations module's four roles, which include editor; a text column, same reasons as the organisations module.
- **One owner enforced by a partial unique index.** `CREATE UNIQUE INDEX ... ON members (project) WHERE role = 2` lets the database refuse a second owner, cheaply and without application code. Rejected: a check constraint, which cannot express "at most one row with this value"; application-only enforcement, which a concurrent insert can defeat.
- **Private as a boolean column, archiving as a separate column.** `is_private` defaults to true; publishing sets it to false. `archived_at` says when it was archived, because an archived project keeps who could read it before. Rejected: one state column for private, public and archived, which would lose whether an archived project was public.
- **`member_kind` distinguishes persons and organisations now.** The column is `member_kind smallint NOT NULL DEFAULT 0 CHECK (member_kind IN (0, 1))`, with the primary key `(project, member_kind, member)`. Every query and the erasure of an account filter `member_kind = 0`. Only persons are written today. Rejected: adding the column with organisations as members, which rebuilds the primary key of a table with rows.
- **The owner hands the project over through the role route.** One statement of the caller's intent, one transaction: the new owner's role and the old owner's go together, so the project has one owner before and after. The repeat after a lost answer comes from an admin and finds the role set. Rejected: a route of its own, a second way to write a role.
- **A device that signed in less than 14 days ago hands no project over** (403 `device_too_new`, from the identity module). Rejected: letting it, with which whoever stole the recovery phrase takes every project for good.
- **The new owner is not asked.** The plan has the owner hand the project to a member, and the member can hand it on or archive it. The hand-over can take them above the 25 projects. Rejected: an offer the member accepts, which needs a table and a state between two owners.
- **The old owner becomes an admin.** They ran the project, and can leave or lower their role next. Rejected: contributor, which takes rights nobody asked to give up.
- **An invitation and a new owner publish `projects.place_offered`** (`ws_core::ProjectPlaceOffered`) in their transaction, with the project, the account and which of the two it is. The [notifications module](../notifications/README.md) tells the account by it. The new owner is told because nobody asked them, also when they follow an owner whose account was deleted. Rejected: an event for each, which the same handler reads in the same way.
- **A project that goes publishes `projects.deleted`** (`ws_core::ProjectDeleted`) in its transaction, with its id, and the social module removes its follows. Rejected: only for one that was public, because social also holds blocks of any id.
- **The owner or an admin changes the name and the description.** An admin already decides who belongs to the project and invites people under its name, and a change can be taken back. Rejected: the owner alone, as in an organisation, whose words everyone who is signed in reads once it is verified; and every contributor, who decides nothing for the project today.
- **A change names the words it replaces.** Of two people who change them at once, the second gets 409 `words_changed` and sees what stands before they replace it, and a repeat after a lost answer finds its own words and succeeds. Rejected: the last one wins, with which the first change is lost and nobody is told.
- **Nobody follows an owner whose account a moderator closed, for the owner of the platform to confirm.** A complaint can reverse a closing at any time, and an owner who comes back finds the project theirs. The cost: until then nobody hands it over or archives it, and with no admin nobody invites. Rejected: making the longest-serving admin the owner, as after a deletion, or letting an admin archive, neither of which a reversal could undo; and giving a contributor an admin's rights for that time, which nobody gave them.
- **An admin whose account is closed follows a deleted owner only when no other admin is there.** Rejected: the longest-serving admin whatever their account, which passes over people who could act; and archiving the project when every admin's account is closed, which is final.
- **No hand-over to an account the hub deleted or a moderator closed.** A closed account could not act as owner, and a deleted one is still on the list of members until the erasure ran; as owner it would leave the project to whichever admin served longest, or archived. Either gets the 404 of an account that is no member. Rejected: allowing it, as a promotion in an organisation, which can have a second owner, is allowed.
- **Archiving is final, and needs no admin's consent.** Rejected: a route back, until somebody needs one: it has to say who may take it when no owner remains.
- **Archiving removes the open invitations.** Nobody could accept them, and an accept answers as for a withdrawn one. Rejected: keeping them with a refusal of their own, which leaves a list of invitations that cannot be answered with yes.
- **Nobody is removed from an archived project.** Whoever could read it before still can. Rejected: removal by the owner, which takes the work from a person who has a part in it.
- **The owner of an archived project may leave it without a hand-over.** There is nothing left to run, and roles no longer change. Rejected: 409 `last_owner`, which would hold them there for good.
- **Archiving is `project_write`.** It ends what creating began. Rejected: `invitation_write`, whose budget is sized for a team of invitations.
- **Deletion removes the project when no member remains.** Rejected: archiving with no readers, which leaves a project nobody can see.
- **A project whose owner goes passes to its longest-serving admin, and never to a contributor.** An admin already runs the project. A contributor who became the owner would get rights nobody gave them. With no admin the project is archived. Rejected: closing the project, as an organisation with no admin closes, which takes the work of the members who remain.
- **Invitations have this module's own table and statements.** They follow the form of the organisations module's. Rejected: one crate for the invitations of both with the schema as a parameter, which needs SQL built at run time and ties two modules whose rules differ: a project has one owner and will have organisations as members.
- **One neutral answer for an account that cannot be invited.** An account that does not exist, a deleted one, the caller and an account with a block between it and the caller get the same 422 `cannot_invite_account`. The route checks the caller's right to send this invitation first, so nobody else can ask. Rejected: a code for each cause, which tells the inviter of a block.
- **100 open invitations per project,** the number an organisation has. Rejected: no limit, which lets one admin fill the table.
- **An invitation does not expire.** It stands until the person answers it or the project withdraws it, also when its inviter is gone. Rejected: an expiry date, which makes an admin invite again a person who was away.
- **A contributor gets 403 on the open invitations and on withdrawing.** They know that the project exists. Rejected: 404, which claims something they can see is false.
- **One shape for an invitation on every route.** The invited person also reads their own account id, and the project its own name. Rejected: a shape per reader, as the organisations module has, which adds types and tells nobody less.
- **Rate limit class `invitation_write`, shared with the organisations module.** One budget for one person's invitation writes. Rejected: a class of its own, which doubles what one account can send.
- **Rate limit class `project_write` with 10/600.** Same budget as `organisation_write`. A class of its own so creating projects does not stop the person from creating organisations. Rejected: sharing `organisation_write`, which ties two unrelated actions.
- **The name and description rules live in `ws_core::text`, shared with the organisations module.** One set of rules, one place to fix a defect. Each module maps the shared error to its own problem codes. Rejected: a copy per module, which means three places to fix one rule (profiles, organisations, projects).

## Not here yet

Bringing an archived project back; organisations as members; a notification of a removal; publishing; a picture, links or any public page; posts and stories in a project; following; support and a project's money; the phone app.
