# ws-costs

The costs module: the plan's "Cost transparency" and "Commission at cost", in the Postgres schema `costs`.

- **Metering** adds up what each account used of the hub per UTC day, and what the platform used as a whole. Usage reaches it only through the outbox, as `usage.recorded` events.
- **The ledger** holds what the platform paid, as entries with a month, a category, an amount and the source they came from, and serves the platform's costs per finished month to everyone. A member of staff who holds `enter_costs` enters costs through the hub's route, or the operator enters them from a file on the host (see "Entering costs from a file"). The number of accounts for the cost per account comes from the identity module through `ws_core::AccountCount`.
- **The commission rate** follows from the ledger and the payments once a quarter, see "The commission rate".

It depends on no other module crate and reads no other module's tables.

The crate docs (`cargo doc -p ws-costs --open`) hold the full rules. This file is the short version.

## Routes

| Route | Does | Answers |
|---|---|---|
| `GET /costs/usage` | The caller's own usage per finished UTC day, newest day first | 200, 400, 401, 404, 410, 413 |
| `GET /costs/months` | The platform's costs per finished month, the same for everyone, newest month first | 200, 400 |
| `POST /costs/entries` | A staff member with `enter_costs` takes in cost entries, all or none | 200, 201, 400, 401, 403, 409, 422 |
| `GET /costs/entries` | A staff member with `enter_costs` lists the entries of a month, newest day first | 200, 400, 401, 403 |

The usage route takes no body: a body of one byte or more gets 413. The cost months route reads no body and ignores one, as the hub's other unsigned reads do. See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers of each class and the reasons.

### Usage

The route is signed and takes no account id, so the only usage an account can read is its own. With the query `organisation` an owner or an admin reads that of an organisation that has a voice key; everybody else gets 404 `organisation_not_found`. Every answer carries `Cache-Control: no-store`. Rate limit class of `ws-api`: `account_read`, limited per client and per account.

Query: `before=YYYY-MM-DD` gives the days before that day, and `limit` the number of days per page, 1 to 366, 31 by default. A day without usage is left out. The current UTC day, by the hub's system time, and any later day are never served: a `before` after today counts as today. A finished day can still grow: usage metered for it arrives with the next metering step and its delivery, later after a failed step or a downtime.

Body: `{"days": [{"day": "YYYY-MM-DD", "stored_byte_seconds": "…", "served_bytes": "…", "transcode_milliseconds": "…"}, ...], "next_before": "YYYY-MM-DD"|null}`. Pass `next_before` as `before` for the next page. Amounts are whole numbers in decimal digits, as strings.

Refusals are problem details with a `code`:

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The query has a parameter the route does not take, such as `account`, or one twice |
| `invalid_day` | 400 | `before` is not a day written as `YYYY-MM-DD` |
| `invalid_limit` | 400 | `limit` is not a whole number from 1 to 366 |
| `account_deleted` | 410 | The hub deleted the caller's account |

### The platform's costs

`GET /costs/months` is unsigned and the same for every caller. Rate limit class of `ws-api`: `cost_read`, limited per client only. A 200 carries `Cache-Control: public, max-age=3600`: the answer changes only when the operator takes entries in or a month ends, so a cache may keep it for an hour. A refusal gets the hub's `no-store`.

Query: `before=YYYY-MM` gives the months before that month, and `limit` the number of months per page, 1 to 120, 12 by default. `next_before` is the page's last month, or null on the last page: pass it as `before` for the next page.

Which months it serves:

- Only months that are over, by the hub's UTC system time. The current month and later ones are never served, also when `before` names a later month. The operator may enter a cost of the current month; it shows once the month is over.
- Only months with at least one ledger entry. A month without one is left out, not served as zero: nobody entered its costs, which does not mean it cost nothing.
- Newest first, in pages, so the list can grow for years.

Body of `GET /costs/months?limit=1` on a hub with two months of entries, whose operator took in the three costs of November on 1 December and the credit note of the worked example under "Entering costs from a file" on 3 December:

```json
{"currency": "EUR", "currency_digits": 2,
 "months": [
   {"month": "2026-11", "total_cost_minor": "538240",
    "categories": [{"category": "infrastructure", "amount_minor": "16240"},
                   {"category": "comment_review", "amount_minor": "22000"},
                   {"category": "salaries", "amount_minor": "500000"}],
    "entered": [
      {"category": "infrastructure", "kind": "cost", "entered_on": "2026-12-01", "amount_minor": "18240", "entries": 1},
      {"category": "comment_review", "kind": "cost", "entered_on": "2026-12-01", "amount_minor": "22000", "entries": 1},
      {"category": "salaries", "kind": "cost", "entered_on": "2026-12-01", "amount_minor": "500000", "entries": 1},
      {"category": "infrastructure", "kind": "correction", "entered_on": "2026-12-03", "amount_minor": "-2000", "entries": 1}],
    "last_entered_on": "2026-12-03",
    "accounts_at_close": 1200, "accounts_counted_on": "2026-12-01",
    "cost_per_account_minor": "449", "node_share_basis_points": null, "payments": null}],
 "next_before": "2026-11", "commission": null,
 "hosting": {"provider": "Example Hosting", "energy_statement": "https://hosting.example/energy"},
 "prices": {"stored_gb_month": "0.044", "served_gb": "0.001"},
 "electricity": {"servers_watts": {"low": 5, "high": 40},
                 "stored_tb_month_watt_hours": {"low": 1000, "high": 10000}}}
```

On a hub that takes payments, `payments` and `commission` hold objects instead. Here the support waits, and no rate was calculated yet:

```json
{"payments": {"volume_minor": "1200000", "commission_minor": "120000", "support_minor": null,
              "borne_minor": "2300", "difference_minor": "-420540"},
 "commission": {"rate_basis_points": 1000, "ceiling_basis_points": 1000, "reserve_months": 6,
                "next": null, "calculation": null}}
```

Where each number comes from:

