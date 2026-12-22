# ws-payments

The payments module: the record of money on the hub, in the Postgres schema `payments`. It holds build steps 4 and 10 of [decision 0006](../../../docs/decisions/0006-money.md) and the transfer worker of step 11. Section 2 of the decision defines the accounts, the kinds of entries, the states of a transfer intent and the rules. This page says how to use the module and what it decided beyond that.

No live provider exists yet, so no hub takes payments. A hub that has one puts a `PaymentService`, the provider with the commission rate, into the `AppState`.

## The webhook

| Route | Does | Answers |
|---|---|---|
| `POST /payments/webhook` | Verifies the provider's signature over the raw body, reads the object the event names from the provider, and applies it | 204, 400, 413, 429, 503 |

It takes no session and no signed request, reads at most 256 KiB, and has the rate limit class `payment_webhook`. The provider repeats an event for days until the answer is a success, so the answer says whether it should:

| Code | Status | When |
|---|---|---|
| none | 204 | The object is applied, was applied before, or the ledger needs nothing of it: a checkout nobody paid, a payout of a connected account, an event of another kind |
| `bad_webhook_signature` | 400 | The provider did not sign these bytes. Nothing is stored |
| `send_again` | 503 | The object's charge is not entered yet, the charge has no fee yet, or the provider or the database failed |
| `payments_off` | 503 | The hub has no payment provider |

**An event whose object says something else than the event.** The hub never acts on what an event says, only on the object it reads when the event comes. The read can be newer than the event, and then the later event finds its work done.

## The transfer worker

A task of `ws-worker` works on one intent at a time. It claims the intent that has waited longest for five minutes, in one statement, and holds no lock while it calls the provider. Every change to an intent happens in the book of its payment, under the payment's lock.

| The intent | What the worker does |
|---|---|
| `scheduled` and due | Reads the payee's connected account at the provider. If it cannot receive, or there is none, the worker asks again after an hour. Otherwise it stores `sent` with the next attempt, and then calls |
| `sent` | Lists the payment's transfers and looks for the intent's id. Found: it applies the transfer. Not found: it makes the same call again in the first 30 minutes of the attempt, then only looks, and after 90 minutes sets the intent back to `scheduled`, which begins a new attempt under a new key |
| `confirmed`, and the transfer has to go back (`reverse_from`) | Lists the transfers, and reverses this one unless it went back already. A refusal is entered and tried again each day for 90 days |

A refusal of a transfer makes the intent `failed`. The worker needs a `PaymentService` too: without one its task has nothing to run, and the intents wait.

**Two workers at once, or one that dies.** The hub stores `sent` before the call, so a transfer that may exist always has an intent that says so, and only a `scheduled` intent begins an attempt. Two workers with the same `sent` intent make the same call under the same key, which the provider runs once. A new attempt needs a list that shows no transfer an hour after the last call of the old one, while a call ends after 30 seconds. A process that sleeps between the store and the call for that hour could still call late: then the provider refuses a second transfer above the charge, and one that fits is told to staff. Rejected: a lock on the payment during the call, which a dead worker loses just the same, and which would keep refunds and disputes waiting for the provider.

**A refund or a dispute while the intent is `sent`.** The intent stays `sent`, because the transfer may exist, and the worker makes no further call for it. If the transfer turns up, it is entered, and goes back if the charge did. If it does not, the intent becomes `cancelled` or `held` after the 90 minutes. Rejected: cancelling at once, which would lose sight of a transfer that was made.

**What the logs say.** The payment's id, why staff must look, and what kind of error the provider answered. Never an account of the hub or the provider, an amount, or the provider's own text, which can hold both. The payment's id is also the `transfer_group`, so staff find the text at the provider. Rejected: logging the text, since logs outlive a deletion.

**What needs staff** is what `needs_staff` answers: a payment `apply` could not decide, a `failed` intent, and a reversal refused for 90 days. Build step 12 shows it. A reason of `apply` stays until staff clear it, because a later read does not show whether a person dealt with it. Rejected: a queue of alerts of its own; no module has one.

## Use

| Function | Does |
|---|---|
| `open_payment` | Stores a payment under the id the client made, before its checkout exists. The id is the `transfer_group` of the checkout. A repeat changes nothing, and an id that stands for another payment answers `false` |
| `apply` | Brings one payment to what the provider says of its charge, its transfer, a refund or a dispute, or to a reversal the provider refused or a refund staff settle |
| `connect_account` | Stores the provider's connected account of a payee. Onboarding (build step 5) calls it; until then nothing does, and no intent is sent |
| `needs_staff` | The payments staff must look at, each with a reason |
| `transfer_step` | One step of the transfer worker |
| `apply_platform_payout` | Enters a payout of the platform's own balance, and its return when it failed |
| `apply_balance_transaction` | Enters a movement that names no other object: a `provider_fee`, a `negative_balance` or a `top_up` |

