# 0006: How money flows through the platform

Status: proposed, 2026-12-22. Applies to the payments module and the parts of the costs, organisations and staff modules it touches. Of phase 7, only build steps 1 to 3 are built: traits in `ws-core` and a test double, which no module uses yet. The lawyer and the tax adviser must answer the questions at the end before the first live payment.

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
| Refund reverses transfer | No: the platform must reverse transfers itself (docs.stripe.com/connect/separate-charges-and-transfers, read 2026-12-22) | With `reverse_transfer=true` on the refund (defaults to false; docs.stripe.com/connect/destination-charges, read 2026-12-22) | Handled by the connected account |

Rejected: destination charges, because they tie a charge to exactly one recipient, which does not work for a project's split (one charge, several recipients), and they cannot delay the transfer for a collaboration's approval step.

Rejected: direct charges on the connected account. The platform would not be the merchant of record, and each connected account would handle its own disputes, which the plan does not want ("a dispute goes to the platform", docs/PLAN.md, "Partnerships").

## 1. Modules and who owns what

One new module, `payments`, in `crates/modules/payments`, schema `payments`. It owns the payment ledger, the transfer intents, connected account states, support records, and agreement records. It depends on no other module crate. It meets the other modules through `ws-core`:

| Need | Interface | Implemented by |
|---|---|---|
| Who the recipient is (version 1: an individual) | `PaymentRecipient` trait in `ws-core`: account or project id, members and shares | The organisations or projects module (`crates/ws-app/tests/module_boundaries.rs:209`: `ws-projects`); for version 1, the payments module returns the individual account |
| Revenue and costs reach the cost page | `PaymentCosts` trait in `ws-core` (new): commission earned and support to the platform per month, commissionable volume per quarter, platform-borne fees and losses | The payments module |
| The commission rate | `CommissionRate` trait in `ws-core`: the current rate | The costs module, which the plan says sets it once a quarter |
| Account standing | `AccountStanding` (already in `ws-core`, `crates/ws-core/src/records.rs`) | The identity module |
| Staff actions in the log | `StaffLog` (already in `ws-core`, `crates/ws-core/src/staff.rs`) | The staff module |

`CostSource` stays in the costs module (`crates/modules/costs/src/ledger/mod.rs`), where it is defined. The payments module cannot depend on it. Instead, `PaymentCosts` in `ws-core` lets the costs module read what it needs from the payments module without either depending on the other. Fees a recipient bore are not the platform's costs and never enter the cost ledger. Chargeback losses the platform itself bore raise next quarter's rate under the plan's commission formula (docs/PLAN.md, "Commission at cost").

Rejected: placing `CostSource` in `ws-core` and having payments implement it. `CostSource` accepts `Change::Cost` and `Change::Correction` entries in its cost categories (`crates/modules/costs/src/ledger/mod.rs`); it cannot carry revenue.

The `PaymentProvider` trait in `ws-core` covers: creating a connected account and reading its status, creating an account link for onboarding, creating a Checkout session, creating a charge, reading a charge and its balance transaction (including the fee), listing charges, creating a transfer with `source_transaction` and a `transfer_group`, listing transfers by `transfer_group`, reversing a transfer, creating a refund, listing refunds, reading a dispute, listing disputes, creating a subscription and cancelling it, reading the payout schedule and setting it, creating a payout of the platform's own balance and listing its payouts, and verifying a webhook signature. A test double implements the trait with in-memory state and returns deterministic ids and fees. Every test of the payments module runs against the double.

Rejected: a trait with only single-object reads. The reconciliation job and onboarding flow need list calls and account links.

## 2. The record of money in the hub

An append-only double-entry ledger in the `payments` schema. Each entry has two legs between named accounts, and the legs sum to zero. The first rule: `provider_balance` holds exactly what the platform's balance at the provider holds after the same events, so the reconciliation can compare the two. Every fee the provider takes credits `provider_balance` (reduces it).

| Account | Holds |
|---|---|
| `provider_balance` | The platform's balance at Stripe, equal to that balance after the same events |
| `payable:{account_id}` | What the platform owes a recipient (credit = owed; debit after a dispute = a claim to recover) |
| `commission_earned` | Commission revenue |
| `fees_platform` | Provider fees the platform bore: the fee on support to the platform, fees retained on refunds, dispute fees |
| `support_platform` | Support given to the platform (the gross charge, before fees) |
| `losses` | Failed reversals and unrecoverable chargebacks |
| `platform_bank` | What the platform paid out from its balance at the provider to its own bank account |
| `split:{charge_id}` | A clearing account for a charge with several recipients; zero once the split is entered |

A fee a recipient bore is known from the kind (`fee`) and the debited account (`payable:{account_id}`), so no separate account is needed. `fees_platform` and `losses` are costs with one sign throughout (debit). In every completed story `payable:{account_id}` reaches zero; a non-zero balance means the story is not finished.

