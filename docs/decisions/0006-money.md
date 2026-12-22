# 0006: How money flows through the platform

Status: proposed, 2026-12-22. Applies to the payments module and the parts of the costs, organisations and staff modules it touches. Nothing of phase 7 is built. The lawyer and the tax adviser must answer the questions at the end before the first live payment.

## Decision

We add one `payments` module that owns every record of money on the hub: support payments, collaboration and partnership charges, transfers to recipients, refunds, disputes and the commission. The payment provider sits behind a `PaymentProvider` trait in `ws-core`, so a test double stands in for Stripe in every test and a second provider could follow. The hub's record of money is an append-only ledger of entries in whole minor units with double-entry rules. The provider is Stripe Connect with separate charges and transfers (docs.stripe.com/connect/separate-charges-and-transfers, read 2026-12-22): the platform creates the charge on its own Stripe account, then transfers funds to the connected accounts of the recipients. The platform is the merchant of record, carries refunds and chargebacks, and decides when to transfer.

The smallest version that moves real money safely is one-off support to a person and to the platform, in euros, with the ledger, the commission at the ceiling of 10 percent and the revenue lines on the cost page. Monthly support, goals, support to organisations and projects, collaborations, partnerships, splits and the directory come after, in that order, each as a step that the ones before it do not need. Everything that needs no live Stripe account and no adviser's answer -- the ledger, the provider trait, the test double, the commission arithmetic, the split arithmetic and the records -- can be built and tested first.

