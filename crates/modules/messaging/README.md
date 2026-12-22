# ws-messaging

The messaging module: MLS key packages on the hub. Build step 3 of the messaging protocol (section 19 of `docs/protocol/messaging.md`). A device publishes key packages, another device fetches them to start a conversation, and the hub verifies, stores, hands out and deletes them. No message delivery, no client code, no app changes.

The module depends on `ws-mls` for key package verification. It depends on no other module crate and reads no other module's tables. It asks whether an account was deleted through `AccountStanding` of ws-core, whether a block stands through `BlockCheck`, and reads the device key record through `KeyDirectory`.

## Routes

Every route is signed. Every answer carries `Cache-Control: no-store`.

| Route | Does | Answers |
|---|---|---|
| `POST /messaging/key-packages` | The device publishes a batch of key packages. The hub runs the seven checks of section 6.1 on each; one bad package refuses the whole batch | 200, 400, 401, 409, 410, 413, 422, 429 |
| `GET /messaging/key-packages/{account}` | Fetch one key package per device of the target. Each is consumed in the same transaction. A block in either direction answers as nothing there | 200, 400, 401, 410, 413, 429 |
| `GET /messaging/key-packages` | The caller's stock: how many unused packages each of its devices has | 200, 400, 401, 410, 413, 429 |
| `DELETE /messaging/key-packages` | Delete the calling device's packages, all or by id | 204, 400, 401, 410, 413, 429 |

Rate limit classes: `POST` and `DELETE` are `key_package_publish` (100 per account per hour). `GET .../{account}` is `key_package_fetch` (50 per account per hour). `GET .../key-packages` (count) is `account_read`.

## The seven checks (section 6.1)

Each key package in a publish batch is verified:

1. Well-formed MLS for the suite (`0x0022`).
2. The credential is basic and holds the publishing account's id.
3. The capabilities match `ws_mls::capabilities` exactly.
4. The MLS signing key in the leaf matches the certificate's MLS key.
5. The certificate's signer is the device that signed the request.
6. The certificate verifies with the device key the directory lists.
7. The device key is not revoked.

Checks 2, 4, 5, 6 and 7 go through `ws_mls::verify_leaf`. Checks 1 and 3 are in `ws_mls::verify_key_package`.

## The last-resort package

A device marks one key package as last-resort in the publish request. The hub stores at most one unconsumed last-resort per device (a new one replaces the old). The last-resort is handed out only when no regular package remains for the device, and it is not consumed on use. Regular packages have a lifetime of 7 days; the last-resort has a lifetime of one year.

## Who sees what

A fetch answers with one key package per device of the target, or an empty list. A block in either direction, a deleted account, a missing account and an account with no packages all answer the same empty 200. A caller cannot tell the cases apart.

The hub does not link who fetched whose packages beyond what consuming needs. No log of fetches is stored. The in-memory rate limiter keeps per-account state for the `key_package_fetch` class.

## Limits

| Limit | Number | Source |
|---|---|---|
| Key packages per publish request | 20 | chosen |
| Key package size | 25 KiB | chosen, above the measured 21 KB |
| Regular packages per device | 100 | chosen |
| Last-resort packages per device | 1 | protocol section 6.3 |
| Devices per account | 10 | protocol section 13.4 |
| Publish rate | 100 per account per hour | protocol section 13.1 |
| Fetch rate | 50 per account per hour | protocol section 13.1 |
| Regular lifetime | 7 days | protocol section 6.5 |
| Last-resort lifetime | 1 year | protocol section 6.5 |

## Deleted accounts

When an account is deleted, the handler removes all its key packages. Revoking a device removes its packages through the same mechanism: a device whose key is revoked cannot publish, and the deletion handler removes all packages of the account.

## Export

A key package is public key material the device made and published for anyone to fetch. It holds nothing about the account beyond the account id in the credential. The export does not list key packages: they are ephemeral transport keys, not records about the person.

## Decisions

- **One answer for every kind of "nothing there".** A block in either direction, a deleted account, a missing account and an account with no packages all answer the same empty 200 with the same body and headers. This matches the social module's neutral code for a blocked follow and stops a caller from distinguishing a block from an account that does not exist. Rejected: a 404 for missing accounts, which tells the caller whether an account exists.
- **Per-pair fetch limit not built.** The protocol asks for at most 2 fetches per source per target device per day (section 6.4). This needs an in-memory per-pair tracker that the existing GCRA system does not support. The 50/hour per-account limit bounds the total and is built. Rejected: a database table that links who fetched whose packages.
- **Expired packages are skipped in the fetch query and removed by cleanup.** The fetch query includes `expires_at > now`, so expired packages are never handed out. A separate `remove_expired` function deletes the rows. Rejected: removing in the fetch's transaction, which locks more rows and can delay the fetch.
- **The id is the first 16 bytes of the BLAKE3 hash of the key package bytes.** Publishing the same bytes twice is a no-op (ON CONFLICT DO NOTHING), so the operation converges. Rejected: a random id, which would need a separate dedup check.

## Not here yet

The per-pair fetch limit (2 per source per target device per day, protocol section 6.4). Message delivery, welcomes, the ratchet tree, anything in `ws-ffi`, `packages/crypto` or the apps. The message request setting (section 7.2). Revoking a device's packages on the `identity.key_revoked` event (the deletion handler removes the whole account; a per-device revocation event is not published yet).