Each entry carries a UUIDv7 id, a kind, the Stripe object id it follows from, the two accounts, the amount in whole minor units, the currency, the parent entry where applicable, a timestamp, and the commission rate that applied. Which Stripe object each kind names: `charge` and `commission` name the charge id; `fee` names the balance transaction id (where the fee is read); `transfer` names the transfer id; `refund`, `fee_retained` and `commission_reversal` name the refund id (or the dispute id when from a lost dispute); `transfer_reversal` names the transfer reversal id; `reversal_failed` names the transfer id whose reversal failed; `dispute`, `dispute_fee` and `dispute_won` name the dispute id; `split` names the charge id; `platform_payout` and `platform_payout_failed` name the payout id. One row is one entry with its debit account and its credit account, and the unique index is on `(kind, stripe_object_id, debit_account, credit_account)`, so a webhook delivered twice inserts nothing. A charge with several recipients (section 4) enters `charge`, `fee` and `commission` once, against `split:{charge_id}` in the place of a recipient's account, and then one `split` entry per recipient from `split:{charge_id}` to `payable:{account_id}`: the recipients differ in the credit account, so the index lets each in once. A payout of the platform's own balance is a `platform_payout` entry (debit `platform_bank`, credit `provider_balance`) when the provider confirms it, and a `platform_payout_failed` entry the other way round if the bank returns it; without them the first payout would break the first rule. No entry is ever updated or deleted; a correction is a new entry.

**Transfer intents.** A transfer is not a ledger entry until the provider confirms it. The intent to transfer lives in a table `transfer_intents` with six states:

| State | Meaning |
|---|---|
| `scheduled` | The charge succeeded; `due_at` is set to seven days after the charge |
| `held` | A dispute on the charge is open; nothing is sent until it ends |
| `sent` | The worker is about to call the provider or has called it; stored before the call |
| `confirmed` | The webhook or the reconciliation saw the transfer; the `transfer` ledger entry is written in the same transaction |
| `failed` | The provider refused the transfer call |
| `cancelled` | A refund or a lost dispute arrived before the transfer |

The worker picks a `scheduled` intent whose `due_at` has passed and whose recipient has an enabled payout account, stores `sent` and only then calls the provider, so a refund that arrives during the call never meets a `scheduled` intent whose transfer is already on its way. The transfer has `source_transaction` set to the charge (docs.stripe.com/connect/separate-charges-and-transfers, read 2026-12-22), the charge's payment id as its `transfer_group`, the intent's id as metadata (both random ids, nothing about a person) and an idempotency key derived from the intent's id. A webhook finds the intent by the metadata. A `sent` intent that no webhook confirms within an hour is resolved by the worker: it lists the transfers of that `transfer_group` (the provider's list of transfers filters by destination, `transfer_group` and creation time, not by charge or metadata: docs.stripe.com/api/transfers/list, not read again for this text: confirm in step 17) and looks for the intent's id in their metadata. If the transfer exists the intent is confirmed; if none exists the worker repeats the call, which the idempotency key makes safe within its 24 hours and the list makes safe after them. A provider's refusal makes the intent `failed`.

A refund, in the transaction that records it: a `scheduled` or `held` intent becomes `cancelled`; for a `sent` intent the hub waits until it is resolved, and then reverses the transfer if it exists and cancels the intent if it does not; a `confirmed` transfer is reversed at once. A dispute follows the ledger tables below, and reverses nothing while it is open: when it opens, a `scheduled` intent becomes `held`, and a `sent` or `confirmed` one stays as it is; when it is lost, a `held` intent becomes `cancelled` and a `confirmed` transfer is reversed (a `sent` one once it is resolved); when it is won, a `held` intent returns to `scheduled` with its `due_at` unchanged, so the recipient is paid, and a `confirmed` transfer simply stays. A transfer the provider confirms for an intent that is `cancelled` is entered and reversed at once. A `failed` intent raises `payments.transfer_failed` for staff; `Finance` sets it back to `scheduled` once the cause is gone, through the staff log. A recipient whose payout account is disabled keeps the intent `scheduled`; the recipient sees that money waits and why. How long money may wait is a question for the lawyer (it is the question of holding funds). A deleted recipient: see section 9.

**Commission rounding.** The commission is rounded down to the minor unit (`floor`). The recipient gets the rest: `charge - fee - floor(charge * rate)`.

**Reconciliation.** A job in `ws-worker` runs on a schedule and reads the provider's records of the last 48 hours through the trait: charges, transfers, refunds, reversals, disputes, the platform's own payouts and connected-account states. It uses the same code path as the webhook handler, so a lost webhook is repaired. Where the hub holds an entry the provider does not, it raises a `payments.reconciliation_mismatch` event for staff. The job runs further back once a week (configurable) to catch events older than 48 hours.

Rejected: a table of payments with mutable states instead of a ledger. Mutable states violate the convergence rule (docs/engineering.md).

**Ledger entries for each event (10 euro support to a person, Stripe fee 0.55 euros, commission rate 10%):**

| Event | Kind | Debit | Credit | Amount |
|---|---|---|---|---|
| Charge succeeds | `charge` | `provider_balance` | `payable:recipient` | 10.00 |
| Fee recorded | `fee` | `payable:recipient` | `provider_balance` | 0.55 |
| Commission recorded | `commission` | `payable:recipient` | `commission_earned` | 1.00 |
| Transfer confirmed | `transfer` | `payable:recipient` | `provider_balance` | 8.45 |

`provider_balance` debit 1.00 (Stripe balance: 10.00 - 0.55 - 8.45 = 1.00). `payable:recipient` zero. The 8.45 equals `10.00 - 0.55 - floor(10.00 * 0.10)`.

