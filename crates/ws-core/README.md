# ws-core

The base every Whitespace backend module builds on. See the crate docs (`cargo doc -p ws-core --open`) for the full rules; this file is the short version.

## Module trait

A feature is a type that implements `Module`. The `ModuleRegistry` checks names, mounts routes with their OpenAPI description and runs migrations. Each module owns the Postgres schema named after it and depends on no other module crate.

## Cross-module interfaces

A module that needs another module's records takes a trait from this crate, implemented by the owning module and installed in the `AppState` by the binary. A trait that reads or writes another module's tables does so on the caller's connection, inside the caller's transaction.

| Trait | Implemented by |
|---|---|
| `RequestVerifier` | The identity module |
| `StaffRequestVerifier`, `StaffLog` | The staff module |
| `KeyDirectory`, `KeyRecords`, `AccountStanding`, `AccountCount`, `ReadingAccess`, `OrganisationAccounts` | The identity module |
| `FollowGraph`, `BlockCheck` | The social module |
| `ActsFor` | The organisations module |
| `Pages` | The organisations and the projects module, each for its own pages |
| `ManifestRecords`, `MediaDelisting`, `MessageAttachments`, `ConnectedNodes` | The media module |
| `ManifestUsers`, `PublishedPosts` | The posts module |
| `PublishedComments` | The comments module |
| `HubDirectory` | The directory module |
| `CommentReviewer` | The reviewer binary or service |
| `MailSender` | `ws-mail`, in a worker with `WS_MAIL_HOST` |
| `HubRecordSigner`, `DerivationSigner` | The hub binary (holds the media key) |
| `MessageTagger` | The hub binary (holds the franking keys) |
| `MessageChecker` | The hub binary (holds the franking keys) |
| `Conversations` | The messaging module |
| `PaymentProvider` | `ws-stripe`, on a hub with `WS_STRIPE_KEY` |
| `CommissionRate` | The costs module (`StoredRate`) |
| `PaymentCosts` | The payments module (`LedgerTotals`) |
| `ProjectMembers` | The projects module (`MemberRecords`) |

## Places

