# ws-costs

The costs module: usage metering, the first part of the plan's "Cost transparency". It adds up what each account used of the hub per UTC day, and what the platform used as a whole, in the Postgres schema `costs`. Usage reaches it only through the outbox, as `usage.recorded` events. It depends on no other module crate and reads no other module's tables.

The crate docs (`cargo doc -p ws-costs --open`) hold the full rules. This file is the short version.

## Routes

| Route | Does | Answers |
|---|---|---|
| `GET /costs/usage` | The caller's own usage per finished UTC day, newest day first | 200, 400, 401, 410, 413 |

The route is signed and takes no account id, so the only usage an account can read is its own. Every answer carries `Cache-Control: no-store`. No route takes a body: a body of one byte or more gets 413.

Rate limit class of `ws-api`: the route is `account_read`, limited per client and per account. See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers and the reasons.

Query: `before=YYYY-MM-DD` gives the days before that day, and `limit` the number of days per page, 1 to 366, 31 by default. A day without usage is left out. The current UTC day, by the hub's system time, and any later day are never served: a `before` after today counts as today. A finished day can still grow: usage metered for it arrives with the next metering step and its delivery, later after a failed step or a downtime.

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

Usage is keyed by an account that keeps a resource and the day, never by the account or device that asked for it. Nothing in this module, in the event or in the provider links a reader to what it read (principle 3).

A total stops at the largest `u128`, 2^128 - 1, and a `CHECK` keeps every stored amount at or below it. A sum past it is cut there rather than refused: a delivery that failed for good would block the erasure of every account its event names.

## How the storage provider measures

The rules live in `crates/ws-storage/src/meter.rs`. In short:

- **Stored bytes** come from the provider's own hold accounting: an account keeps the bytes of each of its holds that has a size, while the hold is live. Pending uploads, which the quota counts, are not charged until they become holds. A metering step takes a provider clock reading T and charges each hold that was live at the step before (the cursor) over the time from the cursor to T or to the hold's end, whichever comes first, split at UTC midnight. The cursor is stored in `storage.metering` and moves to T in the same transaction that publishes the usage event, so no second is charged twice and none is lost to a crash.
  - Exact: a hold whose row did not change during the interval, also when it ended inside it.
  - Not exact: a hold that started during an interval is charged from the cursor, and a hold renewed or resized during an interval is charged at its new row for the whole interval. A hold that ended and that the sweep removed before the step, or that the ending of an account removed, is not charged for its time in the interval. Each of these is off by at most one interval of that hold's bytes.
  - After a downtime: the hub runs one step at start, before restart recovery and before it serves, renews leases or sweeps, and tries it five times. Nothing else changes a hold while the hub is down, so a hold that ended during the downtime is charged up to its end and not a second longer, and a hold that recovery attaches or raises, or a lease renewed after the restart, is charged from that step on. The ending of an account that the worker runs during the downtime removes that account's holds before the step, so the platform total misses their bytes since the cursor; the account is deleted and charged nothing either way.
  - A start whose first step fails all five tries: the hub logs the error and starts anyway, unless it lost its claim on the provider state. Recovery, renewals, uploads and the sweep then change holds before the next step that succeeds charges the downtime, so a hold they start, raise or remove is off by at most its bytes over the time from the last step before the downtime to the next step that succeeds, as for any change inside an interval: the downtime and every interval whose step failed after the start, more than after a first step that succeeded.
