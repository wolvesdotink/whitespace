# ws-costs

The costs module: usage metering, the first part of the plan's "Cost transparency". It adds up what each account used of the hub per UTC day, and what the platform used as a whole, in the Postgres schema `costs`. Usage reaches it only through the outbox, as `usage.recorded` events. It depends on no other module crate and reads no other module's tables.

The crate docs (`cargo doc -p ws-costs --open`) hold the full rules. This file is the short version.

## Routes

| Route | Does | Answers |
|---|---|---|
| `GET /costs/usage` | The caller's own usage per UTC day, newest day first | 200, 400, 401, 410, 413 |

The route is signed and takes no account id, so the only usage an account can read is its own. Every answer carries `Cache-Control: no-store`. No route takes a body: a body of one byte or more gets 413.

Query: `before=YYYY-MM-DD` gives the days before that day, and `limit` the number of days per page, 1 to 366, 31 by default. A day without usage is left out.

Body: `{"days": [{"day": "YYYY-MM-DD", "stored_byte_seconds": "…", "served_bytes": "…", "transcode_milliseconds": "…"}, ...], "next_before": "YYYY-MM-DD"|null}`. Pass `next_before` as `before` for the next page. Amounts are whole numbers in decimal digits, as strings.

Refusals are problem details with a `code`:

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The query has a parameter the route does not take, such as `account`, or one twice |
| `invalid_day` | 400 | `before` is not a day written as `YYYY-MM-DD` |
| `invalid_limit` | 400 | `limit` is not a whole number from 1 to 366 |
| `account_deleted` | 410 | The hub deleted the caller's account |

## What it stores

| Table | Holds |
|---|---|
| `account_days` | One amount per account, UTC day and kind |
| `platform_days` | One amount per UTC day and kind, for the platform as a whole. It names no account |
| `applied_events` | The ids of the `usage.recorded` events already added |

Kinds and their units:

| Kind | Unit | Source |
|---|---|---|
| `stored_byte_seconds` | Byte-seconds: 1 GB kept all day is 86,400,000,000,000 | The hub's storage provider |
| `served_bytes` | Bytes | The hub's storage provider |
| `transcode_milliseconds` | Milliseconds of transcoding | None yet: the video pipeline will report it |

Usage is keyed by the account that keeps a resource and the day, never by the account or device that asked for it. Nothing in this module, in the event or in the provider links a reader to what it read (principle 3).

## How the storage provider measures

The rules live in `crates/ws-storage/src/meter.rs`. In short:

- **Stored bytes** come from the provider's own hold accounting, the one its quota uses; there is no second accounting. A metering step reads each account's level at its provider clock reading and charges it times the seconds since the step before, split at UTC midnight. The reading of the step before is stored in `storage.metering` and moves forward in the same transaction that publishes the usage event. So after a crash or a restart the stored byte-seconds are exact: the first step after a restart charges the whole gap, and no step charges any second twice.
- **Served bytes** are counted in memory as the download route hands out each chunk, keyed by day and content id. A step charges them to the accounts with a live hold of the object. A step that fails puts the counts back. A crash loses the served bytes of at most one metering interval (`WS_STORAGE_METER_INTERVAL_SECS`, 300 seconds by default); a clean shutdown runs one last step and loses none. The hub's own check of an upload reads the object too; it serves nobody and is not counted.
- `bins/ws-api/src/metering.rs` is the sink: it locks the standing of the charged accounts, drops every account that is not active, and publishes the rest as `usage.recorded` events of at most 500 entries each.

## Decisions