`areas.tsv` is the list of places a post can be about, and `Area` reads it. [Decision 0012](../../docs/decisions/0012-explore-collections-and-places.md#3-places) says why the list ends where it does.

- **Countries:** those of ISO 3166-1 as CLDR has them, and Kosovo.
- **Regions:** the first division by ISO 3166-2, in the EU, the EEA, Switzerland and the United Kingdom, from 100,000 people.
- **Towns:** in the same countries, from 100,000 people in the town or in the municipality that has its name. A town that is a region of its own stands once, as the region. Nicosia is in as a capital, although its municipality alone has fewer.

An id never changes its meaning and is never used again. A line that goes takes the place off its posts, so take one out only if it is wrong.

`node scripts/areas.mjs` makes the file from CLDR and Wikidata, and says at its top how. A person chooses the towns, since Wikidata does not call Manchester a city and does call a part of Hamburg one. Where a source is wrong or late, the correction stands in the script with its reason. Which region belongs to which country follows ISO 3166. Read every line that changes, for names above all.

The names of regions are CLDR's, so German ones often say what the region is ("Kreis Cluj") and English ones do not. Where a region has the name of its town, the script writes "Zürich (region)", and where a town has that of its country, "Luxembourg (town)": a post shows the name alone.

## Payment traits

Four traits for money. Three are from steps 1 to 3 of `docs/decisions/0006-money.md`. The payments module uses `CommissionRate` and `PaymentProvider`, and `ProjectMembers` from step 21, which says who a project's money is divided between. A hub takes payments only with a provider in its settings.

### PaymentProvider

What the hub asks of the payment provider: connected accounts with their onboarding link, how to find one again whose answer got lost, Checkout sessions, charges, subscriptions, transfers and their reversals, refunds, disputes, payouts, balances, and the verification of webhooks. A refund is always of the whole charge. A reversal names its amount, since a lost dispute below the charge takes only a part back.

Provider object ids are newtypes per kind (`ChargeId`, `TransferId`, ...), so a charge id cannot be passed where a transfer id belongs. A `ProviderError` tells a caller what it must tell apart: `Transient` (the call may have taken effect), `Refused` (it did not), `IdempotencyConflict` (the key was used for another call) and `NotFound`. Its strings are for the hub's logs only and are never shown to a person.

Every call that creates something takes an idempotency key, except the ones for a Checkout session and an onboarding link, which cost nothing when nobody opens them. A key keeps the first answer, refusals and server errors included, unless the call failed before it began. So a caller repeats an unknown outcome under the same key and a refusal under a new one. The documentation of the trait says how long a key holds and what to do after that.

An object carries its state, and one read answers it:

- A Checkout session is open with its address, completed but unpaid, paid with its charge, or expired.
- A session that is `monthly` begins a `PaymentSubscription`, which names its newest paid charge and how long that month runs. `renew_subscription` allows the one month after it, on a charge with the `transfer_group` the hub gives. A month nobody asked for is not charged, and the subscription ends. No page of Stripe was read for this yet; step 17 of the decision says what has to be shown.
- A charge whose fee the provider has not settled has `settled: None`. The caller reads it again later. `created_at` is when the supporter paid, by which the split of a project is chosen.
- A transfer holds its reversals. `list_transfers` finds it by the hub's payment id, and its metadata names the intent.
- A refund names the balance transaction that took its money, or `None` while it waits. A refund and a payout can fail after they succeeded.
- A dispute lists the funds withdrawn, with the first fee, and the funds reinstated. An inquiry has none. `Lost` can still become `Won`. A fee for countering a dispute, or a later one of the card network, names no dispute: only `list_balance_transactions` shows it.

A connected account and the platform each have a balance, and `BalanceOwner` says whose a call reads or pays out. The provider pays nothing out of a connected account by itself. `list_balance_transactions` answers every movement of the platform's balance, so the reconciliation finds what no webhook named.

`verify_webhook` answers a `VerifiedWebhook`: the event, from a closed enum whose `Other` stands for all the hub does not need, and the provider's id of it, which is the same in every delivery, so the handler can drop a repeat. An event only names the object that changed, and the handler reads it.

What the trait says about Stripe follows these pages of docs.stripe.com, read on 2026-12-22: `api/idempotent_requests`, `api/checkout/sessions/object`, `api/checkout/sessions/create`, `api/refunds/object`, `refunds`, `api/disputes/object`, `disputes/how-disputes-work`, `disputes/arbitration`, `api/payouts/object`, `api/balance_transactions/object`, `reports/balance-transaction-types`, `connect/separate-charges-and-transfers`, `connect/account-balances` and `connect/manual-payouts`.

### CommissionRate

The current commission rate in basis points (hundredths of a percent), as a `BasisPoints` that cannot exceed 10 000. The costs module sets it once a quarter. `FixedRate` holds one rate, for tests only.

`BasisPoints::split` splits an amount into the commission, `floor(amount * rate / 10 000)`, and the rest. The two always sum to the amount.

### PaymentCosts

What the costs module reads from the payments module for a period: the volume with the commission on it, the support to the platform, and what the platform bore. The amounts are signed, because a refund counts on the day it is entered and can outweigh the payments of the period.

A total is `None` when a reader could work out from it what one person gave or got. A caller that publishes a total never asks for it again over a period that overlaps.

The hub passes the implementation to `ws_costs::settle_payments`, and calls that only if it has a payment provider.

### The test double

`InMemoryProvider` in `payment_double` is a provider in memory with ids that count up and a clock the test sets. It refuses what a provider refuses:

- An idempotency key stands for one call with all its parameters, for 24 hours. The same call again gets the first answer again, a refusal included, and another call is an `IdempotencyConflict`.
- The transfers of a charge that are not reversed come to at most its amount, less a refund that did not fail and what lost disputes took. A transfer before the fee is settled is refused.
- A transfer and a payout need the available balance they draw on, and a reversal needs it on the connected account. A refund the balance does not cover waits. A dispute takes its money even below zero.
- The reversals of a transfer come to at most its amount, and a charge is refunded once, unless its refund failed.
- A charge with an open dispute takes no transfer and no refund, and one with a lost dispute no refund. An inquiry blocks neither. A transfer made before the dispute can still be reversed.
- A payout of a connected account needs an account that is `Enabled`. So does a transfer, and a source charge that exists, in the same currency. It gets the `transfer_group` of the charge.
- A checkout, a transfer and a payout of zero are refused, and so is a checkout that expires less than 30 minutes or more than 24 hours away.

Its controls play the other side: set an account's status, complete a checkout paid or unpaid, charge the month of a subscription or fail it, settle a charge, move a refund or a payout, open an inquiry or a dispute, end a dispute, move the platform's balance, sign a webhook. `fail_next` fails the next call that changes state, and a `Fault` says whether the call ran and what its key keeps. A control refuses to leave a final state.

It is simpler than a provider in four ways. A month has 30 days, and a test decides when the month that is due is charged. Settling a charge makes its money available at once, so there is no pending balance. A repeat after any refusal answers the refusal, also where a provider would not have begun the call. Money set aside or taken for a connected account's negative balance moves only when a test says so.

## Decisions

| Decision | Chosen | Rejected |
|---|---|---|
| A program nobody hears of | Its row in `programs` stays for 30 days, then the next report of another removes it | Keeping rows for good: a server given back would stay on the operators' page until somebody deletes it by hand |
| Money type | `Money`: u64 minor units with an ISO 4217 `Currency`. Checked arithmetic for add and subtract | A decimal type: more complex, and all provider APIs use integer minor units |
| Commission rounding | `floor` (round down): the recipient gets the rest, and commission plus remainder always equals the amount | `ceil` (round up): the platform would take up to one minor unit more than the rate says |
| Provider error enum | Four variants, for what a caller must tell apart | A single string error: a caller cannot branch on what happened without parsing text |
| Provider id newtypes | One newtype per object kind, wrapping String | A single `ProviderId` type: a charge id passed as a transfer id compiles |
| Webhook event enum | Closed, and each event only names its object | Events that carry amounts and states: they arrive late and out of order, and a handler could trust them. A provider's raw event type: a handler could not match exhaustively |
| Test double gating | `cfg(any(test, feature = "testing"))`, with a `testing` feature that adds no dependency. The types a webhook carries derive serde's traits only there | `cfg(test)` alone: tests in other crates could not reach the double |
| Lists for the reconciliation | Balance transactions, and lists of refunds, disputes and payouts for what moved no money yet or whose answer got lost | Lists of charges and reversals by time as well: the balance transactions name them, and Stripe lists reversals only per transfer |
| A dispute's money | Its balance transactions | A `withdrawn` flag and a fee: a returned fee and a late win would each need another field |
| A subscription | Charges a month only after `renew_subscription` for it | One that runs until it is cancelled: whoever is away then lets it charge |
| An appeal | Part of `DisputeStatus::Open`: the money stays withdrawn and the outcome is open, so the hub does the same | A variant of its own, which every handler would treat like `Open` |
| States the hub does not know | A variant with the provider's word for a dispute and a balance transaction. An unknown refund or payout status counts as on its way and is read again | Guessing the nearest state: a transfer could leave during a dispute nobody understood |
| Payouts of the platform and of connected accounts | One set of calls with a `BalanceOwner` | A second set of calls for connected accounts, with the same rules written twice |
| The double's keys | Forgotten after 24 hours of the test's clock, as the provider's are, so a test fails when a caller repeats an old call without listing first | Keys that hold forever: simpler, and kinder than a provider |
| `PaymentCosts` on a hub without payments | The hub does not ask | A stand-in that answers zero: nobody could tell it from a month without payments |
| Who holds back a total that names one person | The implementer of `PaymentCosts`, which knows the parts | The caller, which would need to learn how many people stand behind each total |
| `PaymentTotals` amounts | Signed minor units in the currency the caller names | `Money`, which cannot fall below zero |
| Which towns are in the list of places | A person adds an id, the script finds the name and the region | All that Wikidata calls a city with enough people: it leaves out towns, takes in parts of cities, and has many twice |
| The list of places in the hub | A file in the binary, read once | A table: each change of the list would be a migration, and every test would need it filled |
| BasisPoints cap | 10 000 (100%). The plan's ceiling is 1 000 (10%), but the type covers the full range so a future change to the ceiling does not change the type | 1 000: a rate above 10% is refused at construction, which couples the type to the plan's ceiling |