**Support to the platform (10 euros, fee 0.55):**

| Event | Kind | Debit | Credit | Amount |
|---|---|---|---|---|
| Charge | `charge` | `provider_balance` | `support_platform` | 10.00 |
| Fee | `fee` | `fees_platform` | `provider_balance` | 0.55 |

No commission, no transfer. `provider_balance` debit 9.45 (Stripe balance: 10.00 - 0.55 = 9.45). `support_platform` credit 10.00 (gross). The fee is a platform cost on the cost page.

**Refund of a person-support charge (Stripe keeps its fee).** Version 1 refunds the whole charge. Rejected: partial refunds, which need a rule for the share of commission and fee and for a split, and nothing in version 1 needs them.

Before the transfer (the intent is cancelled, no transfer reversal):

| Event | Kind | Debit | Credit | Amount |
|---|---|---|---|---|
| Refund | `refund` | `payable:recipient` | `provider_balance` | 10.00 |
| Fee retained | `fee_retained` | `fees_platform` | `payable:recipient` | 0.55 |
| Commission reversed | `commission_reversal` | `commission_earned` | `payable:recipient` | 1.00 |

`provider_balance` debit -0.55 (Stripe balance: 9.45 - 10.00 = -0.55). `payable:recipient` zero. `fees_platform` debit 0.55.

After the transfer:

| Event | Kind | Debit | Credit | Amount |
|---|---|---|---|---|
| Refund | `refund` | `payable:recipient` | `provider_balance` | 10.00 |
| Fee retained | `fee_retained` | `fees_platform` | `payable:recipient` | 0.55 |
| Commission reversed | `commission_reversal` | `commission_earned` | `payable:recipient` | 1.00 |
| Transfer reversed | `transfer_reversal` | `provider_balance` | `payable:recipient` | 8.45 |

`provider_balance` debit -0.55 (Stripe balance: 1.00 - 10.00 + 8.45 = -0.55). `payable:recipient` zero. `fees_platform` debit 0.55.

