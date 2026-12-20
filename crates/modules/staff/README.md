# ws-staff

The staff module: the people who run the platform, their staff keys and their roles, in the Postgres schema `staff`, and the check of staff requests. It is the first step of "Administration and moderation" in [docs/PLAN.md](../../../docs/PLAN.md): a request signed by a current staff key reaches a route that requires a permission, and the route learns who signed.

It depends on no other module crate and reads no other module's tables. A route of any module requires a staff request with `ws_core::StaffRequest<R>`, where `R` names the permission (`ws_core::require::Moderate`, or `require::AnyStaff` for any staff member). The hub puts this module's `StaffVerifier` into the app state.

## What it stores

- **Members**: a staff id of 16 random bytes, when the member was enrolled and, once revoked, when.
- **Roles**: which roles each member holds.
- **Staff keys**: ML-DSA-65 verifying keys in the encoding of an account's device key, each of one member, with when it was enrolled and, once revoked, when. No row is ever deleted, so a revoked key is never enrolled again.
- **Replay records and a replay clock** for staff requests, as section 11 of [the identity protocol](../../../docs/protocol/identity.md) asks, apart from those of account keys.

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

`manage_staff` belongs to owners alone.

## Routes

| Route | Does | Answers |
|---|---|---|
| `GET /staff/me` | The signer's staff id, roles and permissions | 200, 401 |

Rate limit class of `ws-api`: `staff`. Staff are not accounts, so the budget is spent against the client address alone, before the signature is checked; see "Rate limits" in the [root README](../../../README.md#rate-limits).

Body of a 200 for the first owner:

```json
{"staff": "5f0c9a3e8d7b41c2a6e0f1d2c3b4a596",
 "roles": ["owner"],
 "permissions": ["manage_staff", "moderate", "operate_infrastructure", "enter_costs", "read_staff_log"]}
```

Refusals are problem details with a `code`, as section 4 of [staff requests](../../../docs/protocol/staff.md) lists them: 401 `not_staff`, `not_yet_valid`, `expired` or `replayed`, and 403 `missing_permission`.

## Decisions

- **A context of its own for staff signatures.** A staff request uses the canonical form and header of an account's request, signed under `whitespace/staff/v1/api-request`. The two are kept apart by what is signed, so a signature of one domain never verifies in the other, also for a key held in both tables. Rejected: a second canonical form with its own magic, which a client would have to build twice for no gain over the context; telling them apart only by the table that holds the key, which fails as soon as one key sits in both.
- **One refusal before the signature verifies.** An unknown, revoked or account key, a revoked member, a malformed header and a signature that does not verify all get `not_staff`, so the answer tells nobody which keys are staff keys. Only the holder of a current staff key gets `expired`, `replayed` or `missing_permission`. Rejected: the codes of the identity protocol, which tell an unknown key (`wrong_signer`) from a known one (`bad_signature`). The time the answer takes still differs: an unknown key costs a database read, a known one an ML-DSA verification as well. Telling by time needs the key id of a staff key, which no answer shows.
- **The first owner from a setting, applied while the hub has no staff.** `WS_STAFF_FIRST_OWNER_KEY` names the first owner's public key. At start the hub enrols it as an owner if no staff member exists, finds it and changes nothing if it is enrolled already, and enrols nobody once any staff member exists. So the setting cannot later make a new owner, and changing or removing it changes nothing. Setting it takes access to the hub's settings, which only owners hold, and the key is public, so it is no secret to keep. Rejected: a command of the hub binary, which needs the same access and a second way to start; a setting that enrols its key whenever the hub starts, which would let whoever controls the settings add an owner at any time. A database login alone does not use this path, but a login that can write the `staff` schema can write a member: the staff log of the plan, with its hash chain outside the database, is what will show such a write. That write is also the way back for now. The setting enrols nobody once any member exists, a revoked one included, and no route enrols a key yet. So an owner who loses their only staff key, or whose key or membership is revoked, recovers with database access, which the plan gives to owners alone: they insert a new key row for their member, or a new member with the owner role. Rejected: letting the setting enrol again whenever no current owner exists, which would turn a revocation of the last owner into a way for whoever holds the settings to name the next one.
- **Staff routes spend only the client budget.** The account budgets of the hub are keyed by account ids, and staff are few. Rejected for now: a budget per staff member, which a later change adds if staff traffic needs it.
- **Revocation by function for now.** `revoke_key` and `revoke_member` take effect at once, ordered against the acceptance of each request. The routes that enrol staff, give and take roles and revoke come with the admin app.
