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
| `KeyDirectory`, `KeyRecords`, `AccountStanding`, `AccountCount` | The identity module |
| `FollowGraph`, `BlockCheck` | The social module |
| `ManifestRecords`, `MediaDelisting` | The media module |
| `ManifestUsers`, `PublishedPosts` | The posts module |
| `PublishedComments` | The comments module |
| `HubDirectory` | The directory module |
| `CommentReviewer` | The reviewer binary or service |
| `HubRecordSigner`, `DerivationSigner` | The hub binary (holds the media key) |
| `PaymentProvider` | No provider yet: only the test double |
| `CommissionRate` | `FixedRate`, until the costs module computes the rate |
| `PaymentCosts` | The payments module, once it exists |

## Payment traits

Three traits for money, from steps 1 to 3 of `docs/decisions/0006-money.md`. No module uses them yet.

### PaymentProvider

What the hub asks of the payment provider: connected accounts with their onboarding link, Checkout sessions, charges, transfers and their reversals, refunds, disputes, the platform's own payouts, and the verification of webhooks. Reversals and refunds are always of the whole amount.

Provider object ids are newtypes per kind (`ChargeId`, `TransferId`, ...), so a charge id cannot be passed where a transfer id belongs. A `ProviderError` tells a caller what it must tell apart: `Transient` (the call may have taken effect, and a retry may succeed), `Refused`, `IdempotencyConflict` (the key was used for another call) and `NotFound`. Its strings are for the hub's logs only and are never shown to a person.

Every call that creates something takes an idempotency key, except the ones for a Checkout session and an onboarding link, which cost nothing when nobody opens them. The documentation of the trait says how long a key holds and what to do after that.

A charge whose fee the provider has not settled has `settled: None`, in `read_charge` and in `list_charges`. The caller reads it again later.

`verify_webhook` answers a `VerifiedWebhook`: the event, from a closed enum, and the provider's id of it, which is the same in every delivery, so the handler can drop a repeat.

### CommissionRate

The current commission rate in basis points (hundredths of a percent), as a `BasisPoints` that cannot exceed 10 000. `FixedRate` holds one rate and reads nothing. The first quarters will use it at 1 000 basis points, the plan's ceiling of 10 percent.

`BasisPoints::split` splits an amount into the commission, `floor(amount * rate / 10 000)`, and the rest. The two always sum to the amount.

### PaymentCosts

What the costs module reads from the payments module for a range of months: commission earned, support to the platform, commissionable volume and the costs the platform bore, one row per month and currency. The amounts are signed, because a refund counts in the month it happens and can outweigh that month's payments.

A hub without a payments module has no implementation of the trait. The costs module will learn that from an accessor of `AppState` that answers `None`, as `AppState::comment_reviewer` does on a hub without a reviewer, and leaves the fields out. A month without a payment event, in contrast, has no row in the answer.

### The test double

`InMemoryProvider` in `payment_double` is a provider in memory with ids that count up and a clock the test sets. It refuses what a provider refuses:

- An idempotency key stands for one call with all its parameters, for 24 hours. The same call again answers the same object, and another call is an `IdempotencyConflict`. A refused call leaves its key free.
- A charge has left its amount, less its fee, less what was transferred and not reversed, less what was refunded. A transfer above that is refused, and so is one before the fee is settled.
- A transfer is reversed once, and a charge is refunded once.
- A charge with an open or lost dispute takes no transfer and no refund. A transfer made before the dispute can still be reversed.
- A transfer needs a source charge that exists, in the same currency, and an account that is `Enabled`.
- A checkout, a transfer and a payout of zero are refused.

Its controls play the other side: set an account's status, complete or fail a checkout, settle a charge, open and end a dispute, move a payout, sign a webhook, refuse the next call that changes state, or let that call take effect and time out. A control refuses to leave a final state.

It holds no balance, neither the platform's nor a recipient's, so it refuses no payout and no reversal for lack of money. A test of that case uses `refuse_next`.

## Decisions

| Decision | Chosen | Rejected |
|---|---|---|
| Money type | `Money`: u64 minor units with an ISO 4217 `Currency`. Checked arithmetic for add and subtract | A decimal type: more complex, and all provider APIs use integer minor units |
| Commission rounding | `floor` (round down): the recipient gets the rest, and commission plus remainder always equals the amount | `ceil` (round up): the platform would take up to one minor unit more than the rate says |
| Provider error enum | Four variants, for what a caller must tell apart | A single string error: a caller cannot branch on what happened without parsing text |
| Provider id newtypes | One newtype per object kind, wrapping String | A single `ProviderId` type: a charge id passed as a transfer id compiles |
| Webhook event enum | Closed, with the events the decision names | An open enum or a provider's raw event type: a handler could not match exhaustively, and provider types would leak |
| Test double gating | `cfg(any(test, feature = "testing"))`, with a `testing` feature that adds no dependency. The types a webhook carries derive serde's traits only there | `cfg(test)` alone: tests in other crates could not reach the double |
| A charge without a settled fee | It is listed, with `settled: None`: a reconciliation that looks back 48 hours would otherwise miss a charge that settles later | Leaving it out of `list_charges` |
| The double's keys | Forgotten after 24 hours of the test's clock, as the provider's are, so a test fails when a caller repeats an old call without listing first | Keys that hold forever: simpler, and kinder than a provider |
| `PaymentCosts` without a payments module | No implementation at all | A stand-in that answers an empty list: the cost page could not tell it from months without payments and would show zero |
| `MonthlyCosts` amounts | Signed minor units with one currency for the row | `Money`, which cannot fall below zero and would let one row mix currencies |
| BasisPoints cap | 10 000 (100%). The plan's ceiling is 1 000 (10%), but the type covers the full range so a future change to the ceiling does not change the type | 1 000: a rate above 10% is refused at construction, which couples the type to the plan's ceiling |
