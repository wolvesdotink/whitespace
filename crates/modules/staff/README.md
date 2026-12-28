# ws-staff

The staff module: the people who run the platform, their staff keys and their roles, in the Postgres schema `staff`, and the check of staff requests. It builds the first two steps of "Staff and roles" in [docs/PLAN.md](../../../docs/PLAN.md): a request signed by a current staff key reaches a route that requires a permission, and the route learns who signed; owners enrol staff, give and take roles and revoke, and every such change is in the staff log.

It depends on no other module crate and reads no other module's tables. A route of any module requires a staff request with `ws_core::StaffRequest<R>`, where `R` names the permission (`ws_core::require::Moderate`, or `require::AnyStaff` for any staff member), and writes a staff action to the log with `ws_core::StaffLog`, on the transaction of its change, with the `StaffCaller` its request verified as the actor. The hub puts this module's `StaffVerifier` and `Log` into the app state. The service `ws-ops` puts in the verifier and the log, for the hub's audience, against the same database, so a request is accepted once at one of the two; the hub keeps no route under `/ops/`, which is reserved for it ([bins/ws-ops/README.md](../../../bins/ws-ops/README.md)).

## What it stores

- **Members**: a staff id of 16 random bytes, when the member was enrolled and, once revoked, when.
- **Roles**: which roles each member holds.
- **Staff keys**: ML-DSA-65 verifying keys in the encoding of an account's device key, each of one member, with when it was enrolled and, once revoked, when. No row is ever deleted, so a revoked key is never enrolled again.
- **Replay records and a replay clock** for staff requests, as section 11 of [the identity protocol](../../../docs/protocol/identity.md) asks, apart from those of account keys.
- **The staff log**: one entry per change of staff, described below.

No personal data of staff is stored: a member is a staff id, and the name an owner knows them by stays outside the hub.

Staff are not accounts. Nothing here is part of an account, so there is no account export or account deletion for staff; a member leaves by revocation. Nothing here records who viewed what.

## Roles

A role is a named set of permissions. `Role::permissions` in `src/lib.rs` is the one place that maps them, and `ws_core::Permission` is the one vocabulary of permissions, which later changes extend as routes need them.

| Role | Permissions |
|---|---|
| owner | every permission |
| moderator | `moderate` |
| operator | `operate_infrastructure` |
| finance | `enter_costs` |
| auditor | `read_staff_log` |
| curator | `curate` |

`manage_staff` belongs to owners alone. `read_staff_log` also reads the transparency numbers of any year.

## Routes

