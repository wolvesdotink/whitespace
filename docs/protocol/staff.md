# Whitespace staff requests, version 1

The people who run the platform are staff, not accounts (see "Administration and moderation" in [docs/PLAN.md](../PLAN.md)). A staff member signs every request to the hub with a staff key. This document says how, so that a client can be written from it. It builds on section 10 of [the identity protocol](identity.md) and changes only what is listed here. The key words MUST and MAY are used as in that document.

## 1. Staff ids and keys

A staff id is 16 bytes that the hub draws from a secure random source when it enrols a staff member. On the wire it is 32 lowercase hex digits.

A staff key is an ML-DSA-65 key pair. The hub records its verifying key in the encoding of identity section 7.5: the tag byte `0x31` followed by the 1952-byte FIPS 204 public key. In a setting or a JSON body the encoded key is base64url without padding. Its key id is the BLAKE3 hash of the encoded key, as for every key.

## 2. Signing a request

A staff request is signed exactly as identity section 10 says for an account's request, with two differences:

- The account field of the canonical form (identity section 10.3) and of the signature header block (identity section 10.5) holds the staff id.
- The signature is ML-DSA-65 over the canonical form with the context `whitespace/staff/v1/api-request`, not `whitespace/identity/v1/api-request`.

The audience, the time, the nonce, the method, the path, the canonical query, the body hash and the `Whitespace-Signature` header are those of identity section 10. The client follows identity section 10.7.

The context keeps the two kinds of request apart at the signature level. A signature over a request made for an account never verifies as a staff request, and the reverse, also when one key is both an account's device key and a staff key, and also when the two canonical forms are the same bytes.

## 3. Verifying a request

The hub:

1. Parses the signature header (identity section 10.5).
2. Looks up the staff key by the key id the block names. It uses only a key whose record and whose staff member are not revoked.
3. Performs steps 1 to 7 of identity section 10.6 with that key, for that key's staff id, under the staff context.
4. Performs the atomic step of identity section 11 against its replay records and replay clock for staff keys, which are its own and not those of account keys. Step 3 of section 11 checks that the key and its staff member are still not revoked. In the same atomic step the hub checks that the staff member holds the permission the route requires, if it requires one.

A revocation of a key or of a staff member, and a change of a member's roles, is ordered against step 4 as identity section 11 orders a device revocation: every request is accepted before the change is recorded, or not at all.

### 3.1 Two services, one audience

The operations service `ws-ops` verifies staff requests too, for the hub's audience, with the hub's staff keys, replay records and replay clock. The canonical form names the audience but no service, so a request made for the hub and one made for `ws-ops` differ only in their method, path, query and body. The path prefix `/ops/` is reserved for `ws-ops`: the hub has no route under it, and `ws-ops` has no other. A request signed for one service therefore names a path the other does not serve, and since both record it in the same replay records, it is accepted at most once, at one of them. A client signs a request to `ws-ops` exactly as one to the hub.

## 4. Refusals

The hub answers with a problem whose `code` is one of these:

| Code | Status | When |
|---|---|---|
| `not_staff` | 401 | Any failure of steps 1 to 3 other than the time window: no or a malformed header, an unknown or revoked key, a revoked staff member, the wrong staff id, a signature that does not verify |
| `not_yet_valid` | 401 | Step 6 of identity section 10.6 |
| `expired` | 401 | Step 7 of identity section 10.6, or step 2 of identity section 11 |
| `replayed` | 401 | Step 4 of identity section 11 |
| `missing_permission` | 403 | The staff member holds no role with the permission the route requires |

`not_staff` is one answer for every reason, so the answer does not tell whether a key or a staff id belongs to staff. Only a request whose signature verified with a current staff key gets one of the other codes.

The routes that change staff add these codes:

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | A path parameter, the query or the body does not parse |
| `not_found` | 404 | No staff member or staff key has the id of the path |
| `key_unavailable` | 409 | The key is a staff key of another member, or was revoked |
| `member_revoked` | 409 | The staff member is revoked, so their roles and keys no longer change |
| `last_owner` | 409 | The change would leave no member who is not revoked, holds the owner role and has a key that is not revoked |

## 5. Staff routes

