# 0006: How money flows through the platform

Status: proposed, 2026-12-22. Applies to the payments module and the parts of the costs, organisations and staff modules it touches. Nothing of phase 7 is built. The lawyer and the tax adviser must answer the questions at the end before the first live payment.

## Decision

We add one `payments` module that owns every record of money on the hub: support payments, collaboration and partnership charges, transfers to recipients, refunds, disputes and the commission. The payment provider sits behind a `PaymentProvider` trait in `ws-core`, so a test double stands in for Stripe in every test and a second provider could follow. The hub's record of money is an append-only double-entry ledger: every entry has two legs between named accounts, and the legs sum to zero. Amounts are whole minor units with a currency, never floats. The provider is Stripe Connect with separate charges and transfers (docs.stripe.com/connect/separate-charges-and-transfers, read 2026-12-22): the platform creates the charge on its own Stripe account, then transfers funds to the connected accounts of the recipients. The platform is the merchant of record, carries refunds and chargebacks, and decides when to transfer.

The smallest version that moves real money safely is one-off support to a person and to the platform, in euros, with the ledger, the commission at the ceiling of 10 percent and the revenue lines on the cost page. It includes refund and dispute handling, reconciliation, receipts, the supporter's and recipient's own lists, the export and deletion handlers, and the terms a supporter agrees to, all before the first live charge. Monthly support, goals, support to organisations and projects, collaborations, partnerships, splits and the directory come after, each as a step that the ones before it do not need. Everything that needs no live Stripe account and no adviser's answer can be built and tested first.

Whether the platform may receive a gift on its own Stripe balance and pass it on seven days later, as version 1 does, is itself a question for the lawyer (the payment-institution question). Every build step up to the first live charge does not wait for the answer.