| Route | Requires | Does | Answers |
|---|---|---|---|
| `GET /staff/me` | any staff | The signer's staff id, roles and permissions | 200, 401 |
| `GET /staff/reading-pass` | `moderate` | The [reading pass](../identity/README.md#who-may-read-what-an-account-publishes): a moderator reads the post of a case through the public route, and staff have no account that could fetch one | 200, 401, 403 |
| `GET /staff/members` | `manage_staff` | Every member, revoked ones too, with roles, keys, and when each was enrolled and revoked | 200, 401, 403 |
| `POST /staff/members` | `manage_staff` | Enrols a member with one staff key and roles; a current key enrolled again answers its member | 200, 400, 401, 403, 409 |
| `PUT /staff/members/{staff}/roles` | `manage_staff` | Gives a member exactly these roles | 204, 400, 401, 403, 404, 409 |
| `POST /staff/members/{staff}/keys` | `manage_staff` | Adds a staff key to a member: a second device, or a replacement | 200, 400, 401, 403, 404, 409 |
| `DELETE /staff/members/{staff}` | `manage_staff` | Revokes a member with all their keys | 204, 400, 401, 403, 404, 409 |
| `DELETE /staff/keys/{key_id}` | `manage_staff` | Revokes a staff key | 204, 400, 401, 403, 404, 409 |
| `GET /staff/log` | `read_staff_log` | Up to 100 entries of the staff log before `before`, newest first, with the head hash | 200, 400, 401, 403 |

[Staff requests](../../../docs/protocol/staff.md), section 5, gives the bodies. A change sent again with nothing changed in between answers the same and changes nothing. A role change or a revocation takes effect for the next request the member signs, ordered against its acceptance as section 3 of that document says.

Rate limit class of `ws-api`: `staff`. Staff are not accounts, so the budget is spent against the client address alone, before the signature is checked; see "Rate limits" in the [root README](../../../README.md#rate-limits).

Body of a 200 for the first owner:

```json
{"staff": "5f0c9a3e8d7b41c2a6e0f1d2c3b4a596",
 "roles": ["owner"],
 "permissions": ["manage_staff", "moderate", "operate_infrastructure", "enter_costs", "read_staff_log", "curate"]}
```

Refusals are problem details with a `code`, as section 4 of [staff requests](../../../docs/protocol/staff.md) lists them: 401 `not_staff`, `not_yet_valid`, `expired` or `replayed`, 403 `missing_permission`, and on the routes that change staff 400 `malformed`, 404 `not_found`, and 409 `key_unavailable` (the key belongs to another member or was revoked), `member_revoked` or `last_owner`.

## The staff log

Each change of staff writes one entry in the transaction of the change: its `seq`, counted from 1; `at`, the staff clock in seconds; `actor`, the staff id of who acted, or none for the hub enrolling the first owner from its setting; `action`, one of `ws_core::StaffAction` (`enrol_first_owner`, `enrol_member`, `add_key`, `set_roles`, `revoke_key`, `revoke_member`, `case_read`, which the moderation module writes when a moderator opens a case or reads the comment a case names, and asks for again to say who else has the case open (`StaffLog::last_by_other`) and who can decide a complaint in the reader's place (`StaffLog::others_with`), `case_decide`, when a moderator decides one, `media_delist`, when that decision delists the post's media, `account_suspend`, when it suspends the content's author, naming the case, `reports_set_aside`, when it sets the reports of a reporter aside, naming the case, `suspension_end`, when a moderator ends that suspension early, naming the case, `decision_take_back`, when a member takes the decision of a case back without a complaint, naming the case, `account_close`, when it closes the author's account after an earlier suspension, `account_close_grave`, when it closes it because the content is so grave that no warning is due, both naming the case, `handle_remove`, `display_name_remove`, `bio_remove`, `goal_remove`, `links_remove`, `title_remove`, `legal_notice_remove` and `picture_remove`, when it withholds that field of a profile, the last also the picture of another page, naming the case, `complaint_decide`, when a moderator decides a complaint against a case's decision, naming the case, `server_reboot`, which `ws-ops` writes before it asks the provider to reboot a server, and `costs_enter`, which the costs module writes when a member with `enter_costs` enters cost entries through the hub's route, with one zero byte as its resource, and `account_export` and `account_delete`, which `ws-api` writes when the operator exports or deletes an account on the server, `kept_export` and `kept_extend`, which it writes when an owner hands out there what a removal of terrorist content keeps, or keeps it longer, naming the case, `payment_refund`, `refund_settle`, `transfer_send`, `transfer_reverse`, `transfers_suspend`, `transfers_resume` and `payment_close`, which the payments module writes with the action on a payment, before it asks the provider, `books_read`, which it writes when a member with `enter_costs` reads the accounts of a month, `objection_read`, which the collaborations module writes when a member with `enter_costs` opens an objection to a paid part, and `objection_decide`, when one decides it, both naming the objection, `order_enter`, which the moderation module writes when a moderator enters an order of an authority, `order_answer`, when one says that the authority has the answer or that no authority ordered it, `order_silence`, when one changes until when the authority forbids to tell the person, `order_end`, when one says that it no longer holds, `crime_report`, when a moderator notes that they reported a case to the police, `information_enter`, `information_answer`, `information_silence` and `information_tell`, when an owner enters an order for information about a person, closes it, changes until when nobody may tell the person, or tells them, `transparency_publish`, which the moderation module writes when an owner publishes the transparency numbers of a year, `match_tell`, when an owner lets the author read the removal of a known picture, naming the case, and `match_view`, each time a moderator asks to see a picture that a list knows, naming the case, and `collection_open`, `collection_edit`, `collection_order`, `collection_close`, `collection_add` and `collection_take`, when a curator changes a collection of posts, the last two naming the post too); and `resource`, the staff id, key id, case id, order id, account id, payment id, objection id, the provider's id of a server as 8 bytes big endian, a year as its four digits two to a byte, a month as its six, a collection id, for a post in a collection both ids as 49 bytes, or one zero byte for `costs_enter`, it was done to. An entry holds no content and no key material. The log records changes, and reads where a module asks for an entry (a moderator's read of a case, of its comment or of a known picture, a read of an objection, and one of the accounts of a month), not attempts: a retry that changes nothing and a refused request write no entry. Four entries are written before what they record is known to succeed. `account_export` and `kept_export` commit before the file is written, and stay when the export fails. `server_reboot` records that `ws-ops` asked the provider, commits before the provider is asked, and stays when the provider refuses or does not answer. The `case_read` of a read of a case's comment commits before the hub asks its key directory, and stays when the directory then cannot answer and the moderator gets no comment.

Each entry also holds `previous`, the hash of the entry before it (32 zero bytes for the first), and `hash`, BLAKE3 over this encoding:

```text
"whitespace/staff/v1/log-entry" || seq (8 bytes, big endian) || at (8 bytes, big endian)
  || previous (32 bytes) || 0x00, or 0x01 || actor (16 bytes)
  || len(action) (1 byte) || action (ASCII) || len(resource) (1 byte) || resource
```

`check_log` reads the log from the first entry and answers the head hash, or the first entry whose seq does not follow, whose previous is not the hash before it, or whose hash is not that of its fields. An entry rewritten together with its hash shows as the entry after it, whose previous no longer fits; a deletion of the newest entries leaves an intact chain and shows only against a head kept from before. No route changes or deletes an entry, and a trigger refuses every update, delete and truncate of the table.

## Decisions

- **A context of its own for staff signatures.** A staff request uses the canonical form and header of an account's request, signed under `whitespace/staff/v1/api-request`. The two are kept apart by what is signed, so a signature of one domain never verifies in the other, also for a key held in both tables. Rejected: a second canonical form with its own magic, which a client would have to build twice for no gain over the context; telling them apart only by the table that holds the key, which fails as soon as one key sits in both.
- **One refusal before the signature verifies.** An unknown, revoked or account key, a revoked member, a malformed header and a signature that does not verify all get `not_staff`, so the answer tells nobody which keys are staff keys. Only the holder of a current staff key gets `expired`, `replayed` or `missing_permission`. Rejected: the codes of the identity protocol, which tell an unknown key (`wrong_signer`) from a known one (`bad_signature`). The time the answer takes still differs: an unknown key costs a database read, a known one an ML-DSA verification as well. Telling by time needs the key id of a staff key, which no answer shows.
- **The first owner from a setting, applied while the hub has no staff.** `WS_STAFF_FIRST_OWNER_KEY` names the first owner's public key. At start the hub enrols it as an owner if no staff member exists, finds it and changes nothing if it is enrolled already, and enrols nobody once any staff member exists. So the setting cannot later make a new owner, and changing or removing it changes nothing. On every start while the key is a staff key, also once it is revoked, it logs that key's staff id, which the owner needs to sign. Setting it takes access to the hub's settings, which only owners hold, and the key is public, so it is no secret to keep. Rejected: a command of the hub binary, which needs the same access and a second way to start; a setting that enrols its key whenever the hub starts, which would let whoever controls the settings add an owner at any time.
- **A current owner always remains.** A current owner is a member who is not revoked, holds the owner role and has a key that is not revoked. Every change checks, in its own transaction, that one remains, and is refused with `last_owner` otherwise: revoking the last owner, their last key, or taking their role. So no route can leave the platform without an owner, and no database write is needed to undo a revocation. The way back from a lost device is another owner, or a second key of the same owner, adding a key. Only an owner who loses their only key while no other owner has one still needs database access, which the plan gives to owners alone: they insert a new key row for their member. Two owners, or two keys, avoid that. A login that can write the `staff` schema can write a member at any time; the staff log does not record such a write, and the chain shows it once its head is kept outside the database. Rejected: letting the setting enrol again whenever no current owner exists, which would turn a revocation of the last owner into a way for whoever holds the settings to name the next one; counting owners without a current key, which would let the last owner revoke their last key and leave nobody able to sign.
- **Changes of staff run one at a time.** Each takes the log's table lock first, so two changes at the same moment are ordered and the second sees the first. Under the lock, before its own writes, a change checks again that the signer's key and the signer are current and hold `manage_staff`: a request accepted just before its signer was revoked or lost the owner role is refused with `not_staff`. Then it checks that a current owner remains. Rejected: locking only the owners' rows, which misses a role taken from a member whose row the other change does not lock.
- **Enrolment takes a key the member made.** The owner sends the new member's public key, which the member made on their own device and handed over out of band, so no secret passes through the hub. Enrolling a current key again answers its member and leaves the roles as they are; the roles route changes them. A key that was ever revoked is refused, so an old device never comes back. Rejected: an invitation the hub sends to the new member, a later change; answering an enrolment of a known key with the roles of the body, which would make a retried enrolment change roles.
- **Roles as a whole set.** The roles route takes every role the member holds afterwards, so a retry converges. Rejected: routes that add or remove one role, which need two calls for a swap and leave a member between them.
- **Every append waits for the one before.** An append takes the log's table lock and the staff clock's row and holds both until the caller's transaction commits, so all staff actions, of every module, run one at a time, the acceptance of a staff request waits for the clock row meanwhile, and a module appends as the last statement before its commit. While staff are few that costs nothing that matters. Rejected: a log without a single chain, such as one chain per module, which would leave no total order of staff actions to check.
- **The log's head is copied outside the database by the server, not by the hub.** `deploy/staff-log.sh` keeps it in a file of root on the database server and compares the log with it every five minutes; [docs/deploy.md](../../../docs/deploy.md) says how to read it. Rejected: the hub writing it, whose login could change the log and its copy together.
- **Changes of staff are told by the database server, not by the hub.** `deploy/staff-changes.sh` posts one line for each to the operator's alert address. Rejected: the hub sending it, which would need the address and a record of what it has told.
- **No display names.** A member is a staff id. Whether the hub keeps a label an owner gives each member is a later decision for the owner. Rejected for now: a name column, which would be the first personal data of staff in the hub.
- **Staff routes spend only the client budget.** The account budgets of the hub are keyed by account ids, and staff are few. Rejected for now: a budget per staff member, which a later change adds if staff traffic needs it.

- **The server's commands name an owner and prove nothing.** `account_export`, `account_delete`, `kept_export` and `kept_extend` come from `log_on_server`, which only checks that the named owner is current: whoever runs the command has the database in their hands. The actions are written by nothing else, so a reader knows which actors signed nothing. Rejected: a signature with the staff key, which lives in the owner's browser; and a file beside the log, which would not commit with the deletion.

## Not here

Each is a later change: display names of staff; an invitation flow where the hub talks to the new member; a second person confirming an action.
