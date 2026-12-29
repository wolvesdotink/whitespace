# 0006: How money flows through the platform

Status: proposed, 2026-12-22. Applies to the payments module and the parts of the costs, organisations and staff modules it touches. Built so far: build steps 1 to 4, which are the traits in `ws-core`, a test double and the ledger in `crates/modules/payments`, step 5, onboarding, for people, with its screen, steps 6 to 8, the totals of the ledger, the commission rate and the cost page, step 9, support, for people, step 10, the webhooks, step 11, the transfers and the platform's share, step 12, refunds and disputes, step 13, the reconciliation, step 14, the lists, receipts and terms, step 15 but for what the questions leave open, step 16, one-off support end to end against the double, step 16a, the payout of a recipient's connected account to their bank, step 19, monthly support, step 20, goals, for people, step 25, the yearly summary, for people and organisations, of step 21 the split and the fund, and of step 22 support to an organisation and to a project, once or each month, and that staff can hold back a project's money, with the screens for both, and step 22a, support to the platform itself, with its screen on the web. The provider for Stripe is built (`crates/ws-stripe`) and has never asked Stripe anything. No hub has a key, so no money can move, and until the questions at the end are answered only a key of a test account may be set. The lawyer and the tax adviser must answer the questions at the end before the first live payment. Every page of docs.stripe.com, support.stripe.com and stripe.com named here was read on 2026-12-22.

## Decision

We add one `payments` module that owns every record of money on the hub: support payments, collaboration and partnership charges, transfers, refunds, disputes and the commission. The payment provider sits behind a `PaymentProvider` trait in `ws-core`, so a test double stands in for Stripe in every test and a second provider could follow. The record of money is an append-only double-entry ledger in whole minor units with a currency, never floats. The provider is Stripe Connect with separate charges and transfers (docs.stripe.com/connect/separate-charges-and-transfers): the platform creates the charge on its own Stripe account, then transfers funds to the recipients' connected accounts. The platform is the merchant of record, carries refunds and chargebacks, and decides when to transfer.

Version 1 is one-off support to a person and to the platform, in euros, with the ledger, the commission at the ceiling of 10 percent, the revenue lines on the cost page, refund and dispute handling, reconciliation, receipts, the supporter's and recipient's own lists, the export and deletion handlers, and the terms a supporter agrees to, all before the first live charge. Monthly support, goals, support to organisations and projects, collaborations, partnerships, splits and the directory come after, each as a step that the ones before it do not need.

Whether the platform may receive a gift on its own Stripe balance and pass it on seven days later is itself a question for the lawyer. Every step up to the first live charge can be built and tested without the answer.

Rejected: separate modules for support, agreements and payouts. The commission, the ledger's rules and the reconciliation would each become a `ws-core` trait that one module implements.

## Criteria

1. The platform never becomes a payment institution.
2. No module crate depends on another.
3. State changes converge: every webhook, retry and reconciliation leads to the same state (docs/engineering.md).
4. Card data never touches the hub.
5. Counts and totals are only for their owner, except raised totals and splits the recipient made public (docs/PLAN.md, "Counts").
6. Every test runs against the double, and a second provider could follow.

## Comparison

| | Separate charges and transfers | Destination charges | Direct charges |
|---|---|---|---|
| Merchant of record | The platform | The platform (with `on_behalf_of`: the connected account) | The connected account |
| Whose balance a refund or chargeback debits | The platform's | The platform's, with or without `on_behalf_of` (docs.stripe.com/connect/disputes) | The connected account's |
| One charge, several recipients | Yes | No | No |
| Delayed transfer for collaborations | Yes | No: the transfer is part of the charge | Not applicable |
| Refund takes the money back from the recipient | No: the platform reverses the transfer | With `reverse_transfer=true` on the refund | It is the recipient's charge |

Rejected: destination charges (one recipient per charge, no delay for an approval). Rejected: direct charges (each connected account would handle its own disputes; the plan says "a dispute goes to the platform", docs/PLAN.md, "Partnerships").

## 1. Modules and who owns what

One new module, `crates/modules/payments`, schema `payments`. It owns the ledger, the transfer intents, the connected accounts' states, support records and agreements. It meets the other modules through `ws-core`:

| Need | Interface | Implemented by |
|---|---|---|
| Who belongs to a project, and who owns it | `ProjectMembers` (built) | The projects module. The payments module owns the shares |
| Revenue and costs for the cost page | `PaymentCosts` (built) | The payments module |
| The commission rate | `CommissionRate` (built) | The costs module, which the plan says sets it once a quarter |
| Account standing | `AccountStanding` | The identity module |
| Staff actions in the log | `StaffLog` | The staff module |

Fees a recipient bore are not the platform's costs and never enter the cost ledger. Losses the platform bore raise next quarter's rate (docs/PLAN.md, "Commission at cost").

Rejected: placing the costs module's `CostSource` in `ws-core` and having payments implement it. It carries cost entries only, not revenue.

**The provider trait** is documented in `crates/ws-core/README.md`, "Payment traits", with what the double does and leaves out.

Rejected: a trait with only single-object reads. Reconciliation needs lists.

## 2. The record of money in the hub

Each entry has a debit account and a credit account and one amount, so the ledger always sums to zero. **The first rule:** `provider_balance` holds exactly what the platform's Stripe balance holds after the same events, counting its available, pending and reserved parts together. **The second rule:** when a payment's story has ended, its `payable`, `fund`, `refunds_owed` and `split` accounts are zero.

| Account | Holds |
|---|---|
| `provider_balance` | The platform's balance at Stripe |
| `payable:{payee}` | What the platform owes a recipient |
| `refunds_owed` | What the platform still owes supporters whose refund failed |
| `commission_earned` | Commission revenue |
| `support_platform` | Support given to the platform, before fees |
| `fees_platform` | Provider fees the platform bore |
| `losses` | What the platform lost: failed reversals, chargebacks nobody else bears |
| `platform_bank` | What the platform paid out to its own bank account |
| `split:{payment}` | A clearing account for a payment with several recipients |
| `fund:{project}` | What the platform owes the owner of a project as its fund |

`{payee}` is a random id that one table maps to the account. The ledger itself names no account of the hub, so a deletion removes the mapping and never touches an entry (section 9).

Each entry carries a UUIDv7 id, a kind, the Stripe object it follows from, the two accounts, the amount, the currency, the parent entry where there is one, a time, and, on a `commission`, the rate that applied. A unique index on `(kind, stripe_object_id, debit_account, credit_account)` lets the same event in once. No entry is updated or deleted; a correction is a new entry. Which object a kind names:

| Kinds | Object |
|---|---|
| `charge`, `commission`, `split` | The charge |
| `fee`, `dispute_fee`, `provider_fee`, `negative_balance`, `top_up` | The balance transaction |
| `transfer`, `reversal_failed` | The transfer |
| `transfer_reversal` | The reversal |
| `refund`, `refund_failed`, `refund_settled` | The refund |
| `fee_retained`, `commission_reversal`, `split_reversal` | The refund or the lost dispute that caused it. A `split_reversal` and the `split` that follows it can also name the intent of a member who could not receive their part |
| `dispute`, `dispute_excess`, `dispute_won` | The dispute |
| `undo` | The entry it undoes, by the hub's id |
| `platform_payout`, `platform_payout_failed` | The payout |

**One payment, one lock.** Every step below runs in one transaction under a lock of the payment. Stripe does not promise the order of events and can deliver one twice (docs.stripe.com/webhooks). So a webhook is only a hint: the handler reads the object from the provider and writes the entries that its current state asks for and the ledger lacks. The hub stores the event id in the same transaction. An event about the transfers of a payment is the exception: it can name several, so each is applied and the event's id is not stored.