The caller keeps to this:

- **Read first, then apply.** Read the object from the provider outside any transaction, and pass it. `apply` runs its own short transaction, so none is open during a call to the provider.
- **Pass the event's id** when an event led to the read. The hub stores it with the entries, and a second delivery answers `Repeated`. The event of a charge for no payment of the hub is not stored: staff hear of it at each delivery.
- **`Waits`** means the hub has no entered charge for the object yet. Nothing is stored, so the same event counts when it comes again. Let the provider repeat it.
- **`Applied`** says why staff must look at the payment, if they must. The transfers that have to go back are marked in the same transaction, and the worker reverses them.
- **A transfer carries its intent's id** in its metadata, under `INTENT_METADATA`.
- **Whoever changes an intent or a payment outside this crate's functions holds the lock** of the payment's row in `payments.payments`.

The caller checks the amount of a payment, the minimum of 2.00 euros included, and that its recipient's account is active.

## Why any order works

`apply` locks the payment, loads all its entries, refunds, disputes and intents, adds what the object asks for and the ledger lacks, and commits.

An older read that arrives after a newer one does no harm. What moved money stays true, so an older read only shows fewer movements, whose entries exist. Everything else a refund or a dispute asks for follows from the furthest stage it was seen in, which only moves forward: pending, taken, failed for a refund; inquiry, inquiry closed, open, lost, won for a dispute.

A dispute counts as won once its money is back, not when its status says so.

## Accounts and deletion

`payments.payees` maps an account to a random id and to its connected account. No other row names an account. The export and the deletion of an account are build step 15: until then the module has no handler for either, and no route may call `open_payment` or `connect_account`, which write the first row about an account.

## Decisions

| Decision | Chosen | Rejected |
|---|---|---|
| What a refund or dispute did so far | Read from the ledger's entries, plus the stage of each refund and dispute | Flags on the payment, which could disagree with the entries |
| Rules and tables | The rules work on a payment loaded whole, without a database or a clock | Rules in SQL, one statement per case, where no single place shows what a payment adds up to |
| A hub without a provider | The route exists and answers `payments_off`, as the media routes do without hosted storage. The API document is the same for every hub | A route that exists only with a provider, which the document could not describe |
| The provider in the `AppState` | A `PaymentService` extension, a type no other module can name, which holds the provider and the rate together | An accessor of `AppState` that every module can call, with a test that forbids it |
| A charge without its fee | The provider repeats the event until the fee is there | A job of its own that reads the charge again, which the reconciliation will do anyway |
| An event about several transfers | Each is applied, and the event's id is not stored | Storing the id with the first, which would keep a repeat from the others after a crash |
| Whether a payee can receive | Read from the provider before each first call | A state stored in the hub, which no event of the trait keeps current |
| The time | The database's clock, one for every process | Each process's own, so that a worker whose clock is ahead would think an hour had passed |
| An object before its charge | Refused with `Waits`, and its event is not stored | A table of objects that wait, a second queue beside the provider's repeats |
| Two disputes on one charge | The payee bears one, whichever is still out: the win of one goes to the losses while another is out | The payee bears the first the hub saw: when the win of the first arrives after the second dispute, a loss of the second would never reach the payee |
| A refund that fails after staff refunded again | The supporter is owed nothing while the other refund has their money: the failure goes to the losses | Owing each failed refund, which counts the debt twice when the hub hears of the two out of order |
| A refund beside an open dispute | It debits the losses and still gives the charge back, so a later win goes to the losses too | Waiting for the dispute's end, while the balance has moved already |
| A reversal refused again after a late win undid the first refusal | The undo is undone | A second `reversal_failed`, which the unique index keeps out |
| A transfer of a cancelled intent, seen after a late win | The payee keeps it, and the new intent is cancelled unless the worker has sent it | Reversing it and paying again, while the provider refuses a second transfer above the charge. If the second one goes through all the same, that one is reversed |
| A new intent after a late win | Due at once | Another seven days, which the payee has waited already |
| Unclear cases | The money waits as `held` and staff are told: a dispute below the charge or in another currency, a status the hub does not know, a refund of a part of the charge, a refund that failed before it took money | A guess that moves money |