Rejected: separate modules for support, agreements and payouts. Each would need its own schema for the same ledger, and the boundary test already stops modules from depending on each other, so splitting the payment logic would force every cross-cutting rule (the commission, the ledger's double-entry invariant, the reconciliation) into `ws-core` traits that only one module implements. One module with the provider behind a trait is simpler and loses nothing the plan asks for.

Rejected: destination charges, where Stripe creates a charge on the platform and moves part of it to one connected account in the same call. Destination charges tie a charge to exactly one recipient, which does not work for a project's split (one charge, several recipients), and they cannot delay the transfer for a collaboration's approval step. Separate charges and transfers decouple the charge from the transfers, so one charge can fund several transfers at different times (docs.stripe.com/connect/separate-charges-and-transfers, read 2026-12-22).

Rejected: direct charges on the connected account. The platform would not be the merchant of record, and each connected account would handle its own disputes, which the plan does not want ("a dispute goes to the platform").

## Criteria

1. The platform never becomes a payment institution.
2. No module crate depends on another (AGENTS.md, `crates/ws-app/tests/module_boundaries.rs`).
3. State changes converge: every webhook, retry and reconciliation leads to the same state (docs/engineering.md, "Operations that change state converge").
4. Card data never touches the hub.
5. Amounts are whole minor units, never floats (costs module pattern, `crates/modules/costs/README.md`, "Ledger").
6. Counts and totals are only for their owner, except raised totals and splits the recipient made public (docs/PLAN.md, "Counts").
7. The provider trait covers enough that every test runs against the double and a second provider could follow (docs/PLAN.md, "Pluggability", `PaymentProvider`).

## 1. Modules and who owns what

One new module, `payments`, in `crates/modules/payments`, schema `payments`. It owns:

- The payment ledger (every charge, fee, commission, transfer, refund, dispute, reversal).
- The state of each connected account (Stripe account id and onboarding status, nothing of the identity documents).
- Support records (one-off, monthly, goals).
- Agreement records (collaboration terms, partnership terms, approval states).

It depends on no other module crate. It meets the other modules through `ws-core`:

| Need | Interface | Implemented by |
|---|---|---|
| Who the recipient is, the split | A trait `PaymentRecipient` in `ws-core` that returns the account or project id, its members and their shares | The organisations or projects module, once projects merge |
| Revenue reaches the cost page | `CostSource` (already in `ws-core`, `crates/modules/costs/README.md`) | The payments module, as a new adapter beside `ManualFile` |
| The commission rate | A trait `CommissionRate` in `ws-core` that returns the current rate | The costs module, which the plan says sets it once a quarter |
| Account standing | `AccountStanding` (already in `ws-core`) | The identity module |
| Staff actions in the log | `StaffLog` (already in `ws-core`) | The staff module |

The `PaymentProvider` trait in `ws-core` covers: creating a connected account and reading its status, creating a Checkout session, creating a charge, reading a charge and its balance transaction (including the fee), creating a transfer, reversing a transfer, creating a refund, reading a dispute, creating a subscription and cancelling it, and verifying a webhook signature. A test double implements the trait with in-memory state and returns deterministic ids and fees. Every test of the payments module runs against the double.

## 2. The record of money in the hub

An append-only ledger in the `payments` schema. Each entry has:

- A UUIDv7 id.
- A `kind`: `charge`, `fee`, `commission`, `transfer`, `refund`, `dispute`, `reversal`, `payout_fee`.
- The Stripe object id (charge id, transfer id, etc.) that ties the hub's record to the provider's.
- The amount in whole minor units with the currency, as the costs module does (`bigint`, decimal strings in the API).
- The account that gave, the account or project that received, or the platform.
- The parent entry (the charge of a fee, the transfer of a reversal).
- A timestamp.
- The commission rate that applied, stored with the entry at the time of the charge.

Double-entry rule: every charge has a fee entry and a commission entry. Every transfer to a recipient has a corresponding debit of the platform balance. The sum of all entries for one payment is zero. A reconciliation job, run by the worker on a schedule, reads the provider's charges, transfers and disputes of the last 48 hours through the trait and compares them with the ledger. A mismatch creates a `payments.reconciliation_mismatch` event and logs the details. No entry is ever updated or deleted; a correction is a new entry of kind `reversal`.

Convergence with the provider: each entry carries the Stripe object id. Creating an entry is guarded by a unique index on `(kind, provider_id)`, so a webhook that arrives twice inserts once. A webhook that arrives out of order (transfer before charge) queues the transfer and processes it when the charge entry exists. The reconciliation job repairs anything a lost webhook would leave behind.

## 3. One support payment, end to end

**The web surface.** The plan says support is paid on the website and the app links out (docs/PLAN.md, "Support", "Paying"). The app's web build already exists (`apps/mobile`, exported with `pnpm --filter @whitespace/mobile export:web`). The support page is a route in the web build, at `/support/{handle}`, that shows the recipient, the amount field, the supporter's visibility choice and a button that opens a Stripe Checkout session. The app on a phone shows the same page and links out to it in a browser. Card data never touches the hub: Stripe Checkout is a hosted payment page (docs.stripe.com/payments/checkout, read 2026-12-22).

**Who the supporter must be.** Signed in, because the hub records who gave. An adult: the plan says "giving and receiving money needs an adult" (docs/PLAN.md, "Support"). The hub checks the account's date of birth, which the identity module holds, against 18 years. Where no date of birth is recorded, the supporter confirms they are 18 before the first payment.

**One-off support of 10 euros to a person.**

1. The supporter opens the support page, enters 10 euros and chooses visibility (named to the recipient, unnamed, or public).
2. The hub creates a Stripe Checkout session on the platform's account, with `mode: 'payment'` and no `transfer_data`, for 10.00 euros.
3. The supporter completes the Checkout page. Card data stays with Stripe.
4. Stripe sends a `checkout.session.completed` webhook. The hub verifies its HMAC-SHA256 signature (docs.stripe.com/webhooks, read 2026-12-22) and processes it idempotently by the session id.
5. The hub reads the charge's balance transaction to learn the exact Stripe fee (not verified: the `balance_transaction` object's `fee` field; the docs page returned 404 on 2026-12-22). If the fee cannot be read yet, a background job retries.
6. The hub writes four ledger entries in one transaction: `charge` +10.00, `fee` for the Stripe fee (say -0.55), `commission` for 10% of 10.00 = -1.00, `transfer` for the remainder to the recipient.
7. The hub calls the provider trait to create a transfer of 8.45 to the recipient's connected account.
8. The recipient sees the support in their list. The supporter's name follows their visibility choice. The costs module receives the commission and fee amounts through `CostSource`.

