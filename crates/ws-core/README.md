# ws-core

The base every Whitespace backend module builds on. See the crate docs (`cargo doc -p ws-core --open`) for the full rules; this file is the short version.

## Module trait

A feature is a type that implements `Module`. The `ModuleRegistry` checks names, mounts routes with their OpenAPI description and runs migrations. Each module owns the Postgres schema named after it and depends on no other module crate.

## Cross-module interfaces

A module that needs another module's records takes a trait from this crate, implemented by the owning module and installed in the `AppState` by the binary. Each trait runs queries on the caller's connection, inside the caller's transaction.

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
| `HubRecordSigner` | The hub binary (holds the media key) |
| `PaymentProvider` | The Stripe adapter or the test double |
| `CommissionRate` | The costs module (or `FixedRate` in the first quarters) |
| `PaymentCosts` | The payments module (or `NoPayments` without one) |

## Payment traits

Three traits for money, added by decision 0006.

### PaymentProvider

The payment provider behind which Stripe Connect or another provider stands, with 15 async methods: connected accounts (create, read, account link), checkout (create), charges (read, list), transfers (create with `source_transaction` and `transfer_group`, list by group), transfer reversals (reverse), refunds (create), disputes (read, list), platform payouts (create, list), and webhook verification.

Provider object ids are newtypes per kind (`ChargeId`, `TransferId`, ...) so a charge id cannot be passed where a transfer id belongs. Errors are a closed enum: `Transient` (a retry may succeed), `Refused` (the provider refused for good), `IdempotencyConflict` (the key was used with other parameters), `NotFound`. The trait never exposes a provider's raw message.

Idempotent calls: `create_transfer`, `reverse_transfer`, `create_refund` and `create_platform_payout`, each by their `idempotency_key` parameter. `create_checkout` is not idempotent: each call creates a new session.

Webhook events are a closed enum of seven variants: `CheckoutCompleted`, `TransferCreated`, `DisputeCreated`, `DisputeWon`, `DisputeLost`, `PayoutPaid`, `PayoutFailed`. Monthly support events are not here (step 19).

### CommissionRate

The current commission rate in basis points (hundredths of a percent), as a `BasisPoints` type that cannot exceed 10 000. `FixedRate` holds the rate at a fixed value, used in the first quarters at the 10 percent ceiling (1 000 basis points).

`BasisPoints::split` splits an amount into commission and remainder: commission is `floor(amount * rate / 10 000)`, remainder is the rest. The two always sum to the amount.

### PaymentCosts

What the costs module reads from the payments module: commission earned, support to the platform, commissionable volume and platform-borne costs per month and currency. `NoPayments` is the stand-in for a hub without a payments module: it returns no data.

### The test double

`InMemoryProvider` in `payment_double` (behind `cfg(any(test, feature = "testing"))`): an in-memory provider with deterministic ids (they count up), no clock of its own, and the following invariants:

- Idempotency: same key and parameters returns the first result; different parameters returns `IdempotencyConflict`.
- A transfer cannot exceed what its source charge has left (charge minus fee minus prior transfers plus reversals and refunds).
- A reversal cannot exceed the transfer.
- A refund cannot exceed the charge.
- A transfer to an account that is not `Enabled` is refused.

Controls: complete or fail a checkout, enable or disable an account, open/win/lose a dispute, fail the next transfer or payout, make the next mutating call time out after the state was changed, and produce a signed webhook payload for any event.

## Decisions

| Decision | Chosen | Rejected |
|---|---|---|
| Money type | `Money`: u64 minor units with an ISO 4217 `Currency`. Checked arithmetic for add and subtract | A decimal type: more complex, and all provider APIs use integer minor units |
| Commission rounding | `floor` (round down): the recipient gets the rest, and commission plus remainder always equals the amount | `ceil` (round up): the platform would take a fraction of a cent more than the rate says, and commission plus remainder could exceed the amount for small values |
| Provider error enum | Four variants that tell a caller what it must tell apart: retry, refused, idempotency conflict, not found | A single string error: a caller cannot branch on what happened without parsing text |
| Provider id newtypes | One newtype per object kind, wrapping String | A single `ProviderId` type: a charge id passed as a transfer id compiles |
| Webhook event enum | Seven variants, closed, matching the events the decision names | An open enum or a provider's raw event type: a handler could not match exhaustively, and provider types would leak |
| Test double gating | `cfg(any(test, feature = "testing"))` with a `testing` feature that adds no dependency. Inner `#![allow]` for the hostile-input lints, with a reason: the state comes from the double, not from strangers | `cfg(test)` alone: integration tests in the same crate and tests in other crates could not reach the double |
| PaymentCosts stand-in | `NoPayments` returns an empty list, following the costs module's rule that absent fields are absent, not zero | A `None` without a type: every caller must handle `Option` |
| BasisPoints cap | 10 000 (100%). The plan's ceiling is 1 000 (10%), but the type covers the full range so a future change to the ceiling does not change the type | 1 000: a rate above 10% is refused at construction, which couples the type to the plan's ceiling |