| Field | Source |
|---|---|
| `currency`, `currency_digits` | `ledger_currency`: the currency the first entry set, and its minor digits. Null while the ledger is empty |
| `month` | `month` of `ledger_entries` |
| `categories` | Per category of the month with at least one entry, the sum of `amount` of its entries, corrections included, in the order of the table under "Categories": the sum of the category's rows of `entered`. A category that is not listed has no entry |
| `total_cost_minor` | The sum of `amount` of every entry of the month: the sum of `categories`, and the sum of `entered` |
| `entered` | Every entry of the month, costs and corrections, summed per category, kind (`cost`, or `correction` for an entry with `corrects` set) and `entered_on`, the UTC day of the take-in, and never a day before an earlier take-in, so the rows up to a day are the month as it stood at the end of that day. The day is the database's clock, read when the take-in holds the ledger's lock, or the latest day the ledger holds if that is later; the clock of the machine that runs the command plays no part. Oldest day first, then costs before corrections, then in the order of the categories. `amount_minor` is the sum of `amount`, `entries` the number of entries it sums. A cost entered late shows as a row of its day, and a second take-in on a day already listed shows as a changed sum and number of entries of that day's rows, or as a new row of that day |
| `last_entered_on` | The latest `entered_on` of the month's entries: the day of the last row of `entered`. Like `entered_on`, the UTC day of the take-in by the database's clock, and never a day before an earlier take-in, so it never goes back |
| `accounts_at_close`, `accounts_counted_on` | `month_accounts`: the accounts the hub held when it closed the month, and the day it counted them. Null if it did not close the month |
| `cost_per_account_minor` | `total_cost_minor` divided by `accounts_at_close`, rounded to the nearest minor unit, a half up. Null without accounts |
| `node_share_basis_points` | `month_accounts`: how many of `accounts_at_close` had a storage node connected when the hub closed the month, as a share in hundredths of a percent, rounded up. Null if the hub did not count them, and while fewer than five accounts, but not none, have a node or have none |
| `payments` | The month's row of `month_payments`, see "The commission rate". Null without one: on a hub that took no payments by then, and on the first day after the month. An amount in it is null while it waits; zero means that nothing moved |
| `difference_minor` in `payments` | `commission_minor` plus `support_minor`, less `borne_minor` and `total_cost_minor`. An amount that waits is left out, so the difference gives none away. It follows a late cost, as the total does |
| `hosting` | `WS_API_HOSTING_PROVIDER` and `WS_API_HOSTING_ENERGY_URL`, the same on every page: who runs the servers, and where that provider itself says which energy they run on. The hub does not check the statement. Null without the settings |
| `prices` | `WS_API_STORED_GB_MONTH_PRICE` and `WS_API_SERVED_GB_PRICE`, the same on every page: what keeping 10^9 bytes for 30 days and serving 10^9 bytes costs the platform, as decimals in units of `currency`. The app estimates from them what an account costs. Null without the settings, and while the ledger has no currency |
| `electricity` | `WS_API_SERVERS_WATTS` and `WS_API_STORED_TB_MONTH_WATT_HOURS`, the same on every page: what all servers take at any moment, and what keeping 10^12 bytes for 30 days takes, each from the least to the most. The operator works them out, and nothing measures them. There is none for traffic: [decision 0019](../../../docs/decisions/0019-electricity.md) says why. Null without the settings |
| `commission` | The rate in force, the same on every page. Null on a hub that never took payments |
| `calculation` in `commission` | The last row of `rates` that applies, with the day it was calculated and the day since when it applies. Null before the first applies, while the rate is the ceiling |
| `next` in `commission` | The rate after this one: the quarter it comes from, the first of the month from which it applies, and the rate once it is calculated. Until then the day is the earliest possible, and it moves on while a month of that quarter has no cost. Null before the first calculation, since no quarter is sure to be the first |

Every amount is a whole number of minor units, as decimal digits in a string with a `-` for a fall; divide by 10^`currency_digits` for units. A sum can pass 2^53, which a JavaScript `Number` rounds, so a client parses the strings as big integers (`BigInt`). The sums are exact. The one division, the cost per account, is rounded once, from the exact total; nothing is rounded twice. `src/ledger/totals.rs` tests the rounding.

The ledger's rules keep every cost with its corrections at zero or more, so no category and no month sums to less than zero. A month where one does anyway, through rows written past the rules, is a broken ledger: the read answers 500 and logs the month, and names no entry.

What it does not serve, and why:

- **How much media comes from storage nodes.** No node reports to the hub, and an app can fetch from a node directly, so the hub knows only what its relay sent, and a share made of that would claim a measurement. `node_share_basis_points` counts accounts instead.
- **What the platform stored and served.** The bytes the hub's own storage served per month, which metering totals (`ws_costs::platform_totals`): on a small hub they come close to one creator's reads in a month, which the rule "Counts only for their owner" keeps with that creator.
- **Single entries and their notes.** See "Decisions".

`accounts_at_close` counts the accounts of people. An organisation's bytes are in the platform's totals, so the people who divide the cost carry them. It is a count, and the plan's rule "Counts only for their owner" allows it: it is a platform total that belongs to no account and names none. It records nothing about what accounts did: an account counts from its creation to its deletion, used or not, so no table holds who was active when (principle 3). On a small hub it still tells something: the difference between two months shows how many accounts came and went, and with one account the cost per account is that person's share of the costs. See "Decisions".

Refusals:

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The query does not parse, has a parameter the route does not take, or one twice |
| `invalid_month` | 400 | `before` is not a month written as `YYYY-MM` |
| `invalid_limit` | 400 | `limit` is not a whole number from 1 to 120 |

### Entering costs through the hub

`POST /costs/entries` is a staff request requiring `enter_costs`. It takes in 1 to 120 entries, each with the same members as a line of the file (see "Members" below), checked by the same code. Rate limit class of `ws-api`: `staff`.

Body:

```json
{"entries": [
  {"id": "2026-11-servers", "month": "2026-11", "category": "infrastructure", "amount": "182.40", "currency": "EUR", "note": "invoice R-4711"},
  {"id": "2026-11-servers-credit", "corrects": "2026-11-servers", "amount": "-20.00", "currency": "EUR", "note": "credit note G-12"}
]}
```

Answer 201, or 200 when every entry was in the ledger already:

```json
{"added": 2, "already": 0}
```

A client whose answer was lost signs a new request with the same entries: the ledger ends as after one.

A request that adds to the ledger writes one `costs_enter` entry to the staff log, with one zero byte as its resource; one that adds nothing writes none. An owner finds what it added in the ledger by the day the entries were entered.

Refusals:

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The body is not JSON of this shape, or holds no entry or more than 120 |
| `invalid_entry` | 422 | A member breaks a rule; `pointer` names the entry and the member |
| `entry_conflict` | 409 | The ledger holds an entry with this id and other values; `pointer` names the entry |

One wrong entry refuses the whole request, and the answer names the first.

### Listing a month's entries

`GET /costs/entries?month=YYYY-MM` is a staff request requiring `enter_costs`. It answers every entry of that month, the running month too, however it was entered, so that a person finds the id a correction must name. It does not say who entered one: the ledger holds no staff id, and an owner finds who entered through the route on a day in the staff log. Rate limit class of `ws-api`: `staff`.

