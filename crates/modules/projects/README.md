# ws-projects

The projects module: projects and their members, in the Postgres schema `projects`. A project is work that people and organisations do together. A new project is private: only its members see its page, its members and its posts. Its owner can publish it, see "Going public". The module knows an account only by the `AccountId` of a signed request, or of the organisation that such a request names. It depends on no other module crate and reads no other module's tables. It asks the identity module whether an account was deleted through `AccountStanding` of ws-core, and the social module whether a block stands between two accounts through `BlockCheck`. `PlaceRecords` answers other modules. As `ws_core::ProjectPlaces` it says which invitations of an account are open, which projects it owns, which of its projects go public, and in which projects it may post: in any role, until the project is archived. As `ws_core::ProjectFounding` it makes the project that two accounts agreed on in the [collaborations module](../collaborations/README.md): private, with one of them as its owner and the other as an admin. As `ws_core::Pages` it says which projects are public, an archived one included, and who belongs to one. `MemberRecords` answers `ws_core::ProjectMembers`: who belongs to a project, since when, and who owns it, for the payments module that divides its money.

The crate docs (`cargo doc -p ws-projects --open`) hold the full rules. This file is the short version.

## Routes

Every route but the search is signed, and every answer carries `Cache-Control: no-store`. The account that acts or reads is the signer, or the organisation that the parameter `organisation` names, see "Organisations". "The caller" below is that account.

| Route | Does | Answers |
|---|---|---|
| `POST /projects` | The caller creates a project and becomes its owner. A retry with the same `creation_key` returns the existing one and compares nothing of the body: the answer shows the stored name, so it claims nothing false. A caller who is no longer a member gets 404, also when the project is gone | 201 created, 200 already exists, 400, 401, 404, 409, 410, 413 |
| `GET /projects/{id}` | One project the caller is a member of, or one that is public | 200, 400, 401, 404, 410, 413 |
| `PUT /projects/{id}` | The owner or an admin changes the name, the description and the links | 200, 400, 401, 403, 404, 409, 410, 413 |
| `GET /projects` | The projects the caller is a member of, newest membership first, in pages | 200, 400, 401, 404, 410, 413 |
| `GET /projects/search` | The public projects whose name matches, in pages, for anyone with a reading pass, see "Search" | 200, 400, 401 |
| `GET /projects/{id}/members` | The members of the project with their roles, for any member, and for everyone once it is public and no moderator removed its page, newest first, in pages. Who is no member is not shown an account that is deleted or closed, so a page can be short before the last one | 200, 400, 401, 404, 410, 413 |
| `POST /projects/{id}/invitations` | The owner or an admin invites a person or an organisation as contributor or admin. A repeat while the invitation is open returns it unchanged | 201 created, 200 already open, 400, 401, 403, 404, 409, 410, 413, 422 |
| `GET /projects/{id}/invitations` | The open invitations of the project (admin or owner), newest first, in pages | 200, 400, 401, 403, 404, 410, 413 |
| `DELETE /projects/{id}/invitations/{invitation_id}` | The invited person declines, or the owner or an admin withdraws. A caller who is not a member always gets 204, a contributor 403 | 204, 400, 401, 403, 404, 410, 413 |
| `POST /projects/{id}/invitations/{invitation_id}/accept` | The caller accepts an invitation and becomes a member. A repeat answers with the membership | 200, 400, 401, 404, 409, 410, 413 |
| `GET /projects/invitations` | The caller's own open invitations, newest first, in pages. Leaves out those with a block between the caller and the inviter before it chooses the page, so neither a short page nor a cursor tells of one | 200, 400, 401, 404, 410, 413 |
| `PUT /projects/{id}/members/{account}` | The owner or an admin sets a member's role, or a member lowers their own. The owner hands the project over by setting another member's role to `owner`, and becomes an admin. Setting the role a member already has returns the membership unchanged | 200, 400, 401, 403, 404, 409, 410, 413, 422 |
| `DELETE /projects/{id}/members/{account}` | The owner or an admin removes a member. A caller who is not a member always gets 204, a contributor 403 | 204, 400, 401, 403, 404, 409, 410, 413 |
| `POST /projects/{id}/leave` | The caller ends their own membership. A caller who is not a member gets 204 | 204, 400, 401, 403, 404, 409, 410, 413 |
| `POST /projects/{id}/archive` | The owner archives the project for good. A repeat gets 204 | 204, 400, 401, 403, 404, 409, 410, 413 |
| `PUT /projects/{id}/publication` | The owner announces that the project goes public in 7 days. A repeat changes nothing, and once the project is archived it is 409 `project_archived` | 200, 400, 401, 403, 404, 409, 410, 413 |
| `DELETE /projects/{id}/publication` | The owner calls that off. A repeat changes nothing, and once the project is public it is 409 `project_public` | 200, 400, 401, 403, 404, 409, 410, 413 |

