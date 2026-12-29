# ws-stripe

`Stripe` asks Stripe for what the payments module needs of a payment provider, over Stripe's HTTP interface. `ws-api` and `ws-worker` use it once `WS_STRIPE_KEY` is set. No request has ever gone to Stripe: [decision 0006](../../docs/decisions/0006-money.md) says what step 17 must show with a test account.

## Use

Build a `SecretKey` and a `Stripe` from it, once, before the hub takes requests: it reads the system's certificate roots from disk. The key says itself whether it moves real money (`SecretKey::mode`). Each request opens a connection of its own. A call is over after 30 seconds, every request it takes included.

`ws_core::PaymentProvider` says what each call means. The methods here name the page of Stripe's reference they follow, as of `API_VERSION`.

`Stripe::verify_webhook` takes the raw body of a delivery and its `Stripe-Signature` header. It says only which object to read: the body's own account of its state is not used. The caller bounds the body before it calls. Stripe sends the platform's own events and those of connected accounts to an endpoint each, with a secret each, and signs with two secrets while one replaces another. The client takes all that are in use.

## Connected accounts

An account can receive (`Enabled`) once Stripe made its `transfers` active and lets it pay out. Before that it is `Pending` while Stripe asks for something, and `InReview` while its owner can only wait, a state the hub does not know included. Only an account that Stripe rejected is `Disabled`. Of its bank the hub reads Stripe's id alone.

## Payments

A supporter pays on Stripe's own page, with a card or a wallet that holds one. Stripe takes the hub's list of allowed ways to pay as a filter on what the account switched on, so the hub drops a page that does not take cards alone. The hub sends the amount, its id of the payment, when the page closes and where the browser goes afterwards, and nothing about the person. It drops a page whose sum is another one than it asked for, and one whose address is not `https`. A session counts as paid only when Stripe names the charge.

A monthly payment is a subscription with an end (`cancel_at`): the end of the last month the hub asked for. Asking for the next one moves it by a month. Stripe's page for the first payment can set no end, so `read_checkout` sets it once the page is paid, and `read_subscription` if it is still missing.

**Until one of the two succeeds the subscription has no end**, and Stripe charges every month. That is seconds while `ws-api` gets Stripe's events. If the hub is away, or refuses the events, it lasts until Stripe sends one again or `ws-worker` reads the session. Whoever switches a hub off for good must therefore cancel in Stripe's dashboard each subscription that has no end.

The group of a month stands in the subscription's metadata, from which Stripe copies it into the month's invoice, and `read_charge` puts it onto the charge. These reads therefore change something at Stripe; a repeat finds it done.

## What the operator sets at Stripe

In Stripe's dashboard, for a test account and for the live one:

- **Connect:** the name, the colour and the icon of the form for recipients, which Stripe requires, and that the form asks for a bank account.
- **Payment methods:** cards are on. Without them the hub drops each page it asks for, and nobody can give.
- **Billing:** a subscription is cancelled once every try to charge it failed.
- **Payouts** of the platform's own balance: by hand. The hub starts them.
- **What recipients can do in their own login** (the settings of the Express Dashboard under Connect): two switches are off, the one that lets them pay out by themselves and the one that lets them change when payouts go. The hub's [wait of 14 days for a new bank account](../modules/payments/README.md#a-new-bank-account) holds only then: with either one on, whoever got into the login sends the money to their own bank at once. The hub does not read these switches and cannot warn of one.
- **Who watches the money that staff hold back.** Nothing to set, but somebody has to look: a hold in the admin app ends on the 87th day after the payment, and then the money goes to the recipient's bank. It stands under Payments from the 80th day on, so staff look there at least once a week and [decide before the 87th](../../docs/deploy.md#when-somebody-writes-about-a-bank-account-they-did-not-set).
- **Two webhook endpoints** for the same address, `/payments/webhook` of the hub, both in the version `API_VERSION`. Each has a signing secret of its own, and the hub needs both. It starts with one and warns.
  - For the account's own events: `checkout.session.*`, `customer.subscription.*`, `invoice.paid`, `invoice.payment_failed`, `transfer.*`, `refund.*`, `charge.dispute.*` and `payout.*`.
  - For connected accounts: `account.updated`, `account.application.deauthorized`, `account.external_account.*` and `payout.*`.