```json
{"entries": [
  {"id": "2026-11-servers-credit", "category": "infrastructure", "kind": "correction", "amount": "-20.00", "currency": "EUR",
   "corrects": "2026-11-servers", "note": "credit note G-12", "entered_on": "2026-12-03"}
 ],
 "next_after": null}
```

`amount` is written as it was entered, `corrects` is null for a cost, and `note` is empty without one. The latest `entered_on` comes first, then the ids downwards, up to 100 on a page; pass `next_after` as `after` for the next one. A `month` that is missing, given twice or not written so gets 400 `invalid_month`, an `after` that is not one entry id 400 `malformed`. An `after` the ledger does not hold gets an empty page.

## Entering costs from a file

The operator hands the hub its costs in a file of JSON lines, one entry per line, and takes it in with a command of `ws-api`:

```sh
cargo run -p ws-api -- --enter-costs costs-2026-11.jsonl
```

The command needs only `DATABASE_URL` and the other shared settings, and runs beside a running hub. Run it from the same version as the hub: it migrates nothing, and refuses a database that is not at the version of its own binary with exit status 1. On a database behind it, such as a new installation, start the hub of this version once first. On one ahead of it, or with a migration that differs from this binary's, run the command from the version of the running hub. It takes in every entry of the file or none:

```text
ws-api: 4 entries added to the cost ledger, 0 were in it already
```

A worked example, `costs-2026-11.jsonl`, for November 2026:

```json
{"id": "2026-11-servers", "month": "2026-11", "category": "infrastructure", "amount": "182.40", "currency": "EUR", "note": "invoice R-4711"}
{"id": "2026-11-review-gpu", "month": "2026-11", "category": "comment_review", "amount": "220.00", "currency": "EUR"}
{"id": "2026-11-salaries", "month": "2026-11", "category": "salaries", "amount": "5000.00", "currency": "EUR", "note": "with employer contributions"}
{"id": "2026-11-servers-credit", "corrects": "2026-11-servers", "amount": "-20.00", "currency": "EUR", "note": "credit note G-12"}
```

Enter a month's salaries as one entry, as the example does: the sum of every salary with what the employer pays on top, and keep who got what in your own records. The public read sums each day's entries per category, and a row of one entry shows that entry's amount, so a salary entered on its own, or on a day of its own, shows that person's salary. A correction of the salaries is one entry too, and shows its own amount.

Members:

| Member | Holds |
|---|---|
| `id` | 1 to 64 letters, digits, `.`, `_`, `:` or `-`. It names the entry for good: give each entry its own. Ids are case-sensitive: `Servers` and `servers` are two entries |
| `month` | `YYYY-MM`, not after the month of the take-in's day (see `entered` under "The platform's costs"). A cost only |
| `category` | One of the categories below. A cost only |
| `amount` | A decimal with exactly the currency's digits after the point, such as `182.40`. A cost is more than zero; a correction is not zero and may be negative. At most 10,000,000,000.00 either way |
| `currency` | `EUR`, `USD`, `GBP` or `CHF`, and the ledger's currency once it has one |
| `corrects` | The id of the cost this entry corrects. A correction only: it takes that cost's month and category, so it names neither |
| `note` | Optional, at most 500 characters on one line. Private: only staff with `enter_costs` read it |

Any other member is refused. Blank lines are skipped. The file is UTF-8 without a byte order mark: a file that starts with one is refused with a message that names it. A file holds at most 10,000 entries and 4 MiB.

Categories, in the order the public read lists them:

| Category | For |
|---|---|
| `infrastructure` | Servers, storage, bandwidth and the other running costs of the hub, apart from the comment review server |
| `comment_review` | The server that runs the comment reviewer, its own line by the plan |
| `payment_fees` | Fees of payment processing that the payments module does not record. What it records counts as borne by the platform, and entered here too it would raise the rate twice |
| `app_store_fees` | Fees of the app stores |
| `salaries` | Salaries, with what the employer pays on top |
| `other` | Everything else, such as legal and tax advice or domains |

The rules, which `src/ledger/plan.rs` checks before anything is stored:

- Taking the same file in again changes nothing: an entry whose id the ledger holds with the same values counts as "in it already". So a take-in whose answer was lost can run again, and two at once store each entry once.
- An entry cannot change. An id the ledger holds with other values, a note included, refuses the file. To fix a cost, add a correction that names it and carries the difference. To move a cost to another category, correct it to zero and enter a new cost.
- A correction names a cost of the ledger or of the same file, never another correction. A cost and its corrections never sum to less than zero.
- The first entry ever taken in sets the ledger's currency, and every later entry must be in it. Convert an invoice in another currency at the rate of the payment, and write the original amount in the note.
- One wrong entry refuses the whole file, and the command lists every wrong line, at most 50, then exits with status 1. For a file whose line 2 names no category of the list and whose line 4 changes a cost taken in before:

```text
ws-api: the cost ledger took in nothing from costs-2026-11.jsonl:
line 2: category is one of infrastructure, comment_review, payment_fees, app_store_fees, salaries, other
line 4: the ledger holds an entry 2026-11-servers with other values. An entry cannot change: write a correction that names it in corrects
```

A refusal goes to standard error and can name ids and amounts of the file, such as "c would sum to -2.00 EUR", never a note. A cron job or a log that keeps the command's output keeps those ids and amounts.

A take-in reads only the ledger entries its file names and the sums of the costs it corrects, so its time grows with the file, not with the ledger.

Use the route for the monthly costs a finance member enters from the admin app. Use the command for the first installation and for large files an operator keeps beside the database.

Entries arrive through the trait `CostSource`: a source reads its entries, each with its place for messages, and `ws_costs::take_in` checks them against the ledger and stores all or none. The file is the first source, `ManualFile`. An adapter for the invoices of a provider or an app store implements the same trait, async so it can fetch, adds a variant to `Source` and to the migration's check, and keeps the ids of its service, so that fetching the same invoice again changes nothing.

## The commission rate

The hub calls `settle_payments` every minute if it takes payments. It does what is due, one step for each call, and a hub that was off catches up in order. All days are UTC days of the database's clock.

1. **From the second day after a month** it stores the month's payments, once: volume, commission, support and what the platform bore. A total the payments module holds back stays empty, and the first later month that can show it holds it with its own.
2. **From the 15th day after a quarter**, once each of its three months has a cost in the ledger, it stores the rate with every number that produced it. The rate applies from the first day of the next month, so all charges of a month have one rate. The first quarter is the earliest that has such costs and is not over before the first month stored: a hub that starts in the middle of a quarter keeps the ceiling until the next one is over. What its payments left after the costs of the months before that quarter begins the reserve.