**When an entry is written.** When Stripe's balance moves, not when the story ends: a platform payout is entered when it is created, a dispute when its funds are withdrawn, and a refund when it names its balance transaction. A refund the balance does not cover waits without one and has taken nothing; if it fails then, no entry is written, the intent stays `held`, and staff see it, because the supporter still has nothing. A charge is entered once its fee is known, together with `fee` and `commission`; everything else about that payment waits for it.

**Transfer intents.** The intent to transfer lives in a table with six states:

| State | Meaning |
|---|---|
| `scheduled` | Waits for `due_at`, seven days after the charge |
| `held` | A dispute or an inquiry is open, or a refund is requested |
| `sent` | The worker is about to call the provider or has called it; stored before the call |
| `confirmed` | The transfer exists; the `transfer` entry is written in the same transaction |
| `failed` | The provider refused the transfer |
| `cancelled` | The charge went back before the transfer |

The worker picks a `scheduled` intent that is due and whose recipient can receive transfers, stores `sent` with the number of the attempt, and only then calls the provider. The transfer has `source_transaction` set to the charge, the payment id as `transfer_group`, the intent's id as metadata, and an idempotency key made from the intent's id and the attempt.

- **No answer, or a server error.** The outcome is unknown. After five minutes the worker lists the transfers of the `transfer_group` (the list filters by it: docs.stripe.com/api/transfers/list) and looks for the intent's id. If the transfer exists, the intent is `confirmed`. If not, the worker calls again under the same key, for the first 30 minutes of the attempt. Then it only looks, and once the list has shown for an hour that nothing was made, the intent is `scheduled` again and the next attempt has a key of its own. While a refund or a dispute stops the payment, the worker looks and does not call.
- **A refusal** makes the intent `failed`, which staff see. `Finance` sets it back to `scheduled` through the staff log, which raises the attempt: under the old key Stripe would repeat the old refusal for 24 hours.
- **The platform's balance is too low.** `source_transaction` guarantees a transfer only while the charge has not settled. After seven days it draws on the available balance, which other payments' refunds and disputes lower. The hub raises an alert once the available balance is below what it has owed for seven days, or the whole balance is below all it owes, and the owner tops it up: `top_up`, debit `provider_balance`, credit `platform_bank`.

**What gives a charge back.** Two things do: a refund, and a lost dispute over all of it that debited the recipient. One below the charge takes only its part, see "The rarer paths". Each then writes `fee_retained` and `commission_reversal`, sets a `scheduled`, `held` or `failed` intent to `cancelled`, and reverses a `confirmed` transfer. A `sent` intent is resolved first. A charge is given back once.

- **A refund request** by staff sets a `scheduled` intent to `held` in the transaction that records the request, before the call to the provider, so no transfer leaves meanwhile. If the provider refuses, the intent stays `held` until `Finance` asks again or lets the recipient have the money. Stripe takes no refund while a dispute is open (docs.stripe.com/disputes/how-disputes-work), and the hub refuses one on a charge a dispute already took.
- **A transfer the provider confirms for a `cancelled` intent** is entered and reversed at once. After a late win (section 2) the recipient keeps it instead, and the new intent is cancelled, unless the worker has sent it. The provider refuses a second transfer above the charge. One that still fits, because a high fee left the recipient at most half of the charge, is reversed.
- **A recipient who cannot receive transfers** keeps the intent `scheduled` for 60 days after the charge. Then the hub refunds it (question 12 for the owner), unless the recipient keeps another part of the charge: then it waits, and `Finance` sees it.

**Commission rounding.** `floor(charge * rate)`, and never more than `charge - fee`. The recipient gets the rest. A rest of zero makes no transfer.

**Reconciliation.** A job in `ws-worker` compares the ledger with the provider every hour in two ways, through the same code as the webhooks:

1. It lists the balance transactions since the last run, with a day of overlap. Each must have its entry. This proves the first rule and finds the fees and corrections no webhook names.
2. It reads again every object whose story is open, whatever its age: `sent` intents, pending refunds, open disputes and inquiries, checkouts past their time. An unsettled charge and a payout on its way it reads once a movement of them has no entry, since each of their next steps moves the balance. A look at recent objects only would miss a dispute that ends 75 days after it opened, or a refund that fails after 45, and an intent would stay `held` for good.

What it cannot match after an hour, the operator hears through `deploy/watch.sh`, with the object and the amount. Rejected: a list for staff, who have no action that settles it. Stripe itself repeats a webhook for up to three days.

Rejected: a table of payments with mutable states instead of a ledger.

### The entries