These are the rules and defaults of the first version. The project owner may change any of them.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| An object several accounts hold | Each holder is charged in full, for stored and for served bytes. The platform total counts each object and each served byte once | Splitting the cost between holders: one account's usage would change when another account starts or stops holding the same bytes, which tells it that someone else holds them. The quota already charges each holder in full |
| Who is charged for served bytes | The accounts that hold the object when the step runs. Bytes of an object nobody holds by then count for the platform only | The reader: it would link the reader to what it read. The holders at the time of the download: the counts would have to keep each download's holders, more state for an error of at most one interval |
| Unit of stored bytes | Byte-seconds per day | Average bytes per day: it needs a division that loses digits, and a day that is not over yet has no average. Gigabyte-months: a price unit, for the billing later, not for the record |
| How stored bytes are sampled | The level at a step's reading stands for the whole interval since the step before. The error per change is at most one interval of that change's bytes | Recording every hold change with its time: exact, but a second accounting beside the provider's, which the brief rules out |
| Which clock cuts the days | UTC days of the provider clock, which never goes back and is the clock that decides whether a hold is live | The database clock or the API's system time: a second clock that can disagree with the one that ends holds |
| Amounts | Whole numbers held as `u128`, stored as `numeric(39, 0)` and sent as decimal strings | `bigint` and JSON numbers: a year of byte-seconds of a large hub passes 2^63, and JSON numbers lose digits above 2^53 in JavaScript |
| Transcoding | Milliseconds of processing time, a kind with no source yet | Seconds: too coarse for short clips. Compute-dollars: a price, not usage |
| Redelivered events | The id of every added event stays in `applied_events` for good, so a redelivery adds nothing | Removing ids after a while: a delivery late enough would count twice. The table grows by one row per metering step |
| Platform totals after a deletion | They stay as they were. A deletion changes no past day | Taking the account's share out: the platform did use those bytes, and the totals name nobody |
| Usage of an account that is not active | Dropped by the sink, and again by the handler, under a lock of the account's standing. It counts for the platform only | Keeping it until the erasure: a late event could bring a deleted account's rows back. An unknown account: the hub never made it, so there is nobody to charge |
| Paging | By day, with `before` and a limit, newest first | An opaque cursor: a day is already a stable, public position in the caller's own list |
| The worker's handler state | `ws_app::handler_state` adds the identity module's account standing, so the handler can lock it | Building the state in each binary: the worker had a bare pool, where the lock is unavailable |

## Events

The module publishes nothing. It subscribes to two events:

| Topic | Handler | Does |
|---|---|---|
| `usage.recorded` | `costs.record_usage` | Adds the amounts to the account and platform totals, once per event id |
| `identity.account_deleted` | `costs.erase_account` | Removes every row of the account |

`usage.recorded` (defined in `ws-core`, so a source needs no costs crate):

```json
{"source": "hosted_storage",
 "entries": [{"account": "<32 hex digits>", "day": "YYYY-MM-DD", "kind": "served_bytes", "amount": "1000"}],
 "platform": [{"day": "YYYY-MM-DD", "kind": "served_bytes", "amount": "1000"}]}
```

The event names its accounts for the outbox's account index, so an erasure waits until every usage event of the account is done.

`src/store.rs` gives the transaction: it locks the standing of every charged account before any lock of this schema, adds the event id, then adds the amounts of active accounts and the platform amounts in key order. A deletion either commits first, and the handler skips the account, or waits, and the erasure removes what the handler wrote.

## Account deletion

The handler removes every row of the account in `account_days` in one statement. It is idempotent. Usage that arrives after the deletion is dropped, so no row comes back. The platform totals stay. From the moment the hub accepts the deletion, the route answers 401 to the account's former devices, or 410 `account_deleted` to a request already authenticated.

## Account export

The module adds the section `costs` to the account export of the identity module (bundle format in `crates/modules/identity/README.md`):

| Kind | Data |
|---|---|
| `usage` (one per day and kind, oldest first) | `day`: `YYYY-MM-DD`, `kind`, `amount`: decimal digits as a string |

## Tests

- `src/totals.rs`: proptest of the aggregation against a model ledger, with any order and any redelivery.
- `src/tests.rs`: the store against the same model, and an erasure.
- `tests/usage.rs`: usage from the outbox to the route once, amounts past the `u64` range, the stranger test, paging, every refusal, deletion with late usage, and the export.
- `crates/ws-storage/tests/metering.rs`: byte-seconds per holder, the midnight split, served bytes for holders and the platform, an unmetered read, a restart, a failed sink and two steps at once.
- `bins/ws-api/tests/metering.rs`: a download at the hub's provider through the outbox to the owner's route, then a search of every table for the reader's account id, device key id and address; and the last step of a clean shutdown.
- `bins/ws-api/tests/deletion.rs`: the costs rows before and after a deletion, and the `costs` section of the export.

Every test runs on a manual or a fixed clock. None waits a fixed time.

## Not here yet

- Prices, bills and the cost page of the plan: this module only measures.
- Transcoding usage, which comes with the video pipeline.
- Storage providers the hub does not run: they report nothing to the hub.
- A platform read route. `ws_costs::platform_totals` reads the totals for the cost page later.