The formula, in whole minor units:

```text
left           = reserve before + commission + support - costs - borne - late costs
reserve        = left, at least 0
founders       = what left lacks to 0
reserve target = (costs + borne, at least 0) * 6 / 3, rounded down
top-up         = a fourth of (reserve target - reserve), rounded up; all of it if it is below 0
needed         = costs + borne + top-up - support
rate           = needed / volume, rounded down to 0.01 percent, from 0 to the ceiling of 10 percent
```

`StoredRate` answers the last rate set before this month, or the ceiling before the first. It waits for no lock.

- **A late cost**, entered after the rate of its quarter was set, changes no stored rate. The next calculation takes it out of the reserve.
- **A quarter without volume** gets the ceiling if anything is needed, and zero if not.
- **A month without a cost** holds the rate back, and the rate before stays. If a month cost nothing, the operator enters a cost and corrects it to zero.
- **An amount that is held back** does not count until it shows. So the rate gives no hidden amount away, and whoever sees both tables can repeat it.
- **Volume and commission of two rates in one total** show how much fell under each rate: when a total waited over a change of the rate, or holds a refund of a payment from before it. That can be one person's amount, without a name. Rejected: a total for each rate that waits for ten parts of its own, because a few refunds from earlier rates could hold every total back for good, and without a volume the rate stays at the ceiling.

## What it stores

| Table | Holds |
|---|---|
| `account_days` | One amount per account, UTC day and kind |
| `platform_days` | One amount per UTC day and kind, for the platform as a whole. It names no account |
| `applied_events` | The ids of the `usage.recorded` events already added |
| `ledger_currency` | One row: the ledger's currency, set by the first entry taken in. Triggers refuse every update, delete and truncate |
| `ledger_entries` | Every ledger entry: source, id, month, category, amount in minor units, the cost it corrects, the private note and the UTC day it was taken in. Triggers refuse every update, delete and truncate |
| `month_accounts` | One row per closed month: the number of accounts and the day the hub counted them. Triggers refuse every update, delete and truncate |
| `month_payments` | One row per month over: volume, commission, support and what the platform bore, empty where a total is held back. Triggers refuse every update, delete and truncate |
| `rates` | One row per quarter: the rate, the day it was set, and every number that produced it. `CHECK`s hold the sums. Triggers refuse every update, delete and truncate |

The ledger tables hold no account id and nothing about a person. The month totals are not stored: on each read the database sums the entries, so nothing can disagree with them.

Kinds and their units:

| Kind | Unit | Source |
|---|---|---|
| `stored_byte_seconds` | Byte-seconds: 1 GB kept all day is 86,400,000,000,000 | The hub's storage provider |
| `served_bytes` | Bytes | The hub's storage provider |
| `transcode_milliseconds` | Milliseconds a server worked on smaller versions of videos, by the hub's clock | The media module, after each job a server worked on |

Usage is keyed by an account that keeps a resource and the day, never by the account or device that asked for it. Nothing in this module, in the event or in the provider links a reader to what it read (principle 3).

A total stops at the largest `u128`, 2^128 - 1, and a `CHECK` keeps every stored amount at or below it. A sum past it is cut there rather than refused: a delivery that failed for good would block the erasure of every account its event names.

## How the storage provider measures

The rules live in `crates/ws-storage/src/meter.rs`. In short:

- **Stored bytes** come from the provider's own hold accounting: an account keeps the bytes of each of its holds that has a size, while the hold is live. Pending uploads, which the quota counts, are not charged until they become holds. A metering step takes a provider clock reading T and charges each hold that was live at the step before (the cursor) over the time from the cursor to T or to the hold's end, whichever comes first, split at UTC midnight. The cursor is stored in `storage.metering` and moves to T in the same transaction that publishes the usage event, so no second is charged twice and none is lost to a crash.
  - Exact: a hold whose row did not change during the interval, also when it ended inside it.
  - Not exact: a hold that started during an interval is charged from the cursor, and a hold renewed or resized during an interval is charged at its new row for the whole interval. A hold that ended and that the sweep removed before the step, or that the ending of an account removed, is not charged for its time in the interval. Each of these is off by at most one interval of that hold's bytes.
  - After a downtime: the hub runs one step at start, before restart recovery and before it serves, renews leases or sweeps, and tries it five times. Nothing else changes a hold while the hub is down, so a hold that ended during the downtime is charged up to its end and not a second longer, and a hold that recovery attaches or raises, or a lease renewed after the restart, is charged from that step on. The ending of an account that the worker runs during the downtime removes that account's holds before the step: the account is deleted and charged nothing, and the platform total still has the bytes until the sweep removes them.
  - A start whose first step fails all five tries: the hub logs the error and starts anyway, unless it lost its claim on the provider state. Recovery, renewals, uploads and the sweep then change holds before the next step that succeeds charges the downtime, so a hold they start, raise or remove is off by at most its bytes over the time from the last step before the downtime to the next step that succeeds, as for any change inside an interval: the downtime and every interval whose step failed after the start, more than after a first step that succeeded.