The example: 10.00 euros to a person, provider fee 0.55, commission rate 10 percent, dispute fee 20.00. The fee is an example. Stripe Germany lists 1.5 percent plus 0.25 for standard cards of the EEA (stripe.com/de/pricing), and 20 euros for a dispute (support.stripe.com/questions/june-2025-pricing-updates-for-disputes, seen in a search extract only; the account's contract decides).

| Event | Kind | Debit | Credit | Amount |
|---|---|---|---|---|
| Charge | `charge` | `provider_balance` | `payable` | 10.00 |
| | `fee` | `payable` | `provider_balance` | 0.55 |
| | `commission` | `payable` | `commission_earned` | 1.00 |
| Transfer | `transfer` | `payable` | `provider_balance` | 8.45 |
| Refund | `refund` | `payable` | `provider_balance` | 10.00 |
| Charge given back (refund or lost dispute) | `fee_retained` | `fees_platform` | `payable` | 0.55 |
| | `commission_reversal` | `commission_earned` | `payable` | 1.00 |
| and the transfer reversed | `transfer_reversal` | `provider_balance` | `payable` | 8.45 |
| or its reversal refused | `reversal_failed` | `losses` | `payable` | 8.45 |
| Dispute takes the money | `dispute` | `payable` | `provider_balance` | 10.00 |
| | `dispute_fee` | `fees_platform` | `provider_balance` | 20.00 |
| Dispute won | `dispute_won` | `provider_balance` | `payable` | 10.00 |

What `provider_balance` and Stripe then hold, with `payable` at zero:

| Story | Balance | Borne by the platform |
|---|---|---|
| Charge, transfer | 1.00 | nothing |
| Charge, refund | -0.55 | 0.55 |
| Charge, transfer, refund, reversal | -0.55 | 0.55 |
| The same, reversal refused | -9.00 | 0.55 and 8.45 |
| Charge, transfer, dispute won | -19.00 | 20.00 |
| Charge, transfer, dispute lost, reversal | -20.55 | 20.55 |
| The same, reversal refused | -29.00 | 20.55 and 8.45 |
| Charge, dispute lost while `held` | -20.55 | 20.55 |

Stripe keeps the fee of a refunded charge (docs.stripe.com/refunds), and the fee for a received dispute whatever its end. It may take a second fee when the platform answers a dispute, and returns that one on a win (docs.stripe.com/disputes/how-disputes-work); an appeal costs a fee that never comes back, and fees of the card network can follow about a month after the ruling (docs.stripe.com/disputes/arbitration). Stripe books these apart from the dispute, so the reconciliation finds them and enters each as `provider_fee`, tied to no payment.

**Support to the platform.** `support_platform` stands in the place of `payable`, `fees_platform` bears the fee, and there is no commission and no transfer, so a refund or a lost dispute takes no fee, commission or transfer back. A charge of 10.00 leaves 9.45. A refund or a dispute debits `support_platform`, and a dispute won credits it. On a charge already refunded, a dispute and its win go to `losses`, as below.

**The rarer paths.** A script walked every order of a transfer, a refund, its failure and settlement, a dispute, its end and late win, and a reversal that succeeds later, up to eight events after a charge, for a person, a split and support to the platform. The rules below keep both rules of the ledger in all of them. The tests of the payments module run random stories of the same events against the ledger, for a person and for support to the platform, with a second dispute that comes after the first ended. Neither covers two disputes open at the same time. A test of the reconciliation does, for two disputes over the whole charge of a person who has the money.

- **An inquiry** (dispute status `warning_...`) moves no money and costs no fee. It sets the intent to `held` and writes no entry. A full refund ends most inquiries.
- **A dispute on a charge already given back** debits `losses`, not the recipient, and nothing is given back a second time. A win credits `losses`.
- **Two disputes on one charge.** The recipient bears one of them, whichever is still out. The other debits `losses`, and the win of one goes to `losses` while another is out.
- **A dispute above the charge.** `dispute_excess` moves the part above the charge from the debited account to `losses` when the dispute is lost.
- **A lost dispute below the charge** gives nothing else back: the commission stays, and the recipient bears the disputed amount up to their part. A transfer they have goes back by that amount, an intent becomes one over the rest, and `dispute_excess` moves what is above their part to `losses`. A late win pays them what they lack through a new intent. Beside a refund or another dispute it goes to `Finance`.
- **A dispute lost and later won.** Stripe calls this a late win. The hub enters `dispute_won` and one `undo` for each `fee_retained`, `commission_reversal`, `split_reversal` and `dispute_excess` the loss wrote. Then each recipient's transfer decides, once a reversal on its way has its answer. If the reversal is still refused, the recipient has the money: `undo` the `reversal_failed` and stop trying again. If the transfer was cancelled or reversed, at once or later, a new intent, due at once, pays the recipient, and `reversal_failed` stays, since the later reversal settled it. A dispute counts as won when its money is back on the balance, not when its status says so.
- **A refund that fails.** A card refund waits up to 45 days for balance, then fails; a bank can also return it. The money is back on the balance and the supporter has nothing: `refund_failed` debits `provider_balance` and credits `refunds_owed`, and staff see it. `Finance` enters `refund_settled` (debit `refunds_owed`, credit `platform_bank`) and then pays another way, in this order, since a dispute could take the debt between a payment and its entry. While a dispute is open or lost, or another refund has succeeded, or after `refund_settled`, the supporter has the money already: `refund_failed` then credits `losses` instead. That dispute's win credits `refunds_owed` only if every refund failed, `Finance` has not paid and no other dispute has the money. A dispute won before the failure changes nothing. A dispute that comes after the failure debits `refunds_owed` while it is still owed, and its win credits it again; after `refund_settled` it debits `losses`. More than one dispute on a charge whose refund failed goes to `Finance`.
- **A reversal that succeeds later.** The hub tries a refused reversal again each day for 90 days. A success debits `provider_balance` and credits `losses`, since `reversal_failed` already settled the recipient's account.
- **A recipient's negative balance.** The platform answers for it (section 7). Stripe reserves the amount within the platform's balance, which changes no entry, and takes it after 180 days (docs.stripe.com/connect/account-balances): `negative_balance`, debit `losses`, credit `provider_balance`.
- **Fees that belong to no charge.** Stripe Germany lists, for platforms that set their own prices, 2 euros per month for each account that was paid out, and 0.25 percent plus 0.10 per payout (stripe.com/de/connect/pricing). `provider_fee`: debit `fees_platform`, credit `provider_balance`. The platform bears them (question 14 for the owner).
- **The platform's own payout.** `platform_payout` (debit `platform_bank`, credit `provider_balance`) when it is created, and the reverse when it fails, which can happen days after it was reported paid (docs.stripe.com/payouts).

**Refunds are of the whole charge.** Rejected: partial refunds, which need a rule for the share of commission, fee and split.

## 3. One support payment, end to end

**The surfaces.** The plan says support is paid on the website and the app links out. `/support/{handle}` is a route of the web build of `apps/mobile`, for a signed-in person. On the phone, the app sends the hub a signed request, and the hub answers the address of the provider's hosted checkout, which the app opens in the external browser. That browser shows only the provider's page and the hub's plain result page, without a session, and the result page links back into the app. Both surfaces use the same signed request. Whether the stores allow the amount to be chosen in the app is part of the owner's check of the store rules, needed before step 9.

Rejected: a handoff token that signs the browser in, a new bearer credential. Rejected: support without an account in version 1, since the hub could neither hold the limits per supporter nor show a person what they gave.

**Who the supporter must be.** Signed in and an adult. The hub holds no date of birth, so the supporter states that they are an adult, and the statement and its time are stored with the payment. Whether that is enough is a question for the lawyer.

**One-off support of 10 euros to a person:**

1. The app sends a signed request with a payment id it made, the recipient, the amount, the visibility choice and the adult statement.
2. The hub checks the request: the recipient can receive transfers now, is not the supporter, and the caps hold. Open sessions count towards the caps, or a person could open many and pay them all. The hub stores the payment, creates a Checkout session with the payment id as `transfer_group` and an expiry of a little over 30 minutes, the shortest Stripe allows, and answers its address. A repeat with the same payment id answers the same session, so a lost answer never leads to two charges.
3. The person pays on Stripe's page (docs.stripe.com/payments/checkout).
4. Stripe sends `checkout.session.completed`. The hub verifies the signature and reads the session. It goes on only when the session is paid: with a payment method that settles later, the event comes while it is unpaid (docs.stripe.com/checkout/fulfillment). Version 1 takes only methods that confirm at once: cards, and wallets that hold cards. Bank debits bring later failures, longer disputes and double refunds (docs.stripe.com/refunds).
5. The hub reads the charge and the exact fee from its balance transaction, whose `fee` is in minor units (docs.stripe.com/api/balance_transactions/object), and writes `charge`, `fee` and `commission` and the intent for 8.45 with `due_at` seven days later, in one transaction. The fee can be missing at first: the hub then asks for the event again, and the provider repeats it.
6. After seven days the worker sends the transfer (section 2). The recipient sees the support in their list from step 5 on, with the state of the money.

The app reads the payment's state with a signed request. It can be "pending" for a short time, and the app says so.

**Monthly support.** A Stripe subscription. It charges a month only if the hub asked for that one month, which the hub does in the last three days before it. So while the hub is away, at most the one month it had already asked for is charged, and after that the support ends. One gap remains: Stripe's page for the first payment can set no end, so the hub sets it when it first reads the paid session, within seconds of Stripe's event. If the hub is away just then, or cannot reach Stripe, the support has no end until the hub is back, and Stripe charges every month until then. Rejected: a subscription that charges until somebody cancels it, which charges every month for as long as the hub is away, also for a recipient who has closed their account.

- **Each month is a payment** like the first: its own id, charge, seven days, commission at the rate of that day, refund and dispute. The caps hold when the support begins. A later month is not refused by a cap, but counts for the day it is charged on. The amount never changes.
- **A supporter can stop at any time, at once and without a reason.** The hub stores it before it asks Stripe. A charge made after that goes back, and a month charged before it stays given. Rejected: ending it at the end of the paid month, since a gift gives nothing in return that could run on until then.
- **What ends it besides:** what holds in the last three days before a charge. The recipient cannot receive money, is closed or held back by staff, or one of the two blocked the other. An organisation or a project takes no new money, for whatever reason somebody could not begin to support it now (sections 4 and 7): its page is not public, the project is archived or has no owner who can receive, the supporter now belongs to it, or there is a block with a member, also one who joined later. Money of a month went back or is disputed. A deletion on either side ends it at once, and so does the closing of the supporter's account, since somebody whose account is closed cannot stop it. A reversal does not begin it again. A recipient who can receive again before that loses nothing. The supporter reads why, but not which of the recipient's reasons it was. Rejected: a pause, which would begin to charge again months later without a word. What happens in the last five minutes before a charge comes too late for that month, and while Stripe tries a failed month again, up to an hour late, since Stripe picks the time.
- **New terms need a new yes.** Within a day the hub tells the supporter that it serves other terms than they agreed to. Unless they agree to those before the next charge, the support ends. If they change while Stripe tries a failed month again, the supporter is told and the support ends at once. Rejected: going on under the old terms, or taking silence for a yes.
- **Another commission** is told within a day and before the charge it applies to, except a change in the last five minutes before it, or in the last hour while Stripe tries a failed month again. It needs no yes, since the supporter pays the same.
- **A charge that fails.** Stripe retries up to 8 times within 2 weeks by default (docs.stripe.com/billing/revenue-recovery/smart-retries). The supporter is told once that the month was not charged, and once more that the support ended when Stripe gives up. The hub does not ask them to come back, and the recipient learns nothing of it.

**Before anybody can switch it on:** step 17 has to show what it says below, and the lawyer has to answer question 11. Until then `WS_PAYMENTS_ALSO` does not name `monthly`.

**A goal.** A target amount with a description. Payments to it are tagged, and the bar shows their total less what was given back. No deadline.

- **When a payment counts:** once it is transferred, seven days after the charge, with the amount the supporter paid. The bar can fall after a refund or a dispute. Rejected: at the charge, where a refund in the first week makes the bar fall and a watcher sees when somebody gave.
- **What others see:** the state of the last midnight in UTC, the bar in steps of 10 percent up to 100, and the total as "at least" 10, 20, 50, 100 euros and so on. A goal starts at 100 euros. The steps blur a single gift and do not hide it. With one supporter a step says roughly what came in, and that it came about a week before. Somebody who gives several small sums themselves and watches the steps can work out a lone gift to the cent, but not from whom it is. The owner has to confirm this. Rejected: the exact sums, and showing nothing until ten people gave, with which a small goal looks empty.
- **Public unless hidden**, each by its own switch. Nobody sees a total before its owner has said once whether they may. Neither shows while the recipient can receive no money.
- **The words** are part of the profile, so a report of the profile covers them and a moderator can remove them. The goal then shows only with other words.
- **An organisation and a project** have a goal by the same rules, one at a time, which an owner sets. Its words are part of the page and go with it when a moderator removes the page. Those who read the page's money today read the exact sums: the owners of an organisation, and all members of a project. A gift to a project counts whole once its first part is transferred. Rejected: once every part is, since a member whose own part arrived would learn that another cannot receive. Rejected: each part by itself, since the steps of one gift would name the members of a public split.
- **A monthly support** goes on when its goal is reached or ended, after the end without a goal. Rejected: ending it with the goal, which stops support that somebody meant for a person.

**Support to the platform.** No transfer and no commission, once or each month, and without a goal. Each month follows the rules of any other monthly support, but for two: its giver is told of no other commission, since there is none, and it ends as not renewed once the operator closes support to the platform. It appears as its own line on the cost page. The hub shows nobody who gave, staff included: the payment is always unnamed, and staff who open its case see what they see of any payment. Whoever may open the platform's account at Stripe sees there the name of the payer and what else they typed, and the form says so. Rejected: the giver's choice as for a recipient, which would name givers to the people who also moderate them.

**Support to an organisation or a project.** The same flow. For a project, the charge triggers the split. A project takes new money only while it is public, not archived, and its owner can receive the fund. The supporter can read how the money is divided, unless the owner hides that, and the screen has to say that an unaccepted share goes to the fund and so to the owner. All of its members read who gave and how much, so nobody can support a project with a member whom they blocked or who blocked them. Rejected: showing the gifts to the owner alone, who could then tell the members any sum.

## 4. A project's split

The plan's rules (docs/PLAN.md, "A project's money"): the owner sets each member's share and the fund's share; the platform pays each member straight; a share counts once the member accepted it, and until then goes to the fund; a change applies only to money that arrives after it; the fund is paid to the owner, marked as the fund.

**How the split runs.** `N = charge - fee - commission`. `D` is the sum of all declared shares. Each accepted member with share `s` gets `floor(N * s / D)`. The fund gets the rest: its own share, every unaccepted share and the rounding. The payment keeps a copy of the shares as they were when the charge succeeded, by the provider's time of the charge, so a later change never touches it, also when the hub hears of the charge late. A share of zero cents makes no transfer.

A member can accept a share only with a payout account the provider has enabled. Such an account can be disabled later; its intent then waits like any other.

| Example, N = 845, D = 100 | A | B | Fund |
|---|---|---|---|
| A 30, B 20, fund 50, all accepted | 253 | 169 | 423 |
| A 30, B 30 not accepted, fund 40 | 253 | 0 | 592 |

**Who agrees to what.** A member accepts the share they read, out of the sum they read. A later split keeps that agreement while the member's part of the whole is the same, and any other part has to be accepted again. Who left the project and came back accepts again too.

**An organisation in a project** has a share, and the fund if it owns the project, like a person. Its owners alone declare the split, accept a share and read what came, since section 7 gives them the organisation's money. A supporter reads no name of an organisation without a public page. Its owners cannot support the project; its admins and editors can, since nothing of the money is theirs. Rejected: persons alone as members for the money. A project that an organisation owns could then get none, or its fund would go to a person's own account.

**When somebody goes, or cannot receive.** Three answers, which question 15 asks the owner to confirm:

- A member who leaves the project after the charge keeps their part of it. One who left before the hub first heard of the charge has none, since the hub asks then who belongs to the project.
- A member whose account was deleted, or an organisation that closed, before their part was due, or who cannot receive it for 60 days, also because staff hold back their transfers, leaves it to the fund. After a refund or a dispute took money, that part waits, and `Finance` sees it. The parts of the others go out. Rejected: refunding the part, since refunds are of the whole charge.
- The fund goes to whoever owns the project when it is sent. A project without an owner has nobody to pay: a charge that lands then goes back. If staff hold back the owner's transfers and the project gets another owner, the fund goes to that one. If the owner cannot receive the fund for 60 days, the charge goes back while nobody has a part of it, and otherwise the fund waits and `Finance` sees it. Rejected: the owner at the time of the charge, who may have left the project with its money.

**When staff hold back a project,** which `Finance` can by any payment to it, with a reason and an entry in the staff log, nothing that has not left goes to a member or the owner, of no payment to it, and nobody can support it. Every member reads that it is held, not why. Nothing moves between them meanwhile. 60 days after its charge a payment goes back of which nobody has a part. If somebody has one, the rest waits, and `Finance` sees it. Rejected: holding back the owner alone, who can hand the project over, after which the fund goes to the next owner.

**A lost dispute below the charge** is borne by all: what is left is divided by the same shares. Rejected: the fund bears it first, which takes the project's money for the members, and which nobody agreed to.

**In the ledger.** `split:{payment}` stands in the place of `payable` for the charge, its fee, its commission, and a refund or dispute of it. One `split` entry per recipient moves their part from it to their `payable`, or for the fund to `fund:{project}`. When the charge is given back, each recipient's transfer is reversed or cancelled on its own, and one `split_reversal` per recipient moves their part back from their `payable`. So one member's failed reversal is a loss of that part only. The fund has an account of its own because the owner can also have a share as a member.

Rejected: a member who accepts without a payout account, whose money the platform would have to hold. Rejected: rounding up, which can pay out more than came in.

## 5. Collaborations and partnerships

[Decision 0011](0011-collaborations.md) replaces the first four steps and the states of this section: the `collaborations` module holds the terms, each part is a payment of its own, and silence counts as approval. What follows about 90 days, partnerships and the payment institution still holds.

**Collaborations** (docs/PLAN.md, "Requests and collaborations"):

1. Both parties sign the terms, structured data the payments module stores.
2. The paying side pays. The charge stays on the platform's balance.
3. When the deliverable is approved, the hub creates the transfer less fee and commission.
4. If nobody confirms by the deadline in the terms, or a side disputes, a staff member with the `Finance` role decides. The log entry commits before the provider is called, as for `ServerReboot`.

The deadline and the decision must end within 90 days of the charge. That is how long Stripe lets an account outside the US and Thailand keep funds, and Stripe offers no escrow (docs.stripe.com/connect/manual-payouts).

**States of an agreement.** `draft`, `negotiating`, `signed`, `paid`, `delivered`, `approved`, `disputed`, `completed`, `cancelled`.

**Partnerships.** A monthly subscription on the platform's account. Each month's charge waits for the organisation's confirmation before the transfer.

**The payment-institution question.** If the lawyer says no to the platform's balance holding a gift for seven days, one charge has one connected account: a split of one charge and a hold until approval both go. Version 1 would shrink to support for one person or organisation at a time and to the platform.

- **With destination charges** and `on_behalf_of`, the connected account is the merchant of record, but the platform's balance still bears refunds and disputes. The commission becomes an `application_fee_amount`.
- **With direct charges**, the connected account handles refunds and disputes itself. The commission becomes an application fee.

Rejected: an authorisation captured later. Card networks hold one for about 5 to 7 days (docs.stripe.com/payments/place-a-hold-on-a-payment-method).

## 6. The commission

The costs module sets the rate once a quarter (docs/PLAN.md, "Commission at cost"): last quarter's costs plus a fourth of what the reserve lacks, less support to the platform, divided by last quarter's volume, at most 10 percent.

- The costs module stores each quarter's rate with the inputs that produced it, and exposes the current one through `CommissionRate`.
- It reads volume, commission, support to the platform and the costs the platform bore through `PaymentCosts`. The cost page shows them and the difference. A refund, a dispute or a late win counts in the month it is entered, and a total from which a reader could work out one person's part waits for a later month (`crates/modules/payments/README.md`).
- A payment stores the rate that applied when its charge was entered. A later change does not touch it. For a part of a collaboration it is the rate that both sides signed ([decision 0011](0011-collaborations.md), section 4).
- The commission is taken from the gross amount, and the provider's fee passes through at cost.
- The first quarters sit at the ceiling, with the gap shown as founder funding.

**VAT on the commission** is a question for the tax adviser. [0014](0014-vat-on-the-commission.md) has a design for each answer. The hub stores each recipient's country, and the provider has whether they are a business and their VAT ID (section 10), so that either answer can be built.

## 7. Onboarding to receive

A person or organisation creates a connected account through the hub, with Stripe's hosted onboarding and the Express Dashboard. The hub stores the account's id and state (`pending`, `in_review`, `enabled`, `disabled`), and nothing of the identity documents. Stripe calls the account type `express` deprecated for new platforms (docs.stripe.com/connect/express-accounts): the hub asks for the same properties one by one or through Stripe's newer accounts interface, which step 17 settles. The platform answers for the accounts' negative balances, as Stripe recommends for this charge type.

**Payout countries.** docs.stripe.com/connect/cross-border-payouts lists 35 countries that a German platform can transfer to: AT, AU, BE, BG, CA, CH, CY, CZ, DE, DK, EE, ES, FI, FR, GB, GR, HR, HU, IE, IT, LI, LT, LU, LV, MT, NL, NO, PL, PT, RO, SE, SG, SI, SK, US. The page on separate charges and transfers names only the US, Canada, the UK, the EEA and Switzerland, so AU and SG stay closed until the live account shows otherwise. Accounts abroad need Stripe's full service agreement (docs.stripe.com/connect/service-agreement-types). Latin America, Africa and most of Asia are not covered. Posting works everywhere; receiving opens country by country.

**Legal notice.** The hub shows a prompt at onboarding and stores that a notice was given and when (docs/PLAN.md, "Legal notice"). The person can write the notice on the same page of the app; it is a field of their [profile](../../crates/modules/profiles/README.md), and nothing here asks whether there is one.

**A new device** (identity section 9.7) neither sets up nor corrects where money goes, for a person or for an organisation. Otherwise whoever got into an account sends the payouts to their own bank on the first day. Rejected: telling the person alone, since the money can have left before they read it.

**Another bank account** waits 14 days before money goes there, the first one too, and every device and the mailbox hear of it at once. The rule above guards only our own door: each recipient also has a login at Stripe with an email address and a code by SMS or mail, which an unlocked phone receives, and the hub is not asked there. Rejected: a signature of the person, which leaves that login open; a signature beside the wait, about as much code again for the smaller of the two doors; seven days, because somebody can be away for two weeks and every other wait against a thief has 14; no wait for the bank account that was there before, because a thief can be the one who was there first. Built, and the [payments module's README](../../crates/modules/payments/README.md#a-new-bank-account) has the cases. It needs two switches at Stripe off, which `docs/before-opening.md` names.

**Who acts for an organisation.** Its owners alone set it up, and they alone read its payments and payouts, because docs/PLAN.md gives the handling of money to owners. Rejected: its admins read too. Nobody can support an organisation they own.

**A former owner's login.** Whoever set up a connected account keeps a login at the provider that the hub cannot end, and could change the bank account of money that is the organisation's. So the statement an owner makes says it and asks for an email address of the organisation, and the hub tells the remaining owners when one goes. Both only warn. A bank account that somebody sets with that login waits 14 days, and every owner hears of it. Support to organisations stays closed until step 17 shows how such a login ends.

**An organisation whose page is not public**, because it is not verified, a moderator removed it or no owner's account is open, gets no new money. What was paid already goes out as for a closed person, and its owners read in the same lists as before what arrived, what is on its way and what left for the bank. While no owner's account is open, nobody reads them until a decision is reversed, and nobody can correct the bank account through the hub. Rejected: giving it back, since the provider checked the legal entity and not the website. If the organisation ends, section 9's rule for a deletion holds.

**Age.** Stripe's help page says 18 for these accounts, but its services agreement admits people from 13 with a guardian (both seen in search extracts only). So the hub does not rely on Stripe: a recipient states that they are 18 or older, as a supporter does. Step 17 confirms what Stripe checks.

Rejected: accounts whose onboarding the platform builds itself. More work, the same checks.

## 8. Refunds, chargebacks, fraud

The plan: "a payment is final, except after fraud or a technical error. A chargeback by the supporter's bank is outside our control."

**Who carries a chargeback.** The platform's balance is debited. The hub reverses the transfer when the dispute is lost; if that fails, the platform bears the loss. A dispute usually comes within 120 days of the charge (docs.stripe.com/disputes/how-disputes-work), long after the transfer.

**When the recipient gets the money.** Every transfer is made seven days after its charge. That leaves time to stop a transfer on an early fraud. It changes the plan's "Every payment goes to the recipient when it is made" and is an owner question. During the wait the money sits in the platform's general balance, so:

- The platform's own payouts are manual. Once a month a job pays out to its bank at most what the ledger says is the platform's (commission and support to it, less fees and losses), never more than the available balance less everything in `payable`, `split` and `refunds_owed`, and keeps back a reserve for disputes, a config value (`platform_reserve`, built). Proposed for the owner to confirm: 500.00 euros, the default of the setting.
- Stripe asks that funds be paid out within 90 days, so the job runs at least monthly.
- A recipient's connected account is on manual payouts too. The hub pays it out in the month its balance reaches 25.00 euros, a config value, and otherwise 75 days after the payment, before the 90 days end. What is still disputed then comes back to the platform by a reversal and is sent again if the recipient is right. Money rests nowhere longer because a dispute could come: the platform bears that loss (question 11). Rejected: a rest of weeks for everybody. A failed payout puts the money back on that account, and Stripe pays nothing more to its bank until the recipient has corrected the bank details, so the hub tells them. The wait for another bank account (section 7) goes before both days: a change after day 76 keeps money past the 90 days. A hold by staff lasts to day 87 after the payment, and they see the payment from day 80 on.
- Stripe's funds segregation would keep recipients' money apart. It is a private preview, available in Germany on request (docs.stripe.com/connect/funds-segregation).

**No bank account of a recipient is debited.** Stripe by default takes a balance below zero back from the owner's bank (`debit_negative_balances`, docs.stripe.com/api/accounts/create). The hub switches that off for each account it opens, so what a reversal cannot take back stays the platform's loss, as above. Rejected: Stripe's default, which takes money from somebody's bank for a gift they were told is theirs. The owner confirms this one.

**Limits of version 1.** Stripe's fraud screening and strong customer authentication as it applies them (not verified: depends on the live account). No support to oneself. A cap per supporter per day and per recipient per day, as config values. A stolen device key can give up to the cap, cancel monthly support, approve a deliverable, change its own project's split and open its own account's Express Dashboard. It cannot touch another account's money. A stolen staff key with `Finance` can refund charges until it is revoked; the staff log shows it.

**What staff can do.** The `Finance` role can refund a charge, reverse a transfer, send a failed transfer again, settle a failed refund, and suspend a recipient's transfers or those of a whole project. Each needs a reason. A transfer goes back only with a refund, because the ledger would send the money again otherwise; alone, staff can ask again for a reversal the hub gave up after 90 days. These are new `StaffAction` variants with a `StaffResource::Payment`. The log entry commits before the provider is called. Rejected: giving them to `Moderate`; the plan puts payouts under `Finance`.

## 9. Privacy and counts

- **Who learns of a supporter.** The supporter chooses: named to the recipient only (the default), unnamed, or public. A public listing shows the name and not the amount, and no list orders by money.
- **The public list of supporters.** Both sides have to want it: the supporter picks "everybody" with the payment, and the recipient shows a list, which they do not until they say so. The owner of an organisation or a project says so for it. A name appears on the first day of the month after its transfer, in UTC. Rejected: at the next midnight, when the goal's bar moves too, so that both together would tell roughly how much that person gave. With one gift in a month, or one whose transfer falls on the last day of it, a reader can still guess. The name stays until the supporter takes it off, which works at once, for all they gave to that recipient and for the months to come. Rejected: twelve months after the last gift, since nobody asked for that end. It also goes when the money went back and when either account is deleted, and it is not shown while one of the two blocks the other, either account is closed or the recipient cannot receive. A block with any member of a project counts. The list holds account ids alone, in the order of these ids, without a number, an amount or a date. The platform itself has none.
- **What the provider learns.** Stripe sees the supporter's card data, name, billing address and amount, and through `source_transaction` which connected account the money went to. The hub puts no handle, account id or visibility choice into metadata or redirect addresses. The recipient sees each transfer's time and amount in the Express Dashboard, which can hint at who gave, even for unnamed support. Whoever may open the platform's account at Stripe sees there who paid and, through the transfer, for whom, also for unnamed support. The form says that, and as few people as possible may open it.
- **Totals.** The recipient can hide raised totals.
- **Retention.** The tax adviser sets the period. A ledger entry is never deleted while the law requires it.
- **Export.** A supporter's export has their payments, a recipient's the payments received and the splits.
- **Deletion.** In this order, each step safe to repeat:
  1. The hub expires the account's open Checkout sessions, as supporter and as recipient. A charge that still lands is refunded at once.
  2. It ends every monthly support the account gives and every one it receives. A charge that still lands is refunded.
  3. A `scheduled` intent to the account that is due is sent; one that is not due is refunded. A `held`, `sent` or `failed` intent keeps its connected account until it is paid or cancelled. So does a due one whose recipient cannot receive transfers, until question 12's rule ends it. For a member of a split only their part follows these rules, and it goes to the project's fund instead of back (section 4). Reversing a later loss needs only the transfer's id.
  4. The account goes from the row that maps it to its payee id, and its payments name only that id, so the records left name nobody. The row itself keeps the connected account and the statement until the questions on retention are answered. A hash of the account id would not do, since the hub keeps deleted account ids for good. Stripe keeps its own records.

Whether erasure and the retention duty can both be met is a question for the lawyer.

## 10. Reporting and tax data

**Who has what of a recipient.** The hub collects nothing that the provider keeps for it.

| What | The hub | The provider |
|---|---|---|
| Country | The person names it once, and it opens the account at the provider | Checks it |
| Private person or business | Only whether the recipient is an organisation | Has it, `business_type` of the account |
| VAT ID | Nothing | Has it if the recipient gave one, and shows us only that there is one ([0014](0014-vat-on-the-commission.md), section 1) |
| Name, address, date of birth, tax number, bank account | Nothing | Has them |
| Each charge, fee, commission, refund and dispute | The ledger | On the platform's account, so not in the recipient's papers |
| Each transfer and reversal | The ledger | On the recipient's account too |
| The sums of a year | Nothing: added up from the ledger when somebody reads them | Its papers for the recipient show only the transfers, and what it paid to their bank |

**The yearly summary** is built for people and, on the hub, for the owners of an organisation. A recipient reads, for each year and month, what came in as support and for parts of collaborations, the provider's fee, the commission, what went back and what was sent to their account at the provider, and saves it as a table (CSV) that spreadsheet programs open. It names no giver. Money that goes back counts in the month in which it goes back. The payments module's README says how each movement counts.

Rejected: asking for the VAT ID and whether somebody is a business at the hub too, which people would fill in twice and which could contradict the provider. The owner confirms this one: it means that a second provider has to bring these fields or the hub has to ask then. Rejected: a PDF, from which an adviser would copy the numbers by hand.

**Which sum is "the total received"** the tax adviser says (question 4): the summary shows what people paid and each deduction, so either answer can be read from it.

**If DAC7 covers gifts** (question 3), the report of Directive (EU) 2021/514 and the German PStTG needs for each recipient their name, address, tax number with the country that gave it, VAT ID, date of birth or register number, bank account, and for each quarter what was paid, the fees and commission, and the number of payments. The hub would have to add the number of payments to the sums of the ledger, group the months into quarters, and get the other fields from the provider, which offers DAC7 reports for platforms (docs.stripe.com/connect/platform-tax-reporting), or ask for them. The recipient gets a copy of what was reported. This list was not checked against the text of the law; the tax adviser confirms it. Nothing of it is built, and nobody is asked for more.

**How long the numbers stay.** An entry of the ledger, the random id, the country and the statement stay until the tax adviser's question 2 and the lawyer's question 9 are answered; no period is built. After a deletion they name nobody at the hub. The person gets their sums in the export.

## 11. The app stores

No in-app purchase is involved. The owner must confirm before the live launch whether the stores allow a gift from one person to another outside their purchase system when the platform takes a commission, whether the app may link out for payment in every country, and, before step 9, whether the amount may be chosen in the app. Not verified: the current rules of Apple and Google.

A gift to the platform itself goes to the maker of the app, for which the stores may ask more. So until this is answered the web app alone offers it, and the phone app says nothing about it. A gift made on the web still stands in the list of what one gave, in the phone app too, and somebody can stop there what they give each month.

Rejected: an in-app purchase. The stores keep 15 to 30 percent (docs/PLAN.md, "Support"), more than the commission.

## 12. Security

- **Webhooks.** The hub verifies each one by its HMAC-SHA256 signature (docs.stripe.com/webhooks), drops and logs a bad one, and applies an event id it has stored no second time.
- **Idempotency keys.** Every call that moves money carries one: from the intent's id and attempt for a transfer, from the payment id, the number of its failed refunds and the day for a refund, from the transfer's id and the day for a reversal. Stripe keeps a key for at least 24 hours and answers a repeat with the first result, refusals and server errors included, unless the call failed before it began (docs.stripe.com/api/idempotent_requests). So the same key serves an unknown outcome, and a new one a known refusal. After 24 hours the hub lists what exists before it calls again.
- **The provider's secret key** is an environment variable that `ws-api` and `ws-worker` read, and no module. A live key does nothing without a second setting that says so (`WS_STRIPE_LIVE`), and a test key with that setting stops the start. Rejected: the key alone, where a key from the wrong page of Stripe's dashboard moves real money. The provider travels in `AppState` as an extension of a type of `ws-payments`, which no other module can name. `ws-payments` and `ws-stripe` are in `HOSTILE_CRATES`. Rejected: the key in the database, where a dump would carry it.
- **Amounts.** The hub checks the supporter's amount against the minimum of 2.00 and the two caps, and decides every other amount itself. The owner chose 2.00: the card fee of 0.28 and a commission of 0.20 then leave the recipient 1.52. Rejected: 1.00, where the card fee alone takes 0.27.
- **Rate limits.** New classes: `support_write`, 10 per account per 10 minutes, `payment_setup`, 10 per account per 10 minutes, and `payment_webhook`, per client address.

## Build steps

| Step | Does | Needs | Waits for |
|---|---|---|---|
| 1 | `PaymentProvider` trait and the test double (built) | Nothing | Nothing |
| 2 | `CommissionRate` trait and a fixed rate of 10 percent (built) | Nothing | Nothing |
| 3 | `PaymentCosts` trait (built) | Nothing | Nothing |
| 4 | The `payments` module: ledger, transfer intents, their rules and tests, with every order of events of section 2 (built) | Steps 1, 2 | Nothing |
| 5 | Onboarding: create an account, read its state, the adult statement and the legal-notice prompt (built for people and for organisations, each with its screens) | Steps 1, 4 | Nothing |
| 6 | The `PaymentCosts` implementation (built) | Steps 3, 4 | Nothing |
| 7 | The commission rate computed and stored in the costs module (built) | Step 6 | Nothing |
| 8 | The revenue, support, platform-borne costs and difference lines on the cost page, and the rate with its numbers (built) | Steps 6, 7 | Nothing |
| 9 | The support page on the web build and the signed-request flow for the phone (built for people, organisations and projects; Whitespace itself: step 22a) | Steps 4, 5 | The owner's answer on the amount (section 3) |
| 10 | Webhooks: signature, repeats, the charge into the ledger (built) | Step 4 | Nothing |
| 11 | The transfer worker, with the reversals, and the job that pays the platform's share to its bank (built) | Steps 4, 10 | Nothing |
| 12 | Refunds and disputes: the staff actions, failed refunds, the rarer paths of section 2 (built) | Steps 4, 10, 11 | Nothing |
| 13 | Reconciliation (built) | Steps 4, 10, 11 | Nothing |
| 14 | Receipts, supporter and recipient lists, the terms a supporter agrees to (built) | Steps 4, 10 | Nothing |
| 15 | Export and deletion (built for people and one-off support; what was not due at a deletion is refunded) | Steps 4, 10, 11 | Nothing |
| 16 | One-off support end to end against the double, with refund and dispute (built for people: `apps/admin/e2e/whole-payment.e2e.ts` in both apps against one hub) | Steps 9 to 15 | Nothing |
| 16a | The payout from a recipient's account at the provider to their bank, section 8 and question 14 (built for people and for the members of a project, against the double) | Steps 11, 12, 16 | Nothing |
| 17 | The same against a Stripe test account. The crate that asks Stripe (`crates/ws-stripe`) and the settings that turn it on are built, and so is the program that asks a test account what is open (`cargo run -p ws-stripe --example against_stripe`). No request has gone to Stripe yet | Steps 16, 16a | A Stripe account (owner) |
| 18 | One-off support live | Step 17 | Lawyer Q1, Q4 to Q10; Tax Q1 to Q5; owner (store rules) |
| 19 | Monthly support (built for people: `apps/admin/e2e/whole-support.e2e.ts` starts, renews and stops one against the double) | Steps 14, 16 | Lawyer Q11 |
| 20 | Goals, of people, organisations and projects (built). `WS_PAYMENTS_ALSO` keeps them closed until it names `goals` | Step 16 | Lawyer Q12; owner, question 17 |
| 21 | The split arithmetic and the fund (built, for persons and organisations as members, with what the owner says the fund is for and what it was spent on) | Step 4 | Nothing |
| 22 | Support to organisations and projects, and that staff can hold back the money of a project (built: support to both, once or each month, and the hold, with the screens for both, also for a project that an organisation owns) | Steps 16, 21 | Nothing. `WS_PAYMENTS_ALSO` keeps both closed until it names them. To open it for organisations: step 17's answer on a former owner's login |
| 22a | Support to the platform itself, once or each month (built, with its screen in the web app alone, see section 11). `WS_PAYMENTS_ALSO` keeps it closed until it names `platform`, and each month until it names `monthly` too | Steps 8, 16; each month: 19 | Tax Q6; Lawyer Q14, and Q11 for each month; owner, question 18 |
| 22b | The public list of supporters (built, see section 9). `WS_PAYMENTS_ALSO` keeps it closed until it names `supporters` | Step 14 | Lawyer Q15; owner, question 19 |
| 23 | Collaborations (built, [decision 0011](0011-collaborations.md); closed until the operator sets `WS_OPEN_PAID_WORK`) | Step 16 | Lawyer Q2 |
| 24 | Partnerships (built, closed by the same switch) | Step 23 | Lawyer Q3 |
| 25 | Tax data per recipient, yearly download (built) | Step 16 | Tax adviser Q2, Q3, Q4 |
| 26 | The creator directory with audience bands (built, behind the app's switch for working together) | Step 5 | Nothing |

**What step 17 must show**, because Stripe's pages leave it open: whether the platform can end the login of somebody who set up a connected account, or make the provider ask them again, before anybody opens support to organisations (section 7); that a reversal can take a connected account below zero when the platform answers for negative balances (one page says a reversal needs enough balance or connected reserves); how a transfer behaves with `source_transaction` after the charge settled; which fees reach the platform's balance outside a charge; whether the total `fee` is enough on interchange-plus pricing; whether a reversed transfer frees its charge for a new one, which a late win needs; whether Stripe refuses a transfer while a dispute is open; whether a charge with a lost dispute below it takes a transfer of the rest; and whether the list of balance transactions fits into the 30 seconds that one call may take with all its pages. After a long gap it may not, and then the reconciliation never catches up. For step 16a: the least amount of a payout in each currency; how long money of a transfer is pending on the connected account; that the account's bank gets another id once its owner corrected it, and that the onboarding link lets them do so on an account that is enabled; how late a payout that was reported paid can fail; and that a payout of money that stands beside a reversal under way is refused, not paid. For the wait at another bank account (section 7), which rests on what Stripe's pages say: that a bank account changed in the recipient's own login gets another id too; that with both switches off that login neither starts a payout nor changes when payouts go; that a payout to a named bank account (`destination`) goes there and nowhere else, and what an account without one in euros holds; and, on a live account alone, that the switches are off there too and that a pause of its payouts in the dashboard stops those the hub starts and shows in `payouts_enabled`.

**What the run of step 16 does not show**, though the tests of the crates do: an account that is `in_review` or asks for more after it was enabled, a payment that settles later, and an event that comes again after the hub refused it. **What the double cannot show**, so step 17 must as well: a payment that needs the bank's confirmation; money that is pending before it is available; the events Stripe sends for our own refunds, transfers and reversals beside the answers the hub already has; and that a declined or left page keeps its session open, which here is only the test's page.

**What monthly support leaves open.** Somebody who already gives a person money each month can begin a second monthly support for them, for example to give another amount, and the form does not say that both run: it would need a request of its own to know. A supporter whose own account staff closed reads in the list that Whitespace did not renew the support. That the closing ended it stands with the decision.

**For monthly support** it must show what Stripe's pages say and nobody has tried: that a subscription can be allowed one month at a time, for example by moving the date on which it cancels, without a charge or a credit for a part of a month, and that the day of its months stays when that date moves, also for a support that began on the 31st; that the charge of a month can carry the hub's id as its `transfer_group`; what a cancellation does to an invoice that Stripe is about to charge or tries again; and, with a real test account, that a subscription ends when Stripe gives up on a month, which depends on the account's settings. It also has to give the hub a page of Stripe on which a supporter puts another card on a support that runs. Until then the app tells somebody whose card failed to stop the support and begin a new one. If the first does not hold, the hub has to cancel in time instead, and the promise falls that at most the one month it had already asked for is charged while it is away.

## Questions for the lawyer

1. Does receiving gifts on the platform's own Stripe balance and transferring them seven days later make the platform a payment institution under German or EU law? (Before step 18)
2. The same for a collaboration's money between the charge and the approval. (Step 23)
3. The same for a partnership's month, up to 30 days. (Step 24)
4. Can support through the platform be a gift that is final, as the plan says? (Before step 18)
5. Does the platform need a licence or registration for these payment flows? (Before step 18)
6. Is a statement of adult status enough for a supporter and a recipient, or must the platform verify age? (Before step 18)
7. What consumer protection and withdrawal rights apply to a supporter who pays on the website? (Before step 18)
8. Must a private person who receives gifts have a legal notice, and what must it say? (Before step 18)
9. How does erasure under Article 17 GDPR meet the retention duty for payment records? (Before step 18)
10. Does the platform have money-laundering or sanctions duties beyond what Stripe does for connected accounts? (Before step 18)
11. Is monthly support, a gift with nothing in return, a contract that needs the cancellation button of § 312k BGB, and what must the page say before the first charge? How long before a charge must a supporter be told that the commission or the terms changed, and is a change of the commission, which lowers what the recipient gets and not what the supporter pays, one of them? (Before step 19 is switched on)
12. Does what a goal says bind the person to use the money for it, and can a supporter ask for it back if they do not? (Before step 20 is switched on)
13. Staff can hold back the money of a person, an organisation or a project, and the one it is held from reads only that it is held. Is that a restriction of monetary payments for which Article 17 of the Digital Services Act asks for a statement of reasons, and when may the hub leave out the reason, such as during a check for fraud? (Before step 18)
14. Do the terms for supporters, and the answer to question 4 that a gift is final, also hold when the operator itself receives the money, once or each month? (Before step 22a is switched on)
15. A gift to a party, a church or a trade union can show what somebody believes, and one to a self-help group their health (Article 9 GDPR). Is choosing "everybody" in the form, beside a sentence that says so, the explicit consent this needs, and does taking the name off in one step meet the right to withdraw it? (Before step 22b is switched on)

## Questions for the tax adviser

All before step 18, but question 6 before step 22a is switched on.

1. Is the commission subject to VAT, and what applies to businesses in another EU country, private persons and recipients outside the EU?
2. What are the retention periods for payment records?
3. Does DAC7/PStTG cover gifts, or only collaborations and partnerships? Which fields must the hub collect from onboarding on?
4. How is support taxed for the person who receives it?
5. Can the UG pursue non-profit status while taking an at-cost commission, and how does that shape the reserve? (docs/PLAN.md, open question 1)
6. How is money given to the platform, with nothing in return, taxed for the company (income tax, VAT), and what may the page call it? Without non-profit status it must not read as a donation with a receipt.

## What the owner must do or decide

1. Create a Stripe account for the platform and enable Connect.
2. Confirm the store rules on linking out for payment, including where the amount may be chosen.
3. Set the currency for the first opening (the plan and the costs module use EUR).
4. Set the countries of the first opening.
5. **The limits.** Answered: the ceiling of 10 percent and the reserve of six months are fixed in the code, and the rate starts at the ceiling. Each rate asks for a fourth of what the reserve lacks. Rejected: asking for all of it at once, which keeps the rate higher for longer.
6. Confirm that an unaccepted share of a project's money goes to the project's fund.
7. Confirm that giving and receiving money needs an adult of 18.
8. Decide the seven-day delay, and whether recipients with a history get a shorter one or none.
9. Confirm that support to the platform beyond costs and the reserve is carried into the next quarter.
10. Decide whether a payment not yet transferred is refunded when its recipient's account is deleted, or paid to the last known payout account. Built: what was not due is refunded, as section 9 says.
11. Decide whether the founders cover chargeback losses and dispute fees in the early months, or the commission rate carries them from the start.
12. **Money for a recipient who can no longer receive it.** Stripe wants funds paid out within 90 days. Recommended: the hub refunds the supporter 60 days after the charge, and tells both. Built this way: both get a notification without the reason, and read it in their lists. Alternative: `Finance` decides each case by day 90.
13. **A lost dispute below the charge.** Recommended: the hub takes the disputed amount from the recipient by a partial reversal, up to what was transferred; the rest is a loss; the commission stays. Built this way. Alternative: `Finance` settles each case by hand, since version 1 sells nothing in parts and such disputes should be rare.
14. **Stripe's fees per account and payout.** Answered: the hub pays a recipient out in the month their balance at Stripe reaches 25.00 euros, and otherwise before Stripe's 90 days end (docs.stripe.com/connect/manual-payouts). A recipient paid out in a month costs the platform about 2.10 euros plus 0.25 percent, more than the commission on 20 euros, so a person with small support costs it at most every third month. The platform bears the fee and shows it on the cost page. Rejected: monthly payouts to everyone, which cost the most; and taking the fee from the recipient's first transfer of a month, a quarter of a single gift of 10 euros and more than all of a gift of 2.
15. **A project's money when somebody goes.** Confirm the answers of section 4: a part that its member cannot receive goes to the fund, the fund goes to whoever owns the project when it is sent, and all bear a lost dispute below the charge by their shares. Two things follow from it. An owner whom staff hold back can hand the project over, and the fund goes to the next owner, unless staff hold back the project. And an owner who removes a member after a supporter paid and before the hub hears of it, mostly within seconds, takes that member's part for the fund; to rule it out, the projects module would have to keep who belonged to a project when. Built this way.
16. **What ends a monthly support.** Confirm the answers of section 3: it ends and never pauses, a support ends when money of one of its months goes back or is disputed, staff who hold back a recipient end the supports to them that fall due, so does a project that is archived or handed to somebody who cannot receive money yet, a block with a member who joins a project later ends the support of whoever is blocked, who reads that the project cannot receive from them and not that a block ended it, a support that began goes on although a month exceeds a cap, and new terms end it unless the supporter agrees, while another commission is only told. Built this way.
17. **What others see of a goal and the total raised.** Confirm the steps, the look at midnight, the smallest goal of 100 euros, and that a payment counts seven days after its charge, knowing that somebody who gives small sums can work out a lone gift to the cent (section 3, "A goal"). Built this way.
18. **Who learns who supports the platform.** Confirm that the hub shows it to nobody, staff included, and that only those who may open the platform's account at Stripe can see there who paid (section 3). The same people see there who paid for a gift to somebody else, also for an unnamed one (section 9). The form says so in both cases. Alternative: a list for staff who hold `finance`. Built this way.
19. **The public list of supporters.** Confirm that a name appears on the first day of the month after the transfer, and that it stays until the supporter takes it off (section 9). Alternatives: at the next midnight, which is simpler and lets people guess the amount beside a goal; and twelve months after the last gift. Built this way.
20. **How long a new bank account waits.** Built: 14 days, for the first one, for a corrected mistake and for the one that was there before (section 7). What the owner can change is how long. Shorter pays an honest person sooner and leaves whoever is away less time.

## What this changes in the plan

Changes to `docs/PLAN.md` go in a separate pull request:

- "Every payment goes to the recipient when it is made": every transfer waits seven days. Alternative: an immediate transfer, which leaves no time to stop a fraudulent one.
- "The app shows the support page and links out": on the phone, the person chooses the amount in the app and then opens the provider's page. Alternative: the amount is chosen on the web page, which then needs a session handoff.
- "A payment is final, except after fraud or a technical error": also refunded when the recipient's account is deleted before the transfer. Alternative: question 10.
- Costs the plan does not name: the fee Stripe keeps on a refund, dispute fees and losses, and the fees of question 14.

## Revisit when

- The lawyer answers the payment-institution question with no: the charge type, the ledger entries, splits and holds change (section 5).
- The tax adviser answers the DAC7 question: onboarding may need more fields.
- Stripe changes its payout countries or account requirements, or opens funds segregation to the platform.
- The platform adds a second currency (version 1 is EUR only) or a second provider.
- Monthly volume makes the seven-day delay worth shortening.
