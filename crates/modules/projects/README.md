# ws-projects

The projects module: projects and their members, in the Postgres schema `projects`. A project is work that people and organisations do together. A new project is private: only its members see its page, its members and its posts. The module knows an account only by the `AccountId` of a signed request. It depends on no other module crate and reads no other module's tables. It asks the identity module whether an account was deleted through `AccountStanding` of ws-core.

The crate docs (`cargo doc -p ws-projects --open`) hold the full rules. This file is the short version.

## Routes

Every route is signed. The account that acts or reads is always the signer, and every answer carries `Cache-Control: no-store`.

| Route | Does | Answers |
|---|---|---|
| `POST /projects` | The caller creates a project and becomes its owner. A retry with the same `creation_key` returns the existing one and compares nothing of the body: the answer shows the stored name, so it claims nothing false | 201 created, 200 already exists, 400, 401, 409, 410, 413 |
| `GET /projects/{id}` | One project the caller is a member of | 200, 400, 401, 404, 410, 413 |
| `GET /projects` | The projects the caller is a member of, newest membership first, in pages | 200, 400, 401, 410, 413 |

Rate limit classes of `ws-api`: `POST` is `project_write` (a write to the caller's own records, 10 per account per 10 minutes, a class of its own so creating projects does not stop the person from creating organisations or editing their profile). The two reads are `account_read` (cheap reads of one's own records). See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers and the reasons.

Bodies:

- `POST /projects`: `{"name": "...", "description": "...", "creation_key": "<32 hex digits>"}`. A 201 also has `Location: /projects/{id}`.
- `GET /projects/{id}`: `{"id": "<32 hex digits>", "name": "...", "description": "...", "created_at": <epoch>, "is_private": true, "role": "owner"}`.
- `GET /projects`: `{"projects": [{"id": "...", "name": "...", "role": "..."}], "next_cursor": "..."|null}`. Pages take a `cursor` and a `limit` of 1 to 100, 50 by default.

A retry with the same `creation_key` and a different name or description answers 200 with the stored project and compares nothing.

A `GET` with a body is refused (413). A deleted account gets 410 `account_deleted` on every route.

## Who sees what

A member sees the projects it belongs to. For anyone else, and for an id that does not exist, the same 404 with the same body and headers, so the route tells nobody whether a project exists. No count of members anywhere.

## Roles

Stored as an integer: 0 = contributor, 1 = admin, 2 = owner. Each includes the rights of the roles below it. Only `owner` is written today.

## Storage

Three tables in the `projects` schema: `projects` with the id, name, description, `is_private` flag and creation time; `creation_keys` with the account, the client key and the project it made, keyed by `(account, client_key)`; and `members` with the project, `member_kind` (0 person, 1 organisation), `member` (the id), role and join time, keyed by `(project, member_kind, member)`. Only persons are written today. A partial unique index on `members (project) WHERE role = 2` enforces one owner per project. The `is_private` boolean defaults to true; publishing later sets it to false. Archiving will add its own column (when it was archived), because an archived project keeps who could read it before: a public project that is archived stays readable by anyone who could read it when public.

## Deleted accounts

When an account is deleted, its memberships go. Today the owner is the only member, so the project's rows go with it. The later step changes one place in `store::erase`: check for owners, then promote the longest-serving admin, then archive the project if no admin remains.

## Export

The `projects` section of the account export lists the account's memberships: the project's id, name and the role.

## Decisions

- **The creation key is the caller and 16 client bytes.** Same as the organisations module, for the same reasons. Rejected: a server-drawn key in a reservation step, which adds a round trip.
- **A repeat with the same key and another body answers 200 with the stored project and compares nothing.** The answer shows the stored name, so it claims nothing false. Rejected: a 409 for a body that differs, which needs the body's digest stored for a case only a broken client reaches.
- **An account creates no project while it owns 25 or more.** A person may run more projects than organisations (which allows 10): a photographer, a musician or a studio may have many at once. 25 is generous without being unbounded. Rejected: 10, which is too low for a person with many small projects; no limit, which lets one account fill the database.
- **Roles are integers.** 0 = contributor, 1 = admin, 2 = owner. Three roles, not four: a project has no editor role because the plan names only contributor, admin and owner. Each includes the rights below. Rejected: the organisations module's four roles, which include editor; a text column, same reasons as the organisations module.
- **One owner enforced by a partial unique index.** `CREATE UNIQUE INDEX ... ON members (project) WHERE role = 2` lets the database refuse a second owner, cheaply and without application code. Rejected: a check constraint, which cannot express "at most one row with this value"; application-only enforcement, which a concurrent insert can defeat.
- **Private as a boolean column, archiving as a separate column.** `is_private` defaults to true; publishing sets it to false. Archiving will add its own column (when it was archived), because an archived project keeps who could read it before. Rejected: one state column for private, public and archived, which would lose whether an archived project was public.
- **`member_kind` distinguishes persons and organisations now.** The column is `member_kind smallint NOT NULL DEFAULT 0 CHECK (member_kind IN (0, 1))`, with the primary key `(project, member_kind, member)`. Every query and the erasure of an account filter `member_kind = 0`. Only persons are written today. Rejected: adding the column with organisations as members, which rebuilds the primary key of a table with rows.
- **Deletion removes the project when no member remains.** Today the owner is the only member. The later step adds the promotion and archiving rule, in one place in `store::erase`. Rejected: archiving with no readers, which leaves a project nobody can see.
- **Rate limit class `project_write` with 10/600.** Same budget as `organisation_write`. A class of its own so creating projects does not stop the person from creating organisations. Rejected: sharing `organisation_write`, which ties two unrelated actions.
- **The name and description rules live in `ws_core::text`, shared with the organisations module.** One set of rules, one place to fix a defect. Each module maps the shared error to its own problem codes. Rejected: a copy per module, which means three places to fix one rule (profiles, organisations, projects).
- **The crate is in `HOSTILE_CRATES`.** Signed requests come from anyone on the internet, and the module parses the body, the query, the path and the text itself. Rejected: leaving it out, which lets a panic or wrap-around on bytes from strangers pass unnoticed.

## Tests

One test file in `tests/projects.rs` with one test per behaviour: creating makes the owner; a repeat makes no second (with created_at on both); the owner reads the project (200 with id, name, description, created_at, is_private, role, Cache-Control), a non-member and a missing id get the same 404; the list holds exactly the caller's; the ownership limit, and a repeat at the limit answers the stored project; deletion of the owner removes the project, creation keys are gone even when another member keeps a project alive, and the deleted account gets 410 on each route; the export; a GET with a body is refused.

## Not here yet

Invitations and accepting, for people and for organisations; changing roles and handing over ownership; publishing and archiving; editing the name and description; a picture, links or any public page; posts and stories in a project; following; support and a project's money; the phone app.
