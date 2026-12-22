# ws-messaging

The messaging module: MLS key packages on the hub, in the Postgres schema `messaging`. It is build step 3 of the messaging protocol (section 19 of `docs/protocol/messaging.md`). A device publishes key packages, another account's device fetches them to start a conversation, and the hub checks, stores, hands out and deletes them.

The module uses `ws-mls` to check key packages. It depends on no other module crate and reads no other module's tables. It asks for the standing of an account through `AccountStanding` of ws-core, for a block through `BlockCheck`, and for device keys through `KeyDirectory`.

## Routes

Every route is signed. Every answer carries `Cache-Control: no-store`.

| Route | Does | Answers |
|---|---|---|
| `POST /messaging/key-packages` | Publishes a batch for the calling device, all or nothing. Publishing a batch again changes nothing and answers as the first time | 200, 400, 401, 409, 410, 413, 422, 429 |
| `GET /messaging/key-packages/{account}` | Hands out one key package per device of the account | 200, 400, 401, 410, 413, 429 |
| `GET /messaging/key-packages` | The caller's stock: how many regular packages each of its devices has, and whether a last-resort one is there | 200, 400, 401, 410, 413, 429 |
| `DELETE /messaging/key-packages` | Deletes the calling device's packages: the ids in the body, at most 100, or all of them without a body | 204, 400, 401, 410, 413, 429 |

`POST` and `DELETE` have the rate limit class `key_package_publish`, the fetch has `key_package_fetch`, and the count has `account_read`.

## Problem codes

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The body, an id or the path does not parse, the batch is empty, a query is there, or a delete names more than 100 ids |
| `batch_too_large` | 400 | More than 20 key packages in one request |
| `device_package_limit_reached` | 409 | The device would hold more than 100 regular packages |
| `too_many_devices` | 409 | Ten other devices of the account hold packages |
| `account_deleted` | 410 | The hub deleted the caller's account |
| `invalid_key_package` | 422 | A package failed a check. The detail says which package and why, and `pointer` names the entry, such as `/key_packages/3`. Also when the device key was revoked while the request ran; then there is no `pointer` |

## Which packages count

A package is usable when it is not consumed, not expired, and of a device whose key the directory knows and has not revoked. Only usable packages are handed out, counted and held against a limit. The condition stands once in `store.rs`, in `usable!`.

A publish deletes the account's rows that are not usable, except those of the packages it repeats. Rows of an account that never publishes again stay until they are deleted with the account; a periodic job that removes them is not built.

A package expires 7 days after its publication, a last-resort package one year after, or when its own leaf's lifetime ends if that is sooner.

## The last-resort package

The publish request marks it. A device has at most one, and a new one replaces the old. The hub hands it out when no regular package of the device is left, and does not consume it.

## Lock order

Each route is one transaction. It takes its locks in this order:

1. Account standing, shared, through `AccountStanding::lock_standing`: the caller's, and on a fetch the target's in the same call.
2. Publish: the caller's device key, shared, through `KeyDirectory::lock_device_key`. A revocation waits until the publish commits.
3. Publish and delete: an advisory transaction lock keyed by the account, so these run one after the other for one account.
4. Key package rows. A fetch skips rows that another transaction holds, so it waits for no row.

The count takes only the first. The erasure takes only rows, after the deletion of the account committed.

## Who learns what

A fetch answers the same status, body and headers when either side blocks the other, when the account is deleted or never existed, and when it has no packages. All of these run the same statements, but the time of an answer can still show that an account behind a block has rows here, because the hub reads its devices either way.

The hub stores that a package was consumed, not who fetched it.

## Revocation and deletion

Revoking a device deletes nothing here. From then on its packages are not handed out or counted, and the account's next publish deletes them. A fetch that is running when the revocation commits can still hand one out. When an account is deleted, the handler of the deletion event removes all its rows.

The account export leaves key packages out: they are public keys for others to fetch and say nothing about the person beyond the account id.

## Decisions

- **The publish limit is 100 requests an hour per account.** Section 13.1 of the protocol says per device. The hub's limiter counts by account, and one budget for at most ten devices is the stricter reading. Rejected: a second limiter keyed by device.
- **Capabilities must equal those of `ws_mls::capabilities`.** Rejected: accepting a superset, which lets a package advertise extensions and proposals the rule exists to keep out.
- **One answer for every kind of "nothing there".** Rejected: 404 for a missing account, which tells the caller whether an account exists.
- **A publish cleans up, not a fetch.** Rejected: deleting in the fetch, which makes a stranger's request wait for the owner's rows.
- **The id of a used package stays until the package expires, without its bytes.** A device whose publish got no answer repeats it, and another device of the account may have published in between. The hub then still knows which packages it handed out. Rejected: deleting used rows at the next publish, which hands such a package out twice; the second person who used it could not start a conversation with it.
- **The id is the first 16 bytes of the BLAKE3 hash of the package.** The same bytes have the same id, so a repeat finds its row. Rejected: a random id, which needs a second key to find a repeat.

## Not here yet

- The limit of 2 fetches per source account per target device per day (section 6.4). It needs a design that works across hub processes and does not record who asks for whom. Until then one account can fetch 50 times at once and then once every 72 seconds, and each fetch takes one regular package of every device of the target. It empties a device with 10 packages in 10 requests and one with 100 in about an hour. Every add after that uses the last-resort package, whose key does not change between uses, until the device publishes again.
- The setting of who may start a conversation (section 7.2).
- Welcomes, message delivery and the ratchet tree.