When the transfer reversal fails (the connected account's balance is insufficient; docs.stripe.com/api/transfer_reversals, read 2026-12-22): the last entry changes to `reversal_failed` debiting `losses` 8.45, crediting `payable:recipient` 8.45. `provider_balance` debit -9.00 (Stripe balance: 1.00 - 10.00 = -9.00). `payable:recipient` zero. `losses` debit 8.45.

**Refund of platform support:**

| Event | Kind | Debit | Credit | Amount |
|---|---|---|---|---|
| Refund | `refund` | `support_platform` | `provider_balance` | 10.00 |

`provider_balance` debit -0.55 (Stripe balance: 9.45 - 10.00 = -0.55). `support_platform` zero. The fee Stripe kept stays in `fees_platform` (debit 0.55).

**Dispute opened (Stripe debits the charge plus a dispute fee of 15.00):**

| Event | Kind | Debit | Credit | Amount |
|---|---|---|---|---|
| Dispute | `dispute` | `payable:recipient` | `provider_balance` | 10.00 |
| Dispute fee | `dispute_fee` | `fees_platform` | `provider_balance` | 15.00 |

`provider_balance` debit -24.00 (Stripe balance: 1.00 - 10.00 - 15.00 = -24.00). `fees_platform` debit 15.00.

**Dispute lost:** the same `fee_retained` and `commission_reversal` entries as a refund, plus the transfer reversal (or `reversal_failed` to `losses` when it fails). When the intent was still `held` no transfer was made, and the first two entries alone bring `payable:recipient` to zero:

| Event | Kind | Debit | Credit | Amount |
|---|---|---|---|---|
| Fee retained | `fee_retained` | `fees_platform` | `payable:recipient` | 0.55 |
| Commission reversed | `commission_reversal` | `commission_earned` | `payable:recipient` | 1.00 |
| Transfer reversed | `transfer_reversal` | `provider_balance` | `payable:recipient` | 8.45 |

`provider_balance` debit -15.55 (Stripe balance: -24.00 + 8.45 = -15.55). `payable:recipient` zero. `fees_platform` debit 15.55. If the reversal fails: `reversal_failed` debiting `losses` 8.45 instead; `provider_balance` stays at debit -24.00 (Stripe balance: -24.00). `losses` debit 8.45.

**Dispute won:** Stripe returns the charge amount. The dispute received fee is not returned, even on a won dispute (support.stripe.com/questions/dispute-fees-faq, read 2026-12-22; only a separate dispute countered fee, where charged, is returned on a win).

| Event | Kind | Debit | Credit | Amount |
|---|---|---|---|---|
| Dispute won | `dispute_won` | `provider_balance` | `payable:recipient` | 10.00 |

`provider_balance` debit -14.00 (Stripe balance: -24.00 + 10.00 = -14.00). `payable:recipient` zero. `fees_platform` debit 15.00 (the dispute fee stays).

## 3. One support payment, end to end

**The web surface.** The plan says support is paid on the website and the app links out (docs/PLAN.md, "Support", "Paying"). The app's web build already exists (`apps/mobile`, exported with `pnpm --filter @whitespace/mobile export:web`). `/support/{handle}` is a route in the web build, for the signed-in web build.

**How a person on the phone pays.** No sign-in in an external browser. The app sends the hub a signed request that names the recipient, the amount, the supporter's visibility choice and the adult statement. The hub creates the provider's hosted checkout for exactly that and answers its address and a payment id. The app opens the address in the external browser. The browser shows only the provider's Checkout page and the hub's plain result page (a "thank you" or an error), without a session. Card data never touches the hub: Stripe Checkout is a hosted payment page (docs.stripe.com/payments/checkout, read 2026-12-22). The result page links back into the app. The app then reads the payment's state by a signed request with the payment id. The state comes from the webhook, so it can be "pending" for a short time, and the app says so. The web build, which has its own enrolled key, follows the same signed-request flow. Whether the stores allow the amount to be chosen in the app before the link out is part of the owner's store-rules check (docs/PLAN.md, open question 4). If they do not, the choice of amount happens on the web page, which then needs a handoff the design rejects (see below); the answer matters and the owner must confirm before step 9 is built (the live launch, step 18, waits for the whole store-rules check).

Rejected: a handoff token that signs the browser in. That would be a new bearer credential, against the house rule that no security property rests on the browser alone (docs/PLAN.md, "Staff and roles": "the key does depend on the browser"; the signed-request scheme means the external browser carries no session of its own).

Rejected: support without an account in version 1. Without an account there is no way to hold the per-supporter limits or show a person what they gave.

**Who the supporter must be.** Signed in, because the hub records who gave. An adult: the plan says "giving and receiving money needs an adult" (docs/PLAN.md, "Support"). The repository holds no date of birth: the identity module's schema (`crates/modules/identity/migrations/0001_identity.sql`) stores accounts, device keys, revocations and replay records, but no age or date of birth. Version 1: the supporter states that they are an adult when they give (the statement and its time are stored with the payment). A recipient's age is checked by the provider's identity verification at onboarding: Stripe runs identity verification on Express accounts (docs.stripe.com/connect/express-accounts, read 2026-12-22); the platform does not see the identity documents. Whether self-attestation is enough for supporters is a question for the lawyer.

**One-off support of 10 euros to a person.** The flow:

1. The supporter opens the app, enters 10 euros and chooses visibility. The app sends a signed request to the hub with the amount, the recipient, the visibility choice and the adult statement.
2. The hub validates the request, checks the per-supporter daily cap, and creates a Stripe Checkout session on the platform's account, with `mode: 'payment'` and no `transfer_data`, for 10.00 euros.
3. The hub answers the Checkout session's URL and a payment id. The app opens the URL in the external browser.
4. The supporter completes the Checkout page. Card data stays with Stripe.
5. Stripe sends a `checkout.session.completed` webhook. The hub verifies its HMAC-SHA256 signature (docs.stripe.com/webhooks, read 2026-12-22) and processes it idempotently by the session id.
6. The hub reads the charge's balance transaction to learn the exact Stripe fee: the `balance_transaction` object's `fee` field, an integer in minor units (docs.stripe.com/api/balance_transactions/object, read 2026-12-22). If the balance transaction is not yet available (async payment methods), a background job retries.
7. The hub writes the `charge`, `fee` and `commission` ledger entries in one transaction, as the table in section 2 shows. The `payable:recipient` balance is now 8.45.
8. A transfer intent is created with state `scheduled` and `due_at` set to seven days after the charge. After seven days (see section 8) the worker sends the transfer to the provider with `source_transaction` set to the charge, and an idempotency key derived from the intent id.
9. When the provider confirms the transfer, the hub writes the `transfer` entry. `payable:recipient` goes to zero.
10. The recipient sees the support in their list. The supporter's name follows their visibility choice.

**Monthly support.** A Stripe subscription (`charge_automatically`) that creates a charge each month. The hub stores the subscription id. An `invoice.paid` webhook records the successful month; `invoice.payment_failed` marks the month as failed and notifies the supporter. Stripe Smart Retries retries failed subscription payments for up to 8 attempts within a configurable window (default 2 weeks; docs.stripe.com/billing/revenue-recovery/smart-retries, read 2026-12-22). After the final retry the subscription moves to the state the account's settings choose (`past_due`, `canceled` or `paused`), and the hub records it. The supporter can stop monthly support at any time for the future: the hub cancels the subscription at the end of the current period.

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

**How the split runs.** The fee and the commission come off the gross charge first. The split runs on `N = charge - fee - commission`, the net amount. `D` is the sum of all declared shares: accepted, unaccepted and the fund's. Each accepted member with share `si` gets `floor(N * si / D)`. The fund gets `N` minus the sum of those floors, which absorbs the fund's own share, every unaccepted share and the rounding rest (the plan pays the fund to the project's owner, marked as the fund: docs/PLAN.md, "A project's money"). Transfers always sum to `N`.

A member can accept a share only with a payout account the provider has enabled, so no transfer ever waits for onboarding. A share not accepted stays in `D` and its portion goes to the fund.

**Worked example.** N = 845 cents (8.45 euros, from a 10 euro charge with fee 0.55 and commission 1.00). Member A accepted, share 30. Member B accepted, share 20. Fund share 50. D = 100.

- A: floor(845 * 30 / 100) = 253
- B: floor(845 * 20 / 100) = 169
- Fund: 845 - 253 - 169 = 423
- Sum: 253 + 169 + 423 = 845

**With an unaccepted share.** N = 845. A accepted, share 30. B unaccepted, share 30. Fund share 40. D = 100.

- A: floor(845 * 30 / 100) = 253
- Fund: 845 - 253 = 592 (absorbs the fund's 40, B's unaccepted 30 and the rounding rest)
- Sum: 253 + 592 = 845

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

**The payment-institution question.** Version 1 itself rests on the lawyer's answer: the platform's balance receives a gift and passes it on seven days later. What does not wait for the answer: every build step up to the first live charge (the ledger, the provider trait, the double, the commission arithmetic, the split arithmetic). What a "no" would change: with destination or direct charges one charge has one connected account, so a split of one charge across several recipients goes (the split needs separate transfers from one charge to multiple connected accounts), and holding money for a collaboration until approval goes (the transfer is part of the charge). Version 1 would then shrink to support for one person or organisation at a time and to the platform, and the ledger entries, who carries chargebacks and how the commission is taken would all change with the charge type.

- **With destination charges**: the connected account is the merchant of record for each charge when `on_behalf_of` is set. The connected account carries refunds and chargebacks directly. The commission would be taken as an `application_fee_amount` parameter on the charge. The ledger would record the application fee instead of a separate commission entry.
- **With direct charges**: the connected account handles all disputes. The platform would take its commission as an `application_fee`.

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

**Payout countries.** From Germany, Stripe Connect cross-border payouts cover 35 countries: AT, AU, BE, BG, CA, CH, CY, CZ, DE, DK, EE, ES, FI, FR, GB, GR, HR, HU, IE, IT, LI, LT, LU, LV, MT, NL, NO, PL, PT, RO, SE, SG, SI, SK, US (docs.stripe.com/connect/cross-border-payouts, read 2026-12-22). That is 34 outside Germany. Cross-border payouts require connected accounts under the full service agreement (docs.stripe.com/connect/service-agreement-types, read 2026-12-22). Latin America, Africa and most of Asia are not on the list. AU and SG are on the list; whether they work with separate charges and transfers from a German platform should be confirmed on the live account. Posting works everywhere; receiving money opens country by country, limited to this list.

**Legal notice.** The plan requires a legal notice from anyone who receives money through the platform, where the law asks for one (docs/PLAN.md, "Germany as base, global reach", "Legal notice"). The hub shows a prompt at onboarding and stores that the notice was given and when.

**Age.** 18 to give or receive. The recipient's age is checked by Stripe's identity verification at onboarding. The supporter self-attests (section 3).

Rejected: Custom connected accounts. More work for the platform (the platform manages the onboarding UI and identity collection), same KYC outcome.

## 8. Refunds, chargebacks, fraud

The plan: "a payment is final, except after fraud or a technical error. A chargeback by the supporter's bank is outside our control" (docs/PLAN.md, "Support", "Cancelling").

**Who carries a chargeback.** With separate charges and transfers, the platform's balance is debited for disputes, including a dispute fee (docs.stripe.com/connect/separate-charges-and-transfers, read 2026-12-22). The platform then reverses the transfer to the recipient. If the connected account's available balance is insufficient, the reversal fails (docs.stripe.com/api/transfer_reversals, read 2026-12-22: only possible "if the destination account has enough balance"). The platform then carries the loss (a `reversal_failed` entry in the ledger). A dispute can come up to 120 days after the charge (docs.stripe.com/disputes/how-disputes-work, read 2026-12-22). The seven-day transfer delay (below) does not cover that.

**When the recipient gets the money.** Version 1: every transfer is made seven days after its charge. This is a platform-side delay: the transfer intent sits in `scheduled` state with `due_at` set to seven days after the charge. During the wait, the funds from the charge sit in the platform's general Stripe balance. `source_transaction` is set on the transfer when it is created, not before: it links the transfer to its charge and lets the transfer proceed even if the charge has not settled, but it does not reserve or hold funds during the wait (docs.stripe.com/connect/separate-charges-and-transfers, read 2026-12-22). The platform's own payouts must therefore be set to manual, with a platform-side payout job that pays out to the platform's bank only what the ledger says belongs to the platform (commission and support to the platform, less fees and losses). Without that, automatic payouts could drain the balance before transfers are made. For accounts outside the US, Stripe requires manual payouts within 90 days (docs.stripe.com/connect/manual-payouts, read 2026-12-22); the platform's payout job must run within that window. Stripe offers EEA Funds Segregation as an alternative for segregating platform funds in the EEA (docs.stripe.com/connect/funds-segregation, read 2026-12-22; not verified: availability on the live account). Seven days gives time to reverse a transfer on a fraudulent early charge. It does not cover chargebacks that come later; the platform carries that loss unless the reversal succeeds. This contradicts the plan's "Every payment goes to the recipient when it is made" (docs/PLAN.md, "Support", "Kinds"): it is listed as a plan change and an owner question (a shorter delay for recipients with a history, or no delay at all).

**Limits of version 1.** Stripe's fraud screening and strong customer authentication (SCA/3D Secure) as the provider applies them (not verified: the exact rules depend on the live account's configuration and the cardholder's bank). No support to oneself. A cap per supporter per day and a cap per recipient per day, as configurable values following the costs module's pattern (docs/PLAN.md, "Commission at cost": "config values"). A stolen device key can send support up to the daily supporter cap, cancel monthly subscriptions, approve a collaboration's deliverable, change its own project split and open the Express Dashboard of the key's connected account. It cannot change another account's connected account, split or transfers. A compromised staff device key with `Finance` can refund charges, logged in the staff log; revocation stops it.

**What staff can do.** A staff member with the `Finance` role (docs/PLAN.md, "Staff and roles"; `crates/modules/staff/README.md`: the `finance` role) can refund a charge, reverse a transfer, and suspend a recipient's payouts. These are `PaymentRefund`, `PaymentTransferReverse` and `PaymentSuspend` as new `StaffAction` variants, with the payment id or connected account id as the resource in a new `StaffResource::Payment([u8; 16])` variant. The `StaffLog` entry is committed before the provider is called, as `ServerReboot` does (`crates/ws-core/src/staff.rs:225-228`).

Rejected: assigning payment actions to `Moderate`. The plan puts payouts and costs under `Finance` (docs/PLAN.md, "Staff and roles": "Finance: enter and correct costs; later, payouts and the tax reports"), not under `Moderator`.

## 9. Privacy and counts

- **Who learns of a supporter.** The supporter's three choices: named to the recipient only (the default), unnamed to the recipient, or public. The list of supporters is never ordered by amount (docs/PLAN.md, "Feeds and discovery": "no list anywhere orders by money raised"). A "public" listing shows the supporter's name but not the amount.
- **What the provider learns.** Stripe sees the supporter's card data, name and billing address, and the charge amount. The charge is on the platform's account, but `source_transaction` on the transfer links the charge to the recipient's connected account. Stripe therefore knows which real-world payer funded which KYC-verified connected account, through the charge, transfer and balance transaction records on its side. What is kept out of Stripe metadata and redirect URLs: handles, visibility choices and account ids. The redirect URL after Checkout is a generic result page, not `/support/{handle}`. Even for "unnamed" support, the recipient can see the transfer's timing and amount in the Express Dashboard, which may correlate with a charge.
- **Totals.** The recipient can hide raised totals (docs/PLAN.md, "Support", "What others see"). No list orders by money.
- **Retention.** Tax and bookkeeping retention periods are a question for the tax adviser. The hub keeps payment records for at least as long as the law requires. This document does not set the period; it asks the adviser (see "Questions for the tax adviser").
- **Export and deletion.** A supporter's export includes their payments. A recipient's export includes payments received and the split. On deletion, the payment rows replace the account id with a fresh random surrogate that is kept nowhere else (`crates/modules/identity/README.md:40-41` shows that the identity module keeps every deleted `AccountId` forever in `identity.account_ids` and `identity.deleted_accounts`, so a hash of the account id could be reversed against those tables; a random surrogate cannot). Stripe retains the connected account on its side after the hub's deletion; the platform cannot erase it there. A recipient's deletion ends their monthly subscriptions (the hub cancels each) and pays out what is due: a `scheduled` intent whose `due_at` has passed is sent to the provider; a `scheduled` intent whose `due_at` has not passed is refunded. Whether GDPR article 17 erasure and bookkeeping retention duties can both be met is a question for the lawyer. A ledger entry is never deleted while the law requires it.

Rejected: ordering supporters by amount. The plan forbids any list ordered by money (docs/PLAN.md, "Feeds and discovery").

## 10. Reporting and tax data

The hub stores per recipient: country, business or private person, VAT ID, total received per calendar year. What the DAC7 report (EU Directive 2021/514, German PStTG) must contain is a question for the tax adviser: the directive requires more fields than these four (full legal name, address, TIN, date of birth for individuals, financial account identifier, quarterly amounts, transaction counts, fees). The hub must collect from onboarding onward whatever fields the adviser says are needed. Stripe offers Platform Tax Reporting for EU DAC7 (docs.stripe.com/connect, read 2026-12-22; the exact coverage should be confirmed on the live account). Whether DAC7 covers voluntary gifts and support (not only collaborations and partnerships, which are for consideration) is itself a question for the tax adviser. A recipient can download a summary of their received payments per year for their own tax return.

Rejected: relying on Stripe alone for the data. The hub must hold it regardless, because a second provider could follow and the cost page needs it.

## 11. The app stores

Support is paid on the website. On the phone, the person chooses the amount and visibility in the app, the app sends the signed request to the hub, and the hub answers the provider's Checkout URL (section 3). The external browser shows only the provider's page and the hub's result page, without a session. `/support/{handle}` is for the web build, where the person is signed in. No in-app purchase is involved.

The store rules the owner must have confirmed before the live launch, step 18 (docs/PLAN.md, open question 4; the one that decides step 9's shape is whether the amount may be chosen in the app): whether the stores allow a gift from one person to another outside their purchase system when the platform takes a commission, and whether the app may link out to a website for payment in every country. Not verified: the current Apple and Google store rules on linking out for payments. The owner reads the current rules.

Rejected: an in-app purchase flow. The stores keep 15 to 30 percent (docs/PLAN.md, "Support", "Paying"), which would exceed the platform's at-cost commission.

## 12. Security

- **Webhook signatures.** Every incoming webhook is verified by its HMAC-SHA256 signature against the endpoint secret (docs.stripe.com/webhooks, read 2026-12-22). A bad signature is dropped and logged.
- **Replay.** The hub stores every processed webhook event id and drops duplicates.
- **Idempotency keys.** Every call to the provider that creates or changes money carries an idempotency key derived from the transfer intent's id (for transfers) or the payment id and operation (for charges, refunds, reversals). A retry past Stripe's 24-hour idempotency window first lists the transfers of the payment's `transfer_group` through the trait (section 2).
- **The provider's secret key.** Stored as an environment variable. Both `bins/ws-api` (for the webhook endpoint secret and the API key) and `bins/ws-worker` (for the API key, used by the reconciliation job and transfer worker) read it (README.md, line 22: `ws-worker` runs background jobs). Neither module crate reads it. A boundary test in `crates/ws-app/tests/module_boundaries.rs` confines `AppState::payment_provider` to `ws-payments`, as the existing tests confine other interfaces. `ws-payments` and any separate Stripe HTTP client crate are listed in `HOSTILE_CRATES` (docs/engineering.md, "New crates"), since they parse bytes from Stripe's webhooks and API.
- **Amounts.** Every amount is decided by the hub. The client sends the supporter's chosen amount; the hub validates it against the minimum (1.00 of the currency), the per-supporter-per-day cap and the per-recipient-per-day cap.
- **Rate limits.** New classes: `support_write` (creating a support payment, 10 per account per 10 minutes), `payment_webhook` (incoming webhooks, per client address). The other payment routes use existing classes (`account_read`, `staff`).
- **What the staff log records.** `PaymentRefund`, `PaymentTransferReverse`, `PaymentSuspend` as new `StaffAction` variants, with `StaffResource::Payment([u8; 16])`.

Rejected: storing the provider's API key in the database. An environment variable read by only the two binaries keeps it out of modules and of SQL dumps.

## Version 1

The smallest version: one-off support to a person and to the platform, in euros, with the double-entry ledger, the commission at the 10 percent ceiling, the revenue lines on the cost page, refund and dispute handling, reconciliation, receipts, the supporter's and recipient's own lists, the export and deletion handlers, and the terms a supporter agrees to. Test-mode integration with the provider is a step of its own before the live launch. It needs a live Stripe account, the owner's confirmation of the store rules, and the lawyer's answer on payment-institution rules.

## Build steps

| Step | Does | Needs | Waits for |
|---|---|---|---|
| 1 | `PaymentProvider` trait in `ws-core` and the test double (built, without the calls for a charge outside Checkout, for subscriptions and for the payout schedule: the first step that needs one adds it) | Nothing | Nothing |
| 2 | `CommissionRate` trait in `ws-core` and a fixed-rate implementation at 10% (built) | Nothing | Nothing |
| 3 | `PaymentCosts` trait in `ws-core` (built) | Nothing | Nothing |
| 4 | The `payments` module with its schema: the double-entry ledger, transfer intents, their rules and tests | Steps 1, 2 | Nothing |
| 5 | Connected-account onboarding: create, read status, the age check and legal-notice prompt | Steps 1, 4 | Nothing |
| 6 | The `PaymentCosts` adapter that feeds commission earned, support to the platform, commissionable volume and platform-borne costs to the costs module | Steps 3, 4 | Nothing |
| 7 | The commission calculation in the costs module: reading volume from the payments module's ledger through `PaymentCosts`, computing the rate, storing it | Steps 4, 6 | Nothing |
| 8 | The revenue, support-to-platform, platform-borne-costs and difference lines on the cost page | Steps 6, 7 | Nothing |
| 9 | The support page on the web build and the signed-request flow for the phone: recipient, amount, visibility, adult statement, Checkout redirect, payment-state read | Steps 4, 5 | Nothing |
| 10 | Webhook handling: signature verification, idempotent processing, the charge-to-ledger flow | Step 4 | Nothing |
| 11 | The transfer worker: intent states (`scheduled`, `held`, `sent`, `confirmed`, `failed`, `cancelled`), the seven-day delay, `source_transaction`, `transfer_group`, idempotency keys, resolving a `sent` intent, and the job that pays the platform's own share out to its bank with its ledger entries | Steps 4, 10 | Nothing |
| 12 | Refund and dispute handling: `StaffAction` variants for `Finance`, the `StaffLog`-before-provider pattern, transfer reversals, the `reversal_failed` entry | Steps 4, 10, 11 | Nothing |
| 13 | Reconciliation job: charges, transfers, refunds, reversals, disputes, platform payouts, account states, the mismatch event | Steps 4, 10, 11 | Nothing |
| 14 | Receipts, supporter and recipient lists, the terms a supporter agrees to | Steps 4, 10 | Nothing |
| 15 | Export and deletion handlers: random surrogate, end subscriptions, pay out or refund | Steps 4, 10, 11 | Nothing |
| 16 | One-off support end to end against the test double, with refund and dispute | Steps 9, 10, 11, 12, 13, 14, 15 | Nothing |
| 17 | Test-mode integration with the provider (every step above against a Stripe test-mode account) | Step 16 | A Stripe account (owner) |
| 18 | One-off support live | Step 17 | Lawyer Q1, Q4-Q10; Tax Q1-Q5; owner (store rules) |
| 19 | Monthly support: subscriptions, `invoice.paid` and `invoice.payment_failed` webhooks, failed-payment handling, cancellation | Step 16 | Nothing |
| 20 | Goals: target, bar, public total | Step 16 | Nothing |
| 21 | The split arithmetic, the rounding rule, the fund | Step 4 | Nothing |
| 22 | Support to organisations and projects with the split | Steps 16, 21 | Nothing |
| 23 | Collaboration terms, states, approval, the delayed transfer | Step 16 | Lawyer Q2 |
| 24 | Partnership subscriptions, monthly confirmation, dispute to `Finance` | Step 23 | Lawyer Q3 |
| 25 | Tax-data recording per recipient, yearly download | Step 16 | Nothing |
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
8. Must a private person who receives gifts through the platform have a legal notice, and what must it say? (Before step 18)
9. How does GDPR article 17 erasure meet the bookkeeping and tax retention duty for payment records? (Before step 18)
10. Does the platform have AML or sanctions screening duties beyond what Stripe performs on connected accounts? (Before step 18)

## Questions for the tax adviser

1. Is the commission subject to VAT? If so, does the reverse-charge rule apply for businesses in another EU country, and what about private persons and non-EU recipients? (Before step 18)
2. What are the retention periods for payment records under German tax and bookkeeping law? (Before step 18)
3. Does DAC7/PStTG cover voluntary gifts and support, or only collaborations and partnerships (which are for consideration)? Which fields must the hub collect from onboarding onward? (Before step 18)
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
10. Decide whether a payment not yet transferred is refunded when its recipient's account is deleted, or paid to the last known payout account.
11. Decide whether the founders cover chargeback losses and dispute fees in the early months, or the commission rate carries them from the start.

## What this changes in the plan

These sentences of `docs/PLAN.md` gain detail or change:

- "Every payment goes to the recipient when it is made" (Support, Kinds): version 1 delays every transfer by seven days. Owner question: a shorter delay for recipients with a history, or no delay at all. Alternative: immediate transfer, which removes the platform's ability to reverse a fraudulent charge.
- "The app shows the support page and links out" (Support, Paying): on the phone, the person chooses the amount and visibility in the app, then opens the provider's Checkout page in the external browser, without signing in there. Owner question: whether the stores allow this flow. Alternative: the amount is chosen on the web page, which then needs a session handoff.
- "A payment is final, except after fraud or a technical error" (Support, Cancelling): when a recipient's account is deleted before the transfer, a `scheduled` intent whose `due_at` has not passed is refunded. Owner question: whether this exception is acceptable. Alternative: pay out to the last known account even on deletion.
- Stripe keeps its fee on a refund (0.55 on a 10 euro charge): the platform bears that cost. This is not a plan change but a cost the plan does not name.
- Chargeback losses and dispute fees the platform could not recover raise next quarter's commission rate under "Commission at cost". Owner question: whether the founders cover these losses in the early months instead. Alternative: the platform absorbs them into the rate from the start.
- The plan names `collabs`, `support` and `payments` as separate module crates in the architecture table: this decision merges them into one `payments` module. The boundary test passes because the merge keeps them in one crate.
- "where the law asks for one" (Legal notice): this document adds a prompt at onboarding and a stored flag with its time.

Changes to the plan text, if any, go in a separate pull request.

## What stays open

- **The balance transaction's fee field on IC+ pricing.** The claim that the exact Stripe fee of one payment can be read from `balance_transaction.fee` is verified (docs.stripe.com/api/balance_transactions/object, read 2026-12-22). On Interchange Plus pricing the fee can be composed of several parts visible in `fee_details`. Whether the total `fee` field is enough for the pass-through or whether individual components matter is a question for the live account.
- **Transfer reversals on insufficient balance.** A reversal is refused when the connected account's balance is insufficient (docs.stripe.com/api/transfer_reversals, read 2026-12-22). Step 12 designs around it with the `reversal_failed` entry and the `losses` account.
- **DAC7 through Stripe.** Stripe offers Platform Tax Reporting (docs.stripe.com/connect, read 2026-12-22). The exact coverage for a German platform should be confirmed on the live account. Step 25 builds the data recording regardless.
- **Multi-currency.** Version 1 is EUR only. Support for other currencies, and the costs module's one-currency rule, come later.
- **EEA Funds Segregation.** Stripe offers a preview for segregating platform funds in the EEA (docs.stripe.com/connect/funds-segregation, read 2026-12-22; not verified: availability on the live account). Without it, separate-charge funds pool in the platform's main balance and the platform's own payouts must be manual. The owner should confirm whether this is available and whether to use it.

## Revisit when

- The lawyer answers the payment-institution question: if "no", the charge type changes (section 5), which changes the ledger entries, who carries chargebacks, whether a split of one charge can go to several recipients, and whether collaborations can hold funds.
- The tax adviser answers the DAC7 question: the fields the hub must collect may change onboarding.
- Stripe changes its cross-border payout countries or its Express account requirements.
- The platform adds a second currency or a second payment provider behind the trait.
- Monthly volume makes the seven-day transfer delay worth shortening for established recipients.