- **Served bytes** are counted in memory as the download route hands each chunk to the reader's connection, keyed by day and content id, from the first metering step of the process on. A step charges an object's bytes to one account at most: the account of the attached generation, the uploader whose bytes the provider serves, if it has a live hold with a size on the object at T and no other account had a hold on the object, with a size or without, at any moment from the cursor to T. Everything else counts for the platform only: an account that only leases the object, an uploader that shares the object with another account, a deleted uploader, an uploader whose hold ended, and the uploader of the sealed photo of a private message, since the number would tell its sender when it was opened. So does any load that asked for it (section 8.1 of the storage binding). So an uploader never sees the reads of a post on this hub by another account that holds the same bytes, also not after a second account uploaded them again (the provider keeps the first upload and discards the copy) and not when it names the object in a new manifest later. The provider counts every request for the content id, though: reads through a post elsewhere that names this provider for the bytes, and requests by anyone who knows the content id, count for the uploader. In return the uploader learns that another account holds the bytes, because its served count stops, the same kind of fact the quota already shows for holds without a size; and any account can switch the uploader's served-bytes charge off by leasing the object, which under-charges the uploader and shows nothing about readers. Not exact: a second account's hold that ended and that the sweep or an account ending removed before the step does not switch the charge off for that interval, so the uploader can see at most one interval of reads while another account still held the bytes.
- Counts that a failed or raced step took go back into memory. A crash loses the served bytes counted since the last step that committed: one interval while steps succeed, more while they fail. A clean shutdown waits up to 5 seconds for a step in flight and one last step, so it loses no served bytes unless those steps take longer or requests are still running when the shutdown deadline passes. A step whose commit the server finished but whose answer the hub never got, such as on a broken connection, puts its served counts back too, so the next step charges those bytes a second time. The counts keep at most 16,384 pairs of day and content id in each of 16 shards, chosen by the first digest byte, 262,144 in all; bytes of an object whose shard is full count for the platform only, and are never charged to an account, until a step commits and empties the counts. Content ids can be chosen to fill one shard, which sends the bytes of about a sixteenth of all objects to the platform only until then. The hub's own check of an upload reads the object too; it serves nobody and is not counted.
- `bins/ws-api/src/metering.rs` is the sink: it locks the standing of the charged accounts, drops every account but those of active people and of organisations, and publishes the rest as `usage.recorded` events of at most 500 entries each, all in one statement. Right before the lock it arms the server's `transaction_timeout` with `WS_STORAGE_METER_LOCK_TIMEOUT_MS`, 3000 milliseconds by default. The step runs four statements after it begins to lock (the lock, the read of deleted accounts, the publish of every event and the move of the metering cursor) and its commit, and the server ends the transaction when the limit passes, also while the hub is idle between two statements. So the step holds the standings for at most that limit, which the hub refuses to set above 4000 milliseconds, one second below the five seconds an account deletion waits for a lock. The read of the holds before the lock runs under `WS_STORAGE_METER_READ_TIMEOUT_MS`, 30 seconds by default. A step that runs out of either limit, or that someone cancels, commits nothing, its served bytes wait for the next step, and the hub logs the error "metering step was cancelled or exceeded its statement timeout" with the setting to raise. It logs it once for each failed step, so the error repeats every interval while steps keep failing. A start whose first step fails all five tries logs the same words, says that the hub starts without the step, and starts. A role or database setting the session inherits can end a step too: a `transaction_timeout` that ends it during the read of the holds is reported as the read's limit.
- The lock and the publish grow with the number of accounts a step charges. One step is tested for 10,000 charged accounts with four entries each (two kinds over two days, the most a step writes for each account while every step succeeds, since steps are at most an hour apart), under the default limit (`bins/ws-api/tests/metering.rs`). A step after a downtime or after failed steps writes one stored entry for each account and each UTC day since the cursor, and served entries for each day the counts span, so it takes longer; if it does not fit its limit, every later step covers more days and fails too, until the limit is raised. A hub with many more holders needs a higher limit, and past the largest one a way to lock that does not grow with them (see "Not here yet"). Until then, every step of such a hub fails and logs the error, and the hub serves anyway, but no usage reaches this module.

## Decisions

These are the rules and defaults of the first version. The project owner may change any of them.

### Metering

| Decision | Chosen | Rejected, and why |
|---|---|---|
| An object several accounts hold | Each holder is charged its full stored bytes. The platform total counts each object with a live hold with a size, and each served byte, once. Objects from before per-account accounting have no holds, so the platform's stored totals miss their bytes | Splitting the cost between holders: one account's usage would change when another account starts or stops holding the same bytes, which tells it that someone else holds them. The quota already charges each holder in full |
| Who is charged for served bytes | The account of the attached generation, the uploader, only for an interval in which it was the only account with a hold on the object: its own hold with a size is live at the step, and no other account's hold, with a size or without, was live at any moment from the cursor to the step. Everything else counts for the platform only, and so does the sealed photo of a private message | Every holder: any account could name someone else's object in a manifest and read that object's view counts from its own usage, which the plan's "Counts" rule forbids. The reader: it would link the reader to what it read. The uploader at the time of the download: the counts would have to keep each download's uploader, more state for an error of at most one interval |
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
| Transcoding | Milliseconds of processing time | Seconds: too coarse for short clips. Compute-dollars: a price, not usage |
| Redelivered events | The id of every added event stays in `applied_events` for good, so a redelivery adds nothing | Removing ids after a while: a delivery late enough would count twice. The table grows by one row per usage event; a step publishes one event per 500 entries: one entry per account that keeps bytes and day, and one more for each account charged that day for serving its uploads |
| Platform totals after a deletion | They stay as they were. A deletion changes no past day | Taking the account's share out: the platform did use those bytes, and the totals name nobody |
| Usage of a deleted or unknown account | Dropped by the sink, and again by the handler, under a lock of the account's standing. It counts for the platform only | Keeping it until the erasure: a late event could bring a deleted account's rows back. An unknown account: the hub never made it, so there is nobody to charge |
| How long a step holds account standings | At most `WS_STORAGE_METER_LOCK_TIMEOUT_MS`, 3000 milliseconds by default, 100 to 4000, from just before the lock to the commit. The server's `transaction_timeout` enforces it, and all events go out in one statement | One second per statement: it does not bound the time between statements, and four statements plus the round trips came close to the five seconds a deletion waits. One transaction per batch: the cursor move and the events would no longer commit together, so a crash between them could charge time twice or lose it. A fixed limit: a hub with more holders could never finish a step. A limit above 4000: a deletion behind a slow step could time out. The bound assumes a deletion waits the full five seconds: a `lock_timeout` below five seconds that the database role or the database sets shortens that wait and the margin with it |
| How long the read of the holds may run | `WS_STORAGE_METER_READ_TIMEOUT_MS`, 30 seconds by default, 100 to 600000 milliseconds, reported like the lock limit | No limit: the read scans every live hold with a size on each step, grows with them, and holds the provider's ownership fence while it runs |
| What one step is tested for | 10,000 charged accounts with four entries each, the most a step writes per account while every step succeeds, under the default limit of 3000 milliseconds. A debug build on a loaded machine takes about 0.8 seconds for the whole step | A larger count: the test would slow CI down, and a debug build on a busy runner needs a wide margin below the limit to stay deterministic |
| Paging | By day, with `before` and a limit, newest first | An opaque cursor: a day is already a stable, public position in the caller's own list |
| The worker's handler state | `ws_app::handler_state` adds the identity module's account standing, so the handler can lock it | Building the state in each binary: the worker had a bare pool, where the lock is unavailable |