Every route is a staff request as section 2 says, and requires the permission named. Staff ids are 32 lowercase hex digits and key ids 64; a staff key in a body is encoded as section 1 says. Times are seconds since the Unix epoch. A change signed and sent again, with nothing changed in between, answers the same and changes nothing more. Once the changes before it have committed, a change checks again that the signer's key and the signer are current and hold `manage_staff`, and answers `not_staff` otherwise, so a request accepted just before its signer was revoked or lost the role changes nothing.

`POST /staff/members` (`manage_staff`) enrols a member. The member makes their key pair on their own device and hands the public key to the owner by any means; no secret passes through the hub. Body:

```json
{"key": "MQ...", "roles": ["moderator"]}
```

Answer 200, also when the key is already a current staff key, which answers its member and changes nothing:

```json
{"staff": "9a3e8d7b41c2a6e0f1d2c3b4a5965f0c"}
```

`PUT /staff/members/{staff}/roles` (`manage_staff`) gives the member exactly these roles; the answer is 204:

```json
{"roles": ["moderator", "auditor"]}
```

`POST /staff/members/{staff}/keys` (`manage_staff`) adds a key to a member, body `{"key": "MQ..."}`, and answers 200 with `{"key_id": "..."}`.

`DELETE /staff/members/{staff}` and `DELETE /staff/keys/{key_id}` (`manage_staff`) revoke the member with all their keys, or the key, and answer 204.

`GET /staff/members` (`manage_staff`) answers every member, revoked ones too, in the order they were enrolled:

```json
{"members": [{"staff": "9a3e8d7b41c2a6e0f1d2c3b4a5965f0c", "roles": ["moderator"],
              "enrolled_at": 1767225600, "revoked_at": null,
              "keys": [{"key_id": "3f...", "enrolled_at": 1767225600, "revoked_at": null}]}]}
```

`GET /staff/log` (`read_staff_log`) answers up to 100 entries of the staff log, newest first, and `head`, the hash of the newest entry of the whole log, or null while it is empty. The query parameter `before`, a seq in decimal, asks for the entries before it; the next page is the one before the last seq of a page, and an empty page is the end.

```json
{"head": "c1...",
 "entries": [{"seq": 2, "at": 1767225600, "actor": "5f0c9a3e8d7b41c2a6e0f1d2c3b4a596",
              "action": "enrol_member", "resource": "9a3e8d7b41c2a6e0f1d2c3b4a5965f0c", "hash": "c1..."}]}
```

`actor` is null for the entry the hub writes when it enrols the first owner from its setting. `resource` is the id the action was done to in hex: a staff id, a key id, a case id, an account id for `account_export` and `account_delete`, an order id for `order_enter`, which the moderation module writes when a moderator enters an order of an authority, and for `order_answer`, when one says that the authority has the answer or that no authority ordered it, and for `order_silence`, when one changes until when the authority forbids to tell the person, and for `order_end`, when one says that the order no longer holds, the case id for `crime_report`, when a moderator notes that they reported it to the police, the id of an order for information for `information_enter`, `information_answer`, `information_silence` and `information_tell`, which the same module writes when an owner enters one, says that the authority has the answer, changes until when nobody may tell the person, and tells them, a case id for `kept_export` and `kept_extend`, which a command on the hub's server writes with the owner it was told as `actor`, for `server_reboot`, which `ws-ops` writes when an operator asks it to reboot a server, the provider's id of the server as 8 bytes big endian, or one zero byte for `costs_enter`, which the costs module writes when a member with `enter_costs` enters cost entries through the hub's route (the entries' ids are text in the ledger with the day they were entered). For `transparency_publish`, which the moderation module writes when an owner publishes the transparency numbers of a year, it is the year, its four digits two to a byte, so its hex reads as the year. For `payment_refund`, `refund_settle`, `transfer_send`, `transfer_reverse`, `transfers_suspend`, `transfers_resume` and `payment_close`, which the payments module writes when a member with `enter_costs` acts on a payment, it is the payment's id. For `books_read`, which it writes when such a member reads the accounts of a month, it is the month, the digits of its year and its own two to a byte, so January 2027 reads as `202701`. For `collection_open`, `collection_edit`, `collection_order` and `collection_close`, which the posts module writes when a curator changes a collection of posts, it is the collection's id, and for `collection_add` and `collection_take` the collection's id with the post's behind it. For `objection_read` and `objection_decide`, which the collaborations module writes when such a member reads an objection to a part of a collaboration or decides about its money, it is the objection's id. The README of the staff module gives the encoding each `hash` is computed over, so a client can check the chain from a head it kept.