- **Served bytes** are counted in memory as the download route hands each chunk to the reader's connection, keyed by day and content id, from the first metering step of the process on. A step charges an object's bytes to one account at most: the account of the attached generation, the uploader whose bytes the provider serves, if it has a live hold with a size on the object at T and no other account had a hold on the object, with a size or without, at any moment from the cursor to T. Everything else counts for the platform only: an account that only leases the object, an uploader that shares the object with another account, a deleted uploader and an uploader whose hold ended. So an uploader never sees the reads of a post on this hub by another account that holds the same bytes, also not after a second account uploaded them again (the provider keeps the first upload and discards the copy) and not when it names the object in a new manifest later. The provider counts every request for the content id, though: reads through a post elsewhere that names this provider for the bytes, and requests by anyone who knows the content id, count for the uploader. In return the uploader learns that another account holds the bytes, because its served count stops, the same kind of fact the quota already shows for holds without a size; and any account can switch the uploader's served-bytes charge off by leasing the object, which under-charges the uploader and shows nothing about readers. Not exact: a second account's hold that ended and that the sweep or an account ending removed before the step does not switch the charge off for that interval, so the uploader can see at most one interval of reads while another account still held the bytes.
- Counts that a failed or raced step took go back into memory. A crash loses the served bytes counted since the last step that committed: one interval while steps succeed, more while they fail. A clean shutdown waits up to 5 seconds for a step in flight and one last step, so it loses no served bytes unless those steps take longer or requests are still running when the shutdown deadline passes. A step whose commit the server finished but whose answer the hub never got, such as on a broken connection, puts its served counts back too, so the next step charges those bytes a second time. The counts keep at most 16,384 pairs of day and content id in each of 16 shards, chosen by the first digest byte, 262,144 in all; bytes of an object whose shard is full count for the platform only, and are never charged to an account, until a step commits and empties the counts. Content ids can be chosen to fill one shard, which sends the bytes of about a sixteenth of all objects to the platform only until then. The hub's own check of an upload reads the object too; it serves nobody and is not counted.
- `bins/ws-api/src/metering.rs` is the sink: it locks the standing of the charged accounts, drops every account that is not active, and publishes the rest as `usage.recorded` events of at most 500 entries each, all in one statement. Right before the lock it arms the server's `transaction_timeout` with `WS_STORAGE_METER_LOCK_TIMEOUT_MS`, 3000 milliseconds by default. The step runs four statements after it begins to lock (the lock, the read of deleted accounts, the publish of every event and the move of the metering cursor) and its commit, and the server ends the transaction when the limit passes, also while the hub is idle between two statements. So the step holds the standings for at most that limit, which the hub refuses to set above 4000 milliseconds, one second below the five seconds an account deletion waits for a lock. The read of the holds before the lock runs under `WS_STORAGE_METER_READ_TIMEOUT_MS`, 30 seconds by default. A step that runs out of either limit, or that someone cancels, commits nothing, its served bytes wait for the next step, and the hub logs the error "metering step was cancelled or exceeded its statement timeout" with the setting to raise. It logs it once for each failed step, so the error repeats every interval while steps keep failing. A start whose first step fails all five tries logs the same words, says that the hub starts without the step, and starts. A role or database setting the session inherits can end a step too: a `transaction_timeout` that ends it during the read of the holds is reported as the read's limit.
- The lock and the publish grow with the number of accounts a step charges. One step is tested for 10,000 charged accounts with four entries each (two kinds over two days, the most a step writes for each account while every step succeeds, since steps are at most an hour apart), under the default limit (`bins/ws-api/tests/metering.rs`). A step after a downtime or after failed steps writes one stored entry for each account and each UTC day since the cursor, and served entries for each day the counts span, so it takes longer; if it does not fit its limit, every later step covers more days and fails too, until the limit is raised. A hub with many more holders needs a higher limit, and past the largest one a way to lock that does not grow with them (see "Not here yet"). Until then, every step of such a hub fails and logs the error, and the hub serves anyway, but no usage reaches this module.

## Decisions