**Monthly support.** A Stripe subscription (`charge_automatically`) that creates a charge each month. The hub stores the subscription id. A `invoice.payment_failed` webhook marks the month as failed and notifies the supporter. After the final retry (Stripe retries with exponential backoff for up to 3 days, docs.stripe.com/webhooks, read 2026-12-22; Smart Retries for subscriptions, docs.stripe.com/billing/subscriptions/overview, read 2026-12-22), the subscription moves to `past_due` or `canceled` depending on the platform's Stripe settings, and the hub records the state. The supporter can stop monthly support at any time for the future: the hub cancels the subscription at the end of the current period.

**A goal.** A goal is a target amount with a description. The hub stores the target, the total raised so far (a sum of the ledger entries of kind `charge` for this goal), and whether the bar is public. Every payment to the goal is a one-off or monthly support with the goal as a tag. The bar shows the total divided by the target. The goal has no deadline (docs/PLAN.md, "Support", "Kinds").

**Support to the platform.** The same flow, but no transfer and no commission. The charge stays on the platform's Stripe account. The ledger entry names the platform as recipient. The costs module lists it as revenue under its own line (docs/PLAN.md, "Cost transparency", "Commission at cost": "support given to the platform carries no commission").

**Support to an organisation and to a project.** Same flow as support to a person. For an organisation, the transfer goes to the organisation's connected account. For a project, the charge triggers the split (see section 4).

## 4. A project's split

The plan's rules (docs/PLAN.md, "A project's money"):

- The owner sets each member's share and the fund's share, as integers that sum to a denominator.
- The platform pays each member straight to their connected account.
- A share counts once the member has accepted it.
- A change applies only to money that arrives after it.

One payment of P minor units to a project with shares s1, s2, sf (fund) where s1 + s2 + sf = D:

1. Each member's amount: floor(P * si / D). The fund or, if no fund, the last member in alphabetical order of account id gets the remainder so the sum is exactly P.
2. The hub creates one transfer per member with a connected account and an accepted share.
3. A member with no connected account or in a country without payouts: their share goes to the fund until they onboard. The hub records it as a pending transfer.
4. The fund's share is transferred to the owner's connected account, marked as the project's fund.

The rounding rule: the leftover minor unit goes to the fund's share when it exists, otherwise to the member whose account id sorts last. This keeps the sum exact and is deterministic.

The record of the fund's spending: a plain list of entries (date, amount, description) that the owner writes through a route and that members see, and that everyone sees when the split is public (docs/PLAN.md, "A project's money").

## 5. Collaborations and partnerships

**Collaborations.** The plan's flow (docs/PLAN.md, "Requests and collaborations"):

1. Terms are structured data signed by both parties, stored in the payments module.
2. The paying side pays. The hub creates a charge on the platform's account.
3. "Stripe holds the funds": the charge lands on the platform's Stripe balance. The hub does not transfer until the deliverable is approved. With separate charges and transfers, the platform controls when to transfer, so "holding" is simply not transferring yet. There is no Stripe-imposed time limit on when the platform must transfer after a charge, though the plan asks the lawyer to confirm this does not make the platform a payment institution (docs/PLAN.md, "Organisations, projects and collaborations": "the lawyer confirms that this setup meets that aim before phase 7, including partnership fees that wait for the month's confirmation. We also confirm how long Stripe lets a platform keep funds before it transfers them"). This confirmation is a question for the lawyer (see "Questions for the lawyer" at the end).
4. The deliverable is approved. The hub creates the transfer minus fee and commission.
5. If nobody confirms within a deadline the terms set, or either side disputes, the case goes to a staff member with the `moderate` permission, who decides in the staff log.

