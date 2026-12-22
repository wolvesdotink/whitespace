# ws-payments

The payments module: the record of money on the hub, in the Postgres schema `payments`. It holds build steps 4 and 10 of [decision 0006](../../../docs/decisions/0006-money.md), whose section 2 defines the accounts, the kinds of entries, the states of a transfer intent and the rules. This page says how to use the module and what it decided beyond that.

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

## Use

| Function | Does |
|---|---|
| `open_payment` | Stores a payment under the id the client made, before its checkout exists. The id is the `transfer_group` of the checkout. A repeat changes nothing, and an id that stands for another payment answers `false` |
| `apply` | Brings one payment to what the provider says of its charge, its transfer, a refund or a dispute, or to a reversal the provider refused or a refund staff settle |
| `apply_platform_payout` | Enters a payout of the platform's own balance, and its return when it failed |
| `apply_balance_transaction` | Enters a movement that names no other object: a `provider_fee`, a `negative_balance` or a `top_up` |

The caller keeps to this:

- **Read first, then apply.** Read the object from the provider outside any transaction, and pass it. `apply` runs its own short transaction, so none is open during a call to the provider.
- **Pass the event's id** when an event led to the read. The hub stores it with the entries, and a second delivery answers `Repeated`. The event of a charge for no payment of the hub is not stored: staff hear of it at each delivery.
- **`Waits`** means the hub has no entered charge for the object yet. Nothing is stored, so the same event counts when it comes again. Let the provider repeat it.
- **`Applied`** names the transfers that must be reversed at the provider now, and why staff must look at the payment, if they must. After a reversal, pass the transfer again; after a refusal, pass `ReversalRefused`.
- **A transfer carries its intent's id** in its metadata, under `INTENT_METADATA`.
- **Whoever changes an intent or a payment outside this crate's functions holds the lock** of the payment's row in `payments.payments`, as the transfer worker will when it stores `sent` or `failed`.

The caller checks the amount of a payment, the minimum of 2.00 euros included, and that its recipient's account is active.

## Why any order works

`apply` locks the payment, loads all its entries, refunds, disputes and intents, adds what the object asks for and the ledger lacks, and commits.

An older read that arrives after a newer one does no harm. What moved money stays true, so an older read only shows fewer movements, whose entries exist. Everything else a refund or a dispute asks for follows from the furthest stage it was seen in, which only moves forward: pending, taken, failed for a refund; inquiry, inquiry closed, open, lost, won for a dispute.

A dispute counts as won once its money is back, not when its status says so.

## Accounts and deletion

`payments.payees` maps an account to a random id. No other row names an account. The export and the deletion of an account are build step 15: until then the module has no handler for either, and no route may call `open_payment`, which writes the first row about an account.

## Decisions

| Decision | Chosen | Rejected |
|---|---|---|
| What a refund or dispute did so far | Read from the ledger's entries, plus the stage of each refund and dispute | Flags on the payment, which could disagree with the entries |
| Rules and tables | The rules work on a payment loaded whole, without a database or a clock | Rules in SQL, one statement per case, where no single place shows what a payment adds up to |
| A hub without a provider | The route exists and answers `payments_off`, as the media routes do without hosted storage. The API document is the same for every hub | A route that exists only with a provider, which the document could not describe |
| The provider in the `AppState` | A `PaymentService` extension, a type no other module can name, which holds the provider and the rate together | An accessor of `AppState` that every module can call, with a test that forbids it |
| A charge without its fee | The provider repeats the event until the fee is there | A job of its own that reads the charge again, which the reconciliation will do anyway |
| An event about several transfers | Each is applied, and the event's id is not stored | Storing the id with the first, which would keep a repeat from the others after a crash |
| The time | The database's clock, one for every process | Each process's own, so that a worker whose clock is ahead would think an hour had passed |
| An object before its charge | Refused with `Waits`, and its event is not stored | A table of objects that wait, a second queue beside the provider's repeats |
| Two disputes on one charge | The payee bears one, whichever is still out: the win of one goes to the losses while another is out | The payee bears the first the hub saw: when the win of the first arrives after the second dispute, a loss of the second would never reach the payee |
| A refund that fails after staff refunded again | The supporter is owed nothing while the other refund has their money: the failure goes to the losses | Owing each failed refund, which counts the debt twice when the hub hears of the two out of order |
| A refund beside an open dispute | It debits the losses and still gives the charge back, so a later win goes to the losses too | Waiting for the dispute's end, while the balance has moved already |
| A reversal refused again after a late win undid the first refusal | The undo is undone | A second `reversal_failed`, which the unique index keeps out |
| A transfer of a cancelled intent, seen after a late win | The payee keeps it, and the new intent is cancelled unless the worker has sent it | Reversing it and paying again, while the provider refuses a second transfer above the charge. If the second one goes through all the same, that one is reversed |
| A new intent after a late win | Due at once | Another seven days, which the payee has waited already |
| Unclear cases | The money waits as `held` and staff are told: a dispute below the charge or in another currency, a status the hub does not know, a refund of a part of the charge, a refund that failed before it took money | A guess that moves money |