These are the rules and defaults of the first version. The project owner may change any of them.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| An object several accounts hold | Each holder is charged its full stored bytes. The platform total counts each object with a live hold with a size, and each served byte, once. Objects from before per-account accounting have no holds, so the platform's stored totals miss their bytes | Splitting the cost between holders: one account's usage would change when another account starts or stops holding the same bytes, which tells it that someone else holds them. The quota already charges each holder in full |
| Who is charged for served bytes | The account of the attached generation, the uploader, only for an interval in which it was the only account with a hold on the object: its own hold with a size is live at the step, and no other account's hold, with a size or without, was live at any moment from the cursor to the step. Everything else counts for the platform only | Every holder: any account could name someone else's object in a manifest and read that object's view counts from its own usage, which the plan's "Counts" rule forbids. The reader: it would link the reader to what it read. The uploader at the time of the download: the counts would have to keep each download's uploader, more state for an error of at most one interval |
| Served bytes of an object that several accounts hold, such as bytes a second account uploaded again | Counted for the platform only while another account holds the object. So an uploader never sees the reads of a post on this hub by another account that holds the same bytes. The provider counts every request for the content id, though: reads through a post elsewhere that names this provider for the bytes, and requests by anyone who knows the content id, count for the uploader. The uploader learns that someone else holds the bytes, because its served count stops, and any account can switch the uploader's charge off by leasing the object; that under-charges and shows nothing about readers. Only another account's hold of any kind counts, so a hold without a size switches the charge off too | Charging the first uploader for every read: it would see the view count of another account's post of the same bytes, for the cost of one upload ahead of it, and could resume that at any time by naming the object again. Charging the post's account: the provider cannot tell which post a download is for. Counting served bytes for the platform only until a download can name the hub's manifest: no account would see what serving its uploads costs. Only holds with a size switching the charge off: a hold without a size on an attached object is rare, since recovery gives such holds their size, and the stricter rule costs nothing |
| Unit of stored bytes | Byte-seconds per day | Average bytes per day: it needs a division that loses digits, and a day that is not over yet has no average. Gigabyte-months: a price unit, for the billing later, not for the record |
| How stored bytes are measured | Each hold live at the cursor is charged up to the step's reading or its end, read from the hold rows at the step. A start, renewal or resize inside an interval is off by at most one interval of that hold's bytes | Recording every hold change with its time: exact also for those, but a second accounting beside the provider's, which could disagree with the quota's accounting |
| Which clock cuts the days | Stored bytes: UTC days of the provider clock, which never goes back and decides whether a hold is live. Served bytes: the UTC day of the hub's system time when the chunk was handed out. A forward jump of the system time moves the provider clock forward for good: the next step charges stored time up to the jumped reading, on days that may not have come yet, and holds end early by that clock | The database clock: a second clock that can disagree with the one that ends holds |
| The metering interval | 300 seconds by default, 1 to 3600 (`WS_STORAGE_METER_INTERVAL_SECS`) | Longer: more served bytes lost to a crash and a larger error for holds that change. Shorter: more steps, events and lock time for little gain |
| Hub downtime | Stored time while the hub is down is charged as stored: each hold that was live at the last step before the downtime is charged up to its end or to the first step of the restart, which runs before restart recovery and before the hub can change a hold. Only the ending of a deleted account, which the worker can run meanwhile, removes holds before that step. If that step fails all five tries, the next step that succeeds charges the downtime after recovery and the hub changed holds: an error of at most the time from the last step before the downtime to the next step that succeeds, for each hold that changed | Charging nothing for the downtime: the bytes were kept on disk all the time. Charging the level at the restart for the whole gap: wrong for every hold that ended or was renewed meanwhile |
| A first step that fails at start | After five tries, the hub logs the error and starts without it, unless it lost its claim on the provider state. The metering task keeps trying every interval and logs each failure as an error | Refusing to start until a step succeeds: a step that can never succeed, such as one for more accounts than the largest limit allows, would keep the whole hub down because of the meter, and anyone who can make accounts and upload could bring a hub there |
| When a served byte counts | When the provider hands the chunk to the reader's connection, not when the reader received it | Counting delivered bytes: the provider cannot tell, and a reader that hangs up early still cost the reads and the sending of what was handed out |
| What the route and the export show of the current day | Nothing: only finished UTC days, by the hub's system time | Showing the current day as it grows: a caller that polled it every interval would see when its objects were read, to the interval. Serving the current day in the export only, as the account's data: at three exports an hour, an account would see its served count about every 20 minutes |
| Amounts | Whole numbers held as `u128`, stored as `numeric(39, 0)` within the `u128` range and sent as decimal strings. A sum stops at the largest `u128` | `bigint` and JSON numbers: a year of byte-seconds of a large hub passes 2^63, and JSON numbers lose digits above 2^53 in JavaScript. Refusing a sum past the range: the delivery would fail for good and block erasures |
| Transcoding | Milliseconds of processing time, a kind with no source yet | Seconds: too coarse for short clips. Compute-dollars: a price, not usage |
| Redelivered events | The id of every added event stays in `applied_events` for good, so a redelivery adds nothing | Removing ids after a while: a delivery late enough would count twice. The table grows by one row per usage event; a step publishes one event per 500 entries: one entry per account that keeps bytes and day, and one more for each account charged that day for serving its uploads |
| Platform totals after a deletion | They stay as they were. A deletion changes no past day | Taking the account's share out: the platform did use those bytes, and the totals name nobody |
| Usage of an account that is not active | Dropped by the sink, and again by the handler, under a lock of the account's standing. It counts for the platform only | Keeping it until the erasure: a late event could bring a deleted account's rows back. An unknown account: the hub never made it, so there is nobody to charge |
| How long a step holds account standings | At most `WS_STORAGE_METER_LOCK_TIMEOUT_MS`, 3000 milliseconds by default, 100 to 4000, from just before the lock to the commit. The server's `transaction_timeout` enforces it, and all events go out in one statement | One second per statement: it does not bound the time between statements, and four statements plus the round trips came close to the five seconds a deletion waits. One transaction per batch: the cursor move and the events would no longer commit together, so a crash between them could charge time twice or lose it. A fixed limit: a hub with more holders could never finish a step. A limit above 4000: a deletion behind a slow step could time out. The bound assumes a deletion waits the full five seconds: a `lock_timeout` below five seconds that the database role or the database sets shortens that wait and the margin with it |
| How long the read of the holds may run | `WS_STORAGE_METER_READ_TIMEOUT_MS`, 30 seconds by default, 100 to 600000 milliseconds, reported like the lock limit | No limit: the read scans every live hold with a size on each step, grows with them, and holds the provider's ownership fence while it runs |
| What one step is tested for | 10,000 charged accounts with four entries each, the most a step writes per account while every step succeeds, under the default limit of 3000 milliseconds. A debug build on a loaded machine takes about 0.8 seconds for the whole step | A larger count: the test would slow CI down, and a debug build on a busy runner needs a wide margin below the limit to stay deterministic |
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