**What "holds the funds" is in Stripe's terms.** The platform charges on its own account and delays the transfer. The funds sit in the platform's Stripe balance. This is the standard use of separate charges and transfers, not an authorisation captured later (an auth-and-capture has a 7-day limit for most card networks, which is too short for a collaboration). The design isolates this: if the lawyer says the platform may not hold funds this way, the charge moves to the moment of approval instead, and the approval step creates both the charge and the transfer. Only the timing changes; the ledger and the split stay the same.

**Partnerships.** A monthly subscription on the platform's account. Each month's charge waits for the organisation's confirmation before the transfer. If neither side confirms within 30 days, the case opens for a moderator. Either side can end the partnership to the end of the paid month: the hub cancels the subscription at the end of the current period.

**States of an agreement.** `draft` (terms proposed), `negotiating` (counter-terms), `signed` (both signed), `paid` (charge created), `delivered` (deliverable submitted), `approved` (other side approved, transfer created), `disputed` (goes to moderator), `completed`, `cancelled`. Only the transitions the plan names are allowed. Version 1's dispute resolution: a staff member with `moderate` reads the terms and the deliverable, decides, and logs the decision. No escrow account, no automated judgment.

## 6. The commission

The plan's formula (docs/PLAN.md, "Commission at cost"): the costs module sets the rate once a quarter. The rate is the last quarter's costs plus any reserve top-up, less support to the platform, divided by the last quarter's volume. The ceiling is 10 percent, the start is at the ceiling, the reserve holds six months.