The hub answers any other event and does nothing.

## Against a test account

`against_stripe` shows with a Stripe test account what decision 0006 leaves open for step 17. It does what the hub does, pays with Stripe's test cards, asks a person to fill in Stripe's forms, and prints one page: each open point is shown or not shown, with what Stripe answered. The points that no test account can show say who can.

```sh
WS_STRIPE_KEY=sk_test_... cargo run -p ws-stripe --example against_stripe
```

It asks for a person: to fill in Stripe's form for a recipient, to pay on two pages, to change the recipient's bank in the form and in the recipient's own login, and to say whether that login can pay out. Months pass on two clocks of Stripe's in some minutes. It takes a test key alone, needs no hub and no webhook endpoint, and leaves what it made in the test account.

## Transfers and payouts

Every answer is held against what was asked: the sum, the account, the charge, the bank account. One that differs counts as unknown, and the hub's lists then show what exists. A payout and an available balance are of the platform or of one connected account, on which the call then runs. A payout names the bank account it goes to, and Stripe refuses one of another currency. So the hub reads the default one for euros, the only currency it pays out, from every page of an account's bank accounts. An account with none in euros counts as one without a bank account.

## What a failure means

| Stripe's answer | `ProviderError` | Why |
|---|---|---|
| 400, 402 | `Refused` | Nothing happened, and the same call is refused again |
| `idempotency_error` | `IdempotencyConflict` | The key stands for another call |
| 404, or 403 with `account_invalid` | `NotFound` | The second is how Stripe answers for an account that left the platform |
| 401, any other 403 | `Transient` | The hub's own key is wrong. A refusal would stop each transfer that is due until staff send it again |
| 409, 429 | `Transient` | The same call runs, or the limit is reached |
| 5xx, any other status, no answer, one that is not as documented, such as a proxy's page under any status, or one about another object than the hub asked for | `Transient` | Nobody can say whether it happened |

The error keeps Stripe's status and its code for the error. Its sentence can name a person, so it is dropped.

## Decisions

Stripe's pages were read on 2026-12-23.

| Chosen | Rejected, and why |
|---|---|
| The calls we need over `HubClient` of [`ws-fetch`](../ws-fetch/README.md) | An SDK: Stripe lists none of its own for Rust, and one of somebody else's is code we would have to read for the few calls we need. An HTTPS client of this crate: a third copy of the TLS and answer rules |
| TLS 1.3 alone, as everywhere but for Apple. The first call of step 17 shows whether Stripe offers it | 1.2 beside it: nothing shows that it is needed |
| One version of the interface in the code (`API_VERSION`) | The account's own, which somebody can change in Stripe's dashboard: the answers would change under a hub that runs |
| An amount in a currency the hub does not know makes the whole answer unusable | Leaving that object out: a list that lacks a movement of money looks complete |
| A kind of balance transaction the hub does not know goes to staff in Stripe's word | An error: one new kind would hide every other movement |
| The time of a signature may lie five minutes to either side of the hub's clock | Only an old one refused: Stripe's page asks for a clock that is right, and a signature from the future shows one that is not |
| An event of the other mode is answered and does nothing | Refusing it: Stripe repeats a refused event for three days, and in live mode the endpoint for connected accounts gets test events too |
| A transfer without a charge or a group is left out | An error: the owner can make one by hand in Stripe's dashboard, and the balance transactions show it to staff |
| The hub asks for `transfers` alone | `card_payments` too: Stripe asks the owner for more, and no charge is ever made on their account |
| A person is opened as `individual`; for an organisation Stripe's form asks what kind it is | The hub asks it: the kind cannot be changed after the first link, and the hub does not know the law's words for each country |
| The page says "Support / Unterstützung" | The recipient's handle, which decision 0006 keeps from Stripe. One word in one language: the hub does not know the page's, and in German "Support" is a help desk |