Rate limit classes of `ws-api`: `POST /projects` is `project_write` (a write to the caller's own records, 10 per account per 10 minutes, a class of its own so creating projects does not stop the person from creating organisations or editing their profile), and so are `PUT /projects/{id}`, `POST /projects/{id}/archive` and both routes of `/projects/{id}/publication`. Inviting, accepting, declining or withdrawing, setting a role, removing a member and leaving are `invitation_write` (60 per account per 10 minutes). The search is `profile_search`, one budget with the searches for people and organisations, since the app asks all of them at once. The other reads are `account_read` (cheap reads of one's own records). See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers and the reasons.

Bodies:

- `POST /projects`: `{"name": "...", "description": "...", "creation_key": "<32 hex digits>"}`. A 201 also has `Location: /projects/{id}`.
- `GET /projects/{id}`: `{"id": "<32 hex digits>", "name": "...", "description": "...", "links": ["https://example.org/"], "created_at": <epoch>, "is_private": true, "public_at": <epoch>|null, "archived_at": <epoch>|null, "role": "owner", "owner": {"account": "<32 hex digits>", "kind": "person"|"organisation"}|null}`. `picture`, the content id of its picture in the [media module](../media/README.md#pictures-of-pages), is there and in the search if the page has one. `public_at` is when the project went or goes public. Without `role` for a caller who is not a member. `owner` is null for an archived project whose owner left, and for a caller who is not a member while the owner's account is deleted or closed. Both routes of `/projects/{id}/publication` take no body and answer the same. `links` is absent when there are none.
- `PUT /projects/{id}`: `{"name": "...", "description": "...", "links": ["https://example.org/"], "replaces": {"name": "...", "description": "...", "links": []}}`, the new words by the rules of a new project, and those the caller read. If neither stand, 409 `words_changed`. The links follow the [rule of a profile](../profiles/README.md#fields), or 400 `invalid_links`. Without `links` they stay as they are, and in `replaces` they are then not compared, so a client that knows none removes none. Answers as `GET /projects/{id}`.
- `GET /projects`: `{"projects": [{"id": "...", "name": "...", "archived_at": <epoch>|null, "role": "..."}], "next_cursor": "..."|null}`.
- `GET /projects/search?q=<query>`: `{"projects": [{"id": "...", "name": "...", "description": "..."}], "next_cursor": "..."|null}`, with `sort=newest` (the default) or `sort=oldest`, and `cursor` and `limit` as below.
- `POST /projects/{id}/invitations`: `{"account": "<32 hex digits>", "role": "contributor"|"admin"}`. Answers an invitation: `{"id", "project", "name", "account", "kind", "role", "invited_by"|null, "invited_at", "public_at"|null}`, where `kind` says whether the account is a `person` or an `organisation`. A 201 also has its path in `Location`.
- `GET /projects/{id}/invitations` and `GET /projects/invitations`: `{"invitations": [<an invitation>], "next_cursor": "..."|null}`.
- `POST /projects/{id}/invitations/{invitation_id}/accept`: no body. Answers `{"project", "name", "role", "joined_at"}`.
- `GET /projects/{id}/members`: `{"members": [{"account", "kind", "role", "joined_at"}], "next_cursor": "..."|null}`.
- `PUT /projects/{id}/members/{account}`: `{"role": "contributor"|"admin"|"owner"}`. Answers `{"account", "kind", "role", "joined_at"}`.
- `DELETE /projects/{id}/members/{account}`, `POST /projects/{id}/leave` and `POST /projects/{id}/archive`: no body in either direction.

Every list takes a `cursor` and a `limit` of 1 to 100, 50 by default.

A `GET` with a body is refused (413). A deleted account gets 410 `account_deleted` on every signed route.

The codes of these routes: `forbidden` (403, the caller's role does not allow this), `device_too_new` and `projects_closed` (403, see "Going public"), `invitation_not_found` and `organisation_not_found` (404), `already_a_member`, `invitation_limit_reached`, `last_owner`, `project_archived`, `part_open`, `project_public` and `page_not_public` (409), `invalid_role` and `cannot_invite_account` (422). `src/error.rs` lists every code.

## Who sees what

A member sees the projects it belongs to, and everyone with an account one that is public and whose page no moderator removed. For anyone else, and for an id that does not exist, the same 404 with the same body and headers, so the route tells nobody whether a project exists. No count of members anywhere.

Every member sees the members. Only the owner and admins see the open invitations. An invited person sees their invitation, with the project's name and id, the role, who invited and when the project goes public, and nothing else of the project until they accept. Someone who is neither gets from every route the answer a project that does not exist gives, and never waits for a project's lock, which would tell of it by a late answer.

## Roles

Stored as an integer: 0 = contributor, 1 = admin, 2 = owner. Each includes the rights of the roles below it. Creating a project gives `owner`, and an invitation gives `contributor` or `admin`. The owner and admins change the name, the description and the links, invite with either, set either on every member but the owner, other admins included, and remove every member but the owner. A member may lower their own role. The owner neither steps down, is removed nor leaves until they made another member the owner; they are an admin from then on, and may leave.

## Organisations

An organisation owns and joins projects as a person does. It has no key that signs requests, so a person acts for it: a request of an owner or admin of the organisation names it in the parameter `organisation`, which every signed route takes. The hub asks for that role in the transaction of the act, under the lock of the organisation's row. To everyone else, its editors and members included, the parameter answers 404 `organisation_not_found`. A suspended person acts for no organisation.

- It creates and joins a project, and gets one handed over, while its page is public (409 `page_not_public`, and 422 `cannot_invite_account` for who invites it). One whose page goes down later stays, and keeps its role.
- A block between the organisation and the other account counts, and not one of the person who acts.
- What asks for a device that is not new asks it of the person who acts.
- It reads its project through the same parameter. Without it, its owners and admins are no members of the project, except that they [read its posts and answer them in their own name](../posts/README.md#where-a-post-shows).
- The hub does not record who acted. `invited_by` names the organisation.

## Going public

The owner announces it, and 7 days later the project is public, for good, archived or not. From then on everyone with an account reads its page and who its members are, with their roles, and can follow it. No member of a public project can be left out of the list, so whoever does not want to be named there leaves before. Their posts then show nowhere until they say so, and those of whoever is a member on that day go public with the project: the end of a membership tells the posts module (`PublishedPosts::author_left`). The announcement publishes `projects.announced` for each member, and for whoever joins later, and the notifications module tells them. The owner is told as well, whose stolen phone may have announced it. The owner may call it off until the project is public, also while their account is suspended. Archiving calls it off too.

A moderator's decision can remove the page of a public project. Until every such decision is reversed, only members read the page and the list of members, nobody new follows the project, and to everyone else it answers as an unknown id. As `ws_core::PublishedPages`, `PlaceRecords` withholds and restores the page for the moderation module, and names its owner. Who followed it still does once it is back. A member reads the case ids in `removed_by_cases` meanwhile, and `is_private` is true. The owner and admins can still invite, and the invitation shows the name a moderator removed; the app opens projects only once that is decided (step 16 of [decision 0007](../../../docs/decisions/0007-organisation-voice.md)).

No hub publishes a project before step 16 of [decision 0007](../../../docs/decisions/0007-organisation-voice.md): without `ws_core::ProjectsOpen` in its state, the `PUT` refuses everybody with 403 `projects_closed`.

A device that signed in less than 14 days ago announces nothing, archives no project and hands none over, and the owner leaves an archived one from no such device: 403 `device_too_new`, from the identity module. It can call off.

## Archiving

The owner archives a project, and so does the deletion of the owner's account when no admin is there to follow. Whoever could read the project still can. It takes no invitation, no removal and no change of roles or of its name, description and links: these answer 409 `project_archived` to a member. Its open invitations go. Every member may leave, the owner too, and the last one takes the project with them. No route brings an archived project back. A project that is not archived always has an owner.

While a part of the collaboration that made the project is open, nobody archives it, and the two sides neither leave nor are removed: 409 `part_open`. The [collaborations module](../collaborations/README.md) knows which part is open (`ws_core::CollaborationDrafts`). Everybody else comes and goes as before.

## Search

A project that everyone who is signed in can read is found by its name: every word of the query starts a word of the name, without regard to case. A mark such as a full stop or a hyphen separates words, and a word of one character matches only a whole word. The person chooses the order: by when the project went public, the newest first, or the oldest first. No answer says how many match.

No text is refused. The first 8 words of the first 100 characters count, and a text without a word finds nothing. The words of each name are a column that Postgres makes from the name, with an index. The search reads every project whose name matches and sorts them, so its work grows with those and not with all projects.

## Storage

Four tables in the `projects` schema: `projects` with the id, name, description, links, creation time, when it goes or went public and when it was archived (both nullable), the words of the name for the search, and the cases whose decisions remove its page; `creation_keys` with the account, the client key and the project it made, keyed by `(account, client_key)`; `members` with the project, `member_kind` (0 person, 1 organisation), `member` (the id), role and join time, keyed by `(project, member_kind, member)`; and `invitations` with the id, project, invited account and its kind, role, inviter (nullable) and creation time, unique on `(project, account)`. A partial unique index on `members (project) WHERE role = 2` enforces one owner per project.

Locks are taken in this order: account standings (shared), the row of the organisation that acts (shared), project rows (`FOR UPDATE` to set the name, the description and the links, to invite, to change or end a membership, to announce, to call off, to archive and to erase, `FOR SHARE` to accept, and for a caller of `may_post` or `lock_public`), invitation rows. A write reads the caller's role after it holds the project's lock, but for a withdrawal of an invitation, which takes no project lock: one that crosses with the caller's demotion counts as made before it. An erasure takes project rows in ascending id order, so two never deadlock.

## Deleted accounts

When an account is deleted, or an organisation closes, its memberships go. When the owner goes and others remain, the longest-serving admin becomes the owner in the same transaction, even above the 25 projects an account may own to create another; a person whose account a moderator closed and an organisation whose page is not public follow only when no other admin is there. With no admin the project is archived. In a project that is archived already nobody follows the owner. A project with no member left goes.

Then the invitations the account received go, and `invited_by` becomes null on those it sent: they belong to the project and stand. An invitation answers `invited_by: null` from the moment the hub deletes the inviter's account.

## Closed accounts

An owner whose account a moderator closed stays the owner, and can act for the project again once a complaint reverses that. Until then the admins go on: they change the name and the description, invite, set roles and remove members. What a reversal could not undo waits: handing over, publishing and archiving. An announcement goes on, and nobody else calls it off. In a project with no admin the contributors read on and may leave. A member whose account is closed may leave too, since their name shows in a public project again once a complaint opens the account. If the closed account is deleted, the project passes on as above.

## Export

The `projects` section of the account export lists the account's memberships: the project's id, name and the role; and the open invitations it received: the invitation's id, the project's id and name, the role, who invited or null, and when. It leaves out the invitations that the account's own list leaves out: beside that list they would tell of a block.

## Decisions

- **The creation key is the caller and 16 client bytes.** Same as the organisations module, for the same reasons. Rejected: a server-drawn key in a reservation step, which adds a round trip.
- **A repeat with the same key and another body answers 200 with the stored project and compares nothing.** The answer shows the stored name, so it claims nothing false. Rejected: a 409 for a body that differs, which needs the body's digest stored for a case only a broken client reaches.
- **An account creates no project while it owns 25 or more.** A person may run more projects than organisations (which allows 10): a photographer, a musician or a studio may have many at once. 25 is generous without being unbounded. Rejected: 10, which is too low for a person with many small projects; no limit, which lets one account fill the database. The limit does not count for a project made by a collaboration, which is made whatever its owner owns already. When that account next creates one itself, it is among the 25. Rejected: refusing it, so that the second signature under terms would fail because of what the other side owns elsewhere.
- **The search is unsigned and needs a reading pass.** The hub does not learn who searched, and a visitor finds no more than they can open. Rejected: signing it, which would link a person to what they look for; answering without a pass, which would list pages to people who may not read them.
- **A search does not look into the description.** The answer shows it, so a person can tell two projects of one name apart. Rejected: matching it, with which a project is found by the name of somebody it only mentions.
- **Roles are integers.** 0 = contributor, 1 = admin, 2 = owner. Three roles, not four: a project has no editor role because the plan names only contributor, admin and owner. Each includes the rights below. Rejected: the organisations module's four roles, which include editor; a text column, same reasons as the organisations module.
- **One owner enforced by a partial unique index.** `CREATE UNIQUE INDEX ... ON members (project) WHERE role = 2` lets the database refuse a second owner, cheaply and without application code. Rejected: a check constraint, which cannot express "at most one row with this value"; application-only enforcement, which a concurrent insert can defeat.
- **One time says whether a project is public, another whether it is archived.** `public_at` lies ahead while a project is announced, and nothing has to run when it comes. An archived project keeps who could read it before. Rejected: a flag that a worker sets, which is late whenever the worker is; and one state for private, public and archived, which would lose whether an archived project was public.
- **Members have 7 days before a project is public, for the owner of the platform to confirm.** The plan names everyone in a public project, so the choice a member has is to leave, and they need to hear of it in time. Rejected: publishing at once and telling them afterwards, when their name was out; and asking each to agree, with which one who does not answer holds up the others.
- **Only the owner calls it off, and from any device.** A device is new for longer than the notice runs, so an owner who lost their phone could not stop what its thief announced. Whoever calls off without right costs the project a new announcement. Rejected: asking for a device that is not new, as an announcement does; any admin, who could hold up the owner for ever; and any member, which is asking each to agree.
- **A member's kind is stored with the membership and the invitation.** It never changes, and the app needs it to show a name. No query looks for a member by it, because no two accounts share an id. Rejected: asking the organisations module at each read.
- **Owners and admins of an organisation act for it in a project,** as the plan says, also where the project's owner decides. Rejected: only the organisation's owners, who would then invite and detach themselves; and its editors, who publish and manage nothing.
- **A request names the organisation it acts for.** Rejected: letting an owner or admin act wherever their organisation is a member, with which somebody who belongs to a project twice does not know in which name they act.
- **An organisation whose page is not public neither creates, joins nor gets a project.** The plan asks for the verification. One that loses it later keeps its place, since the website may be back tomorrow. Rejected: taking it out, which would hand its projects over for an outage.
- **The owner hands the project over through the role route.** One statement of the caller's intent, one transaction: the new owner's role and the old owner's go together, so the project has one owner before and after. The repeat after a lost answer comes from an admin and finds the role set. Rejected: a route of its own, a second way to write a role.
- **A device that signed in less than 14 days ago hands no project over** (403 `device_too_new`, from the identity module), and archives and publishes none. Rejected: letting it, with which whoever stole the recovery phrase takes, ends or shows every project for good.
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
- **Archiving and publishing are `project_write`.** They decide about the project as a whole, as creating does. Rejected: `invitation_write`, whose budget is sized for a team of invitations.
- **Deletion removes the project when no member remains.** Rejected: archiving with no readers, which leaves a project nobody can see.
- **A project whose owner goes passes to its longest-serving admin, and never to a contributor.** An admin already runs the project. A contributor who became the owner would get rights nobody gave them. With no admin the project is archived. Rejected: closing the project, as an organisation with no admin closes, which takes the work of the members who remain.
- **Invitations have this module's own table and statements.** They follow the form of the organisations module's. Rejected: one crate for the invitations of both with the schema as a parameter, which needs SQL built at run time and ties two modules whose rules differ: a project has one owner and has organisations as members.
- **One neutral answer for an account that cannot be invited.** An account that does not exist, a deleted one, the caller, an account with a block between it and the caller, and an organisation whose page is not public get the same 422 `cannot_invite_account`. The route checks the caller's right to send this invitation first, so nobody else can ask. Rejected: a code for each cause, which tells the inviter of a block.
- **100 open invitations per project,** the number an organisation has. Rejected: no limit, which lets one admin fill the table.
- **An invitation does not expire.** It stands until the person answers it or the project withdraws it, also when its inviter is gone. Rejected: an expiry date, which makes an admin invite again a person who was away.
- **A contributor gets 403 on the open invitations and on withdrawing.** They know that the project exists. Rejected: 404, which claims something they can see is false.
- **One shape for an invitation on every route.** The invited person also reads their own account id, and the project its own name. Rejected: a shape per reader, as the organisations module has, which adds types and tells nobody less.
- **Rate limit class `invitation_write`, shared with the organisations module.** One budget for one person's invitation writes. Rejected: a class of its own, which doubles what one account can send.
- **Rate limit class `project_write` with 10/600.** Same budget as `organisation_write`. A class of its own so creating projects does not stop the person from creating organisations. Rejected: sharing `organisation_write`, which ties two unrelated actions.
- **The name and description rules live in `ws_core::text`, shared with the organisations module.** One set of rules, one place to fix a defect. Each module maps the shared error to its own problem codes. Rejected: a copy per module, which means three places to fix one rule (profiles, organisations, projects).

## Not here yet

Bringing an archived project back; naming other members of an organisation to act for it in a project; a notification of a removal; a picture and links; the phone app. Support to a project and how its money is divided are in the [payments module](../payments/README.md).