### Ledger

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Money | Whole minor units: `bigint` per entry, at most 10^12 either way, sums in `i128`, served as decimal strings with the currency and its digits | Floats: they lose cents. Decimal strings in units in the API: every client would parse them again, and minor units are what payment services use |
| The hub's currency (owner decision) | Set by the first entry taken in, stored once in `ledger_currency`, never changed. Four currencies with two digits: `EUR`, `USD`, `GBP`, `CHF`. An operator whose first file was in the wrong currency has no way out but the database owner | A setting: it can change while stored amounts cannot, and every past amount would then be served under the new code. Any ISO code: each needs its digits, and a list nobody uses is untested. Open for the owner: a `--currency` the first take-in requires, so the currency is never set by accident |
| An entry in another currency | Refused; the operator converts at the rate of the payment and writes the original in the note | Storing each entry's currency and converting when read: the total would depend on a rate source and a day, a number nobody can trace to an invoice |
| Changing an entry | Never: an entry is corrected by a later entry that names it and carries the difference. Triggers refuse every UPDATE, DELETE and TRUNCATE of `ledger_entries`, `ledger_currency` and `month_accounts`, so no statement of the hub can change or remove an entry, the currency or a month's number of accounts. They do not bind the database owner, who can disable or drop a trigger, drop a table, or set `session_replication_role` to replica | Editing with a history table: a second record of the same entry that can disagree with the first. Deleting: a public number would change without a trace |
| A correction's month and category | Those of the cost it corrects, copied into its row; a foreign key over source, id, month and category holds the copy equal | A correction that names its own month or category: it could move a cost between lines unnoticed. A move is a correction to zero and a new cost, both visible |
| How the operator enters costs | A file of JSON lines that `ws-api --enter-costs` takes in, all or none | The staff route alone (`POST /costs/entries`, which came later and stands beside the file): a first installation has no staff member yet, and a file on the host can hold more entries than one request takes. SQL by hand: no checks, no line numbers, and a typo is public. A folder the worker watches: it runs unattended, and its errors go to a log nobody reads at that moment. CSV: notes with commas need quoting rules; the hub parses JSON already, and one line is one entry |
| Which schema the command needs (owner decision) | The version of its own binary: `ws-api --enter-costs` checks every module's migrations with `ModuleRegistry::check_migrated` and refuses otherwise, migrating nothing | Migrating first, as the hub does at start: a command an operator runs by hand would upgrade every module's schema under a running hub of an older version, which then refuses its next start |
| The same file twice, or a split over files | The operator's ids decide: the same id with the same values is the entry already there, with other values the file is refused | A hash of the line as the id: a fixed typo would become a second entry. A digest of the file: the same entries split over other files would count twice |
| A file with one bad entry | Refused whole, with every wrong line named | Taking the good lines: the ledger would hold half a file, and the next run of the fixed file would have to tell which half |
| Which months a cost may name (owner decision) | The month of the take-in's day and earlier, back to 0001-01. A mistyped month, such as 2006 for 2026, stays in the public list for good: a correction to zero still serves it, with a total of 0 | Later months: no invoice comes from the future, and an early salary entry for next month is a typo more often than a plan. Open for the owner: an earliest month, such as the month the ledger's migration ran, which would refuse such a typo |
| Which clock decides the day of an entry | The database's, through `costs.ledger_today()`, read after the take-in holds the ledger's lock, with the latest `entered_on` of the ledger as a floor. The rows up to a day stay the month at the end of that day, whatever clock a machine has. A database clock that runs ahead puts entries on a day that has not come yet, and later take-ins on that day until the clock reaches it. Tests replace the function, as the database owner, to set the day. The database owner can replace the function as well. A day that is ever ahead, from a replaced function or a clock that ran ahead, also lets costs of months up to that day's month in | The clock of the machine that runs the command: a second machine whose clock is behind, or a take-in that waits for the lock across midnight, lands on a day before one already served. A day parameter of `take_in` for tests: a way to set the day in the hub's own code, which a caller could pass from any clock |
| Categories | A closed set: the plan's lines (salaries, the comment review server, payment and app store fees, infrastructure) and `other` | Free text: two spellings of one category would split a line of the public page |
| What the public sees (owner decision) | Months and categories: the totals, the sums per category, and every entry summed per category, kind and day it was taken in. Single entries, their ids and their notes reach only staff with `enter_costs`. A row of `entered` with `entries` 1 shows that one entry's amount, though not its id or note: on a day the operator took in a single entry of a category, the public sees that entry's amount. In a small team an entry can be one person's salary, so the operator enters a month's salaries as one entry ("Entering costs from a file" says so), and a row of the category `salaries` then shows the team's salaries, not a person's. The ledger does not enforce this | Serving each entry with its note: a note can name a supplier, and every salary entered on its own would show, on any day. Dropping `entries`: a row of one entry still shows that entry's amount, so it would not keep a single salary private, and a later take-in on a listed day whose corrections cancel would change no sum, with only `entries` to show it. The category `salaries` of a team of one is that person's salary anyway; the plan asks for that line, so the owner should know it |
| How a change after the fact shows (owner decision) | Per month, every entry, costs and corrections, summed per category, kind and the UTC day of the take-in (`entered`), with the number of entries of each row. The trace is per day: a reader can rebuild the month as it stood at the end of each day, and a second take-in on a day already listed shows as a changed sum and number of entries of that day's rows, or as a new row of that day | Only the corrections per day: a cost entered late for a finished month, the normal case for a late invoice, changed the total with no trace. A time to the second or a revision number per take-in: a reader could rebuild states within a day, at the price of a second piece of state or of publishing when the operator works. Only the corrected total: a reader could not tell that a number changed. Every single entry: see the line above |
| The number of accounts | The accounts the hub held, created and not deleted, when it closed the month, called `accounts_at_close`. Stored once and never changed | "Active" accounts by sign-ins or requests: a record of who was active when, which principle 3 and the plan's "Counts" forbid. Counting later from the identity module's tables: a deleted account keeps no creation time, on purpose, so a past month's number would change with each deletion |
| What the number of accounts reveals on a small hub (owner decision) | `accounts_at_close` for every closed month, whatever the number. The difference between two months shows how many accounts came and went, and with one account the cost per account is that person's share | Serving no count, and no cost per account, below a threshold of accounts: it hides the comings and goings on a small hub, and the page then has no cost per account for it |
| When a month is closed | Within a minute of its end while the hub runs: the hub tries every minute, and the first try in the month after stores the count, with the day it counted | A count exactly at the end: it needs each deleted account's creation time. Closing a month later than the month after: a count of another month shown as this one's; such a month has no count, and its cost per account is null |
| How the module learns the count | `ws_core::AccountCount`, which the identity module implements with the rows of `identity.accounts`, read in the closing transaction | Events of creation and deletion summed in this module: a second count beside the accounts table that can drift, and a late delivery would change a closed month. The identity module publishes no creation event either |
| When the rate is set | From the 15th day after the quarter, when each month has a cost | On the first day, before the invoices are in: a rate without them is too low, and the next one too high. When a member of staff says so: the plan says it is calculated, not chosen |
| A cost entered after its rate | Comes out of the reserve in the next calculation | Setting the rate again: a stored rate never changes. Counting it as a cost of the next quarter: the reserve target would grow by it twice over |
| Two processes at once | Both take the ledger's lock, and the second finds the step done. The primary key is the last guard | A lock of its own: a cost could come in between two reads of the ledger |
| The payments of a month | Stored once | Read from the payments ledger each time: whether a total is held back depends on the months before |
| An amount that is held back | Left out of the rate, and the rate is higher until it shows | Counted at once: a reader could work it out from the rate |
| Missing reserve (owner decision) | Each rate asks for a fourth of what is missing | All of it at once: the first years' rate would be higher. Equal parts by a fixed plan: a second piece of state, which a late cost or a bad quarter would upset |
| Ceiling and months of reserve (owner decision) | Constants of this module, stored with each rate | Settings, as the plan says: two processes with different ones would answer two rates before the first is stored |
| Payments on a hub that takes none | `payments` and `commission` are null | Zeros: a client would claim that the platform earned nothing |
| An amount that waits | Null in its month, and left out of the difference | Leaving the field out: a client could not tell it from an older hub. A difference that counts it: it would give the amount away |
| When the next rate applies | The hub serves the quarter and the day | A client that works out the day: the rule would stand in two places. The day of the calculation alone: a reader would take it for the day of the change |
| Storage nodes on the cost page (owner decision) | The share of accounts that have one connected, counted once as the month closes. Hidden while fewer than five accounts, but not none, are the share or the rest, the number under which the transparency report hides counts too | The share of media served from nodes, as the plan said: nobody can measure it. The number of accounts with a node: with `accounts_at_close` beside it, one more account in a month points at whoever announced theirs |
| Where the platform runs (owner decision) | The provider's name and the address of its own statement, as settings. The page says whose statement it is, and that Whitespace does not check it | A sentence of ours about the energy: a claim we cannot prove. Hetzner as a default: another operator's hub would name a provider it does not use |
| What an account costs (owner decision) | An estimate in the app: the account's own usage times two prices the operator states from the provider's price list | The account's share of the infrastructure costs by its share of the platform's usage: whoever divides the two learns what everybody else used, and on a new hub a gigabyte would seem to cost what all servers do. Prices in the code: they differ by provider and change |
| A month without entries | Left out of the read | Served with zero: nobody entered its costs, which is not a cost of zero |
| Paging | By month, with `before`, 12 a page by default, 120 at most, newest first. The database sums the entries of at most 120 months and hands the hub one row per month, category, day and kind, so the memory of a read does not grow with the number of entries or their notes | An opaque cursor: a month is a stable, public position. Reading the entries and summing them in the hub: a read of a large ledger held every entry, notes included, in memory |
| Caching | `public, max-age=3600` | `no-store`: each open of the cost page reads the database for numbers that change a few times a month. A day: a change after the fact would stay hidden that long |
| Rate limit | `cost_read`, 600 a minute per client, no account budget | `post_read`, 6000 a minute: a page that sums the entries of up to ten years in the database is not a scroll read. Another class's budget would also tie this route to reads it has nothing to do with |
| Bounds | An entry at most 10^12 minor units either way, an id at most 64 bytes, a note at most 500 characters, a file at most 4 MiB and 10,000 entries | No bounds: an operator file is trusted input, but a wrong file of any size should fail fast, and sums must stay far inside `i64` |
| The staff route's bound per request | 120 entries: a person enters a month, not a year, and 10 entries per category over 6 categories with corrections leaves room | The file's 10,000: a person at a screen who sent 10,000 entries got no feedback for minutes. No bound: a request whose answer was lost could retry with any size, but a bound protects the lock time |
| One staff log entry per request that adds to the ledger (owner decision) | Who entered and when, once per request | One per ledger entry: each would hold the same actor and resource. One also when nothing was added: a repeat that changed nothing would show as a second act |
| The staff log's resource is one zero byte | The log wants at least one byte, and an entry's id is text of 1 to 64 bytes that a person chose | A hash of the ids: it needs the ids to check. The first entry's id: a request of several entries names one |
| No amount and no note in the log | The log records who acted. An owner reads the entries by their `entered_on` day | The total amount: for a request of one salary entry it is that person's salary. The number of entries: it says nothing the day does not |
| Listing a month's entries writes nothing to the staff log (owner decision) | The log records acts, and reads of what a person wrote or a reporter's name, as a case holds them. The ledger holds nothing about an account, and the readers are the people who enter it. The lists of members, cases and complaints write nothing either | An action `costs_read`: the page lists the month after every entry, so the log would hold two entries for each act, and each read would wait for the log's lock |
| The list comes in pages | 100, as the staff log's: a file can bring 10,000 entries into one month, each with a note | The whole month in one answer: its size would have no bound |