- The rate lives in the costs module, in a table `commission_rate` with the quarter, the rate as a fraction in minor units (numerator and denominator, both integers), and the inputs that produced it. The costs module exposes it through `CommissionRate` in `ws-core`.
- A payment learns the rate at the time of the charge: the payments module reads `CommissionRate` and stores the rate with the ledger entry. A rate change after the charge does not change the commission of past payments.
- The Stripe fee passes through "at cost": the hub reads the balance transaction's `fee` field after the charge succeeds and records it as a `fee` entry. If the exact fee is not yet available (async payment methods), a background job polls until it is. The commission is calculated on the gross amount, not the net: the supporter pays the amount, the platform takes the fee and the commission, the recipient gets the rest.
- The cost page shows (once the payments module exists, completing what the costs module's "Not here yet" lists): revenue from commissions, support to the platform, the difference between costs and revenue, and the current rate with the numbers that produced it.
- The first quarters sit at the 10 percent ceiling, with the gap between costs and commission revenue shown as founder funding (docs/PLAN.md, "Commission at cost").

**VAT on the commission.** A question for the tax adviser. The hub stores per recipient: country, whether they are a business or private person, and VAT ID if they provided one. With those fields either answer (VAT applies or not, reverse charge for businesses in another EU country) can be built.

## 7. Onboarding to receive

A person or organisation that wants to receive money creates a Stripe connected account through the hub. The hub stores:

- The Stripe connected account id.
- The onboarding status: `pending`, `enabled`, `disabled`.
- Nothing of the identity documents. Stripe runs the KYC checks (not verified: the page at docs.stripe.com/connect/account-types returned 404 on 2026-12-22; the claim that Stripe runs identity checks on connected accounts is from general knowledge and should be confirmed with the provider's documentation).

The hub uses Express connected accounts, where Stripe hosts the onboarding flow and the dashboard. The person never enters identity data on the hub.

**Payout countries.** From Germany, Stripe Connect cross-border payouts cover 33 countries: AT, AU, BE, BG, CA, CH, CY, CZ, DE, DK, EE, ES, FI, FR, GB, GR, HR, HU, IE, IT, LI, LT, LU, LV, MT, NL, NO, PL, PT, RO, SE, SG, SI, SK, US (docs.stripe.com/connect/cross-border-payouts, read 2026-12-22). Posting works everywhere; receiving money opens country by country, limited to this list.

**Legal notice.** The plan requires a legal notice from anyone who receives money through the platform (docs/PLAN.md, "Germany as base, global reach", "Legal notice"). The hub shows a prompt at onboarding and stores the flag.

**Age.** 18 to give or receive. The hub checks the date of birth the identity module holds.

## 8. Refunds, chargebacks, fraud

The plan: "a payment is final, except after fraud or a technical error. A chargeback by the supporter's bank is outside our control" (docs/PLAN.md, "Support", "Cancelling").

**Who carries a chargeback.** With separate charges and transfers, the platform's balance is debited for disputes (docs.stripe.com/connect/separate-charges-and-transfers, read 2026-12-22). The platform then reverses the transfer to the recipient. If the connected account's available balance is insufficient, the reversal fails (not verified: the transfer-reversals page returned 404 on 2026-12-22). To limit the platform's loss:

- A new recipient's first payout is delayed by 7 days, so a chargeback on an early payment can still be reversed.
- A cap per supporter per day (configurable, default 500 euros) limits the damage of a compromised account.
- The hub records every dispute as a `dispute` ledger entry. A staff member with `moderate` reviews it and can suspend the recipient.

**What staff can do.** A staff member with `moderate` can: review a dispute, refund a charge (which the hub creates through the provider trait), and suspend or close an account involved in fraud. Every action goes through the staff log.

**What the supporter and recipient see.** The supporter sees the refund or the dispute's status. The recipient sees the reversal and its reason.

## 9. Privacy and counts

- **Who learns of a supporter.** The supporter's three choices: named to the recipient only (the default), unnamed to the recipient, or public. The list of supporters is never ordered by amount (docs/PLAN.md, "Feeds and discovery": "no list anywhere orders by money raised").
- **What the provider learns.** Stripe sees the supporter's card data, name and billing address, and the charge amount. It does not see the supporter's Whitespace handle or which recipient they support (the charge is on the platform's account; the metadata carries only the internal payment id).
- **What the hub keeps.** The ledger entries, the supporter's visibility choice, the recipient. No table links a viewer to what they viewed (principle 3).
- **Retention.** Tax and bookkeeping retention periods are a question for the tax adviser: the hub must keep payment records for at least as long as the law requires. The document does not set the period; it asks the adviser (see "Questions for the tax adviser").
- **Totals.** The recipient can hide raised totals (docs/PLAN.md, "Support", "What others see"). No list orders by money.
- **Export and deletion.** A supporter's export includes their payments. A recipient's export includes payments received and the split. Account deletion anonymises the supporter in ledger entries (replaces the account id with a hash) but keeps the entry for the retention period. A ledger entry is never deleted while the law requires it.

## 10. Reporting and tax data

The hub stores per recipient: country, business or private person, VAT ID, total received per calendar year. With these fields the platform can produce the DAC7 report (EU Directive 2021/514, which obliges platforms to report what sellers and creators earn) or hand the data to the provider if Stripe offers a DAC7 feature (not verified: docs.stripe.com/connect/dac7 returned 404 on 2026-12-22; the tax-reporting page covers only US 1099 forms). A recipient can download a summary of their received payments per year for their own tax return.

This is a question for the tax adviser: what the report must contain, which fields the hub must record, and whether Stripe's tax-reporting features cover the EU obligation.

## 11. The app stores

Support is paid on the website. The app shows the support page (the recipient's page with a "Support" button) and links out to the web build's `/support/{handle}` route in an external browser. No in-app purchase is involved.

The store rules the owner must have confirmed before the build (docs/PLAN.md, open question 4): whether the stores allow a gift from one person to another outside their purchase system when the platform takes a commission, and whether the app may link out to a website for payment in every country. The plan notes that as far as we know, the stores keep 15 to 30 percent of in-app purchases, which the commission cannot absorb. This confirmation is for the owner, not for this document: do not build the payment flow in the app without it.

Not verified: the current Apple and Google store rules on linking out for payments. The plan marks this as an open question. The owner reads the current rules.

## 12. Security

- **Webhook signatures.** Every incoming webhook is verified by its HMAC-SHA256 signature against the endpoint secret (docs.stripe.com/webhooks, read 2026-12-22). A webhook with a bad signature is dropped and logged.
- **Replay.** The hub stores every processed webhook event id and drops duplicates.
- **Idempotency keys.** Every call to the provider that creates or changes money (create charge, create transfer, create refund, reverse transfer) carries an idempotency key derived from the payment id and the operation, so a retry creates nothing twice.
- **The provider's secret key.** Stored as an environment variable, read only by the hub binary (`bins/ws-api`), never by a module crate. The `PaymentProvider` trait in `ws-core` does not expose the key; the hub builds the concrete Stripe client and passes it as the trait. This follows the pattern of the hub media key (docs/PLAN.md, AGENTS.md: "only the hub binary holds the hub media key").
- **Amounts.** Every amount is decided by the hub. The client sends the supporter's chosen amount; the hub validates it against the minimum (1.00 of the currency) and the per-supporter-per-day cap. No amount comes from a webhook or from the client unsanitised.
- **Rate limits.** New classes: `support_write` (creating a support payment, 10 per account per 10 minutes), `payment_webhook` (incoming webhooks, per client address). The other payment routes use existing classes (`account_read`, `staff`).
- **What a compromised account can do.** It can send support up to the daily cap. It cannot change another account's connected account, split or transfers. A compromised staff device key with `moderate` can refund charges, logged in the staff log; revocation stops it.
- **What the staff log records.** `PaymentRefund`, `PaymentDispute`, `AgreementDecide` as new `StaffAction` variants, each with the payment id or agreement id as the resource.

## Version 1

The smallest version: one-off support to a person and to the platform, in euros, with the ledger, the commission at the 10 percent ceiling and the revenue lines on the cost page. It needs a live Stripe account, the owner's confirmation of the store rules, and the lawyer's answer on payment-institution rules. Everything before the first live charge can be built and tested against the double.

## Build steps

| Step | Does | Needs | Waits for |
|---|---|---|---|
| 1 | The `PaymentProvider` trait in `ws-core` and the test double | Nothing | Nothing |
| 2 | The `CommissionRate` trait in `ws-core` and a fixed-rate implementation at 10% | Step 1 | Nothing |
| 3 | The `payments` module with its schema: the payment ledger, the double-entry rules and their tests | Steps 1, 2 | Nothing |
| 4 | The `CostSource` adapter that feeds commission and fee entries to the costs module | Step 3 | Nothing |
| 5 | The commission calculation in the costs module: reading volume from the payments module's ledger, computing the rate, storing it | Steps 3, 4 | Nothing |
| 6 | The revenue, support-to-platform and difference lines on the cost page | Steps 4, 5 | Nothing |
| 7 | Connected-account onboarding: create, read status, the age and legal-notice checks | Step 1 | Nothing |
| 8 | The support page on the web build: recipient, amount, visibility, Checkout redirect | Steps 3, 7 | Nothing |
| 9 | Webhook handling: signature verification, idempotent processing, the charge-to-ledger flow | Step 3 | Nothing |
| 10 | One-off support end to end against the test double | Steps 8, 9 | Nothing |
| 11 | One-off support against a live Stripe account in test mode | Step 10 | A Stripe account (owner) |
| 12 | Monthly support: subscriptions, failed-payment handling, cancellation | Step 10 | Nothing |
| 13 | Goals: target, bar, public total | Step 10 | Nothing |
| 14 | Support to organisations and projects with the split | Steps 10, and projects merged | Nothing |
| 15 | The split arithmetic, the rounding rule, pending transfers for un-onboarded members | Step 14 | Nothing |
| 16 | Collaboration terms, states, approval, the delayed transfer | Step 10 | Lawyer (payment institution) |
| 17 | Partnership subscriptions, monthly confirmation, dispute to moderator | Step 16 | Lawyer (payment institution) |
| 18 | Refund and dispute handling, transfer reversals, the 7-day delay for new recipients | Step 10 | Nothing |
| 19 | Reconciliation job: compare the provider's records with the ledger | Step 10 | A Stripe account (owner) |
| 20 | Tax-data recording per recipient, yearly download | Step 10 | Tax adviser (DAC7) |
| 21 | The creator directory with audience bands | Step 7 | Nothing |

Steps 1 through 10 need no live Stripe account and no adviser's answer.

## Questions for the lawyer

1. Does holding funds on the platform's Stripe balance between a collaboration's charge and the approval-triggered transfer make the platform a payment institution under German or EU law? (Step 16)
2. For a partnership where the monthly charge waits up to 30 days for the organisation's confirmation: same question. (Step 17)
3. How long may the platform hold funds on its Stripe balance before transferring to the recipient? Is there a legal limit beyond what Stripe imposes? (Steps 16, 17)
4. Can support through the platform be a gift that is final, as the plan says? (Before step 11)
5. Does the platform need a licence or registration for the payment flows described here? (Before step 11)

## Questions for the tax adviser

1. Is the commission subject to VAT? If so, does the reverse-charge rule apply for businesses in another EU country? What about private persons? (Step 5)
2. What are the retention periods for payment records under German tax and bookkeeping law? (Step 3)
3. What must the DAC7 report contain, and which fields must the hub record per recipient? (Step 20)
4. How is support taxed for the person who receives it? (Before step 11)
5. What does the platform report about creator earnings, and to which authority? (Step 20)

## What the owner must do or decide

1. Create a Stripe account for the platform and enable Connect.
2. Confirm the app store rules on linking out for payment (open question 4 of the plan).
3. Set the currency for the first opening (the plan and the costs module use EUR).
4. Set the countries of the first opening, within the 33 countries Stripe supports from Germany.
5. Confirm the ceiling of 10 percent, the reserve of six months and the starting rate at the ceiling.
6. Confirm that until a member accepts their share, that share goes to the project's fund (open question 7 of the plan).
7. Confirm that giving and receiving money needs an adult of 18 (open question 7 of the plan).

## What this changes in the plan

These sentences of `docs/PLAN.md` gain detail or constraints but do not change. The document adds nothing the plan does not already say. Changes to the plan text, if any, go in a separate pull request:

- "Payments: Stripe Connect behind a trait" (Architecture table): confirmed as separate charges and transfers with Express accounts.
- "Revenue comes from the payments module" (Cost transparency, Ledger): built as a `CostSource` adapter, steps 4 and 6.
- "Once per quarter the costs module sets the rate" (Commission at cost): step 5 adds the `CommissionRate` trait and the calculation.
- "Support is paid on the website. The app shows the support page and links out." (Support, Paying): the web surface is a route in the web build, step 8.
- "Stripe holds the funds" (Organisations, projects and collaborations): holding is simply not transferring yet; the charge sits on the platform's Stripe balance.

## What stays open

- **The balance transaction's fee field.** The claim that the exact Stripe fee of one payment can be read from `balance_transaction.fee` could not be verified (the API page returned 404 on 2026-12-22). Step 9 depends on it. If the fee is not available per charge, the platform falls back to the published fee schedule and records the difference as a reconciliation entry.
- **Transfer reversals on insufficient balance.** The claim that a reversal fails when the connected account's available balance is insufficient could not be verified (the page returned 404 on 2026-12-22). Step 18 designs around it with the 7-day delay.
- **DAC7 through Stripe.** Whether Stripe offers a DAC7 feature for EU platforms could not be verified (the page returned 404 on 2026-12-22). Step 20 builds the data recording regardless.
- **Connected-account identity checks.** The details of what Stripe checks for Express accounts could not be verified (the page returned 404 on 2026-12-22). Step 7 uses Express accounts and relies on Stripe's hosted onboarding.
- **Multi-currency.** Version 1 is EUR only. Support for other currencies, and the costs module's one-currency rule, come later.
- **The fund's spending record.** Whether it is a plain list of entries or something richer is an owner decision (open question 7).