The section holds every finished UTC day; the current day appears in exports from the next day on.

## Tests

- `src/totals.rs`: proptest of the aggregation against a model ledger, with any order and any redelivery.
- `src/tests.rs`: the store against the same model, and an erasure.
- `tests/usage.rs`: usage from the outbox to the route once, amounts past the `u64` range, a sum past the `u128` range, the stranger test, paging, the current day left out until it is over, every refusal, deletion with late usage, the export, and the current day left out of the export until it is over.
- `crates/ws-storage/src/meter.rs`: the midnight split, the served counts, nothing counted before the first step, and the bound of the counts.
- `crates/ws-storage/tests/metering.rs`: byte-seconds per holder, the midnight split, a hold that ends inside an interval, a restart after ten days in which one hold ended and one was renewed, served bytes for a sole uploader and for nobody of an object two accounts hold, an uploader whose hold ended, a deleted uploader, a copy uploaded by a second account whose reads the first uploader never sees (also after it names the object again), a second hold that ended inside an interval and still switches the charge off for it, an unmetered read, a restart, a failed sink, two steps at once, and a read of the holds past its limit.
- `bins/ws-api/src/metering.rs`: a shutdown with a step in flight, a raced last step, the retries of the first step, the message of a step that ran out of time, the errors that still stop the start, and an error logged for each failed try and each failed interval step.
- `bins/ws-api/tests/metering.rs`: a download at the hub's provider through the outbox to the owner's route, then a search of every table for the reader's account id, device key id and address; an object that two accounts hold, whose reads neither of them sees; a restart whose first step charges the downtime before recovery attaches a pending upload; a restart whose first step fails every try, which logs the error, starts, serves, and charges the downtime from the old cursor at the next step; a step that holds the standings too long, which commits nothing and keeps its served bytes; a step idle between two statements, which the server ends at the limit; a step for 10,000 charged accounts with four entries each, across a fixed midnight, under the default limit; the sink with more than 500 entries and accounts that are deleted or unknown; and the last step of a clean shutdown.
- `bins/ws-api/tests/deletion.rs`: the costs rows before and after a deletion, a metering step between the deletion and its handlers that must not name the account, and the `costs` section of the export.

Every test runs on a manual or a fixed clock, or on Tokio's paused clock, and none reads the wall time where a UTC midnight could change its result. None waits a fixed time to let something happen; the restart whose first step fails waits the pauses between its tries, shortened to 150 milliseconds in all. The tests of the time limits let the database server's own timer end a step, and wait for that.

## Not here yet

- Prices, bills and the cost page of the plan: this module only measures.
- Transcoding usage, which comes with the video pipeline.
- Storage providers the hub does not run: they report nothing to the hub.
- A platform read route. `ws_costs::platform_totals` reads the totals for the cost page later.
- Exact stored bytes for holds that start, change or are removed inside an interval. It needs the time of every hold change, a second accounting beside the provider's.
- Telling reads of the uploader's own posts apart from other requests for its bytes. Anyone who knows a content id can raise its uploader's served bytes by requesting the object, and a post on another hub that names this provider counts for the uploader. That must be solved before any bill uses served bytes.
- Charging a long gap in parts, a day at a time. After a downtime or failed steps whose gap touches N UTC days, one step writes N stored entries per account, and a step that does not fit its limit never fits again.
- A way to lock the standings that does not grow with the number of holders. A step locks every account it charges and publishes all their entries within one limit of at most four seconds, so past some number of holders no step can commit. Locking in parts needs a design change: the cursor and the events of a step commit together today.
- A read of the holds that does not grow with their number. Each step scans every live hold with a size, then groups and sorts them. It has a time limit, but nothing keeps it short; that needs running totals kept beside the holds, a second accounting.