## Events

The module publishes nothing. It subscribes to two events; the ledger uses none:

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

`src/store.rs` gives the transaction: it locks the standing of every charged account before any lock of this schema, adds the event id, then adds the amounts of active people and of organisations and the platform amounts in key order. A deletion either commits first, and the handler skips the account, or waits, and the erasure removes what the handler wrote.

## Account deletion

The handler removes every row of the account in `account_days` in one statement. It is idempotent. Usage that arrives after the deletion is dropped, so no row comes back. The platform totals stay. From the moment the hub accepts the deletion, the usage route answers 401 to the account's former devices, or 410 `account_deleted` to a request already authenticated.

The ledger holds no account id and nothing about a person: `ledger_currency`, `ledger_entries` and `month_accounts` name no account, and a deletion changes none of them. Neither do `month_payments` and `rates`, which hold only days, sums and rates. A deletion lowers the number of accounts of the next month the hub closes, never that of a closed month. The database search of `bins/ws-api/tests/deletion.rs` covers the first three with rows in them.

## Account export

The module adds the section `costs` to the account export of the identity module (bundle format in `crates/modules/identity/README.md`):

| Kind | Data |
|---|---|
| `usage` (one per day and kind, oldest first) | `day`: `YYYY-MM-DD`, `kind`, `amount`: decimal digits as a string |

The section holds every finished UTC day; the current day appears in exports from the next day on.

The ledger adds nothing to the export: none of its rows is about an account.

## Tests