Rejected: separate modules for support, agreements and payouts. Each would need its own schema for the same ledger, and the boundary test already stops modules from depending on each other, so splitting the payment logic would force every cross-cutting rule (the commission, the ledger's double-entry invariant, the reconciliation) into `ws-core` traits that only one module implements. One module with the provider behind a trait is simpler and loses nothing the plan asks for.

## Criteria

1. The platform never becomes a payment institution.
2. No module crate depends on another (AGENTS.md, `crates/ws-app/tests/module_boundaries.rs`).
3. State changes converge: every webhook, retry and reconciliation leads to the same state (docs/engineering.md, "Operations that change state converge").
4. Card data never touches the hub.
5. Amounts are whole minor units, never floats (costs module pattern, `crates/modules/costs/README.md`, "Ledger").
6. Counts and totals are only for their owner, except raised totals and splits the recipient made public (docs/PLAN.md, "Counts").
7. The provider trait covers enough that every test runs against the double and a second provider could follow (docs/PLAN.md, "Pluggability").

## Comparison

| | Separate charges and transfers | Destination charges | Direct charges |
|---|---|---|---|
| Merchant of record | The platform | The platform (with `on_behalf_of`: the connected account) | The connected account |
| Who carries refunds and chargebacks | The platform's balance is debited (docs.stripe.com/connect/separate-charges-and-transfers, read 2026-12-22) | The platform's balance, or the connected account with `on_behalf_of` | The connected account |
| One charge, several recipients | Yes: one charge, several transfers at different times | No: one charge ties to exactly one connected account | No: the charge lives on the connected account |
| Delayed transfer for collaborations | Yes: the platform controls when to transfer | No: the transfer is part of the charge | Not applicable |
| Refund reverses transfer | No: the platform must reverse transfers itself (docs.stripe.com/connect/separate-charges-and-transfers, read 2026-12-22) | Automatic | Handled by the connected account |

Rejected: destination charges, because they tie a charge to exactly one recipient, which does not work for a project's split (one charge, several recipients), and they cannot delay the transfer for a collaboration's approval step.

Rejected: direct charges on the connected account. The platform would not be the merchant of record, and each connected account would handle its own disputes, which the plan does not want ("a dispute goes to the platform", docs/PLAN.md, "Partnerships").

## 1. Modules and who owns what

One new module, `payments`, in `crates/modules/payments`, schema `payments`. It owns the payment ledger, the transfer intents, connected account states, support records, and agreement records. It depends on no other module crate. It meets the other modules through `ws-core`:

| Need | Interface | Implemented by |
|---|---|---|
| Who the recipient is (version 1: an individual) | `PaymentRecipient` trait in `ws-core`: account or project id, members and shares | The organisations or projects module, once projects merge; for version 1, the payments module returns the individual account |
| Revenue and costs reach the cost page | `PaymentCosts` trait in `ws-core` (new): commission earned and support to the platform per month, commissionable volume per quarter, platform-borne fees and losses | The payments module |
| The commission rate | `CommissionRate` trait in `ws-core`: the current rate | The costs module, which the plan says sets it once a quarter |
| Account standing | `AccountStanding` (already in `ws-core`, `crates/ws-core/src/records.rs`) | The identity module |
| Staff actions in the log | `StaffLog` (already in `ws-core`, `crates/ws-core/src/staff.rs`) | The staff module |

`CostSource` stays in the costs module (`crates/modules/costs/src/ledger/mod.rs`), where it is defined. The payments module cannot depend on it. Instead, `PaymentCosts` in `ws-core` lets the costs module read what it needs from the payments module without either depending on the other. Fees a recipient bore are not the platform's costs and never enter the cost ledger. Chargeback losses the platform itself bore raise next quarter's rate under the plan's commission formula (docs/PLAN.md, "Commission at cost").

Rejected: placing `CostSource` in `ws-core` and having payments implement it. `CostSource` accepts only `Change::Cost` entries in six cost categories (`crates/modules/costs/src/ledger/mod.rs`); it cannot carry revenue.

The `PaymentProvider` trait in `ws-core` covers: creating a connected account and reading its status, creating an account link for onboarding, creating a Checkout session, creating a charge, reading a charge and its balance transaction (including the fee), listing charges, creating a transfer with `source_transaction`, listing transfers for a charge, reversing a transfer, creating a refund, listing refunds, reading a dispute, listing disputes, creating a subscription and cancelling it, reading the payout schedule and setting it, and verifying a webhook signature. A test double implements the trait with in-memory state and returns deterministic ids and fees. Every test of the payments module runs against the double.

Rejected: a trait with only single-object reads. The reconciliation job and onboarding flow need list calls and account links.

## 2. The record of money in the hub

An append-only double-entry ledger in the `payments` schema. Each entry has two legs between named accounts, and the legs sum to zero. The accounts:

| Account | Holds |
|---|---|
| `provider_balance` | The platform's balance at Stripe |
| `payable:{account_id}` | What the platform owes a specific recipient |
| `commission_earned` | Commission revenue |
| `fees_recipient` | Provider fees borne by the recipient (passed through at cost) |
| `fees_platform` | Provider fees borne by the platform (the fee on support to the platform, dispute fees, unrecoverable chargebacks) |
| `support_platform` | Support given to the platform |
| `losses` | Chargebacks the platform could not recover |

Each entry carries a UUIDv7 id, a kind, the Stripe object id, the two accounts, the amount in whole minor units, the currency, the parent entry where applicable, a timestamp, and the commission rate that applied (stored at the time of the charge). Creating an entry is guarded by a unique index on `(kind, stripe_object_id)`, so a webhook that arrives twice inserts once. A webhook that arrives out of order (transfer before charge) queues the event and processes it when the charge entry exists. No entry is ever updated or deleted; a correction is a new entry.

**Transfer intents.** A transfer is not a ledger entry until the provider confirms it. The intent to transfer lives in a table `transfer_intents` with states: `due` (the charge succeeded and the transfer period has passed), `sent` (the provider accepted the create-transfer call), `failed` (the provider refused it). A transfer call names the charge it pays out from with `source_transaction` (the Stripe parameter name, docs.stripe.com/connect/separate-charges-and-transfers, read 2026-12-22) and carries an idempotency key derived from the intent's id. Stripe keeps idempotency keys for 24 hours; a retry later than that first reads the transfers that exist for the charge through the trait's list call, to avoid paying twice. Only when the provider confirms the transfer (through the webhook or the reconciliation job) does the hub write the settled `transfer` entry to the ledger.

**Commission rounding.** The commission is rounded down to the minor unit (`floor`). The recipient gets the rest: `charge - fee - floor(charge * rate)`.

**Reconciliation.** A job in `ws-worker` runs on a schedule and reads the provider's records of the last 48 hours through the trait: charges, transfers, refunds, reversals, disputes and connected-account states. It uses the same code path as the webhook handler, so a lost webhook is repaired. Where the hub holds an entry the provider does not, it raises a `payments.reconciliation_mismatch` event for staff. The job runs further back once a week (configurable) to catch events older than 48 hours.

Rejected: a table of payments with mutable states instead of a ledger. Mutable states violate the convergence rule (docs/engineering.md).

**Ledger entries for each event (10 euro support to a person, Stripe fee 0.55 euros, commission rate 10%):**

| Event | Kind | Debit account | Credit account | Amount |
|---|---|---|---|---|
| Charge succeeds | `charge` | `provider_balance` | `payable:recipient` | 10.00 |
| Fee recorded | `fee` | `payable:recipient` | `fees_recipient` | 0.55 |
| Commission recorded | `commission` | `payable:recipient` | `commission_earned` | 1.00 |
| Transfer confirmed | `transfer` | `payable:recipient` | `provider_balance` | 8.45 |

After all four: `provider_balance` net 10.00 - 8.45 = 1.55 (the fee and commission stay on the platform's balance). `payable:recipient` net 10.00 - 0.55 - 1.00 - 8.45 = 0.00. Each entry's legs sum to zero. The 8.45 equals `10.00 - 0.55 - floor(10.00 * 0.10)`.

**Support to the platform (10 euros, fee 0.55):**

| Event | Kind | Debit | Credit | Amount |
|---|---|---|---|---|
| Charge | `charge` | `provider_balance` | `support_platform` | 10.00 |
| Fee | `fee` | `support_platform` | `fees_platform` | 0.55 |

No commission, no transfer. `support_platform` net 9.45. `fees_platform` net 0.55. The fee on support to the platform is a platform cost and shows on the cost page.

**Refund (of the 10 euro charge, Stripe does not return its fee):**

| Event | Kind | Debit | Credit | Amount |
|---|---|---|---|---|
| Refund | `refund` | `payable:recipient` | `provider_balance` | 10.00 |
| Fee not returned | `fee_retained` | `fees_platform` | `payable:recipient` | 0.55 |
| Commission reversed | `commission_reversal` | `commission_earned` | `payable:recipient` | 1.00 |
| Transfer reversed | `transfer_reversal` | `provider_balance` | `payable:recipient` | 8.45 |

The refund debits the platform's balance. The transfer reversal returns funds from the connected account. The unreturned fee becomes a platform cost.

**Dispute opened (Stripe debits the platform for the charge amount plus a dispute fee):**

| Event | Kind | Debit | Credit | Amount |
|---|---|---|---|---|
| Dispute | `dispute` | `payable:recipient` | `provider_balance` | 10.00 |
| Dispute fee | `dispute_fee` | `fees_platform` | `provider_balance` | 15.00 |

**Dispute lost:** the transfer reversal and commission reversal entries are the same as for a refund. If the reversal fails because the connected account's balance is insufficient (docs.stripe.com/api/transfer_reversals, read 2026-12-22: a reversal is possible "only if the destination account has enough balance"), the platform carries the loss:

| Event | Kind | Debit | Credit | Amount |
|---|---|---|---|---|
| Reversal failed | `reversal_failed` | `losses` | `payable:recipient` | 8.45 |

**Dispute won:** the charge amount and dispute fee are returned.

| Event | Kind | Debit | Credit | Amount |
|---|---|---|---|---|
| Dispute won | `dispute_won` | `provider_balance` | `payable:recipient` | 10.00 |
| Dispute fee returned | `dispute_fee_returned` | `provider_balance` | `fees_platform` | 15.00 |

## 3. One support payment, end to end

**The web surface.** The plan says support is paid on the website and the app links out (docs/PLAN.md, "Support", "Paying"). The app's web build already exists (`apps/mobile`, exported with `pnpm --filter @whitespace/mobile export:web`). The support page is a route in the web build, at `/support/{handle}`.

**How a person on the phone pays.** No sign-in in an external browser. The app sends the hub a signed request that names the recipient, the amount, the supporter's visibility choice and the adult statement. The hub creates the provider's hosted checkout for exactly that and answers its address. The app opens it in the external browser. The browser shows only the provider's Checkout page and the hub's plain result page (a "thank you" or an error). Card data never touches the hub: Stripe Checkout is a hosted payment page (docs.stripe.com/payments/checkout, read 2026-12-22). The web build, which has its own enrolled key, follows the same signed-request flow. Whether the stores allow the amount to be chosen in the app before the link out is part of the owner's store-rules check (docs/PLAN.md, open question 4). If they do not, the choice of amount happens on the web page, which then needs a handoff the design rejects (see below); the answer matters and the owner must confirm before the build.

Rejected: a handoff token that signs the browser in. That would be a new bearer credential, against the house rule that no security property rests on the browser alone (docs/PLAN.md, "Staff and roles": "the key does depend on the browser"; the signed-request scheme means the external browser carries no session of its own).

Rejected: support without an account in version 1. Without an account there is no way to hold the per-supporter limits or show a person what they gave.

**Who the supporter must be.** Signed in, because the hub records who gave. An adult: the plan says "giving and receiving money needs an adult" (docs/PLAN.md, "Support"). The repository holds no date of birth: the identity module's schema (`crates/modules/identity/migrations/0001_identity.sql`) stores accounts, device keys, revocations and replay records, but no age or date of birth. Version 1: the supporter states that they are an adult when they give (the statement and its time are stored with the payment). A recipient's age is checked by the provider's identity check at onboarding: Stripe runs identity verification ("Identitaetspruefung") on Express accounts (docs.stripe.com/connect/express-accounts, read 2026-12-22); the platform does not see the identity documents. Whether self-attestation is enough for supporters is a question for the lawyer.

**One-off support of 10 euros to a person.** The flow:

1. The supporter opens the app, enters 10 euros and chooses visibility. The app sends a signed request to the hub with the amount, the recipient, the visibility choice and the adult statement.
2. The hub validates the request, checks the per-supporter daily cap, and creates a Stripe Checkout session on the platform's account, with `mode: 'payment'` and no `transfer_data`, for 10.00 euros.
3. The hub answers the Checkout session's URL. The app opens it in the external browser.
4. The supporter completes the Checkout page. Card data stays with Stripe.
5. Stripe sends a `checkout.session.completed` webhook. The hub verifies its HMAC-SHA256 signature (docs.stripe.com/webhooks, read 2026-12-22) and processes it idempotently by the session id.
6. The hub reads the charge's balance transaction to learn the exact Stripe fee: the `balance_transaction` object's `fee` field, an integer in minor units (docs.stripe.com/api/balance_transactions/object, read 2026-12-22). If the balance transaction is not yet available (async payment methods), a background job retries.
7. The hub writes the `charge`, `fee` and `commission` ledger entries in one transaction, as the table in section 2 shows. The `payable:recipient` balance is now 8.45.
8. A transfer intent is created with state `due`. After seven days (see section 8) the worker sends the transfer to the provider with `source_transaction` set to the charge, and an idempotency key derived from the intent id.
9. When the provider confirms the transfer, the hub writes the `transfer` entry. `payable:recipient` goes to zero.
10. The recipient sees the support in their list. The supporter's name follows their visibility choice.

**Monthly support.** A Stripe subscription (`charge_automatically`) that creates a charge each month. The hub stores the subscription id. An `invoice.paid` webhook records the successful month; `invoice.payment_failed` marks the month as failed and notifies the supporter. After the final retry (Stripe retries with exponential backoff for up to 3 days, docs.stripe.com/webhooks, read 2026-12-22; Smart Retries for subscriptions, docs.stripe.com/billing/subscriptions/overview, read 2026-12-22), the subscription moves to `past_due` or `canceled`, and the hub records the state. The supporter can stop monthly support at any time for the future: the hub cancels the subscription at the end of the current period.

**A goal.** A target amount with a description. Every payment to the goal is tagged. The bar shows the total divided by the target. No deadline (docs/PLAN.md, "Support", "Kinds").

**Support to the platform.** No transfer and no commission. The charge stays on the platform's Stripe balance. The ledger entries are those in the second table of section 2. The costs module reads the total through `PaymentCosts` and lists it as revenue on the cost page (docs/PLAN.md, "Cost transparency", "Commission at cost": "support given to the platform carries no commission"). The fee the provider takes on support to the platform is a platform cost and shows as such.

**Support to an organisation and to a project.** Same flow as support to a person. For a project, the charge triggers the split (section 4).

## 4. A project's split

The plan's rules (docs/PLAN.md, "A project's money"):

- The owner sets each member's share and the fund's share, as integers that sum to a denominator D.
- The platform pays each member straight to their connected account.
- A share counts once the member has accepted it.
- A change applies only to money that arrives after it.
- The owner never holds money from a share another member has accepted (docs/PLAN.md, "A project's money").

**How the split runs.** The fee and the commission come off the gross charge first. The split runs on `N = charge - fee - commission`, the net amount. Each member with an accepted share `si` gets `floor(N * si / D)`. The fund (or the last member by account id when there is no fund) gets the remainder so the sum is exactly N.

A member can accept a share only with a payout account the provider has enabled, so no transfer ever waits for onboarding. A share not accepted goes to the fund in the formula itself: the denominator for the split is the sum of accepted shares plus the fund's share, and the unaccepted shares are excluded. This means transfers always sum to N.

Rejected: allowing a member to accept a share without a payout account and holding a pending transfer. That creates a platform-side hold of funds, which is the payment-institution question (section 5), and it conflicts with the plan's rule that "the owner never holds money from a share another member has accepted."

Rejected: rounding up for some members. The sum would exceed the payment.

## 5. Collaborations and partnerships

**Collaborations.** The plan's flow (docs/PLAN.md, "Requests and collaborations"):

1. Terms are structured data signed by both parties, stored in the payments module.
2. The paying side pays. The hub creates a charge on the platform's account.
3. The charge lands on the platform's Stripe balance. The hub does not transfer until the deliverable is approved. With separate charges and transfers, the platform controls when to transfer, so "holding" is simply not transferring yet.
4. The deliverable is approved. The hub creates the transfer minus fee and commission.
5. If nobody confirms within a deadline the terms set, or either side disputes, the case goes to a staff member with the `Finance` role (docs/PLAN.md, "Staff and roles": "Finance: enter and correct costs; later, payouts and the tax reports"; `crates/modules/staff/README.md`: the `finance` role holds `enter_costs`), who decides in the staff log. The `StaffLog` entry is committed before the provider is called, as the `ServerReboot` action does (`crates/ws-core/src/staff.rs:225-228`: "the entry commits before the service asks the provider, so it records the request, not that the server rebooted").

**States of an agreement.** `draft`, `negotiating`, `signed`, `paid`, `delivered`, `approved`, `disputed`, `completed`, `cancelled`.

**Partnerships.** A monthly subscription on the platform's account. Each month's charge waits for the organisation's confirmation before the transfer.

**The payment-institution question.** Version 1 itself rests on the lawyer's answer: the platform's balance receives a gift and passes it on seven days later. What does not wait for the answer: every build step up to the first live charge (the ledger, the provider trait, the double, the commission arithmetic, the split arithmetic). What a "no" would change:

- **With destination charges** (rejected above for other reasons): the connected account is the merchant of record for each charge when `on_behalf_of` is set. The connected account carries refunds and chargebacks directly. The commission would be taken as an `application_fee_amount` parameter on the charge. The ledger would record the application fee instead of a separate commission entry. Holding money for a collaboration until approval may not be possible at all, since the funds move to the connected account as part of the charge.
- **With direct charges**: the connected account handles all disputes. The platform would take its commission as an `application_fee`. Collaboration holds would not be possible.

The design isolates the question: if the lawyer says the platform may not hold funds in its own balance, the charge type changes and the ledger entries change with it, but the schema, the split arithmetic, the reconciliation and the cost-page integration stay.

Rejected: an authorisation captured later (an auth-and-capture has a 7-day limit for most card networks, too short for a collaboration).

## 6. The commission

The plan's formula (docs/PLAN.md, "Commission at cost"): the costs module sets the rate once a quarter. The rate is the last quarter's costs plus any reserve top-up, less support to the platform, divided by the last quarter's volume. The ceiling is 10 percent.

- The rate lives in the costs module, in a table `commission_rate` with the quarter, the rate as a fraction in minor units (numerator and denominator, both integers), and the inputs that produced it. The costs module exposes it through `CommissionRate` in `ws-core`.
- The costs module reads from the payments module through `PaymentCosts` in `ws-core`: the commissionable volume per quarter, commission earned, support to the platform per month, and platform-borne fees and losses (the fee on support to the platform, dispute fees, chargebacks the platform could not recover). These show on the cost page as: revenue from commissions, support to the platform, platform-borne payment costs, and the difference.
- A payment learns the rate at the time of the charge: the payments module reads `CommissionRate` and stores the rate with the ledger entry. A rate change after the charge does not change the commission of past payments.
- The Stripe fee passes through "at cost": the hub reads the balance transaction's `fee` field (docs.stripe.com/api/balance_transactions/object, read 2026-12-22). The commission is calculated on the gross amount: `floor(charge * rate)`. The recipient gets `charge - fee - floor(charge * rate)`.
- The first quarters sit at the 10 percent ceiling, with the gap between costs and commission revenue shown as founder funding (docs/PLAN.md, "Commission at cost").

Rejected: a fixed rate in the payments module. The plan says the costs module sets it once a quarter.

**VAT on the commission.** A question for the tax adviser. The hub stores per recipient: country, whether they are a business or private person, and VAT ID if they provided one. With those fields either answer (VAT applies or not, reverse charge for businesses in another EU country) can be built.

## 7. Onboarding to receive

A person or organisation that wants to receive money creates a Stripe Express connected account through the hub. The hub stores the Stripe connected account id and the onboarding status (`pending`, `enabled`, `disabled`). Nothing of the identity documents: Stripe hosts the onboarding flow and runs identity verification on Express accounts (docs.stripe.com/connect/express-accounts, read 2026-12-22). The person never enters identity data on the hub.

**Payout countries.** From Germany, Stripe Connect cross-border payouts cover 35 countries: AT, AU, BE, BG, CA, CH, CY, CZ, DE, DK, EE, ES, FI, FR, GB, GR, HR, HU, IE, IT, LI, LT, LU, LV, MT, NL, NO, PL, PT, RO, SE, SG, SI, SK, US (docs.stripe.com/connect/cross-border-payouts, read 2026-12-22). That is 34 outside Germany. Cross-border transfers require connected accounts covered by the full framework agreement (the same page). Latin America, Africa and most of Asia are not on the list. Posting works everywhere; receiving money opens country by country, limited to this list.

**Legal notice.** The plan requires a legal notice from anyone who receives money through the platform, where the law asks for one (docs/PLAN.md, "Germany as base, global reach", "Legal notice"). The hub shows a prompt at onboarding and stores that the notice was given and when.

**Age.** 18 to give or receive. The recipient's age is checked by Stripe's identity verification at onboarding. The supporter self-attests (section 3).

Rejected: Custom connected accounts. More work for the platform (the platform manages the onboarding UI and identity collection), same KYC outcome.

## 8. Refunds, chargebacks, fraud

The plan: "a payment is final, except after fraud or a technical error. A chargeback by the supporter's bank is outside our control" (docs/PLAN.md, "Support", "Cancelling").

**Who carries a chargeback.** With separate charges and transfers, the platform's balance is debited for disputes, including a dispute fee (docs.stripe.com/connect/separate-charges-and-transfers, read 2026-12-22). The platform then reverses the transfer to the recipient. If the connected account's available balance is insufficient, the reversal fails (docs.stripe.com/api/transfer_reversals, read 2026-12-22: only possible "if the destination account has enough balance"). The platform then carries the loss (a `reversal_failed` entry in the ledger). A dispute can come up to 120 days after the charge (docs.stripe.com/disputes/how-disputes-work, read 2026-12-22). The seven-day transfer delay (below) does not cover that.

**When the recipient gets the money.** Version 1: every transfer is made seven days after its charge. This is a platform-side delay: the transfer intent sits in `due` state until the worker sends it. The provider mechanism that holds the money meanwhile is `source_transaction` on the transfer: when the transfer names the charge as its source, the funds are held on the platform's balance until the transfer is created (docs.stripe.com/connect/separate-charges-and-transfers, read 2026-12-22). Seven days gives time to reverse a transfer on a fraudulent early charge. It does not cover chargebacks that come later; the platform carries that loss unless the reversal succeeds. This contradicts the plan's "Every payment goes to the recipient when it is made" (docs/PLAN.md, "Support", "Kinds"): it is listed as a plan change and an owner question (a shorter delay for recipients with a history, or no delay at all).

**Limits of version 1.** Stripe's fraud screening and strong customer authentication (SCA/3D Secure) as the provider applies them (not verified: the exact rules depend on the live account's configuration and the cardholder's bank). No support to oneself. A cap per supporter per day and a cap per recipient per day, as configurable values following the costs module's pattern (docs/PLAN.md, "Commission at cost": "config values"). A stolen device key can send support up to the daily supporter cap, cancel monthly subscriptions, and approve a collaboration's deliverable. It cannot change another account's connected account, split or transfers. A compromised staff device key with `Finance` can refund charges, logged in the staff log; revocation stops it.

**What staff can do.** A staff member with the `Finance` role (docs/PLAN.md, "Staff and roles"; `crates/modules/staff/README.md`: the `finance` role) can refund a charge, reverse a transfer, and suspend a recipient's payouts. These are `PaymentRefund`, `PaymentTransferReverse` and `PaymentSuspend` as new `StaffAction` variants, with the payment id or connected account id as the resource in a new `StaffResource::Payment([u8; 16])` variant. The `StaffLog` entry is committed before the provider is called, as `ServerReboot` does (`crates/ws-core/src/staff.rs:225-228`).

Rejected: assigning payment actions to `Moderate`. The plan puts payouts and costs under `Finance` (docs/PLAN.md, "Staff and roles": "Finance: enter and correct costs; later, payouts and the tax reports"), not under `Moderator`.

## 9. Privacy and counts

- **Who learns of a supporter.** The supporter's three choices: named to the recipient only (the default), unnamed to the recipient, or public. The list of supporters is never ordered by amount (docs/PLAN.md, "Feeds and discovery": "no list anywhere orders by money raised"). A "public" listing shows the supporter's name but not the amount.
- **What the provider learns.** Stripe sees the supporter's card data, name and billing address, and the charge amount. The charge is on the platform's account, but `source_transaction` on the transfer links the charge to the recipient's connected account. Stripe therefore knows which real-world payer funded which KYC-verified connected account, through the charge, transfer and balance transaction records on its side. What is kept out of Stripe metadata and redirect URLs: handles, visibility choices and account ids. The redirect URL after Checkout is a generic result page, not `/support/{handle}`. Even for "unnamed" support, the recipient can see the transfer's timing and amount in the Express Dashboard, which may correlate with a charge.
- **Totals.** The recipient can hide raised totals (docs/PLAN.md, "Support", "What others see"). No list orders by money.
- **Retention.** Tax and bookkeeping retention periods are a question for the tax adviser. The hub keeps payment records for at least as long as the law requires. This document does not set the period; it asks the adviser (see "Questions for the tax adviser").
- **Export and deletion.** A supporter's export includes their payments. A recipient's export includes payments received and the split. On deletion, the payment rows replace the account id with a fresh random surrogate that is kept nowhere else (`crates/modules/identity/README.md:40-41` shows that the identity module keeps every deleted `AccountId` forever in `identity.account_ids` and `identity.deleted_accounts`, so a hash of the account id could be reversed against those tables; a random surrogate cannot). A recipient's deletion ends their monthly subscriptions (the hub cancels each) and pays out what is due: a transfer intent in `due` state is sent to the provider, while a charge whose transfer period has not passed is refunded. Whether GDPR article 17 erasure and bookkeeping retention duties can both be met is a question for the lawyer. A ledger entry is never deleted while the law requires it.

## 10. Reporting and tax data

The hub stores per recipient: country, business or private person, VAT ID, total received per calendar year. What the DAC7 report (EU Directive 2021/514, German PStTG) must contain is a question for the tax adviser: the directive requires more fields than these four (full legal name, address, TIN, date of birth for individuals, financial account identifier, quarterly amounts, transaction counts, fees). The hub must collect from onboarding onward whatever fields the adviser says are needed. Stripe offers Platform Tax Reporting for EU DAC7 (docs.stripe.com/connect, read 2026-12-22; the exact coverage should be confirmed on the live account). Whether DAC7 covers voluntary gifts and support (not only collaborations and partnerships, which are for consideration) is itself a question for the tax adviser. A recipient can download a summary of their received payments per year for their own tax return.

Rejected: relying on Stripe alone for the data. The hub must hold it regardless, because a second provider could follow and the cost page needs it.

## 11. The app stores

Support is paid on the website. The app shows the recipient's page with a "Support" button and links out to the web build's `/support/{handle}` route in an external browser. No in-app purchase is involved.

The store rules the owner must have confirmed before the build (docs/PLAN.md, open question 4): whether the stores allow a gift from one person to another outside their purchase system when the platform takes a commission, and whether the app may link out to a website for payment in every country. Not verified: the current Apple and Google store rules on linking out for payments. The owner reads the current rules.

## 12. Security

- **Webhook signatures.** Every incoming webhook is verified by its HMAC-SHA256 signature against the endpoint secret (docs.stripe.com/webhooks, read 2026-12-22). A bad signature is dropped and logged.
- **Replay.** The hub stores every processed webhook event id and drops duplicates.
- **Idempotency keys.** Every call to the provider that creates or changes money carries an idempotency key derived from the transfer intent's id (for transfers) or the payment id and operation (for charges, refunds, reversals). A retry past Stripe's 24-hour idempotency window first reads the existing objects for that charge through the trait.
- **The provider's secret key.** Stored as an environment variable. Both `bins/ws-api` (for the webhook endpoint secret and the API key) and `bins/ws-worker` (for the API key, used by the reconciliation job and transfer worker) read it (README.md, line 22: `ws-worker` runs background jobs). Neither module crate reads it. A boundary test in `crates/ws-app/tests/module_boundaries.rs` confines `AppState::payment_provider` to `ws-payments`, as the existing tests confine other interfaces. `ws-payments` is listed in `HOSTILE_CRATES` (docs/engineering.md, "New crates"), since it parses bytes from Stripe's webhooks.
- **Amounts.** Every amount is decided by the hub. The client sends the supporter's chosen amount; the hub validates it against the minimum (1.00 of the currency), the per-supporter-per-day cap and the per-recipient-per-day cap.
- **Rate limits.** New classes: `support_write` (creating a support payment, 10 per account per 10 minutes), `payment_webhook` (incoming webhooks, per client address). The other payment routes use existing classes (`account_read`, `staff`).
- **What the staff log records.** `PaymentRefund`, `PaymentTransferReverse`, `PaymentSuspend` as new `StaffAction` variants, with `StaffResource::Payment([u8; 16])`.

## Version 1

The smallest version: one-off support to a person and to the platform, in euros, with the double-entry ledger, the commission at the 10 percent ceiling, the revenue lines on the cost page, refund and dispute handling, reconciliation, receipts, the supporter's and recipient's own lists, the export and deletion handlers, and the terms a supporter agrees to. Test-mode integration with the provider is a step of its own before the live launch. It needs a live Stripe account, the owner's confirmation of the store rules, and the lawyer's answer on payment-institution rules.

## Build steps

| Step | Does | Needs | Waits for |
|---|---|---|---|
| 1 | `PaymentProvider` trait in `ws-core` and the test double | Nothing | Nothing |
| 2 | `CommissionRate` trait in `ws-core` and a fixed-rate implementation at 10% | Nothing | Nothing |
| 3 | `PaymentCosts` trait in `ws-core` | Nothing | Nothing |
| 4 | The `payments` module with its schema: the double-entry ledger, transfer intents, their rules and tests | Steps 1, 2 | Nothing |
| 5 | Connected-account onboarding: create, read status, the age check and legal-notice prompt | Steps 1, 4 | Nothing |
| 6 | The `PaymentCosts` adapter that feeds commission earned, support to the platform, commissionable volume and platform-borne costs to the costs module | Steps 3, 4 | Nothing |
| 7 | The commission calculation in the costs module: reading volume from the payments module's ledger through `PaymentCosts`, computing the rate, storing it | Steps 4, 6 | Nothing |
| 8 | The revenue, support-to-platform, platform-borne-costs and difference lines on the cost page | Steps 6, 7 | Nothing |
| 9 | The support page on the web build: recipient, amount, visibility, adult statement, Checkout redirect | Steps 4, 5 | Nothing |
| 10 | Webhook handling: signature verification, idempotent processing, the charge-to-ledger flow, the `invoice.paid` event for monthly renewals | Step 4 | Nothing |
| 11 | The transfer worker: intent states, the seven-day delay, `source_transaction`, idempotency keys, retry past 24 hours | Steps 4, 10 | Nothing |
| 12 | Refund and dispute handling: `StaffAction` variants for `Finance`, the `StaffLog`-before-provider pattern, transfer reversals, the `reversal_failed` entry | Steps 4, 10, 11 | Nothing |
| 13 | Reconciliation job: charges, transfers, refunds, reversals, disputes, account states, the mismatch event | Steps 4, 10, 11 | Nothing |
| 14 | Receipts, supporter and recipient lists, the terms a supporter agrees to | Steps 4, 10 | Nothing |
| 15 | Export and deletion handlers: random surrogate, end subscriptions, pay out or refund | Steps 4, 10, 11 | Nothing |
| 16 | One-off support end to end against the test double, with refund and dispute | Steps 9, 10, 11, 12, 13, 14, 15 | Nothing |
| 17 | Test-mode integration with the provider (every step above against a Stripe test-mode account) | Step 16 | A Stripe account (owner) |
| 18 | One-off support live | Step 17 | Lawyer (payment institution), owner (store rules) |
| 19 | Monthly support: subscriptions, failed-payment handling, cancellation | Step 16 | Nothing |
| 20 | Goals: target, bar, public total | Step 16 | Nothing |
| 21 | The split arithmetic, the rounding rule, the fund | Step 4 | Nothing |
| 22 | Support to organisations and projects with the split | Steps 16, 21, and projects merged | Nothing |
| 23 | Collaboration terms, states, approval, the delayed transfer | Step 16 | Lawyer (payment institution) |
| 24 | Partnership subscriptions, monthly confirmation, dispute to `Finance` | Step 23 | Lawyer (payment institution) |
| 25 | Tax-data recording per recipient, yearly download | Step 16 | Tax adviser (DAC7, retention) |
| 26 | The creator directory with audience bands (needs a `ws-core` trait from the social module for follow counts) | Step 5 | Nothing |

Steps 1 through 16 need no live Stripe account and no adviser's answer.

## Questions for the lawyer

1. Does receiving gift funds on the platform's own Stripe balance and transferring them seven days later make the platform a payment institution under German or EU law? This applies to version 1 support, not only collaborations. (Before step 18)
2. Does holding funds on the platform's Stripe balance between a collaboration's charge and the approval-triggered transfer make the platform a payment institution? (Step 23)
3. For a partnership where the monthly charge waits up to 30 days for the organisation's confirmation: same question. (Step 24)
4. Can support through the platform be a gift that is final, as the plan says? (Before step 18)
5. Does the platform need a licence or registration for the payment flows described here? (Before step 18)
6. Is self-attestation of adult status enough for a supporter, or must the platform verify age? (Before step 18)
7. What consumer protection and withdrawal rights apply to a supporter who pays on the website? (Before step 18)
8. Must a private person who receives gifts through the platform have a legal notice, and what must it say? (Step 5)
9. How does GDPR article 17 erasure meet the bookkeeping and tax retention duty for payment records? (Step 15)
10. Does the platform have AML or sanctions screening duties beyond what Stripe performs on connected accounts? (Before step 18)

## Questions for the tax adviser

1. Is the commission subject to VAT? If so, does the reverse-charge rule apply for businesses in another EU country, and what about private persons and non-EU recipients? (Step 7)
2. What are the retention periods for payment records under German tax and bookkeeping law? (Step 4)
3. Does DAC7/PStTG cover voluntary gifts and support, or only collaborations and partnerships (which are for consideration)? Which fields must the hub collect from onboarding onward? (Step 25)
4. How is support taxed for the person who receives it? (Before step 18)
5. Can the UG pursue non-profit status while taking an at-cost commission, and how does that shape the reserve? (docs/PLAN.md, open question 1) (Before step 18)

## What the owner must do or decide

1. Create a Stripe account for the platform and enable Connect.
2. Confirm the app store rules on linking out for payment (open question 4 of the plan), including whether the amount may be chosen in the app before the link out.
3. Set the currency for the first opening (the plan and the costs module use EUR).
4. Set the countries of the first opening, within the 35 countries Stripe supports from Germany.
5. Confirm the ceiling of 10 percent, the reserve of six months and the starting rate at the ceiling.
6. Confirm that until a member accepts their share of a project's money, that share goes to the project's fund (open question 7 of the plan).
7. Confirm that giving and receiving money needs an adult of 18 (open question 7 of the plan).
8. Decide the seven-day transfer delay, and whether recipients with a history get a shorter one or none at all.
9. Confirm that support to the platform beyond costs and the reserve is carried into the next quarter (open question 7 of the plan).

## What this changes in the plan

These sentences of `docs/PLAN.md` gain detail or change:

- "Every payment goes to the recipient when it is made" (Support, Kinds): version 1 delays every transfer by seven days. This is a plan change.
- The plan names `collabs`, `support` and `payments` as separate module crates in the architecture table: this decision merges them into one `payments` module. The boundary test passes because the split keeps the crate as one.
- The plan puts payouts under `Finance` (Staff and roles), not under `Moderator`: this document follows the plan. The existing document's reference to `moderate` for dispute resolution was wrong.
- "where the law asks for one" (Legal notice): this document adds a prompt at onboarding and a stored flag with its time.
- Platform-absorbed chargeback losses and dispute fees are platform costs that raise next quarter's commission rate. The plan does not say this; it follows from "Commission at cost" and version 1's separate-charge model.

Changes to the plan text, if any, go in a separate pull request.

## What stays open

- **The balance transaction's fee field on IC+ pricing.** The claim that the exact Stripe fee of one payment can be read from `balance_transaction.fee` is verified (docs.stripe.com/api/balance_transactions/object, read 2026-12-22). On Interchange Plus pricing the fee can be composed of several parts visible in `fee_details`. Whether the total `fee` field is enough for the pass-through or whether individual components matter is a question for the live account.
- **Transfer reversals on insufficient balance.** A reversal is refused when the connected account's balance is insufficient (docs.stripe.com/api/transfer_reversals, read 2026-12-22). Step 12 designs around it with the `reversal_failed` entry and the `losses` account.
- **DAC7 through Stripe.** Stripe offers Platform Tax Reporting (docs.stripe.com/connect, read 2026-12-22). The exact coverage for a German platform should be confirmed on the live account. Step 25 builds the data recording regardless.
- **Multi-currency.** Version 1 is EUR only. Support for other currencies, and the costs module's one-currency rule, come later.
- **EEA Funds Segregation.** Stripe offers a preview for segregating platform funds in the EEA (not verified: availability on the live account). Without it, separate-charge funds pool in the platform's main balance. The owner should confirm whether this is available and whether to use it.

## Revisit when

- The lawyer answers the payment-institution question: if "no", the charge type changes (section 5), which changes the ledger entries, who carries chargebacks, and whether collaborations can hold funds.
- The tax adviser answers the DAC7 question: the fields the hub must collect may change onboarding.
- Stripe changes its cross-border payout countries or its Express account requirements.
- The platform adds a second currency or a second payment provider behind the trait.
- Monthly volume makes the seven-day transfer delay worth shortening for established recipients.
