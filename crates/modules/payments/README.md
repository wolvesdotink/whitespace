# ws-payments

The payments module: the record of money on the hub, in the Postgres schema `payments`. It holds build steps 4, 5, 6 and 10 of [decision 0006](../../../docs/decisions/0006-money.md), step 11, which is the transfer worker and the payout of the platform's share, the refunds and staff actions of step 12, the reconciliation of step 13, the lists and terms of step 14, the payouts to recipients of step 16a, the export and deletion of step 15, the monthly support of step 19, the goals of step 20, the split and the fund of step 21, the request of step 9 with which a person supports another, and of step 22 what an organisation and a project need to receive support. Section 2 of the decision defines the accounts, the kinds of entries, the states of a transfer intent and the rules. This page says how to use the module and what it decided beyond that.

Without a provider in its settings (`WS_STRIPE_KEY`) a hub takes no payments. `ws_app::payments` puts a `PaymentService` into the `AppState`: the provider, the commission rate, which is `StoredRate` of the costs module, the members of projects, which is `MemberRecords` of the projects module, the words of goals, which are `ProfileRecords` of the profiles module and `GOALS` of the organisations and of the projects module, the two pages to which the provider sends a browser back (`onboarding_page` is `/from-provider/receiving` of the web app, `support_page` is `/from-provider/support`), the two caps on support, `payout_from`, from which sum on a recipient is paid out within the month (2500 cents, by the owner's answer to question 14), and the reserve that stays of the platform's share. It also puts in `SupportTerms`, the operator's texts for supporters, which `ws-api` does when the folder of the legal texts holds them. Without them `POST /payments/support`, `GET /payments/recipients/{account}`, `GET /payments/projects/{id}/terms` and `GET /payments/platform` answer `payments_off`. `ws-worker` reads the same folder: without the texts it asks for no month of a monthly support and logs an error, so each one ends as `not_renewed` at its next charge. So neither binary starts with a provider and without a text for supporters.

| Route | Does | Answers |
|---|---|---|
| `POST /payments/onboarding` | Stores the statement, creates the connected account and answers a link to the provider's pages | 200, 400, 401, 403, 404, 409, 410, 413, 422, 429, 503 |
| `POST /payments/onboarding/link` | Answers a new link. It takes no statement, so none is stored for a person who only goes on | 200, 400, 401, 403, 404, 409, 410, 413, 429, 503 |
| `GET /payments/onboarding` | Whether the caller can receive money, or an organisation can receive or pay, and the countries in which somebody can | 200, 400, 401, 404, 410, 413, 429, 503 |
| `POST /payments/support` | Stores a payment to a person, an organisation, a project or the platform and answers the provider's page to pay it on | 200, 400, 401, 409, 410, 413, 422, 429, 503 |
| `GET /payments/support/{id}` | What became of a payment the caller gave | 200, 400, 401, 404, 410, 413, 429, 503 |
| `GET /payments/support` | The payments the caller gave, newest first, in pages | 200, 400, 401, 410, 413, 429, 503 |
| `GET /payments/received` | The payments the caller got or has a part of, newest first, in pages | 200, 400, 401, 404, 410, 413, 429, 503 |
| `GET /payments/received/years` | What came in for the caller, or an organisation they own, in each calendar year and month, what was kept, what went back and what was sent on | 200, 400, 401, 404, 410, 413, 429, 503 |
| `GET /payments/payouts` | The payouts to the caller's bank, and when the next one leaves or why none does | 200, 400, 401, 404, 410, 413, 429, 503 |
| `GET /payments/recipients/{account}` | Whether the caller can support an account, and on which terms | 200, 400, 401, 410, 413, 429, 503 |
| `GET /payments/monthly` | What the caller gives each month, in pages of up to 100, the newest first | 200, 400, 401, 410, 413, 429, 503 |
| `DELETE /payments/monthly/{id}` | Stops one | 200, 400, 401, 404, 410, 413, 429, 503 |
| `GET /payments/monthly/{id}/terms` | The text its giver agreed to, as the hub served it then | 200, 400, 401, 404, 410, 413, 429, 503 |
| `PUT /payments/monthly/{id}/terms` | Agrees to the current terms for the months to come | 200, 400, 401, 404, 409, 410, 413, 429, 503 |
| `PUT /payments/goal` | Sets, changes or ends the goal of the caller or of an organisation they own, and says what others see | 200, 400, 401, 404, 409, 410, 413, 422, 429, 503 |
| `GET /payments/goal` | That goal and the total, to the cent, and what others read of them | 200, 400, 401, 404, 409, 410, 413, 429, 503 |
| `PUT /payments/projects/{id}/goal` | The same for a project, by its owner | 200, 400, 401, 403, 404, 409, 410, 413, 422, 429, 503 |
| `GET /payments/projects/{id}/goal` | That goal and the total, to the cent, for the project's members | 200, 400, 401, 404, 410, 413, 429, 503 |
| `GET /payments/goals/{recipient}` | The goal, its bar and the total raised of an account or a project, for everybody | 200, 400, 401, 404, 429, 503 |
| `GET /payments/supporters/{recipient}` | Who supports an account or a project, for everybody, in pages | 200, 400, 401, 404, 429, 503 |
| `PUT /payments/supporters/{recipient}` | Says whether everybody reads that, for its owner | 200, 400, 401, 403, 409, 410, 413, 429, 503 |
| `DELETE /payments/supporters/{recipient}` | Takes the caller's name off | 204, 400, 401, 410, 413, 429, 503 |
| `GET /payments/projects/{id}/split` | The split of a project's money, for its members | 200, 400, 401, 404, 410, 413, 429, 503 |
| `PUT /payments/projects/{id}/split` | Declares it, for the owner | 200, 400, 401, 403, 404, 409, 410, 413, 429, 503 |
| `POST /payments/projects/{id}/split/acceptance` | Accepts the caller's share | 200, 400, 401, 403, 404, 409, 410, 413, 429, 503 |
| `GET /payments/projects/{id}/terms` | Whether the caller can support a project, on which terms, and how its money is divided | 200, 400, 401, 410, 413, 429, 503 |
| `POST /payments/parts` | Answers the provider's page on which an organisation pays for a part of signed terms, or without an `index` for the first month of a partnership | 200, 400, 401, 403, 404, 409, 410, 413, 429, 503 |
| `GET /payments/parts` | The payments for parts that the caller delivers, or that an organisation they own pays for or delivers, newest first, in pages | 200, 400, 401, 404, 410, 413, 429, 503 |
| `GET /payments/platform` | Whether the platform itself can be supported, the smallest and the largest amount, and whether each month too, for everybody | 200, 429, 503 |
| `GET /payments/projects/{id}/received` | The payments a project got, for its members, newest first, in pages | 200, 400, 401, 404, 410, 413, 429, 503 |
| `GET /payments/cases` | The payments staff must look at | 200, 401, 403, 429 |
| `GET /payments/cases/{id}` | Any payment, for staff | 200, 400, 401, 403, 404, 429 |
| `POST /payments/cases/{id}/actions` | Does what a staff member decided about a payment | 200, 400, 401, 403, 404, 409, 413, 429 |
| `GET /payments/books/{month}` | The accounts of a month and its commission by country, for staff | 200, 400, 401, 403, 409, 429 |
| `POST /payments/webhook` | Verifies the provider's signature over the raw body, reads the object the event names from the provider, and applies it | 204, 400, 413, 429, 503 |

## The webhook

It takes no session and no signed request, reads at most 256 KiB, and has the rate limit class `payment_webhook`. The provider repeats an event for days until the answer is a success, so the answer says whether it should:

| Code | Status | When |
|---|---|---|
| none | 204 | The object is applied, was applied before, or the ledger needs nothing of it: a checkout nobody paid, a connected account the hub does not know, an event of another kind |
| `bad_webhook_signature` | 400 | The provider did not sign these bytes. Nothing is stored |
| `send_again` | 503 | The object's charge is not entered yet, the charge has no fee yet, or the provider or the database failed |
| `payments_off` | 503 | The hub has no payment provider, or the operator did not open this kind of support (`PaymentService::also`) |

**An event whose object says something else than the event.** The hub never acts on what an event says, only on the object it reads when the event comes. The read can be newer than the event, and then the later event finds its work done.

## Setting up to receive money

The three routes under `/payments/onboarding` are signed, answer about the caller only and are never cached. Others learn only whether they can support somebody, from `GET /payments/recipients/{account}`. The log says that the provider failed, and never for whom.

**A new device sets nothing up.** The two routes that lead to the provider's pages refuse a device that is new to its account (`device_too_new`, section 9.7 of the [identity protocol](../../../docs/protocol/identity.md)), since whoever opens these pages can name the bank. The routes that declare a split and accept a share refuse it too: whoever divides the money of a project can send it to themself. For the same reason the projects module lets no new device remove a member who accepted a share. Leaving stays open, since nobody is held in a project. The device that created the account is never new, so somebody who just signed up is not stopped. Rejected: refusing only a correction, since a thief who sets up first has the payouts for good; and letting a new device accept a share, whose yes moves money from the fund to an account that the thief may have set up.

**The statement** is `adult`, `legal_notice_read`, the version of the `words` and the `country`. The hub takes only `true` for the first two, and keeps the first statement with its time, whatever comes again. It says, in version 1:

> I am 18 or older. I know that the law can ask me to publish a legal notice when I receive money here.
>
> Ich bin 18 oder älter. Ich weiß, dass das Gesetz von mir ein Impressum verlangen kann, wenn ich hier Geld erhalte.

The app's screens (`/receive-money`, `/organisation-money/<id>`) take their text from the app's translations. Other words, which the lawyer's answers can bring (questions 6 and 8), need a new version in `WORDS` and a decision whether everybody states them again.

**The state** is `null` before the statement, then `pending` (a link leads to the provider's questions, at first or again), `in_review` (wait), `enabled` (money can arrive) or `disabled` (the provider closed the account). The app has a sentence for each; nothing of the provider's text passes through. The hub reads the account when the provider says that it changed. Each read takes a number before it asks, and an answer older than the stored one is dropped, so an account that was disabled does not come back as able.

**One account for one person.** The row of `payments.payees` is stored before the first call, and its id is the account's `reference` at the provider. While no account is stored, a request first looks for one with this reference. If there is none, it calls under the key of the attempt in its first 30 minutes, waits until 90 minutes have passed, and then begins a new attempt, for the same reasons as the transfer worker. A refusal waits the same time, so one rule covers every failure. The account stored first stays, and every link is for the stored one, so an account too many would be one that no person and no transfer ever reaches.

**The countries** come with the state, so the app holds no list of its own and a new one is added in `COUNTRIES` alone.

**The country** cannot change after the first statement, because the provider fixes it at creation and an account may exist whose answer got lost: `country_fixed`. A person who chose the wrong one needs staff, for whom no action exists yet.

## An organisation

An organisation with an account of its own is a payee like a person: `payees.account` holds its id. The three routes under `/payments/onboarding`, `GET /payments/received`, `GET /payments/received/years`, `GET /payments/payouts`, `GET /payments/parts` and the three routes of a project's split take the signed query parameter `organisation` and then answer about it. Without a voice key it has no account and cannot receive.

**Who acts and who reads** are its owners and nobody else, because docs/PLAN.md gives them alone the money. Every other caller gets the 404 `organisation_not_found` of an id nothing has. The role is asked at each request, and for the routes that set up, that declare a split and that accept a share in their transaction. These also refuse a new device, as for a person. A member below owner still reads in the organisation's notifications that support arrived, without a name or a sum. Of its part of a project's money, and of a fund it gets, it is told nothing there, since that would tell them how often the project gets money: its owners find both in `GET /payments/received`. Rejected: telling it like a person; and a notification that only the owners read, which needs a kind of its own and can come later. Rejected: admins read too, as they do a statement of reasons, which would show them who gave how much.

**The statement** has `may_act: true` beside the other two, and its own text in version 1. The hub keeps which owner made it, for their export, until the account of either is deleted, and asks no later owner again: the provider checks who acts for the legal entity. The page has to be public then, so it is verified and shows a legal notice, or the answer is `cannot_receive`. The provider is told that the account is an organisation's.

> I am 18 or older and may act for this organisation. Its page shows a legal notice. Whoever sets this up keeps the login at the payment provider, also after leaving the organisation, and can change the bank account there. So I give the provider an email address that belongs to the organisation.
>
> Ich bin 18 oder älter und darf für diese Organisation handeln. Ihre Seite zeigt ein Impressum. Wer das hier einrichtet, behält den Zugang beim Zahlungsanbieter, auch nach dem Ausscheiden aus der Organisation, und kann dort das Bankkonto ändern. Darum gebe ich dem Anbieter eine E-Mail-Adresse, die der Organisation gehört.

**An owner who goes** leaves the money where it is: it is the organisation's, on its account at the provider, and what is on its way arrives there. From then on they read nothing here and start nothing, but the hub cannot end their login at the provider, with which they could change the bank account. So the other owners are told by `organisation_login_open` to change it there, whenever somebody stops owning an organisation for which the statement was made: by a lower role, by leaving, when they are removed or when their account is deleted. That is not enough to open support to organisations: "What step 17 must show" in the decision has the rest.

**An organisation that only pays** goes through the same setup, because the provider has to check its legal entity before it pays, see "A part of a collaboration". So the setup is open once the operator opened support for organisations or paid work. It brings no support with it: on a hub that is not open for support to organisations nobody gives to it, it sets no goal, it accepts no share of a project's money and shows no list of supporters (both `payments_off`), and no share waits for it in the inbox. `takes_support` in `GET /payments/onboarding` tells the app, so that no screen promises "Support" there.

**When it gets no new money:** while its page is not public, because it is not verified, a moderator removed the page or no owner's account is open. A removal also ends the sessions that are open. After any other of these a session can still be paid for its 35 minutes. What was paid is the organisation's and goes out as for a closed person, and its owners read on in the same lists what arrived and left. While no owner's account is open, nobody reads them until a decision is reversed, and nobody gets a link to correct the bank account. Rejected: giving it back, which punishes the supporters, since the provider checked the legal entity and not the website. If the organisation ends, its account is deleted and the rules of a deletion hold: what is due goes out, and the rest goes back.

**Nobody supports an organisation they own**, because that reads like support to oneself.

## Supporting a person, an organisation, a project or the platform

`POST /payments/support` is signed and never cached. It takes an `id` the client made, the account of the `recipient`, a `project` or `platform: true`, the `amount` in euro cents, the `visibility`, `adult`, the version of the `words`, the version of the `terms` and, to give towards a goal, the id of the recipient's open `goal`. It answers the `url` of the provider's page and until when it is open, 35 minutes.

**The statement** is `adult`, of which the hub takes only `true`. The hub keeps the version with the payment, and `opened_at` is its time. It says, in version 1:

> I am 18 or older.
>
> Ich bin 18 oder älter.

Other words need a new version in `WORDS` of `support.rs`. The ones for receiving have a version of their own.

**The terms** are the operator's text, which `GET /legal/support/{language}` serves. `terms` is the SHA-256 of that whole answer, as for the terms of an account ([docs/legal-texts.md](../../../docs/legal-texts.md)). The hub refuses a version it does not serve now with `terms_not_current`, but takes a repeat under the terms of its first request. It keeps the version with the payment and the text itself once, in `payments.terms_texts`, for good.

**The visibility** is stored with the payment. The request has to name one; a screen proposes `recipient`. The recipient's list keeps to it. It changes in one way: who takes their name off the public list makes each `public` payment to that recipient one for the `recipient`. A hub that is not open for `supporters` refuses `public`.

| Choice | Who learns that this person gave |
|---|---|
| `recipient` | The recipient, with the amount. Of a project, everybody who is or becomes a member |
| `unnamed` | Nobody. The recipient sees the amount and the time |
| `public` | Everybody, without the amount, once the recipient shows the list ("Who supports somebody"). The recipient sees that too |

That is what the hub shows. Whoever may open the platform's account at the provider sees there who paid, whatever the giver chose, and the form says so.

**One payment is paid once.** The hub stores the payment, then asks for a session, then stores that session as the payment's only one. A session whose answer got lost, or that came second, stays open at the provider, but its address reached nobody. A repeat of the request answers the stored session, or `support_closed` once nobody can pay in it. It is refused with `cannot_receive` if the recipient takes no new money at all by then: the account was closed, the organisation or the project is no longer public or has no owner whose account is open, the project was archived, or the giver became an owner of the organisation or a member of the project. Whatever else changed meanwhile does not count. The same id with another recipient, amount, visibility or giver is `payment_id_taken`. After a new id, the hub cannot know that a person meant the same payment, so a client keeps the id until it has an answer.

**`cannot_receive` never says why.** It is one answer for an unknown, deleted or closed account, the caller's own, an organisation that gets no new money or that the caller owns, one that is not `enabled`, one with a block in either direction, and one that reached its cap. "A project" says what else refuses a payment to one. A reason would tell of a block, or how much somebody got today. The giver's own refusals, `payment_id_taken` and `support_limit_reached`, come before those reasons, but after the question whether the account exists and is not closed: anyone can look at the hub and find a deleted or closed account gone.

**Whether somebody can be supported** is `can_receive`, which is `false` for each of those reasons but the cap, and never says which. A cap that is reached stays unsaid here, because it would tell everybody how much somebody got today. The answer holds the terms of a payment made now: the smallest amount, the giver's cap and the commission. Rejected: the state in the public profile, which would show it to people without an account and to those somebody blocked.

**The caps** hold for 24 hours after the end of a session. A project has one of its own, as an account has. They count what was paid, also when it went back later, and each session until the provider says that it ended unpaid. The binary that builds the `PaymentService` sets both. The one for a recipient has to be well above the one for a giver, or one person could keep others from giving with sessions they do not pay.

**Support to the platform** is `unnamed` and without a goal, once or each month. It carries no commission and no transfer, the platform bears the provider's fee, and no cap but the giver's holds. Only its giver finds it, in the list of what they gave; staff who open its case read what they read of any payment. `GET /payments/platform` answers the terms without a signature, so the cost page, which offers it, asks nobody who they are.

**What became of a payment** only its giver reads, one at a time or in the list of what they gave: the recipient, `null` once that account is deleted, the `project` instead if it was for one, `platform`, the visibility, the amount, the commission, `terms`, `monthly`, which is the id of the monthly support it is a month of, `goal`, which is `open`, `ended` or `null`, `goal_id`, which a repeat of the request names, `opened_at`, `expires_at`, `paid_at`, the state and `gone_back`. A receipt needs nothing else. Everybody else, the recipient included, gets the 404 of an unknown id.

| State | Meaning |
|---|---|
| `open` | The giver can pay until `expires_at`. After that the hub waits for the provider to say how it ended |
| `ended` | It ended unpaid, or the provider made no page yet. In the second case a repeat with the same id can still make one |
| `paid` | The giver paid. `paid_at` is `null` until the ledger has the charge |
| `given_back`, `partly_given_back` | A refund or a lost dispute gave the money back, in full or in part. A refund that failed counts as `paid`, and staff see it. It still does after staff noted that they pay it in another way, because the hub cannot see whether they did. `gone_back` then says that the money goes back |
| `disputed` | The giver's bank asks about the payment or disputes it |

**What a person got** stands in `GET /payments/received` from the moment the ledger has the charge: `giver`, which is `null` for `unnamed` and for a deleted account, the visibility, the amount, the provider's `fee`, the `commission`, the `share` that is the recipient's after both, `goal`, as the giver reads it, `paid_at`, `gone_back` and the state. The hub then publishes `payments.support_received`, which the notifications module hears, unless the payment goes back at once because one side's account is gone. They hear of it when it went back. If the provider refuses that refund and staff let the recipient have the money, the list alone tells them.

| State | Meaning |
|---|---|
| `arriving` | The transfer to the recipient's account at the provider is due at `due_at` |
| `transferred` | The money is there |
| `cannot_receive` | It waits, because the provider lets the recipient receive nothing now |
| `disputed` | The giver's bank asks about the payment or disputes it. What is not transferred waits |
| `held` | It waits for staff, or staff hold back the recipient's transfers or the project |
| `no_part` | It is a project's, and the reader gets nothing of it: they had accepted no share when it came, their part went to the fund because they could not receive it, or it is too small for a cent. An owner reads it if they have no part and the fund gets nothing either |
| `going_back`, `given_back` | A refund is under way, or the money went back |

**What came in each year** stands in `GET /payments/received/years`, for each month and the whole year, without a giver or a payment. `received` is support, and `work` is what organisations paid for parts of collaborations. The hub adds it up from the ledger at each request and stores no sum. Each movement counts in the month, in UTC, in which the hub entered it, so a refund in January of a gift from December changes January.

| Sum | What counts |
|---|---|
| `received` | The whole amount of each payment. Of a payment to a project it is the member's part, which has the fee and the commission off, and for its owner the fund, once it was sent |
| `work` | The whole amount of each payment for a part of a collaboration that they deliver |
| `fees`, `commission` | What the provider and the platform kept, less what came back with a refund. So a month can have less than zero |
| `given_back` | What a refund took, and a dispute from the day the provider takes its money. A dispute won takes it off again |
| `transferred` | The transfers to the recipient's account at the provider, less the reversals. Money that the provider refused to take back stays in it and is not in `given_back` |

`received` and `work` less the four others are what the hub still owes them. `transferred` is the one sum that the provider's papers for the recipient show, because the charge, its fee and a refund are on the platform's account. It can differ by a transfer that the provider made just before the turn of a month and the hub entered after it.

**Why money went back** both sides read in `gone_back`, in general words: `account_deleted`, `no_owner` if nobody owned the project when the charge came, `not_received` after 60 days, `operator` for a refund by staff or at the provider, or a month charged after its support ended, `bank` after a lost dispute. What staff wrote stays with staff. For an `unnamed` giver the recipient reads `null`, whatever the reason: `account_deleted` would tell of the giver's account, and a gap for that one alone would tell the same.

**What the provider learns** is the amount, the payment's id and one page for everybody. The log names no payment when a call for a session fails.

## Support each month

`POST /payments/support` with `monthly: true` begins one, and its first payment is also its id. "Monthly support" in section 3 of the decision says what ends it and why it never pauses.

**One month at a time.** From three days before the charge the worker looks each hour, and a last time five minutes before it. If nothing ends the support, it asks the provider for that month, under an id for the payment it will be. The charge carries that id, and once the provider says that the month is paid, the worker stores the payment as a copy of the first one and enters the charge through `apply`. From then on no code asks whether a payment is a month. A worker that is away for those three days ends every support that falls due meanwhile.

**Stopping** stores `ended_at` and then asks the provider in the same request. If it does not answer, the state is `ending`, and the worker asks until it does. A month charged before `ended_at` stays given and is `last_payment`. Its fee can come later, so it can appear after the answer, before the state is `ended`. One charged after `ended_at` goes back and is never `last_payment`, and its recipient reads the reason `operator`, not that the giver stopped. Both times are whole seconds, one by the provider's clock and one by the hub's, so a charge within about a second after a stop can stay.

| Why it ended | Its giver reads | What becomes of the month that is paid |
|---|---|---|
| The giver stopped it | `giver` | It stays given |
| The recipient cannot receive, is closed or held back by staff, deleted their account, or a block stands between the two. For an organisation or a project see below | `cannot_receive`, which does not say which | Reaches the recipient by the rules of a single payment, so after a deletion it goes back if it was not due |
| A refund or a dispute of any month, unless the dispute was won | `money_back` | What the refund or the dispute did |
| The provider gave up on a charge that failed | `charge_failed` | It stays given |
| The giver did not agree to the terms the hub serves | `terms_changed` | It stays given |
| The hub did not ask for the month in time, the provider ended it, or the giver's account is closed or deleted, which ends it at once | `not_renewed` | It stays given |

A block made in the last five minutes before a charge comes too late for that month, and so does anything else that ends a support. The month then follows the rules of a single payment: if nobody can be given it, it goes back. While a failed month is tried again, the provider picks the time and the worker looks once an hour, so a block, changed terms or another commission can come up to an hour late, and changed terms are told and end the support in the same step.

**An organisation or a project** has to take the giver's money before each month as when somebody begins to support it: the same function answers both. So a support ends when an organisation or a project gets no new money, as "An organisation" and "A project" say, when the giver became an owner of the organisation or a member of the project, and when a block stands between the giver and any member, also one who joined later. The giver reads `cannot_receive` for each of these. An organisation that closes deletes its account, which ends the support at once. Everything else counts from three days before the charge. A page that is public again by then loses no support. Until then the giver reads the support as active, also one to a project that its owner archived for good. A project that was handed to somebody who cannot receive money yet loses each support whose charge comes before they can.

**The platform** takes each month too, by the same rules, and always can. So `cannot_receive` never ends such a support. It carries no commission, so its giver is told of no other rate. Once the operator closes support to the platform, it ends as `not_renewed` before its next charge. A worker from before this was built takes such a support for one whose recipient is gone and ends it, so once both are open no older worker may run beside the hub or come back.

Rejected: going on in spite of a block with a member who joined later, since all members read who gives, each month again. Rejected: telling the giver that a block ended it. The members of a project are public, so a giver who sees that one person joined would know who blocked them. What the hub cannot hide: whoever blocks somebody, and then sees an amount without a name stay away, can work out that it was theirs. This is so for a person who receives, and for each member of a project.

**What changed terms do.** The worker looks at each support at least once a day. If the hub no longer serves the version its giver agreed to, `terms_changed_at` is set, the giver is told, and the hub asks for no more months. `PUT /payments/monthly/{id}/terms` with a current version clears it, and the months from then on carry that version. `GET` answers the text they agreed to, so that the app can show it beside the new one. The hub does not say what differs: the operator would answer for what such a comparison leaves out. Without that yes the support ends at the last look before the charge. A month the hub had already asked for is charged under the old terms if no worker runs until then.

**What the giver is told.** `payments.monthly_support_changed`, which the notifications module hears, tells them once of each month that failed, of the end unless they stopped it themselves, of changed terms, and of another commission. It names the support and no reason: `GET /payments/monthly` does. `not_renewed` stands for several causes, so the app says only that Whitespace did not renew the support, which is true of each. Rejected: a reason of its own for an account that staff closed. What staff decided about an account is read with the decision and its reasons. The amount stays the same, so another commission needs no agreement. A month carries the rate of the day of its charge, so a rate that changes in the last five minutes is told after it.

**Who learns what.** The giver sees the amount, the commission, the next charge and a month that failed. The recipient sees each month as a payment of its own, in their export as `support_received`, without a mark that it repeats. They do not learn that a charge failed or that a support ended.

## Goals and the total raised

`PUT /payments/goal` takes the whole wish: `goal`, which is `null` or an `id` the client made, an `amount` from 100 euros up, `words` and `public`, and `total_public`. So one request sets, changes and ends a goal, and a repeat changes nothing. The amount never changes and an ended goal does not open again: whoever set it ends it and sets another. Words left out stay. Who cannot receive money now sets no new goal, but can change and end the open one. The same holds on a hub that is not open for goals (`goals_open`), where others see no goal and nobody begins to give towards one.

**An organisation and a project** have a goal by the same rules, one open at a time. For an organisation an owner sets it, with `organisation` in the query, and for a project its owner does at `/payments/projects/{id}/goal`, an owner of the organisation if one owns the project. No admin and nobody whom an organisation names does. A new device can, since a goal names no bank.

**The words** belong to the profiles, the organisations or the projects module, as a field of the profile or the page that only these routes write. So a report of it covers them, and they go with it. A moderator removes those of a person like a bio, and those of a page with the whole page, like its description. Not built for now: removing the goal of a page alone. A goal without words that others may read is not shown at all.

**The order of locks.** Whoever sets a goal holds the accounts, then the profile or the page, because the words are saved there, and then the rows of this module, as somebody who gives does. So nobody gives towards a goal that just ended. Other acts for an organisation share its page from the start. Setting its goal does not, since the page is then needed alone, and of two that share it each would wait for the other. So the hub asks whether the caller owns the organisation before it holds the page, and again after that.

**What counts.** A payment counts for who got it, from its transfer, seven days after its charge, with the amount the supporter paid, before the fee and the commission. What a refund or a dispute took goes off again, and comes back with a win. So the bar can fall. Money that never reached the recipient never counts. A gift to an organisation or a project that names a goal of its owner is refused with `goal_ended`, and the share of a member counts for the project alone. Every payment goes to the recipient, whether or not the goal is reached.

**A gift to a project counts whole** once the first part of it left, the fund's included. The part of a member who cannot receive can wait for 60 days. Rejected: counting once every part left, because a member whose own part arrived would see the sum stand still and learn that another cannot receive. Rejected: counting each part as it leaves, because one gift would then move the bar several times, and with a public split the size of a step names the member.

**A goal stays with its project.** Another split changes nothing in it, and a new owner finds it and can change or end it. Once the project is archived nobody else sees it, nobody gives towards it and it gets no successor, while its members still read the sums, also of money that was on its way. It ends when the project is deleted with its last member.

**Who reads the exact sums** are those who read the money today: the person, the owners of the organisation, and of a project every person who is a member, with the owners of the organisation that owns it. An organisation that is only a member reads the payments of which it gets something, and `project_not_found` here. Whoever leaves the project reads no sum any more, also if they owned it.

**What others read** is the state at the last midnight in UTC: the bar in steps of 10 percent, where 100 also stands for more, and that the total is at least 10, 20, 50, 100 euros and so on. Nothing says how many people gave. Nobody else sees the total until its owner has said that it is public, so nobody finds theirs shown before they read of it.

**What a stranger can still learn.** With one supporter, a step says that roughly this much came in about a week before. It does not say from whom. Who gives several small sums themselves can move the bar and the total from step to step, and so work out a lone gift to the cent. The same holds for an organisation and a project, and no better: a gift makes one step, and each payment counts for one recipient alone, so no two reads can be subtracted from each other.

**When nothing stands there.** `GET /payments/goals/{recipient}` answers `nothing_shown` alike for a recipient that hides both, does not exist, is closed or deleted, whose page is not public, removed or archived, or that cannot receive money now, also because staff hold it back. All of it shows again once the recipient can receive again. An account that shows its content only to people who are signed in asks for the reading pass here too.

**Monthly support towards a goal** goes on when the goal is reached and still counts for it. After the goal ended it goes on as support without one, and does not count for the next. Its giver reads `goal`: `ended`.

## Who supports somebody

Section 9 of the decision says when a name is on the list and why. `GET /payments/supporters/{recipient}` takes the id of an account or of a project and answers account ids alone, so a client asks for the profiles and shows only who has one. Its order is that of the ids and says nothing.

**The recipient's side** is a row in `payments.supporter_lists`, which holds until they take it out or their account is deleted. `supporters_shown` in `GET /payments/onboarding`, for a person or an organisation, and in the split of a project says what it is, and the terms for a supporter say whether to offer `public`. Without a row, the answer is `nothing_shown`, as for an unknown id and for a recipient who can receive nothing now. A recipient who does not want one name on the list blocks that account.

**The supporter's side** is the visibility of each payment. Of a monthly support, the choice of the first payment holds for every month: the worker copies it into each new one, and a copy made while the giver takes their name off must not bring it back. A public gift made after that puts the name on the list again.

**Blocks, closed accounts and readers** are asked at each read, so a name comes back when a block is lifted. Rejected: taking it off for good on a block, which would need a copy of each block in this module. Who shows what they publish only to people who are signed in is left out without a reading pass, and so is the whole list of such a recipient.

## The split of a project's money

Section 4 of the decision says who gets which part.

The owner declares a share for each member and one for the fund, each up to 10 000, and a member's part is their share out of the sum of all. A member accepts by naming the share and the sum they read, so a change in between answers `split_changed` and is not accepted unread. The transaction that declares a share publishes `payments.share_offered` for each member whose yes it needs, but not while one waited already, and `PaymentService` answers the notifications module which shares still wait (`ws_core::OfferedShares`). They need a connected account the provider enabled. For an organisation its owners do both, whether it owns the project or is one of its members, and its admins do not, although they act for it in the [projects module](../projects/README.md): the money is the owners' alone.

`payments.splits` holds each state of a split with the time it began, and no row changes. A charge takes the newest one that began before the supporter paid, less the shares of who does not belong to the project when the hub first hears of the charge. The payment keeps those shares, also if its fee comes later, and the ledger one account for each recipient.

The worker makes the project's owner the payee of the fund each time it is about to send it, so the fund follows a hand-over and the deletion of an owner, between persons and organisations alike. If staff hold back the transfers of the owner, a hand-over sends the fund to the next one. An attempt that was stored as `sent` keeps its payee.

**The part of a member who cannot receive it** goes to the fund when it would have been sent, for a deleted account or a closed organisation, or 60 days after the charge. An organisation whose page is not public still gets its part, as it gets a gift that was paid. This holds while no refund and no dispute took money. After one, the part waits and staff see it as `waits_for_payee`: two rules that move the same money at once would need a third for what a later win gives back to whom.

Not built:

- A part for which the charge has too little left once somebody kept a large part they had to give back. The provider lets no transfer of this charge pay it, so it waits, and staff see it as `waits_for_payee` after 60 days. Paying it needs a transfer from the platform's balance that names no charge.
- Holding back the part of one member. Staff can hold back the whole project, or a person by a payment to that person. That holds their parts too, which go to the fund after 60 days.
- A project without an owner whose charge also lost a dispute over a part of it: the provider refunds nothing then, and the rest stays with staff as `refund_refused`.

## A project

**Who can be given money.** A project takes new money while it is public, no moderator removed its page, it is not archived, staff do not hold it back, and its owner can receive: their account is open and enabled, and staff do not hold back their transfers. If an organisation owns it, that means what it means for a gift to the organisation: its page is public, the account of one of its owners is open, and the hub is open for support to organisations. The owner gets the fund and with it each part that nobody else gets, so without them the money would wait and go back. Rejected: a project in which any member can receive, whose fund would wait for 60 days.

**Nobody begins to support a project whose fund has no purpose.** While the fund gets a share, or one that waits to be accepted, its owner has to have said what it is for in the [projects module](../projects/README.md#the-fund). Until then a supporter reads `can_receive: false`, and every member `purpose_missing: true` with the split. The cents that rounding leaves do not count. The transaction that stores the payment asks, and holds the project's row until it ends. Monthly support that runs goes on, and a session that is open can still be paid. Rejected: refusing the split without the words, since a project whose owner never declared one gives all of its money to the fund.

**Nobody supports a project they belong to,** or to which an organisation of theirs belongs, and nobody one with a member whom they blocked or who blocked them, because all members read who gave. Rejected: a block with the owner alone, which shows the giver's name and amount to a person they blocked. The admins and editors of an organisation can give to its projects, unless they are members themselves: nothing of the money is theirs, and they read neither who gave nor how much. So can anybody whom an organisation names to act for it in a project. Rejected: refusing them too, although their gift does not come back to them. A giver reads `can_receive: false` for each of these, and not which.

**What a supporter sees of the split.** `GET /payments/projects/{id}/terms` answers `split` beside the terms: the share of each member who accepted, `not_accepted`, which is the sum of the shares that nobody accepted yet, `fund`, which holds the fund's own share and `not_accepted`, the sum `of` all shares, and `fund_record`, what the owner says the fund is for and was spent on. `member` is `null` for a member whom the project's page does not show either, because their account is closed, and for an organisation without a public page. The owner says with `hidden` in `PUT /payments/projects/{id}/split`, which has to name it each time, whether supporters do not see the split; `split` is then `null`, and members read it on. A screen that shows the split has to say:

> A share that a member has not accepted goes to the project's fund. The fund is paid to the project's owner.
>
> Ein Anteil, den ein Mitglied nicht angenommen hat, geht an die Projektkasse. Die Kasse wird an den Owner des Projekts ausgezahlt.

**What a member reads.** The owners of an organisation find its parts and its funds in `GET /payments/received` in its name, and not the payments of which it gets nothing. For a person `GET /payments/projects/{id}/received` answers every payment to the project, also from before they joined: who gave, unless they chose to stay unnamed, the amount, what was taken from it, and in `share` the reader's own part. The owner also reads `fund`. No member is told where the part of another is, or whether that one can receive. The owner can work it out: they know the shares, and `fund` grows when a part goes there. To everybody else the project is the 404 `project_not_found`. Rejected: only payments since the member joined, since the project's work is theirs too and the screen on which somebody gives has to say that members read it.

In their own list, `GET /payments/received`, a person finds each payment of which they have a part, also after they left the project, and those whose fund they are to get as the owner or were paid. `payments.support_received` goes to each member with a part, and to the owner if the fund gets something, but to no organisation ("An organisation" says why).

**When it stops being open.** A moderator's removal of the page ends the sessions that are open. After an archiving, or while the owner cannot receive, also because the page of the organisation that owns the project was removed, a session can still be paid for its 35 minutes. What is paid is divided and sent as always. Rejected: giving it back, which takes from members who did nothing. The event of a removal names the owner and not the project, so the handler looks at every project with an open session.

**When staff hold it back.** `suspend_transfers` on any payment to a project holds back all of its money that has not left: each member's part and the fund, of every payment. `resume_transfers` on any of them ends it. Meanwhile nobody can support the project, a session that is open can still be paid, and money that arrives waits too. Every member reads `held: true` with the split, and the state `held` in the lists for each payment of which they are to get something. The reason that staff wrote stays with staff, as for a person.

No part moves to the fund during the hold, neither for a deleted account nor after 60 days: the hold is no fault of the member, and whoever owns the project is held back with them. A payment of which nobody got anything goes back 60 days after its charge, as one to a person does. If somebody has a part of it, the rest waits, and staff see it as `waits_for_payee`. Rejected: holding the fund alone, since the owner decides about the shares and can be a member with one. Rejected: letting the hold keep money for good, which the provider wants paid out within 90 days.

What is in a member's account at the provider already goes to their bank as always. It lies there with what they got otherwise, and it left before staff decided. To take it back, staff refund the payment.

## A part of a collaboration

An organisation pays for a part of terms that two sides signed, and the money waits on the platform's balance until the part is done ([decision 0011](../../../docs/decisions/0011-collaborations.md), sections 4 to 8). The collaborations module holds the terms, says when a part went live, and gives the money back when it is over without that. `POST /payments/parts` answers `paid_work_closed` without `PaidWorkOpen` in the `AppState`, which `WS_OPEN_PAID_WORK=on` installs in `ws-api` and in `ws-worker`. A worker without it would end every partnership before its next month, so `ws-worker` does not run beside a hub that opened something else (`ws_app::open_parts`).

**What the module knows of the terms** it asks through `ws_core::AgreedParts`: who delivers, the price, the commission and a key that names the part, the same in each version of the terms. The client names the version and the place of the part in it, so nobody pays another price than the one they read. Rejected: the collaborations module calls this one. The hub stores a payment, asks the provider outside a transaction and stores the session, and that order would then stand in two modules.

**Who pays and who reads.** The organisation pays, and an owner does it for them on a device that is not new. Its owners read the payment, and so does whoever delivers, once it is paid. Everybody else gets `organisation_not_found`. Rejected: an owner pays as a person, whose payment would go with their account and whom Stripe would have to treat as a consumer. Both sides read that money went back and never why, because one reason would tell of the other side's account. Both read `disputed` while the payer's bank asks for the money, because whoever delivers has to know that before they go on working. They do not read a charge that went straight back, see "A charge asks again".

**What it was for and what went back.** `GET /payments/parts` answers with each payment the title and the words of its part as `work`, for the same readers and nobody else. They come from the terms that both signed (`AgreedParts::work`), one query for the whole page, and stay when both sign the part away or one of the two accounts is deleted. A month has the title alone. `work` is `null` where nothing that both signed is left. `given_back` is how many cents went back, from the same entries as `state`, and `null` while the payer's bank asks, since nobody knows then what becomes of the money. Rejected: a copy of the words in `payments.parts`, which would outlive the terms. The app takes its receipt from the two, so **the hub has to be updated before the app**. From an older hub without them the app says that the payment was for a part of agreed work, and shows no error.

**One payment for each part.** The key of the part keeps a second one out while the first can be paid or is paid, also if its money went back. Each owner and each repeat gets the same page. A page that ran out, or whose price does not hold any more, ends before the part gets a new one. Rejected: an id that the client makes, as for support, with which two owners would pay twice.

**The commission** is the one in the signed terms, which `payments.parts` keeps. Rejected: the rate on the day of the charge, which could differ from what both sides signed.

**Where the money goes** follows from the `stage` of the part. The collaborations module moves it through `ws_core::PartMoney`, which `PartPayments` implements with `move_part`, in the transaction in which it decides, and the ledger draws the consequences under the payment's lock. Days count from the charge, whatever `due_at` says.

| `stage` | The money | Goes back by itself |
|---|---|---|
| `waits` | Waits. Nothing is public | On day 62, and at once if the account of whoever delivers is deleted |
| `live` | Waits seven days from the publication, whose time the collaborations module names. The side that paid can object until then. Then the part is `done` | - |
| `objected` | Waits for the decision of staff, which makes it `done` or `back` | On day 83, and at once if nothing was live and the account of whoever delivers is deleted |
| `done` | Goes out by the rules of every transfer and payout, not before the seventh day | If the account at the provider cannot receive it: at once if the hub's account is deleted, otherwise on day 83 |
| `back` | Goes back, also when somebody pays only after this | - |

`live` is refused without money that is there and that nobody asks back, so the collaborations module publishes nothing that nobody paid for. It asks for `waits` when the hub withholds what it publishes, and the answer is the same. `objected` comes within the seven days of `live`, or from `waits`, also while the bank asks for the money. `done` comes after one of the two, and nothing leads out of `done` or `back`. A dispute or a refund that is under way comes first, and the stage holds after it. The module keeps since when the payer's bank asks and how many days began while it asked before, from the moment the hub hears of it: the collaborations module moves the last day of the part by them. `part_step` looks at each waiting payment every hour. Rejected: the collaborations module counts these days. A step there that stands still would then keep money past the 90 days of the provider, and it forgets the drafts of a deleted account, whose live part has to be paid.

A live part pays out although the account of whoever delivers was deleted, because the work is done. Their account at the provider stays. If it cannot receive the transfer, the payer gets the money back. If only the payout to the bank fails, staff see the case. Rejected: giving that back by itself, because a bank can return a payout that the next day would go through.

**The payer is checked too.** An organisation pays only while the provider says `enabled` of its account, for a part, for the first month of a partnership and for each later one. docs/PLAN.md promises that the provider checks the legal entity of an organisation before it pays or receives money, and question 3 of decision 0011 builds on it. Rejected: a sentence in the plan that promises less. The answer is `payer_not_set_up`, which only an owner of the payer reads. It comes before `cannot_receive`, so it says nothing of the other side. Rejected: `cannot_receive` for both, which names no cause, so an owner would not learn that they can do something about it. **Staff's own hold** (`suspended`) keeps back what an organisation receives and does not stop it from paying. Rejected: the same condition on both sides, because a hold can come from a doubt about one payment that came in, and would end every partnership the organisation pays for.

If the provider stops the account later, a paid part and a paid month run on, and money that goes back needs no account. A charge in a page that was open goes back, no further month follows, and the partnership does not begin again by itself: an owner pays a first month anew.

**`cannot_receive`** is one answer for a side that is closed, an organisation on either side whose page is not public, a block between the two and a recipient who cannot receive now. All of these count until the hub hears of the charge. A paid part runs on.

**A charge asks again.** A page stays open for 35 minutes. So when the hub first hears of a charge for a part, it asks `AgreedParts` what the part costs now and who delivers it, whatever version holds, and everything that `payer_not_set_up` and `cannot_receive` stand for. If any of it differs from what the page asked, the charge goes back whole and the part can be paid again. The platform bears the fee. Without `Agreements` the first charge is an error: the webhook answers `send_again` and the worker tries again, so nobody works for money that goes back. So the worker needs them too. Rejected: keeping it as for support, where nobody works for it.

**Who is told.** In the transaction that enters it the module publishes `collaborations.changed` (`ws_core::CollaborationChanged`): to whoever delivers that the part is paid, and to both sides that the refund or the lost dispute is in the ledger. If a dispute took some of the money of a part that ends later, they hear it when it ends, since no refund follows. Nobody hears of a dispute that took only some of the money of a live part, which goes on. A charge that goes straight back reaches only the side that paid. Rejected: an event of its own, since the notification leads to the request like every other one of the two sides; and telling them when the hub decides on a refund, which the provider can refuse.

**Limits.** A part costs 10 to 2000 euros. The daily caps on support do not count, since two signatures stand behind the price. One payer can have 10,000 euros in parts that are neither done nor back, with their open pages. A payment that never got a page counts for 35 minutes. A part whose money goes back costs the platform the provider's fee, and this bounds what one payer can cost at once. Above it they read `parts_limit_reached`.

**It is no support:** it counts for no goal, no total raised and no list, and nobody is told that support arrived. `GET /payments/received/years` has it as `work`. On the cost page it counts with the other charges, because it pays the same commission.

**Locks.** Everybody takes them in this order: the post, the accounts, the rows of the organisations, the project, the request, the rows of `payments.payees` in the order of the accounts, the payment.

## A month of a partnership

An organisation pays the fee of a partnership for each month, in advance ([decision 0011](../../../docs/decisions/0011-collaborations.md), section 9). `POST /payments/parts` without an `index` answers the page for the first month. **Each month is a part:** a row of `payments.parts` with a key of its own, so the stages, the seven days, the returns, the export and the rules after a deletion are the ones above. **What repeats is the row of `payments.monthly`** that a monthly support has too, without terms for supporters. The view `payments.months` names the payments of both. Rejected: tables and a worker of its own, which would repeat every rule about a charge that comes late or fails.

**When a month is over.** `parts.ends_at` holds the end of the month that the provider names. The money waits until then and longer than the seven days of a part, and `part_step` moves the month to `live` within an hour after its end. Then the seven days begin. If whoever delivers deletes their account while a month runs, that month goes back whole. A month that ended before that pays out. Rejected: a share of the month, since the terms name no price for a day.

**The next month.** The worker asks for it in the last three days, as for support, and first asks `AgreedParts::month` whether the terms that hold name the same fee, commission and person for a month that begins then. It also needs `PaidWorkOpen` in the state of the worker, both public pages, no block, a payer that the provider checked and a recipient who can receive. Otherwise, or if money of a month went back or somebody asks for it, no month follows. The terms are asked again until minutes before the charge. The first charge asks them as a part does, and if it goes back, none follows.

**A charge that fails** is tried again by the provider for up to two weeks, as for support. Until one comes through no month is paid: `MonthMoney` answers `NextMonth::Failed`, the organisation cannot begin another partnership with the same person, and nothing that is published counts. The partnership ends when the provider gives up.

**Beginning anew.** Another fee needs a new payment, because a page of the provider shows the amount that repeats. While a month runs or another is to follow, the answer is `part_paid`. After that the organisation can pay the first month of what the terms then say. A page from before the end is closed and not used again, also if the terms say the same, because no month would follow it. Of two owners who pay at once both get one page, under the lock of the request. Rejected: raising the amount by itself, which an owner would find on the bill of a card and in no page they opened.

**The limit** of 10,000 euros counts the months that are not done, and the hub asks it only for a first month. A partnership of 2000 euros never holds more than two of them.

Nothing here publishes `payments.monthly_support_changed`, since a partnership is no support.

**What the collaborations module asks.** `PartPayments` answers it the paid months of a request (`ws_core::MonthMoney`) and asks for no further one when a side ends the partnership. An open page for the first month ends then too. `part_step` tells the payer that a month is over, and the worker for monthly payments that one could not be charged. It tells both sides when the hub ends the partnership by itself. All three are `collaborations.changed`, so one row for each request stands in the notifications.

## The transfer worker

A task of `ws-worker` works on one intent at a time. It claims the intent that has waited longest for five minutes, in one statement, and holds no lock while it calls the provider. Every change to an intent happens in the book of its payment, under the payment's lock.

| The intent | What the worker does |
|---|---|
| `scheduled` and due | Lists the payment's transfers. If one carries the intent's id, the worker applies it and sends none: a hub restored from a backup does not know what it sent since, and the provider forgets a key after a day. Then it reads the payee's connected account at the provider. If it cannot receive, or there is none, the worker asks again after an hour. Otherwise it stores `sent` with the next attempt, and then calls. While the payee has nothing of the payment, it goes back instead, see "The refunds the hub asks for", when the payee's account was deleted before the transfer was due, or when the payee still cannot receive 60 days after the charge. It also waits while the charge has too little left for it: what others still have of the charge and what a lost dispute took count, so a part that grew with a loss goes out once the others gave back theirs. Rejected: waiting for everybody who has to give back, since one who cannot would keep the others from their parts for 90 days |
| `sent` | Lists the payment's transfers and looks for the intent's id. Found: it applies the transfer. Not found: it makes the same call again in the first 30 minutes of the attempt, then only looks, and after 90 minutes sets the intent back to `scheduled`, which begins a new attempt under a new key |
| `confirmed`, and the transfer has to go back (`reverse_from`) | Lists the transfers, and reverses what the ledger wants back of this one, unless it went back already. A refusal is entered and tried again each day for 90 days |

A refusal of a transfer makes the intent `failed`. The worker needs a `PaymentService` too: without one its task has nothing to run, the intents wait, and a worker of a hub that has payments warns of it at its start.

**Two workers at once, or one that dies.** The hub stores `sent` before the call, so a transfer that may exist always has an intent that says so, and only a `scheduled` intent begins an attempt. Two workers with the same `sent` intent make the same call under the same key, which the provider runs once. A new attempt needs a list that shows no transfer an hour after the last call of the old one, while a call ends after 30 seconds. A process that sleeps between the store and the call for that hour could still call late: then the provider refuses a second transfer above the charge, and one that fits is told to staff. The same holds for a transfer whose intent is younger than the backup a hub was restored from: the hub makes that intent anew under another id. Rejected: a lock on the payment during the call, which a dead worker loses just the same, and which would keep refunds and disputes waiting for the provider.

**A refund or a dispute while the intent is `sent`.** The intent stays `sent`, because the transfer may exist, and the worker makes no further call for it. If the transfer turns up, it is entered, and goes back if the charge did. If it does not, the intent becomes `cancelled` or `held` after the 90 minutes. Rejected: cancelling at once, which would lose sight of a transfer that was made.

**Refunds, and what a deletion or a closing leaves open,** are work of the same task, see "The refunds the hub asks for", "Accounts and deletion" and "Closed accounts". So are the payout of "The platform's share" and "The reconciliation".

**What the logs say.** The payment's id, why staff must look, and what kind of error the provider answered. Never an account of the hub or the provider, an amount, or the provider's own text, which can hold both. The payment's id is also the `transfer_group`, so staff find the text at the provider. Rejected: logging the text, since logs outlive a deletion.

## The payouts to recipients

Seven days after a payment the money is in the recipient's account at the provider, and nothing leaves there by itself. A step of the worker's task looks at each such account when a transfer to it, its payouts or the account changed, and each day until 100 days after its last payment. It reads the account, its payouts and its balance at the provider and decides anew:

| The money | Leaves |
|---|---|
| `payout_from` or more | At once, one payout a month in UTC |
| Less, or the second sum of a month | 75 days after the payment it came from, so the worker can stand still for two weeks before the provider's 90 days end. The hub counts from the moment the payment was opened, just before the charge, and for a later month of monthly support from the charge itself, also when it hears of it days later. A payout takes all that could leave then, so the balance is made of what came last, or was decided last after a dispute. If that is several payments, the oldest of them sets the day for all |

**What stays**, whatever the sum. The recipient reads the reason and, where one is certain, the last moment, at which the step looks again:

| `wait` | Why | Until |
|---|---|---|
| `sum`, `month` | The rule above | The 75th day, or the next month |
| `disputed` | A refund is asked for, on its way or undecided, the giver's bank asks or disputes, or the provider refused to take back what went to the recipient's bank already | It is decided or given back, or the 75th day. The recipient reads no date |
| `held` | Staff suspended the recipient's transfers. It goes before `sum` and `month` | They resume them, or the 87th day |
| `small` | It is less than the 1.00 euro the provider pays out | The next payment. The smallest payment leaves more than that after its fees, so this is what a dispute left over |
| `new_bank` | The bank account is new to the hub, see "A new bank account" | 14 days after the hub found it. The time is the first moment at which money can leave, not the last |
| `bank` | The bank account that the provider names returned a payout | The provider names another bank account, which then waits its 14 days |
| `account` | The provider pays nothing out of the account, has no bank account for it, or refused the payout | It does. The hub asks each day |

**Money that is disputed on its 75th day** comes back to the platform's balance by a reversal, since it may neither leave for the bank nor stay. If the recipient turns out to be right, a new transfer sends it, and it leaves for the bank at once. If the balance holds less than the disputed payment, that money has left, and from then on the rest leaves by its own rules.

**What a dispute can still cost.** A bank can take a payment back for 120 days and more, and no wait covers that. Money rests seven days at the platform and no longer: the recipient has it early, and the platform bears a loss when a dispute comes after the payout and the account stays empty. Its next payments pay for it, because a refused reversal is asked for each day. Rejected: a longer rest, which takes from every recipient for weeks what a few disputes cost.

**A returned payout** is told once, by the notification `payout_failed`, and on the page for receiving money for as long as money waits for it. Its money is on the balance again and leaves 14 days after the provider names another bank account, also in the same month.

**Nobody is left out.** An account that was deleted, closed by a moderator or suspended keeps its row and its account at the provider, and the same rules pay it out. 80 days after a payment whose money is still there, staff see it with `waits_for_payout` until it is gone, and can give it back unless a dispute about it is open. While staff hold the recipient's money, that is so for every payment. For a part of a collaboration that nobody holds it is 87 days: it can be done until the 83rd day, and what is done after the 75th leaves for the bank at once. Staff then have three days, and a worker can stand still for one week and not for two.

**One payout at most.** A step claims a payee for five minutes and first stores the payouts the provider lists, so it finds one whose answer got lost. The key of the call counts the payouts the hub knows, so two workers make one payout. After a refusal it asks again a day and five minutes later. Right before the call it looks whether the claim is still its own, with the limit that "The platform's share" names.

**One owner.** The provider's balance is the truth and the hub stores none. `payments.payouts` keeps what the recipient reads: the amount, the time, the status and the bank account's id at the provider. `payout_wait`, `payout_at` and `payout_oldest` of the payee are what the last look found, and the next one replaces them. The ledger ends where the money leaves the platform's balance, so the reconciliation does not compare these payouts: the daily look takes over their state from the provider instead. What the provider asks for a payout comes as a fee in the platform's statement, `provider_fee`, and the platform bears it.

**A payment to a project** has no payee. Each member's part and the fund lie in the account of the person they were sent to, beside what that person got otherwise, and leave with it by the same rules. So the step looks for transfers to a payee, not for payments to them. On the 75th day a dispute takes back only what lies in the account the step looks at: the part of somebody whose bank has it already stays where it is until the dispute is decided.

**A payout of an organisation** follows the same rules. When the bank returns one, each owner is told by `organisation_payout_failed`, since they can correct the bank account.

### A new bank account

The bank account stands at the provider, and whoever gets into the recipient's login there can name their own. So each look compares the id of the bank account with the one the hub knows, right after it read the account and before anything else. One that is new starts a wait of 14 days, in which nothing leaves:

- **It goes before every other rule,** also before the 75th day, and before the last payout of an account that ends. The payout names the bank account it was decided for, so one that changes a second before the call gets nothing.
- **It is the default one for euros,** the only currency the hub pays out. A bank account in another currency starts no wait and tells nobody, and an account with none in euros waits as `account`.
- **It starts when the hub finds the bank account,** not when somebody set it. An event of the provider that got lost costs no safety: no payout leaves before a look, and the look finds it. `bank` in the answer of `GET /payments/payouts` has both times, and they are the ones of the mail and of the page.
- **The first bank account waits too.** Otherwise a thief who sets up receiving first gets the money. An honest person loses at most a week by it, since the first money rests seven days anyway.
- **A corrected mistake waits again,** and so does the bank account that was there before. The hub cannot tell the owner who takes it back from a thief whose account was there first. An owner who takes it back loses 14 days and no money. The app says it before it leads to the provider.
- **Who hears of it:** every device of the recipient, or of each owner of an organisation, by a push and in the list of notifications, and each of them by mail who has an address here. No device is left out, because the one in use can be the thief's. The event is `payments.payout_bank_changed`, written in the transaction that stores the bank account.
- **An account that is deleted meanwhile** leaves its row here, so its money waits until the 14 days are over and then goes to that bank account. Rejected: giving it back, which takes the money from an honest person who leaves. The person has no app left, so the mail about the bank account and the one about the deletion say whom to write to. A bank account that changes after the deletion waits the same, and nobody can be told.

**How staff keep such money.** `suspend_transfers` holds it, also for a deleted account, until the 87th day after the payment, 12 days longer than money waits otherwise. Staff see the payment from the 80th day on and decide by the 87th: refund it or let it go. A pause of the account's payouts in the provider's dashboard would have no end. By Stripe's pages it stops payouts that the platform starts, and the hub should then read `account`. That was not tried, and only a live account can show it. If nobody decides, everything in the account leaves for the bank on the 87th day, newer payments too, because the provider wants the money gone within 90 days. Three days stay for a worker that stands still. [deploy.md](../../../docs/deploy.md#when-somebody-writes-about-a-bank-account-they-did-not-set) has the steps. Rejected: a hold until the 75th day like every other wait, which holds nothing of money whose 14 days end later, and leaves staff with the provider's dashboard, which our staff log does not see; and one without an end, which keeps money past the 90 days once somebody forgets it.

**Known limits.** A bank account that changes after the 76th day keeps money past the provider's 90 days. Staff see it from the 80th day on. And the wait holds only while recipients cannot pay out by themselves, which are [two switches at the provider](../../ws-stripe/README.md#what-the-operator-sets-at-stripe).

Rejected, all for the owner to change: a signature of the person instead, because the provider has a login of its own that asks nobody here; both, which guards the smaller of two doors twice; and seven days, because everything else that a thief can begin waits 14, for whoever is away for two weeks.

## What staff do

Staff who hold `enter_costs`, which is the role finance, sign requests to the three routes under `/payments/cases`, see `docs/protocol/staff.md`. The section Payments of the admin app uses them, and has a sentence for each reason and action below. An answer names neither the giver nor the recipient.

`GET /payments/cases` lists what the hub cannot decide: a payment with a reason of `apply`, a `failed` intent (`transfer_refused`), a reversal refused for 90 days (`reversal_refused`), money the payee has not received 60 days after the charge, which the hub does not refund by itself because somebody has another part of the payment, because the charge has too little left for it or because staff chose to send it after a refused refund (`waits_for_payee`), and money still in a recipient's account at the provider 80 days after the payment, or 87 days for a part of a collaboration (`waits_for_payout`).

A reason of `apply` stays until staff close the case, because a later read does not show whether a person dealt with it. `refund_owed`, `refund_failed` and `refund_refused` go by themselves, in the transaction that enters the refund or stores what staff chose instead. Rejected: to leave them until somebody closes the case, because whoever reads one later pays the supporter again. The codes of `apply`:

| Reason | What happened |
|---|---|
| `refund_owed` | A refund failed, and the supporter has nothing |
| `refund_failed` | A refund failed before it took money. The money is held |
| `refund_refused` | The provider refused the refund the hub asked for. Money that is still here is held, also money that comes back later, and then the payment is listed again |
| `refund_in_part` | Somebody refunded a part at the provider. The money is held |
| `refund_beside_dispute` | Refunds and disputes of one payment do not add up |
| `lost_dispute` | A lost dispute took an amount the hub cannot place, or took some of the money of a part that is over: the hub refunds only a whole charge, so staff refund the rest at the provider. The money is held |
| `dispute_currency`, `dispute_status`, `dispute_amount`, `won_nothing` | The hub cannot read the dispute |
| `charge_amount`, `second_charge`, `fee_amount` | The charge does not fit the payment |
| `unknown_transfer`, `unknown_reversal`, `second_part_refused` | A transfer or a reversal the hub did not ask for, or cannot enter |

`GET /payments/cases/{id}` answers for any payment, so staff can also refund one that no reason names. `recipient_deleted` says that the recipient deleted their account, so what staff send goes to the account at the provider that was theirs. `to_project` says that the payment is to a project, whose money the two actions about holding back are then about. `supporter` is the `state` that the supporter reads, and `null` until the hub entered the money. Its `possible` lists the actions that work now:

| Action | Possible | Does |
|---|---|---|
| `refund` | While nothing gave the charge back or is about to, and no dispute has the money | Sets `give_back`. The worker refunds, and takes back a transfer that left |
| `settle_refund` | While the payment owes its supporter a failed refund and no other refund is under way | Enters `refund_settled`. Do it before paying in another way: a dispute can give the supporter the money in between, and then it is refused |
| `send_transfer` | For a `failed` intent, and for money whose refund the provider refused, but not while it waits for a part | Makes it `scheduled`, which begins a new attempt. After a refused refund the payee gets the money, also one whose account was deleted, and the hub asks for no refund by itself any more |
| `reverse_transfer` | For a reversal refused for 90 days | Lets the worker ask for 90 days more |
| `suspend_transfers`, `resume_transfers` | For a payment that is not to the platform | Holds back every transfer to the recipient, whichever payment it is of, and lets it go on. For one to a project see "A project". Meanwhile nobody can support them, and money not sent 60 days after its charge goes back. What the recipient has in their account at the provider already stays there until the 87th day after its payment. A call that already began is not stopped |
| `close_case` | For a reason of `apply` or a reversal refused for 90 days, but not while the supporter is owed a failed refund or the money of a refused or failed one is held | Clears it. Money that is held stays held. The payee keeps what the hub asked back, and the hub asks again only if more has to go back, or if they got to keep it by a late win and a later dispute takes it |

An action needs a reason of 1 to 500 characters, and an `id` the client made. The hub checks and stores it under the payment's lock, with its entry in the staff log in the same transaction, and calls the provider only afterwards. So of two members who decide at once, the second gets `action_not_possible`, and a repeat with the same `id` answers the payment and does nothing. `actions` lists what staff did about the payment, and also each time they held back or let go the money of its recipient by another payment, so whoever ends a hold can read why it began. The staff log holds no text, so the reason is here, in `payments.staff_actions`, and stays after a deletion: it must name nobody.

## What an accountant gets

`GET /payments/books/{month}` answers what the ledger holds of a month, for staff with `enter_costs`. The section Payments of the admin app saves it as two tables (CSV): `accounts` and `commission`. An entry counts in the month in which the hub entered it, in UTC, as in the yearly summary.

- **`accounts`** has each account of the ledger with its balance before the month, the debits and credits of each kind of entry, and its balance after. A balance is the debits less the credits. All `payable` accounts are one, and so are all `fund` and all `split` accounts, so the table names nobody.
- **`commission`** has what the platform kept and gave back for the recipients of each country, by the country that they stated. Its sum is what moved on `commission_earned`. Payments to projects are one row without a country. Rejected: to divide their commission among the countries of the members, before a tax adviser says whose purchase it is.

**A month can be read from the second day after it**, as on the cost page, and never changes: entries stay, and the country of a recipient is fixed, also after their account is deleted. Before that the answer is `month_not_over`. Rejected: the running month, of which two files could say different things.

**A read adds up only what is new since the last month end it knows.** `payments.month_ends` keeps the balance of each account at the ends of the months that somebody read. The first read of a month adds the entries since the nearest end before it, and a later one only those of the month. An entry that comes in late, with a time before an end that is kept, takes away that end and those after it in the same transaction, if the end is stored by then. The trigger does not see an end that a read stores while the entry is not committed yet. The day that a month waits before it can be read covers that: a step would have to run for longer than that day. Rejected: a lock on `entries` while an end is stored, which would hold every payment back behind one slow transaction. Rejected too: adding up the whole ledger for each read, which takes longer every month.

**Each read writes `books_read`** with the month to the staff log and fails without it, because a country with a single recipient shows what they got. Rejected: to hold such a country back, as the cost page does, since a tax return needs every sum.

**The app writes the tables**, in the language and with the decimal comma of whoever saves them. Rejected: files from the hub, which would then hold these words too.

## The refunds the hub asks for

`give_back` of a payment says that the hub has to ask for a refund. Whoever sets it holds the payment's lock, and a `scheduled` intent becomes `held` in the same transaction, so no transfer leaves. The worker then looks in the provider's list for a refund the hub does not know, and asks for one only if there is none. The first new refund the hub sees ends the request, in the transaction that enters it, wherever it hears of it. So no crash, repeat or order of events leads to two.

A refund takes the whole charge, so the hub starts none by itself while the payee has a part. A refund goes out when staff ask for one, for a charge that lands after an account of it was deleted, for money that was not due when its payee's account was deleted, and for money its payee could not receive for 60 days. "A part of a collaboration" has the times of its own.

When the provider refuses, the money is held and staff are told: they ask again, or let the payee have it. A new request goes out a day after the last one, because the provider would repeat its refusal under the key of that day. Rejected: asking each day, which has no end when a dispute took a part of the charge.

**Both sides are told** once the ledger has the refund or the lost dispute: `payments.support_went_back` goes to the giver, to the recipient, to each member with a part of a project's payment, and to whom its fund was paid or, before that, to the project's owner. The notifications module hears it. The event names the payment and no reason, because a reason can tell of the other person, and an account that was deleted hears nothing. The lists say why, as far as they may. A refund that fails afterwards takes nothing back: staff then pay the giver in another way. Rejected: telling them when the hub decides on a refund, which the provider can refuse; and telling the recipient the reason, or only when there is one to tell, which says something of an `unnamed` giver.

## The platform's share

Once a month, on the first day in UTC or as soon as a worker runs after it, the hub pays the platform's share to the platform's bank. The amount is the smaller of two numbers, less `platform_reserve`:

- What the ledger says is the platform's: commission and support to it, less fees and losses, less what its bank has already, plus what its bank put in or paid to a supporter.
- The available balance at the provider, less everything the ledger owes others. Every account that is not the platform's own counts as owed, and so does what the platform has of a payment whose refund is asked for, was refused, is under way or failed with nothing given back. A payment whose payee has too much takes nothing off what another payee is owed. What a dispute took of a project's payment is off what its recipients are owed, as for a person.

The first number keeps out money the hub does not know yet. The second keeps out money that is pending, or that a dispute took before the hub heard of it, so no payout uses what belongs to a payee or a supporter.

**One payout a month.** The ledger says whether the month has one, whoever made it. A payout counts for the month in which the hub enters it, so one of January that the hub finds in February takes February's turn. Each step first enters the payouts the provider lists and the ledger lacks, so a lost answer is found. The call goes out under the month's key, so two workers make one payout even if the first outlives its claim. After a refusal the worker asks again a day and five minutes later, when the provider has forgotten the key. Right before the call it looks whether the turn is still its own, so a process that slept before that look pays nothing. One that sleeps for a day between the look and the call could still pay a second time. If there is nothing to pay, the turn is over until the next month. A payout the bank returns goes out again with the next month's, and the operator hears of the return.

## The reconciliation

Every hour a step compares the ledger with the provider:

1. It writes down each movement of the platform's balance that the provider lists since the last look, with a day of overlap, in `payments.movements`. It enters fees, negative balances and top-ups.
2. The view `payments.differences` adds up both sides for each object of the provider: a charge, a refund, a transfer, a reversal, a dispute, a payout. It shows every object at which they differ, whichever side lacks it.
3. The step reads again each charge, refund, dispute and payout that differs, and each pending refund, open dispute, inquiry and checkout past its time, and applies it as the webhook does. It stops reading at the first call without an answer, so that the transfers do not wait, and the next look reads in another order. The transfer worker looks for the transfers of `sent` intents itself.
4. It applies the refunds and disputes the provider lists since the last look, since one that moved no money yet is in no movement.

A read that changes nothing does not reopen a case that staff closed.

It repairs nothing else. What still differs after an hour is a line of the view `payments.faults`, with the object and the amount. The view has a line for two more faults:

- **The balance is too low for what others are owed.** Either the whole balance is below all that is owed, or the available one is below what has been owed for seven days, since the money of a newer charge can be pending. Two looks in a row must see it, because a transfer whose answer got lost is still owed. The amount is rounded up to whole 100 euros and stays until the shortage is over or grows beyond it, so the operator is not told of each small change.
- **The bank returned a payout of the platform's share.** The line stays until the next payout leaves.

The step stores the lines, because the view adds up the whole ledger. `deploy/watch.sh` posts each line once when it begins and once when it is over, and says when the last look is more than a day old. [What to do then](../../../docs/deploy.md#when-the-payments-do-not-add-up) is in the operator's guide. A line names an object of the provider and an amount, and no account of the hub.

## Use

| Function | Does |
|---|---|
| `open_payment` | Stores a payment under the id the client made, before its checkout exists. The id is the `transfer_group` of the checkout. A repeat changes nothing, and an id that stands for another payment answers `false` |
| `apply` | Brings one payment to what the provider says of its charge, its transfer, a refund or a dispute, or to a reversal the provider refused |
| `needs_staff` | The 100 oldest payments staff must look at, each with a reason |
| `transfer_step` | One step of the transfer worker |
| `monthly_step` | Looks at one monthly support or partnership: enters its month, ends it or asks for the next month |
| `move_part` | Says that a part is live, done or goes back, see "A part of a collaboration" |
| `part_step` | Gives the money of one part back if its time is over |
| `refund_step` | One refund the hub has to ask for |
| `closing_step` | One step that closes a payment of a deleted or closed account |
| `share_step` | Pays the platform's share if the month's turn has come |
| `payout_step` | Looks at the account of one recipient, and pays it out if its time has come |
| `reconcile_step` | Compares the ledger with the provider if an hour has passed |
| `apply_platform_payout` | Enters a payout of the platform's own balance, and its return when it failed |
| `apply_balance_transaction` | Enters a movement that names no other object: a `provider_fee`, a `negative_balance` or a `top_up` |

`LedgerTotals` implements `ws_core::PaymentCosts`, see "What the public may know of the ledger".

The caller keeps to this:

- **Read first, then apply.** Read the object from the provider outside any transaction, and pass it. `apply` runs its own short transaction, so none is open during a call to the provider.
- **Pass the event's id** when an event led to the read. The hub stores it with the entries, and a second delivery answers `Repeated`. The event of a charge for no payment of the hub is not stored: staff hear of it at each delivery.
- **`Waits`** means the hub has no entered charge for the object yet. Nothing is stored, so the same event counts when it comes again. Let the provider repeat it.
- **`Applied`** says why staff must look at the payment, if they must. The transfers that have to go back are marked in the same transaction, and the worker reverses them.
- **A transfer carries its intent's id** in its metadata, under `INTENT_METADATA`.
- **Whoever changes an intent or a payment outside this crate's functions holds the lock** of the payment's row in `payments.payments`.

The caller of `open_payment` checks the amount, the minimum of 2.00 euros included, and that the recipient's account is active.

## Why any order works

`apply` locks the payment, loads all its entries, refunds, disputes and intents, adds what the object asks for and the ledger lacks, and commits.

An older read that arrives after a newer one does no harm. What moved money stays true, so an older read only shows fewer movements, whose entries exist. Everything else a refund or a dispute asks for follows from the furthest stage it was seen in, which only moves forward: pending, taken, failed for a refund; inquiry, inquiry closed, open, lost, won for a dispute.

A dispute counts as won once its money is back, not when its status says so.

## What the public may know of the ledger

`LedgerTotals` answers three totals of a period: the charges with their commission, the support to the platform, and what the platform bore. An entry counts on the UTC day it was entered. So a refund, a dispute or a late win counts when it happens, and the total of a past month never changes.

A total is held back unless nothing moved, or at least ten parts make it up and none is more than half of it. A part is all that one recipient got, for the charges, where a project is one recipient, and for the other two one payment, or all that one person gave to the platform, so ten gifts of theirs do not pass as ten people's. It stays one after they delete their account: their random id stays. Parts that take money back count by their size.

## Accounts and deletion

`payments.payees` maps an account to a random id and to its connected account, if it has one. It has a row for everybody who gave, set up to receive or has a share of a project's money. The row of an organisation also names the owner who made its statement. No other row names an account: `payments.support` and `payments.parts` name a giver by that id.

**The export** has the section `payments` with one record of kind `recipient` for a person who made the statement: `stated_at`, `words`, `country`, `connected_account`, `state`, `total_public`, `supporters_shown` and `goals`, each with its `id`, `amount`, `set_at` and `ended_at`. The words of the open goal are in the record of the profile or the page, and those of an ended one are not kept. One of kind `project_goal` follows for each goal that the account set for a project: `project`, `id`, `amount` and `set_at`. It does not say when the goal ended, because the project can be another's by then. It leaves out the random id and the hub's bookkeeping of its calls. One of kind `organisation_statement` follows for each organisation for which the person made the statement: `organisation`, `stated_at`, `words` and `country`. One of kind `project_share` follows for each share the person had in the split of a project, also in one that no longer holds: `project`, `share`, the sum `of` all shares, `accepted_at`, or `null` while it waited, `since`, and `until`, which is `null` for the share they have now. Then come the support payments, amounts in cents:

- `support_given`, for each payment the person asked for: `payment`, as `GET /payments/support` answers it, `currency` and `words`.
- `support_monthly`, for each support they give each month: what `GET /payments/monthly` answers.
- `part_payment`, for each payment for a part that they deliver: what `GET /payments/parts` answers, without `work`: the section `collaborations` has the terms. The export of an organisation also has those it pays for.
- `received_year`, for each year in which something moved: what `GET /payments/received/years` answers.
- `support_received`, for each payment that was paid to them or of which they have a part or were paid the fund: `payment`, as `GET /payments/received` answers it, and `currency`. The fund of a project they own is left out until it is sent, since it is for whoever owns the project then.

A record of kind `payout` for each payout comes before them, as `GET /payments/payouts` answers it.

**A deletion** takes the account off its row and keeps the rest: the random id, the connected account, its state, the statement and the country. It ends the open goal, whose words go with the profile or the page, and forgets who set the goal of a project. What stays names nobody at the hub; the provider knows who the connected account belongs to. The hub closes nothing there. A transfer that was due before the deletion is still sent, also when a dispute held it back or it has to be made a second time. One that was not due is refunded, on the day it would have been sent. `sent` and `failed` ones run their course.

The row stays because two answers are open, neither of which it could give once it was gone:

- The lawyer's question 9 and the tax adviser's question 2: how long the statement and the country are kept, and the ledger. Until then nothing removes an entry, so the yearly sums could still be worked out for the random id. Nobody can read them any more: the person takes them along in the file of each year or in the export before the deletion.
- What becomes of the connected account. The hub alone starts its payouts, so money on it needs the id. The trait has no call that closes an account.

The answers come after build step 15, which has the export and the deletion.

**The open sessions** of the account end at the provider, those for parts included, both those it gave in and those it would have received from. The deletion marks its payments that are neither paid nor ended, in the statement that takes the account off its row, and the worker closes them: it ends the session, or finds that the giver paid. A payment without a session is looked at again until its end, since a request may still store one. Rejected: calling the provider in the handler of the deletion, where the name would stay for as long as the provider is down.

**A charge that lands afterwards goes back.** A charge the hub first sees when an account of the payment is deleted is marked `give_back`, its intent is `held`, and the worker refunds it. That includes one paid just before the deletion whose event came after, since the hub cannot tell the two apart.

## Closed accounts

While a moderator's decision closes an account, nobody can support it: a request gets `cannot_receive`, also a repeat for an open session, and the open sessions in which it would receive end at the provider. The worker ends them once the module has heard `moderation.account_suspended`. A payment that was made stays, also one made just before its session ended, and its transfer runs its course.

A reversal needs no step here: the next request finds the account open. A session that ended stays ended, and the giver starts a new payment.

- **What the account gives each month ends** with the same event, also a first session that is still open, because nobody can stop a support from a closed account. The giver is told, a charge that comes later goes back, and a reversal does not begin it again. Rejected: waiting for the last days before the charge, within which the closing can come too late. Rejected: letting a closed account stop it, a right of its own for what the closing can do.
- **Of single payments only what the account would receive ends.** A session its owner opened to support someone else once runs out by itself, 35 minutes after it began. Rejected: ending it too, which takes from another person.
- **A charge that lands late stays.** Rejected: giving it back, as after a deletion, which a reversal could not undo.

## Decisions

| Decision | Chosen | Rejected |
|---|---|---|
| What a refund or dispute did so far | Read from the ledger's entries, plus the stage of each refund and dispute | Flags on the payment, which could disagree with the entries |
| Rules and tables | The rules work on a payment loaded whole, without a database or a clock | Rules in SQL, one statement per case, where no single place shows what a payment adds up to |
| Who at the platform learns who supports it | Nobody from the hub: the request has to say `unnamed`, and no list shows such payments. Whoever may open the platform's account at the provider sees there who paid, and the form says so | The giver's choice, as for a recipient: it would name givers to the people who also moderate them. A list for staff who hold `finance`: the same people, and nothing they do needs it |
| Which paid work is open | None. `PaidWorkOpen` opens parts and partnerships together, and has to be in the state of the hub and of the worker | A name in `PaymentService::also`, which the collaborations module could not read |
| Which support is open | One gift to a person with the provider, and organisations, projects, monthly support, goals and the platform itself each only when `PaymentService::also` names it. A closed kind does not begin: nobody sets an organisation up unless paid work is open (see "An organisation that only pays"), reads or declares a split, begins to give each month or gives to the platform (`payments_off`), an organisation that is set up and a project count as recipients that cannot receive (`can_receive` is false), the worker lets each monthly support end as `not_renewed` before its next charge, and nobody sets a goal or sees one of somebody else. Money that came in before is paid out, given back and read as ever | The provider alone, which would open all of it on the day of the first gift, before the answers that decision 0006 waits for. A switch for each route, since a closed one could then strand money that is already here |
| A hub without a provider | The route exists and answers `payments_off`, as the media routes do without hosted storage. The API document is the same for every hub | A route that exists only with a provider, which the document could not describe |
| The provider in the `AppState` | A `PaymentService` extension, a type no other module can name, which holds the provider and the rate together | An accessor of `AppState` that every module can call, with a test that forbids it |
| A charge without its fee | The provider repeats the event until the fee is there | A job of its own that reads the charge again, which the reconciliation does anyway |
| An event about several transfers | Each is applied, and the event's id is not stored | Storing the id with the first, which would keep a repeat from the others after a crash |
| Whether a payee can receive | The person reads the stored state. The worker reads the provider again before each first call | The stored state for both: an event can be late, and then money leaves for an account that cannot take it. The provider for both: each look at the page would be a call |
| Whether a recipient can receive, when somebody gives | The stored state, read under the lock that stores the payment. The money of one who was disabled a moment ago waits as `scheduled` | A read at the provider for each request: one more call, whose answer can be outdated a moment later all the same |
| What a repeat answers | What the provider says of the stored session now | The stored address, which leads a person who has paid to a dead page |
| The records of support | A table beside `payments.payments`, one row for each | More columns there, empty for every other kind of payment |
| The row of a deleted account | Kept without the account | Removed: the hub could not name the connected account, neither to pay out what is on it nor to close it |
| Money that was not due when its payee's account was deleted | Refunded when it would have been sent | Paid to the last known account: the person who left no longer hears of it. Refunded in the handler of the deletion: the giver has it some days earlier, for a second path to the same end |
| Money its payee cannot receive | Refunded 60 days after the charge | Each case to staff by day 90, when the provider wants the money paid out |
| Finding an account whose answer got lost | A `reference` and a list in the trait | The idempotency key alone, which the provider forgets after 24 hours and which can hold an error of a call that worked |
| Where the provider sends the browser | One page for everybody, from the hub's settings | An address the client sends, which could lead a person anywhere |
| An outdated statement in a repeat | Refused with `words_outdated` | Stored as the current one, which the person did not read |
| A list and the export | One view of a payment for both | A shape of the export's own, which can say something else than the screen |
| Why money went back | A column with one of three words, beside the ledger | The reason staff wrote, which can hold what the supporter must not read |
| The time | The database's clock, one for every process | Each process's own, so that a worker whose clock is ahead would think an hour had passed |
| An object before its charge | Refused with `Waits`, and its event is not stored | A table of objects that wait, a second queue beside the provider's repeats |
| Two disputes on one charge | The payee bears one, whichever is still out: the win of one goes to the losses while another is out | The payee bears the first the hub saw: when the win of the first arrives after the second dispute, a loss of the second would never reach the payee |
| A refund that fails after staff refunded again | The supporter is owed nothing while the other refund has their money: the failure goes to the losses | Owing each failed refund, which counts the debt twice when the hub hears of the two out of order |
| A refund beside an open dispute | It debits the losses and still gives the charge back, so a later win goes to the losses too | Waiting for the dispute's end, while the balance has moved already |
| A reversal refused again after a late win undid the first refusal | The undo is undone | A second `reversal_failed`, which the unique index keeps out |
| A transfer of a cancelled intent, seen after a late win | The payee keeps it, and the new intent is cancelled unless the worker has sent it | Reversing it and paying again, while the provider refuses a second transfer above the charge. If the second one goes through all the same, that one is reversed |
| A new intent after a late win | Due at once | Another seven days, which the payee has waited already |
| A refund after the month of its charge | Counts in its own month | Correcting the month of the charge: a public number would change, and the change would show one person's payment |
| A total that could name one person | Held back by the number of its parts and by the largest | The number alone: one large gift among nine small ones shows as nearly the whole total. Rounding: a reader still learns about how much |
| Volume at a rate of zero | Charges count whatever their commission was | Charges with a commission only: a quarter at zero would have no volume, and the next rate would be the ceiling |
| An intent after a lost dispute below the charge | Cancelled, and a new one over what is left | Another amount in the same intent: a transfer of the old amount can turn up, and would then fit no intent |
| The next month of a support | The hub asks for each one, so while it is away at most one more is charged. The first page sets no end, so the hub sets it when it first reads the paid session. A hub that cannot do that has a support without an end | A subscription that runs until it is cancelled, which goes on charging for as long as the hub is away |
| What a month is in the ledger | A payment like the first, with a copy of its terms | Several charges on one payment, for which the ledger's rules, the refunds and the reconciliation would each need a second case |
| Where a partnership repeats | In `payments.monthly`, with its months in `payments.parts` | In `payments.support`, whose lists, caps, goals and export are about gifts |
| New terms for a monthly support | It ends unless the giver agrees before the next charge | Going on under the old terms, which the operator does not serve any more; taking silence for a yes |
| A month charged after the giver stopped | Goes back, by the provider's time of the charge | Kept because the hub had asked for it |
| Stopping while the provider is away | Stored and answered with `ending` | An error, after which the person has to come back |
| How a request to stop is limited | As a read, so a person can stop all their supports at once, also with a suspended account | As a payment, which a person who gives to many would run into |
| A split that changes | A new row with the time it holds from | One row that changes, and a copy when the charge is entered: a charge whose event is late would take the split of a later day |
| Which split a charge takes | By the provider's time of the charge | By the time the hub enters it. The hub's clock and the provider's can differ by seconds, which decides only about a change in those seconds |
| A split that is declared again | Keeps the agreement of each member whose part of the whole is the same | Asking everybody again, which gives the fund their money until they answer. Keeping each share by its number, whose part another member's share makes smaller |
| The clearing account | Named by the payment | Named by the charge, which is the same thing under a name that is no UUID |
| When a payment counts for a goal | Once it is transferred | At the charge: the bar would fall with each refund in the first week, and would show the moment somebody gave |
| How closely others read the bar and the total | Steps, as of the last midnight | The exact sums, live, which show each single gift. Nothing until ten people gave, as in `LedgerTotals`: a small goal would look empty for months |
| The smallest goal | 100 euros, so a step is at least 10 | Any amount: a step of a small goal says closely what one person gave |
| Where the words of a goal live | A field of the profile or the page, with its reports, removals, complaints and deletion | A kind of content of its own, which needs each of those a second time |
| A monthly support whose goal ended | Goes on without a goal, and its giver reads so | Ending it: the giver chose to support the person, and would have to begin again |
| Who acts on payments | Staff with `enter_costs`, which only the role finance holds beside the owner | A permission of its own, which no role would hold without the other |
| Money staff hold back | A mark on the payee or the project, read under the payment's lock before each attempt | Setting their intents to `held`, which the rules would schedule again, and which misses the next payment |
| The sums of a year | Added up from the ledger at each request | A table of sums for each recipient and year, a second place that can differ from the ledger |
| When money that goes back counts | In the month in which it goes back | In the month of its payment, which changes a year that a person has already declared |
| A reversal without a refund | Not offered: the payee is owed the money, so the ledger would send it again | An action that takes a transfer back and leaves the debt |
| When the platform's share is paid | On the first turn of a month, or not that month | On the first day the share is above zero: a few cents would use up the month |
| What keeps a balance from its bank | Decided anew at each look, from the provider's balance and the payments | A second book of what is in the account, which can say something else than the provider |
| Money disputed on its 75th day | Reversed, and sent again if the recipient is right | Left there past the provider's 90 days. Paid out, so that nothing is left to take it from |
| A bank that returned a payout | The hub waits until the account names another one | The next day again: the bank returns it again, and each payout costs a fee |
| A top-up from the platform's bank | Counts as the platform's, so what is not needed goes back with a later payout | Leaving it on the balance for good, which needs a second amount beside the reserve |
| What the provider says moved the balance | Stored line by line, so an object that moved twice, months apart, is compared as a whole | Asking again for each object of the ledger, or comparing only the window of the last look, which misses an entry the provider does not have |
| Who hears of a difference | The operator, through the alerts of `deploy/watch.sh` | A route for staff: no screen would show it, and no action of staff can settle it |
| A difference nobody can explain | It stays, and is told once | An entry that makes the sums fit, which hides the fault |
| Unclear cases | The money waits as `held` and staff are told: a dispute below the charge beside a refund or another dispute, a dispute in another currency, a status the hub does not know, a refund of a part of the charge, a refund that failed before it took money | A guess that moves money |