- `src/totals.rs`: proptest of the aggregation against a model ledger, with any order and any redelivery.
- `src/tests.rs`: the store against the same model; and the ledger's bounds, kept in the code and in the migration's checks: an entry at each bound of the code (ids with every allowed byte, the longest id and note, the largest amount either way, every currency and category) taken in through `take_in`, and one step past each bound written by SQL, which the database refuses.
- `tests/usage.rs`: usage from the outbox to the route once, amounts past the `u64` range, a sum past the `u128` range, the stranger test, paging, the current day left out until it is over, every refusal, deletion with late usage, the export, and the current day left out of the export until it is over.
- `crates/ws-storage/src/meter.rs`: the midnight split, the served counts, nothing counted before the first step, and the bound of the counts.
- `crates/ws-storage/tests/metering.rs`: byte-seconds per holder, the midnight split, a hold that ends inside an interval, a restart after ten days in which one hold ended and one was renewed, served bytes for a sole uploader and for nobody of an object two accounts hold, an uploader whose hold ended, a deleted uploader, a copy uploaded by a second account whose reads the first uploader never sees (also after it names the object again), a second hold that ended inside an interval and still switches the charge off for it, an unmetered read, a restart, a failed sink, two steps at once, and a read of the holds past its limit.
- `bins/ws-api/src/metering.rs`: a shutdown with a step in flight, a raced last step, the retries of the first step, the message of a step that ran out of time, the errors that still stop the start, and an error logged for each failed try and each failed interval step.
- `bins/ws-api/tests/metering.rs`: a download at the hub's provider through the outbox to the owner's route, then a search of every table for the reader's account id, device key id and address; an object that two accounts hold, whose reads neither of them sees; a restart whose first step charges the downtime before recovery attaches a pending upload; a restart whose first step fails every try, which logs the error, starts, serves, and charges the downtime from the old cursor at the next step; a step that holds the standings too long, which commits nothing and keeps its served bytes; a step idle between two statements, which the server ends at the limit; a step for 10,000 charged accounts with four entries each, across a fixed midnight, under the default limit; the sink with more than 500 entries and accounts that are deleted or unknown; and the last step of a clean shutdown.
- `bins/ws-api/tests/deletion.rs`: the costs rows before and after a deletion, a metering step between the deletion and its handlers that must not name the account, and the `costs` section of the export. The search runs with rows in the ledger and a closed month, and the ledger is unchanged after the deletion. A closed month keeps its number of accounts from the identity module when accounts are created and deleted afterwards, and the public read serves it through the production middleware with its cache header.
- `src/ledger/mod.rs`, `src/ledger/manual.rs`, `src/ledger/plan.rs`: months, amounts, ids and notes; the file's format and a name for every wrong line; and the ledger's rules, each refusing at its line.
- `src/ledger/totals.rs`: proptest of the month totals against a plain sum, for any split of entries with corrections over files taken in on any days that never go back, any order within a file, and every file taken in a second time; the total and each category equal to the sums of `entered`, and every entry counted in `entered` on its day; and the rounding of the cost per account.
- `tests/ledger.rs`: a file taken in twice, two take-ins at once, a take-in that waits for one in progress, a read that answers while a take-in holds its lock, a take-in whose clock is behind landing on the latest day the ledger holds, a take-in that waits for the lock across midnight landing on the day it gets it, the migration's own day function answering the UTC day in a session of another time zone, a bad file that takes in nothing and names its line, a correction that counts the stored corrections of its cost from earlier files, a file whose first line is in another currency than the ledger's, an entry with another amount or another note refused, the database refusing every update, delete and truncate of the three tables, a correction and a late cost that show in `entered` on their days in order, a correction that raises a cost served as a correction, the rows up to a day summing to the month as it was served then, a category that sums to less than zero failing the read, two closings of a month at once storing one count, the public read as a stranger without a signature (an empty ledger, the order, paging, the current month, a month without entries, nothing private served), a last page of exactly `limit` months, every refusal of the query, and the number of accounts of a closed month with accounts created and deleted afterwards and a month the hub never closed.
- `bins/ws-api/tests/process.rs`: `ws-api --enter-costs` on a file twice, on a file with a bad line, and on a database behind its version, ahead of it, or with a migration that differs, which it refuses with the advice for each and leaves unchanged; and the running hub closing the month that ended.

Every test runs on a manual or a fixed clock, or on Tokio's paused clock, with these exceptions. The processes of `process.rs` read the system clock. The test of `costs.ledger_today()` reads the database's clock before and after and asserts a day between the two. The suites of `bins/ws-api` sign their requests with the system clock, which the hub checks them against. None reads the wall time where a UTC midnight could change its result. None waits a fixed time to let something happen; the restart whose first step fails waits the pauses between its tries, shortened to 150 milliseconds in all. The tests of the time limits let the database server's own timer end a step, and wait for that.

## Not here yet

- On the app's footprint screen (`apps/mobile`, `/footprint`): a chart, and usage on a node.
- On the app's cost page (`apps/mobile`, `/platform-costs`): a chart over time and a download of the numbers.
- Adapters of `CostSource` other than manual entries. The fees of payments need none: the payments module records them, and they count as borne by the platform. Hetzner offers no invoice by an API (see [infra/README.md](../../../infra/README.md#does-the-api-give-the-bill)). The app stores report their fees only to an account we do not have, and support is paid on the website. Until one of these changes, a program can write the file that `--enter-costs` takes in: the ids make a second run change nothing.
- Changing the ledger's currency, and currencies with other than two minor digits.
- A check of the system clock before a month is closed. A system clock far ahead closes a month that has not ended, with the accounts of that moment, and the count stays: the triggers keep it, and the closing in the real month after finds it. A fix: skip the closing while the system clock and the database's `now()` differ by more than an hour.
- Validators for the cost months. A cached answer carries the `x-request-id` of the caller that first got it, and there is no `ETag`, so `If-None-Match` always gets the whole answer.
- Storage providers the hub does not run: they report nothing to the hub.
- A read of the platform's usage totals. `ws_costs::platform_totals` reads them; see "The platform's costs" for why the public read does not serve them.
- Exact stored bytes for holds that start, change or are removed inside an interval. It needs the time of every hold change, a second accounting beside the provider's.
- Telling reads of the uploader's own posts apart from other requests for its bytes. Anyone who knows a content id can raise its uploader's served bytes by requesting the object, and a post on another hub that names this provider counts for the uploader. That must be solved before any bill uses served bytes.
- Charging a long gap in parts, a day at a time. After a downtime or failed steps whose gap touches N UTC days, one step writes N stored entries per account, and a step that does not fit its limit never fits again.
- A way to lock the standings that does not grow with the number of holders. A step locks every account it charges and publishes all their entries within one limit of at most four seconds, so past some number of holders no step can commit. Locking in parts needs a design change: the cursor and the events of a step commit together today.
- A read of the holds that does not grow with their number. Each step scans every live hold with a size, then groups and sorts them. It has a time limit, but nothing keeps it short; that needs running totals kept beside the holds, a second accounting.
