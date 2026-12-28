# 0011: Collaborations, partnerships and the directory

Status: proposed, 2026-12-23. Step 1 is built, in the [collaborations module](../../crates/modules/collaborations/README.md), and so are step 4, the [collaborations protocol](../protocol/collaborations.md) with its test vectors and the client core, and step 5, the versions of the terms and their signatures in the hub and the project that they create. Step 2 is built too, the reports in the hub and in both apps, and requests to and of organisations in the hub and in the phone app. So are steps 7 to 9, posts and stories as parts, with their drafts and approvals, in the hub and in the phone app, step 20, the report of a missing label and the platform's mark, step 22, the figures in a request, and steps 11 and 12, the directory in the hub and in the phone app. Step 10, the shared figures of posts and stories, is built in the protocol, the client core, the hub and the phone app. Step 14 is built too, the money of a part from its price in the signed terms to its release or return, and the project that its first paid part takes public. Steps 15, 18 and 19, partnerships included, and step 21 are built. So is step 16, the objections in the hub, the phone app has the texts of both sides and what became of them, and the admin app has the page on which staff decide. Work with a price stays closed until the operator sets `WS_OPEN_PAID_WORK`. No build of the phone app offers requests before the owner of the platform decides so. It details steps 23, 24 and 26 of [decision 0006](0006-money.md) and "Requests and collaborations", "Partnerships" and "Counts" in [the plan](../PLAN.md). Applies to a new module `crates/modules/collaborations`, to the payments, projects, posts, stories, social, moderation and messaging modules, and to the app.

Marks: **[code]** read in this repository on 2026-12-23, **[?]** not checked. Everything else is a decision or follows from the plan and 0006. This is not legal advice.

## Decision

A request leads to terms, both sides sign the terms, and the second signature creates the project. The terms list up to ten parts. A part is one post or one story with its own day and, if it is paid, its own price.

**Each paid part is one payment.** Its money goes out whole or goes back whole. So nothing has to be divided, which 0006 rules out, and a long collaboration stays inside the 90 days for which Stripe lets us keep a charge.

The other side approves a draft by its id. The hub lets exactly that draft go live. Seven days later the money leaves. Staff decide only when the side that paid objects.

Collaborations without a price need nothing from the lawyer and open first. Everything with a price stays behind a switch.

## 1. Who owns what

| State | Owner |
|---|---|
| Requests, terms, signatures, parts, drafts, partnerships, entries in the directory | `collaborations`, a new module and schema |
| Charges, transfers, refunds, the monthly subscription | `payments`, which learns only a payment's payer, recipient, amount and commission, which part it is for, and when it may leave |
| The project, its members, whether it is public | `projects` |
| The post or story that went live, and its views | `posts`, `stories` |
| Followers | `social` |
| The thread | `messaging` and the devices |

They meet through traits in `ws-core`, as today. Rejected: all of it in `payments`, as 0006 says. Requests and work without a price must run on a hub without a payment provider, and the module that keeps the ledger should not grow by drafts and briefs.

**Who acts.** A person for themselves. For an organisation its admins and owners send, answer, negotiate, submit and approve, as the plan gives admins the requests. Only an owner signs terms with a price or pays, since money belongs to owners. A device that is new to its account signs no such terms for an organisation, the rule of its onboarding.

## 2. Requests

**Who may send.** Each person and each organisation chooses one: everyone, verified organisations, accounts they follow, or nobody. It starts at "verified organisations", which have shown a legal notice (question 1 for the owner). A refusal is always `not_reachable`: the setting, a block in either direction, and an account that is closed or unknown answer alike. The page of an account offers the button only if the reader may send.

**What it holds.** A title of up to 100 characters, a brief of up to 2000, whether it is a collaboration or a partnership, and which side would pay, if any. A sender can attach figures: their follower count and the counts of up to three of their own posts, as they are at that moment. The hub writes them, not the sender, and they go with the request. For the posts they are likes and views. Whoever takes a request back takes them back too. A declined request keeps them in the lists of both sides, as it keeps its words. An expired one leaves both lists, so nobody reads them but its sender, in the export. In both cases they go with the request, 184 days after its end. While a moderator's removal stands nobody reads them.

| State | How it gets there | What follows |
|---|---|---|
| `open` | Sent | The other side is notified once |
| `accepted` | The other side takes it | Terms can be written |
| `declined` | The other side declines | The sender reads that, without a reason. No new request from them to this account for 30 days |
| `withdrawn` | The sender takes it back | It leaves both lists. Whoever was asked finds it under "Requests that ended" |
| `expired` | 30 days without an answer | The same |

**Limits.** One open request between the same two sides, 20 open ones that a side has sent, 10 new ones a day. Whoever takes a request back asks the same side again after 7 days. An organisation counts as one side, whoever acts.

**The brief** is plain text on the hub, and the form says so. Rejected: the brief as the first message of an encrypted thread. An admin who joins later could not read it, and a recipient without a device that takes messages could not get it.

### Reports

The hub took the settings "everyone" and "accounts they follow" only once reports were built, so that nobody receives what they cannot report. The first four points are for the owner to confirm, questions 10 to 13.

**A. What a removal does.** The hub holds the words, so the outcome is `removed`, as for a post.

- An open request ends: it leaves every list, and nobody can accept it.
- Of an accepted one the title and the brief go, and neither side writes or signs any more.
- What both signed stays readable for both, whole and with both signatures, also if it holds the very words the case was about. Beside it stands one sentence that a decision ended the writing, the same for both sides. It does not say who reported. Each side's export has the signed bytes too. The project they have stays, and has its own report.
- A reversal brings all of it back, an open request only while its 30 days run.
- It counts as a removal when a later decision asks for earlier ones.

Rejected: hiding only the words, because a person could still accept what they cannot read. Rejected: hiding terms that both signed, because each side needs them to prove what was agreed, and a sentence in their place proves nothing.

**B. What a report is about.** One report covers everything the other side wrote in the request: the title and the brief, if that side sent it, and the texts and the note of the newest terms it wrote. So the sender can report whoever was asked, too. The case keeps a copy from the moment of the first report, because the other side can write a new version a second later. A moderator reads the copy, and beside it whether a newer version exists. A report of changed words opens a case of its own, as for a profile. Rejected: the request alone, with a block as the way out of bad terms. A block ends the writing, but no moderator would ever read it.

**C. A request that is over can still be reported.** "Requests that ended", behind a button below "Requests to you", holds for 60 days from its sending what was taken back or expired, only to read and to report. An open one behind a block stands there too, so somebody can block first and report then. The list gives no reason and no time for the end, and counts from the sending, so nobody can tell a block by the other side from a request that was taken back. Rejected: showing them in the normal list, against the table above.

**D. The sender can tell who reported.** A request has one recipient, and the statement of reasons has to name the content. The form says so before the report is sent. Rejected: a statement without the content, which nobody can contest.

**E. A report answers nothing.** The request stays open, and the person declines it or blocks the account. Rejected: declining at once, which tells the sender within the minute.

**F. Only the two sides report**, with an account, also behind a block. There is no report without an account and no order of an authority, because nobody else can know a request. For an organisation its owners and admins report. The report is the organisation's, as the request is: all of them read what became of it, and it has one complaint. The statement about what it wrote goes to the organisation by the rules of its posts. Rejected: a report of the admin who sends it, which the next one could neither read nor contest. Rejected: a report by link, as for a post. The hub could not tell a side from somebody who guesses ids.

**G. Figures attached to a request come later**, in step 22. The settings do not need them, and they need new questions to the social and the posts module. Rejected: holding back the reports for them.

## 3. The thread

The plan asks for an encrypted thread, an MLS group. The hub tells the people of both sides who belongs to it: each person, and for an organisation its owners, its admins and the members they add. Whoever hides being a member belongs to it only after saying so, because the other side then learns who they are. The device of whoever opens it first after the acceptance creates the group and names the request in the creation, so of two at once one wins. Every device in the group brings in who is on the list and missing.

**Whoever hides the membership and is added gets a notification.** It leads to the page that says what the other side will see, where they say that they take part or do nothing. Only they read it, it does not appear among the notifications of the organisation, and it goes once nothing waits for their word. The other side learns nothing before they say so, also not that somebody was asked. Rejected: the admin tells them and sends the address of the page, as it was. An admin who forgets leaves them outside without knowing. Rejected: a message in the thread or a mark on the request, which the other side reads. Rejected: asking them before an admin may add them, a second question for the same yes.

**Somebody who stops belonging to it**, such as an admin who leaves, is treated as the messaging module treats a deleted account [code]: the hub ends the queues of their devices for this group at once and sends the others a notice, and the next device that is online removes them. Rejected: leaving it to the members to notice.

**The hub reads nothing in it.** Staff who decide about money see it only as far as a side reports messages, by the tag the hub put on each.

**Nothing depends on it.** Every version of the terms can carry a note of up to 500 characters that both sides read, so two sides can negotiate without a device that takes messages.

**How it is built** stands in section 7.9 of [the messaging protocol](../protocol/messaging.md) and in the README of the [collaborations module](../../crates/modules/collaborations/README.md#the-message-thread): who counts, what ends a membership, and why a block between the two sides or a removal of the request silences the thread and ends nothing.

## 4. Terms

| Field | Rule |
|---|---|
| The two sides | Two account ids |
| Title | Up to 60 characters. Becomes the name of the project |
| Owner of the project | One of the two sides. The app proposes the one that delivers |
| Parts | 1 to 10. Each has a kind (post or story), who delivers it, what it shows (up to 500 characters), the last day on which it goes live, and a price or none |
| Payer | One side for all paid parts. It never delivers a paid part |
| Commission | What the platform keeps of each price. The hub writes it: that of the version that holds if it has prices, otherwise its rate of now |
| Days to answer a draft | 3 to 14, by default 7 |
| Rounds of changes | 0 to 5, by default 2 |
| Stays up | How many days a post stays public at least, from its publication, 0 to 365. It says nothing about a story, which ends after 24 hours |
| Figures | Whether the side that delivers shares each part's figures, see section 7 |
| Anything else | Up to 2000 characters, such as whether the payer may use the pictures elsewhere |

**Versions.** Either side writes a new version, and the app shows what changed, which it works out from the bytes of both. A version has a number and never changes. Signing names the version, so nobody signs words that were replaced a moment before: a signature under an old one answers `terms_changed`.

**The signature.** The device key of the person signs the bytes of the version, as a new structure type in `ws-protocol`. For an organisation the statement also names it. Each app verifies the other side's signature against the directory before it shows "signed". Rejected: relying on the signed request. The hub would then be the only witness of what was agreed, and it is not a party.

**The hub writes the bytes.** The app sends the fields. The hub checks them, gives the version its number and encodes it. Both sides read these exact bytes, also the one who wrote them. An app shows the terms from the bytes it signs, never from its own form, so the hub cannot change a word unseen. Rejected: an app that builds the bytes. Every client would need a second encoder for all the fields, and two people who write at once would both take the same number.

**Changing signed terms** takes a new version that both sign. Until then the old one holds. A part that somebody paid or submitted a draft of stays word for word and with its price, or it goes, and does not come back with a price. If a paid one goes, the second signature gives its money back, unless the part is done. The commission stays as long as the terms that hold have a price, since the terms state one for all parts and the paid ones were paid by it. Rejected: the rate of the day in each version, which would state another commission for a paid part than its payment has (question 19 for the owner).

**A price** is in whole euro cents, from 10 to 2000 euros for a part. The payer, the prices and the commission stand in the bytes that both sides sign, and an app that does not know prices refuses the terms ([protocol](../protocol/collaborations.md), section 5.4). Before the signature the app shows them, and what is left of each price for the side that delivers, less the provider's fee. Rejected: the rate on the day of the payment, which nobody signed and which the hub alone would vouch for. If a charge goes back, the provider keeps its fee, about 1.5 percent and 25 cents, and the platform bears it, as for support. The upper limit keeps one failed part at about 30 euros (question 4 for the owner).

## 5. The project

The second signature creates the project in the same transaction, with the owner that the terms name and the other side as an admin. Rejected: at the acceptance of the request, which leaves an empty project behind every negotiation that fails. Rejected for the other side: contributor, the role of whoever posts and runs nothing. Both sides run this work, and the one that pays would then have to ask the other for every invitation. **For the owner to confirm:** an admin also removes members and invitations of the other side's people.

- It is a normal project, so others can be invited, and the limit of 25 projects for an account that creates one does not refuse it. It is among the 25 afterwards. From step 7 on, while a part is open, neither side can leave or be removed, and nobody archives the project.
- Without a price, the owner publishes it or not, with the 7 days of [decision 0007](0007-organisation-voice.md).
- **With a price it goes public in the transaction in which its first paid part goes live.** Both sides agreed to that by their signature, and the terms say it above the button. This is the second of the two ways that 0007 leaves open. Whoever is invited later reads it in the invitation, and so knows that a post they place there goes public too. Members read it on the page of the project, and where they choose it for a post. Whoever joined before there was a price read there that they have 7 days, and gets them, see below. Each member then gets the notification of an announced project. Rejected: announcing it 7 days ahead, which delays every post by a week or shows a project whose post never comes.
- **Members who were there before the first price have 7 days (question 23).** When terms with a price hold for a project that exists already, every member who is not one of the two sides is told at once that it goes public with its first paid part, in 7 days at the earliest, and can take their posts out or leave. A part that goes live before that day takes the project public on that day. The owner cannot call it off, since the two sides signed it. If nobody but the two sides is a member, nobody has to wait. Until that day the project itself takes no paid part, and the refusal says from when on it does: only the members would see it there while the seven days of its money run. It can go live on a profile or an organisation's page at once. Any other project shows a paid part only if it is public, also when its author moves the post there before its seven days are over.
- If a moderator removed the page, the part goes live and the page stays away.
- An archived project stays as it is, since its members were told that it never becomes public. Nobody archives it while a part is open, so this needs a part that was signed later or whose work a block ended.
- It needs `ProjectsOpen`, the switch of step 16 of 0007, and organisations as members, its step 13b. A hub without that switch takes no prices either.

## 6. A part, from the draft to the money

| State | What happened | Who can do what |
|---|---|---|
| `agreed` | The terms are signed | The payer pays a paid part, from 45 days before its last day. The other side sees "not paid yet" and need not begin |
| `ready` | It is paid, or has no price | The delivering side submits a draft |
| `submitted` | A draft waits | The other side approves, or asks for changes with a note |
| `changes` | Changes are asked for | The delivering side submits again. After the last agreed round only "approve" remains, and for a paid part "object" |
| `approved` | This draft may go live | The delivering side presses "Publish" |
| `live` | It is public | The side that paid can object for 7 days |
| `done` | The 7 days passed | The money leaves |
| `objected` | The side that paid objected, with a reason | The other side answers once, within 7 days. Then staff decide. See section 8 |
| `ended` | Both agreed to end it, or it ran out | Money that is there goes back |

**A draft is the signed post.** Its id covers the text, the pictures and the label ([posts protocol](../protocol/posts.md), section 13). The other side approves that id, and the posts module asks through a trait, in the transaction of the publication, whether the id is approved. A post under another id is a normal post and not the part. A part is open until it is live or its last day is over, and longer while a draft waits or was approved in the last 3 days. A block, a closed or deleted account and a removal of the request end that, since the two cannot finish the part. The hub forgets a draft that nobody published 60 days after the last day. A paid part without the paid-partnership label is refused when it is submitted, so nobody approves something that cannot go live. The media of a draft need no lease of their own. The registration of a manifest already gives its originals one of 7 days, and the hub renews it while something it holds names the manifest, which a draft does. If a list of known pictures knows a picture of a draft, the hub sends the media of the draft to neither side ([decision 0010](0010-known-images.md)). Rejected: leaving that to the app of the other side, which another app need not do.

**A story** is signed when it runs, so its id differs from the draft's. The draft names a manifest that lasts, since the other side has days to answer, and the hub publishes no such story. The other side approves the draft. When the story runs, its author names the draft, and the hub compares what the two show: the block with the content ids of its originals, the words, the language, the label and the mentioned account. The approved draft stays in the record for both sides for 191 days: 7 until the part is done, and 184 after, the time for which other modules keep what a case needs. It shows what ran, and the story itself ends after a day as every story does. The protocol cannot yet keep former viewers from fetching its photo or video (storage, section 17.3). The draft that stays makes that longer than the day of the story: up to 191 days for whoever kept the id. The app says both before the creator signs terms with a story.

**When staff remove the story of a part**, also after its end, the hub serves the photo or video of its draft to nobody while the removal stands. The words stay for both sides, the media stay stored for the case and an appeal, and a reversal serves them again. The author gets the reasons and can contest them, also when only the draft was left to withhold. Rejected: leaving the media served, since the draft would show for 191 days what staff removed. Rejected: forgetting the draft, which is the record of what both agreed to. Known limit: the hub cannot stop somebody's own computer that holds the media. A removal of the request does the same for the drafts of all its parts. What is live goes on: the post or the story has a case of its own.

**The delivering side publishes, never the hub by itself.** Rejected: publishing on the day in the terms. Nobody wants an advertisement to go out by itself on a day of bad news.

**Silence counts as approval.** If the other side does not answer in the agreed days, after a reminder on the day before, the draft is approved. If the reminder did not go out in time, the days begin again. The silence of a side that cannot answer says nothing: while a block stands between the two, an account is closed or suspended, or a moderator removed the request. The signed terms hold only the number of days. So the app says before the signature that silence counts as approval. Rejected: staff decide, as 0006 has it. Then every payer who forgets makes work for staff and holds back money for work that is done. This is question 2 for the owner, and question 3 of section 12 for the lawyer.

**Nothing came.** On the day after the last day the payer can take the money of the part back, without staff, unless a draft waits for their own answer or was approved in the last 3 days. If the part is not live 62 days after the charge, the hub gives it back by itself. An owner or admin of the payer takes it back, since either can sign the part away too. If the payer takes the money back while the other side publishes, the first of the two counts.

**What public means for the money.** The hub moves the money in the transaction that publishes the part. If it is not there, or the payer's bank asks for it, nothing is published. A post is public when it goes live, and a story when it runs. The seven days begin then, for both. A story ends after 24 hours, and that changes nothing: the part is delivered, and the payer judges it by the draft that both keep. The payments module counts the seven days. Rejected: the collaborations module, which loses the drafts of a deleted account and could no longer say that its live part is done. Rejected: paying a story when it ends. It would leave a day in which the payer could take back the money for what everybody sees.

**What happens to a paid part when one of the two cannot go on:**

| What happens | A part that is not live | A live part |
|---|---|---|
| A block | An approved draft can still go live. No other draft is submitted or answered | Runs on |
| The account that delivers is closed or suspended | Nobody publishes, and the money goes back as when nothing came. If a draft waits that the payer cannot answer any more, that is on day 62 | Runs on |
| That account is deleted | The money goes back at once | Runs on. The payer is told that the part is gone and can object. Otherwise the money goes out |
| The payer's page is hidden, or its account closed or deleted | An approved draft can still go live. Otherwise the payer takes the money back after the last day, or the hub gives it back on day 62 | Runs on |
| A moderator removes the request | Nothing goes live. The payer takes the money back after the last day, also while a draft waits | Runs on |

**While the payer's bank asks for the money** of a part that is not done, both sides read that, and neither a reason nor a day. Nobody submits a new draft, so that nobody goes on working for money that may go. A draft that waits is answered as always, and silence is approval, but nobody publishes it. The seven days of a live part run on, and the money waits for the bank. The last day of a part that is not live waits too: it moves by each day that begins while the bank asks, and both read the day that counts. Otherwise a payer whose bank asks shortly before it could keep a draft from coming and take the money back the day after. The 62 days after the charge do not move, because they keep the money inside the 90 days of Stripe. If the last day had passed before the bank asked, the payer can take the money back here too. If the bank only inquires and has taken nothing yet, the money goes back at once, which ends most inquiries. Otherwise the hub sends nothing before the bank has decided, and nothing at all if the bank gives the money to the payer.

**What the two are told about the money.** Whoever delivers a part gets a notification once it is paid, because they need not begin before. The payer gets one for each part that goes live, with the last day to object in it, so that the seven days do not pass unseen. Both sides get one when the money of a part went back, and the payer when a live part is gone within its 7 days. None names an amount or a reason, and all lead to the parts, which say what is over. An organisation's owners and admins read them in its list, as for the drafts. When the money is released nobody is told: the part was done, and the page of the money shows it.

**Paying a part.** An owner pays for the organisation, on a device that is not new, and the payment is the organisation's. Every owner reads it. Admins, who read the terms, read there whether the part is paid, released or went back, and nothing of the payment. One payer has at most 10,000 euros in parts that went neither out nor back (questions 14 and 15). A payment that went back before the part was live ends the part.

**A charge asks again.** Somebody can pay in an open page for 35 minutes, and the terms or a side can change meanwhile. So when the hub hears of the charge, it asks what it asked before it opened the page: what the terms say now, both sides, their pages, a block between them, whether the recipient can receive, and whether the provider still lets the payer pay. If the part is not to be paid now, or for another price or commission or to somebody else, the money goes back whole, the platform bears the fee, and the part can be paid again. A hub that cannot ask the terms takes no charge until it can. Rejected: telling people that such a page can still be paid, as for support. Here somebody would begin to work for it, or the money would wait for nothing.

**Locks.** Whoever acts on a part locks the post first, then the accounts, the row of the organisation, the project, the request and the payment, in this order. The hub publishes a draft, takes a payment and returns one from different modules, and two of them can meet on one part.

**Beside the label** readers see who paid: "Advertisement with Studio North". The name comes from the hub, not from the signed post, and leads to the page of the side that paid. If that page is not public, only the label shows. For a part without a price there is no name and no label. The creator can still set the label, because the law may ask for it when somebody gets a product.

The hub notes who paid in the transaction that publishes the post or the story. The name stays if the money goes back later, by the payer's bank or by staff: the advertisement was agreed and ran, and the name says who it was for. Rejected: taking it off then. Readers would see an advertisement without its brand because of a dispute that does not concern them, and a payer could remove its name by asking the bank. The hub's own mark of an advertisement never names anybody, since it stands where no agreement on this platform does.

Whoever reads without an account sees the label without the name. The page of an organisation is for signed-in people, and so is every read that names one. Whether the name must stand there too is question 10 of section 12.

**Withheld from the start.** The hub withholds a post or a story as it publishes it if it shows a picture that a list of known pictures knows. Then nobody saw what was paid for, so the money waits and the seven days begin once everybody can read it. Until then the hub gives it back on day 62, or at once when the removal is final, and staff can decide about it before that if the payer objects. A story that ended meanwhile never was public, so its money goes back. The project goes public with the publication all the same: both signed that, and the publication cannot tell its author that a list knows the picture. Neither side reads that the post waits, except its author, who reads it among what waits for a check. For the payer the part looks like any other live one: the seven days count from the publication, the notice that it went live comes with the same day, an objection in that time is accepted, and the return after the last day is refused. The money still waits. Once everybody can read the part, the seven days begin again, so the day only moves in the payer's favour. Staff read in the case that nobody could read it from the start. Rejected: refusing the publication, which would tell whoever tries which pictures the list knows. Rejected: telling the payer, who would learn of an accusation that may be wrong. Rejected: leaving out the day until which the payer can object, which says the same. Rejected: the return after the last day also for such a part, since the page would have to offer it for a post that is live.

**When a removal is final.** The money of a part that nobody could read from the start goes back at once when a moderator upholds the author's complaint against its removal, also after an objection of the payer. An author contests a removal once. After that two things in the hub bring the post back: the end of an order of an authority that the removal rested on ([0009](0009-orders-of-authorities.md), section 4), and an owner of the hub who takes the decision back. Money that went back before that stays back. If a court or a settlement body says later that the removal was wrong, the money stays back, since it is not there to be paid a second time, and the two agree on a new part. So the hub pays nobody twice and takes nothing from whoever delivered. Without a complaint, or while one is open, the money waits until day 62, because the author can complain at any time and the hub may tell them of the removal only after 28 days. Rejected: the removal itself. A complaint can reverse it, and money that went back would tell the author what the hub keeps from them for the police. Rejected: the end of a time to complain. There is none, and the law asks for at least six months, which is longer than the 62 days. Both sides read that the money went back, and no reason. A month of a partnership has no such rule, since no single post decides about it.

**Gone early.** If the post goes within the 7 days, the payer is told within a few minutes and can object. It counts as gone when not everybody can read it: its author deleted it, or the account with it, or took it off every page, the hub withholds it, or a moderator closed the account of its author. An author who shows their posts only to signed-in people still shows it to the payer, so that does not count. The hub gives no reason. The end of a story after its day is none. After the 7 days the money has left, and "stays up" is a promise between the two. Both sides and staff read since when it is gone, and nothing if it comes back. After a deletion of the account the hub has no draft left that says since when: the payer is told, and reads until when they can object.

## 7. What each side reads

| | Both sides | Staff with a case | Everybody |
|---|---|---|---|
| The request and the figures in it | yes | the title and the brief, after a report of who wrote them | no |
| Terms, notes, signatures | yes | yes, after an objection. After a report the texts and the note of one version | no |
| Drafts and what was said about them | yes | yes, after an objection | no |
| The thread | the people in it | reported messages only | no |
| Price, and whether it is paid | yes | yes | never |
| Commission | yes, both signed it | yes | no |
| Fee and payout | the side that is paid | yes, in the cases of payments. Not for an objection, which they do not help to decide | no |
| Likes and views of a part | its author. The other side only what was shared | no | no |
| That the two work together | yes | yes | once the project is public |

**Shared figures.** The author presses "Share the figures", or agreed to it in the terms. The hub then writes likes, views and the time into a report, signs it, and the other side can keep and verify it. A part has one report, and nothing changes it. If the terms share the figures, the hub takes them 7 days after the post went live, and the author cannot press the button before: a report from the first minute would keep the promise and say nothing. Without the terms the author chooses the moment. A story's number is final when the story ends, so its report is written then, and only if the terms asked for it: afterwards the hub has no number any more [code]. One that is deleted or withheld before its end gets none. The report is a new kind of record, and the test that lists who may ask for the hub's signer gets a row. Rejected: letting the other side read the live number, which gives them a view into the account that nobody ends. Rejected too: a report on every press, which comes to the same.

**What outlasts what.** The report stays when the author deletes the post, and none is made of a post that is deleted or that a moderator withholds. It goes from the hub with the account of the author. While a removal of the request stands neither side reads it. The other side keeps what it saved. The hub signs the report and no device does, so a device that is revoked later changes nothing about it. If the hub's own key is revoked, or no certificate of it holds any more, a saved report no longer verifies ([directory protocol](../protocol/directory.md), section 4), and the hub signs the same numbers again for whoever asks.

## 8. When a side objects

The side that paid can object to a live part for 7 days, and says why in up to 2000 characters. Whoever delivers has nothing to object to, because silence pays them. The other side has 7 days to answer, once and as long. Then somebody with the role `Finance` reads the terms, the drafts with their times, what went live and both texts, and decides: **the money goes out, or it goes back.** Both sides read the decision with its reason. The staff log has it before the provider is called, as for every action on money [code].

**An objection to a draft.** The side that paid can object to a draft that waits for it too, once no round of changes is left. Otherwise it could only approve what it does not want, or need the other side for new terms. Nobody can publish the draft any more. If staff release the money, it goes out although nothing went live: the work was done as agreed.

**What it changes.** Nobody changes or takes back what they wrote. Both can still sign terms without the part, and then the money goes back. The part takes no new draft, and the payer cannot take the money back alone. A block, a removal of the request and the closing of the other side keep nobody from objecting, answering or deciding, and a suspended person can answer. If the account that delivers is deleted, the money goes back at once unless the part was live. A part without a price has no objection, since there is no money to decide about.

- The days, counted from the charge, at their longest: the last day of the part is day 45, or later if the payer's bank asked for the money before it, which moves none of the following ones, a draft sent on it is answered by day 59, and it goes live by day 62. An objection comes by day 69, and both sides have written by day 76. Staff decide by day 83, or the hub gives the money back. That leaves a week before Stripe's 90 days end, not the two that support has. Money released after day 75 leaves for the bank as soon as it is transferred, and staff see a case if it is still there on day 87. The operator hears of every objection that is older than 10 days.
- Giving it back is the way out when nobody decided, because the payer can still pay directly, while a payout to a bank cannot be fetched back. The cost: a creator can lose money because staff were slow. So open objections stand first in the list of `Finance`.
- The decision is about the money we hold and nothing else. Both can still go to court, and the app says so.
- **The payer's bank** can take the money back for months by a dispute, whatever staff decided. The rules of 0006 hold then, and the record of terms, approval and publication is what we send the bank.

Rejected: letting staff divide the money. It needs partial refunds with a rule for the commission and the fee, and makes staff judge what half a post is worth. Two sides who want that write two parts. Rejected: a second instance, which does not fit into the 90 days. Rejected: a second text of each side, which adds days that the 90 do not have.

## 9. Partnerships

The terms name a monthly fee, up to 10 posts or stories a month, and an end or none. Only a verified organisation pays, and a person delivers, as the plan says.

1. The organisation pays each month in advance. This uses the monthly support of 0006: one month at a time, never paused, and ended once the provider gives up on a charge that failed.
2. When the creator writes a post or story, they can choose the running partnership. That sets the label, names the partner and counts it for the month. No draft has to be approved, since the plan does not ask for it.
3. At the end of the month the organisation confirms the work or objects. After 7 days without an answer it is confirmed. Section 8 decides an objection, and staff read what counted for the month in place of drafts. The money is then at most 45 days old, so the 90 days hold.
4. Either side ends it, to the end of the paid month. A new version of the terms holds from the next month.

**The terms of a partnership** are terms as in section 4, with a fee for a month in place of prices, and the parts say what is owed in each month. The end is the last day on which a month begins, so every month is whole. Partnership and single parts do not change into each other. **No project is founded**, because the person posts on their own page. Rejected: a project as for parts, which would keep the posts off that page. Rejected: a signed structure of its own, a second format for the same words (questions 27 and 28 for the owner).

**The money of a month** waits until the month is over, and then the seven days of a part begin. The hub asks for the next month only while the terms that hold name the same fee for the same person. After another fee the organisation pays the first month again, on a page that shows the new amount, once the paid month is over. The [payments module](../../crates/modules/payments/README.md) holds the rules (question 29 for the owner). An end by a side belongs to the version that both signed, so another version can begin the partnership anew. The organisation hears that a month is over, and that a charge failed. While the provider tries that charge again, for up to two weeks, no paid month runs, and both sides read that the partnership waits. Both hear that the hub asks for no further month, without the reason.

**On the pages.** Each side chooses whether its own page shows the partnership while it runs. It starts hidden. A page names the other side even if that one hides it, because each speaks only for its own page and every marked post names the partner anyway. The fee is never shown.

**What counts for a month.** The hub counts what the creator publishes for the partnership and shows it to both, beside what the terms owe. It never refuses a post for being one more, and it draws no conclusion from one less: the organisation judges the month. A deleted post stays in the list by its id. A story is gone after a day, and the hub keeps no copy of it for an objection (question 30 for the owner).

**A missing label.** Reports get a category "Advertising without a label", for any post or story. If a moderator agrees, the hub adds the platform's mark that the posts protocol allows, and the creator gets the reasons and can contest them. The creator cannot add the label to what they signed. They publish it again with the label and delete the first, and the mark goes with it. The [moderation module](../../crates/modules/moderation/README.md) holds the decisions. Rejected: removing the post at the first time.

## 10. The directory

A person joins it and leaves it at any time. An entry holds up to three topics from a fixed list, the languages they work in, whether they want paid work, unpaid work or both, and the **band**: under 1,000 followers, 1,000 to 10,000, up to 100,000, up to 1 million, or above.

- **The band is taken once a month**, on the same day for everybody, and stored as a band. Whoever joins gets their first one at once. Rejected: working it out at each read. Whoever looks every hour would see the moment of the thousandth follower and know the exact number.
- **A band begins up to a tenth above its round number.** How far is secret, different for each account and always the same for it. This replaces the round numbers themselves: whoever adds and removes followers of their own around the turn of a month would find the exact number. The price: somebody with 1,050 followers may still read as "under 1,000". A band is never too high (question 14).
- **No sentence.** It replaces "a sentence of up to 200 characters", because nobody could report it. The app shows the profile's bio, which has its own report. The price: somebody cannot say in the directory what they look for, only in their bio, for everybody (question 15).
- The form shows the band before the person joins and says that this is the one place where others learn something about their followers.
- **Who reads it:** signed-in people, and nobody finds an account with a block between them. A closed or suspended account is not in it, and neither is one that takes requests from nobody or whose profile nobody is shown. Somebody who takes requests, but not from the reader, stays in it, and the entry says that the reader cannot ask them. Rejected: leaving them out. With the default of question 1 a person would read an almost empty directory and no word why.
- **Order:** shuffled anew each day, the same for everybody, with a secret of the hub, so that nobody can make an account that comes first. Filters are topic, language, kind of work and band. Rejected: the largest first, which is a ranking by reach.
- Organisations are found through their search, which exists [code]. The directory lists people only, as the plan says "creator". The price: an organisation cannot say that it looks for work together, or on which topic (question 16).

It needs one trait of the social module that answers a band for an account, never a number. The table in `AGENTS.md` names the exception. `no_counts.rs` needs none, because no profile shows the band.

## 11. When somebody goes

| What happens | What follows |
|---|---|
| An account is deleted before a part is paid | The part ends. The other side reads "deleted account" |
| The delivering side is deleted, the part is not live | The money goes back at once |
| The payer is deleted, the part is not live | An approved draft can still go live. Nobody answers one that waits, and its silence is no approval, so the money goes back on day 62 |
| The part is live | It runs on, and 7 days after going live the money leaves. If the delivering side is deleted, the payer is told and can object until then |
| A moderator closes a side | It can do nothing, and a charge in a page that was open goes back. The days run on, so a part that is not live goes back |
| A block between the two | No new request, no messages and no new payment, with the answer that every other reason gets. A charge in a page that was open goes back. A part that is paid runs on, because a block must not decide about money |
| An organisation on either side loses its public page | No new payment, and a charge in a page that was open goes back. A part that is paid runs on |
| Staff hold back the recipient's transfers | They wait, and go back on day 83 |

**Kept and deleted.** Requests that led to nothing go after 184 days. Terms, signatures and drafts of work without a price go when both accounts are gone, and one side's text goes with its account. For paid parts the terms stay with the payment for as long as the payment does (questions of 0006 on retention). Each side's export has its requests, terms, notes, drafts and reports.

## 12. What stays switched off

One switch in `ws-core`, `PaidWorkOpen`, which the operator turns on with `WS_OPEN_PAID_WORK`. It is off by default, and neither process starts with it unless the voices, the projects and a payment provider are on too. The worker needs it as well, or no partnership goes on for another month, so it does not run beside a hub that opened something else. Without it, nobody pays for a part, terms with a price and partnerships answer 403 `paid_work_closed`, and the app shows neither. Requests, work without a price and the directory do not ask it.

| | Before it opens | From whom |
|---|---|---|
| 1 | May the platform's balance hold a collaboration's money until the approval, up to 90 days (question 2 of 0006)? Without a yes, paid collaborations fall away: every other way to charge moves the money at once | Lawyer |
| 2 | The same for a month of a partnership (question 3 of 0006) | Lawyer |
| 3 | Is silence after an agreed time a valid approval between businesses, and if the creator is a private person? | Lawyer |
| 4 | Is our decision about held money an arbitration or a payment service of its own, and what must the terms say about it? | Lawyer |
| 5 | Who is the payer's contract partner, when the platform is the merchant of record at Stripe? | Lawyer |
| 6 | Is a signature by a device key enough for such a contract? | Lawyer |
| 7 | Who writes which invoice: the creator to the payer, we for the commission? Must the terms carry a tax number? | Tax adviser |
| 8 | Work through us is probably reportable under the PStTG [?]. Then step 25 of 0006 comes before the first payout | Tax adviser |
| 9 | Do organisations owe the Künstlersozialabgabe on such prices, and must we tell them [?]? | Tax adviser |
| 10 | Must somebody who reads an advertisement without an account also learn on whose behalf it is shown? Today they read "Advertisement" and no name, because an organisation shows its page to signed-in people only | Lawyer |

## 13. Building it

Each step is one change, or several where it is above 500 lines. Sizes are lines of source without tests, with comments and route descriptions. The first estimate was 9,150 lines in all. Step 1 came to 1,450 instead of 500, because nine routes, two tables, the export and the deletion need more than was counted. The other steps that add routes or tables, and the protocol step, which every client has to learn, are corrected by that. The app steps stay as estimated, but for step 6. It has the lists of requests now, which stood in step 3, because nobody finds the terms without them. Cut into its five parts, it comes to 1,950 instead of 500. Step 2 grew from 900 to 2,100, because a new kind of content touches every list and every read of the moderation module, and its figures became step 22. All steps together come to about 21,450 lines.

| Step | What | Needs | Lines |
|---|---|---|---|
| 1 | The module with requests between people: the setting, limits, states, export, deletion. Built | Nothing | 1,450 |
| 2 | Reports of a request, also of a withdrawn one, in the hub (1,150) and in both apps (350). Then requests of and to organisations, in the hub (300) and in the app (300). Then the hub takes the settings "everyone" and "accounts they follow", and no app offers them before | 1 | 2,100 |
| 3 | App: the setting, the button on pages, writing a request. Then the app offers all of step 6 to everybody | 2, 6 | 350 |
| 4 | Protocol: the signed terms, with test vectors and the client core | Nothing | 1,000 |
| 5 | Terms: versions, notes, signing, and the project that the second signature creates. Built | 1, 4, step 13b of 0007 | 1,000 |
| 6 | App, behind a switch of the build that is off: the lists of requests and answering them, reading terms, what changed, signing, verifying the other signature, writing terms, and the notifications of all this. With a test that the app refuses a signature for a person's side by somebody else (`forItself: false`), and one for an organisation's side by its own account (`forItself: true`). The client core cannot refuse them, because it does not know which side is an organisation | 5 | 1,950 |
| 7 | Parts that are posts: drafts, approval, silence, publishing only what was approved. While a part is open, neither side leaves the project, and nobody archives it | 5, step 14 of 0007 | 1,000 |
| 8 | App: submitting, reading a draft, approving, publishing | 6, 7 | 500 |
| 9 | Stories as parts, and the kept version | 7 | 600 |
| 10 | Shared figures: the record in the protocol and the client core, then the hub, then the app, then the figures of stories. Built | 7, 9, view counts | 1,300 |
| | **Work without a price is complete and can open** | step 16 of 0007 | |
| 11 | The directory in the hub: joining it with the monthly band, then the list that others read. Built | 1 | 900 |
| 12 | The directory in the app. Built | 3, 11 | 400 |
| 13 | The thread, in the hub and in the app, behind the switches of the build for messages and for working together. Built | 2, steps 8 and 12 of messaging | 2,150 |
| 14 | Payments. Built. The charge that waits for its part (800), its release and its return (250), in the [payments module](../../crates/modules/payments/README.md). Prices in the signed terms, with the client core and what the app shows of them (250). In the collaborations module terms with prices (400), the money of a part that goes live or does not come (450), and the project that goes public (250) | 7 | 2,300 |
| 15 | App: writing terms with prices, the label on a draft of a paid part, paying a part, the states of a paid part with the way to take its money back, the yearly line for this work, and who paid beside the label, all built | 8, 14 | 400 |
| 16 | Objections. Built: both texts, the case for `Finance` and its days, the last day of a part, which waits while the payer's bank asks, and a part that the hub withholds or that goes within its 7 days | 14 | 900 |
| 17 | Admin app and app: the screens of step 16. Built | 15, 16 | 450 |
| 18 | Partnerships in the hub, on the monthly support. Built: their terms (350), the payment of each month (350), its reading, its end and the confirmation of a month (500), and the posts and stories that count for a month, with the partnership on the pages (450) | 14, 16 | 1,000 |
| 19 | Partnerships in the app: writing their terms, paying, ending and confirming, the choice in the composer, and the partners on both pages, all built | 17, 18 | 500 |
| 20 | The report category for a missing label, and the platform's mark, in the hub (500) and in both apps (250). Built | Nothing | 750 |
| 22 | Figures attached to a request (section 2), in the hub (250) and in the app (200). Built | 2, 3 | 450 |
| 21 | One paid part and one month from the request to the payout, in both apps against the double. Built: `whole-part.e2e.ts` and `whole-partnership.e2e.ts` in `apps/admin/e2e` | 17, 19 | tests |
| | **`WS_OPEN_PAID_WORK` can be set** | the answers of section 12, step 17 of 0006 | |

## 14. Questions for the owner

1. **Who may send a request to somebody who never touched the setting?** Recommendation: verified organisations. "Everyone" invites spam on the first day, and with "nobody" the feature seems broken.
2. **Does silence count as a yes to a draft and to a partnership's month?** Recommendation: yes, after the agreed days and one reminder. Otherwise staff look at every payer who forgets.
3. **Who may pay for work?** The plan says any side. Recommendation: at first only verified organisations, whose legal entity Stripe checks. A private person who pays has the rights of a consumer, such as withdrawal and a special order button, which we would have to build and the lawyer to check. Work without a price stays open to everybody. A person who wants to pay can set up an organisation, if they have a website.
4. **Who bears the provider's fee when paid work does not happen?** Recommendation: the platform, with 2000 euros as the limit for a part. The payer then gets back all they paid, and it costs us at most about 30 euros each time. The alternative is to keep it from what goes back, which needs partial refunds.
5. **What happens to the money if staff have not decided in time?** Recommendation: back to the payer.
6. **Is it right that the project of a paid collaboration goes public at once with the first part, without the 7 days?** Recommendation: yes, because both sides signed it.
7. **Does a creator's page name an organisation that hides the partnership on its own page?** Recommendation: yes. The posts name it anyway.
8. **May the directory show the band at all?** The plan says so. It is the one exception to "nobody else sees your numbers". Recommendation: yes, monthly and in these five steps.
9. **Shall work without a price open before paid work?** Recommendation: yes. It waits for no lawyer and shows whether the flow is right before money depends on it.

For the owner to confirm, built as section 2 says under "Reports":

10. **Does a removed request end the work of the two, while what both signed stays readable for both?** Recommendation: yes (A).
11. **Does one report cover the request and the newest terms of the other side?** Recommendation: yes (B).
12. **May somebody read and report a request for 60 days, also after its sender took it back?** Recommendation: yes (C).
13. **Is it right that the sender can tell who reported, and that the form says so before?** Recommendation: yes (D).
14. **Does the organisation pay, through an owner on a device that is not new, and do its owners alone read the amount?** Recommendation: yes, as for the money it receives. The alternative is that an owner pays as a person. Built that way.
15. **How much money for parts may the hub hold for one payer?** Recommendation: 10,000 euros. If all of it goes back, the provider keeps 150 to 400 euros at one time, which the platform bears: about 30 euros for each of the largest parts, and more in all for many small ones.
16. **Does a part that is live pay out although the account of whoever delivers is deleted?** Recommendation: yes, because the work is done. If the provider can no longer pay them, the money goes back.
17. **Do both sides read that money went back, and not why?** Recommendation: yes. A reason would tell of the other side's account. The one exception is a dispute: both read that the payer's bank asks for the money, because whoever delivers has to know that before they go on working.
18. **Does a block before the payment keep it from being made, with an answer that does not say so?** Recommendation: yes. After the payment a block changes nothing.
19. **Does the commission of a collaboration stay as signed while its terms have prices, also if the platform's rate changes?** Recommendation: yes. The terms state one commission for all parts, and some may be paid. The two sides can then keep an old rate for as long as they work together without a break. The alternative is the rate of the day in each new version, which needs a commission for each part in the signed terms.
20. **May an admin of the payer take back the money for a part that did not come, and not an owner alone?** Recommendation: yes. An admin can sign the part away too, which gives the same money back. The alternative is an owner on a device that is not new, as for the payment.
21. **Is a paid story paid seven days after it began to run, although it ends after one?** Recommendation: yes, as for a post, and the payer judges it by the draft that both keep.
22. **Does the last day of a part wait while the payer's bank asks for the money?** Recommendation: yes, and it is built. The day moves by each day that begins while the bank asks, and the hub still gives back what is not live 62 days after the charge. The alternative is that the day passes, which is simpler. Then a payer whose bank asks shortly before it keeps a draft from coming, and can take the money back the day after.
23. **Does somebody who joined the project before it had a price keep the 7 days that the app promised them?** Recommendation: yes, and it is built. Until there is a price, whoever places a post in the project reads that they hear of it 7 days before it goes public. So they hear at once that a price holds, and the first paid part takes the project public 7 days after that at the earliest. The alternative is to take it public at once, with their names and their posts, which breaks that promise.
24. **Can only the side that paid object?** Recommendation: yes, and it is built. Silence pays whoever delivers, so there is nothing for them to ask staff for. The alternative is that either side can, as the first text of section 8 had it: staff would then read cases about work that nobody disputes.
25. **Does whoever delivers get the money when staff decide for them about a draft that never went live?** Recommendation: yes, and it is built. They did what the terms say, and the other side did not want it published. The alternative is that staff can only let the draft go live, which puts an advertisement out against the will of the side that paid for it.
31. **Does the money of a part that nobody could read go back once the author's complaint against its removal is upheld, and stay back if a court later finds the removal wrong?** Recommendation: yes, and it is built. The alternative is to wait until day 62 in every case, which is simpler and keeps the payer's money for work that will not appear.

For the owner to confirm, built as section 9 says:

27. **Does a partnership go without a project?** Recommendation: yes, since the plan has the marked posts among the others of the creator. The two still have their request, their terms and their thread. The alternative is a project as for parts, on whose page the posts stand.
28. **Does a partnership end with the last day on which a month begins?** Recommendation: yes, because each month then costs the whole fee. The alternative is any day, which needs a rule for a part of a month.
29. **Does another fee end the payment that repeats?** Recommendation: yes. The organisation pays again on a page with the new amount, after the paid month. The alternative changes the amount by itself, with a notice before it.
30. **Does a story of a partnership leave no copy at the hub?** Recommendation: yes. It is gone for everyone after a day, and an organisation that wants to object has to look at it while it runs. The alternative keeps a copy for the two sides until the days to object are over, as the approved draft of a part is kept, for a story that nobody approved.

For the owner to confirm, built as section 10 says:

14. **May a band begin up to a tenth above its round number, so that nobody can work out the number?** Recommendation: yes. Some people then read one band too low.
15. **Does the directory go without a sentence of its own?** Recommendation: yes, until a field of the profile with its own report carries it.
16. **Does the directory list people only, so that an organisation cannot say in it that it looks for work together?** Recommendation: yes.

For the owner to confirm, built as section 7 says:

26. **Does the hub take the figures that the terms share 7 days after a post went live, once, and not when the author says so?** Recommendation: yes. The alternative is the day that the author chooses, which is the best one for them.

## What this changes elsewhere

- Decision 0006, section 1: the agreements move from `payments` to `collaborations`. Section 5 points here: a payment for each part, silence counts as approval, and the states of section 6 here.
- The plan: who pays (question 3), and one price for each deliverable in place of one for all.
- The protocol texts spoke of a "brand" where the plan says "organisation". They now say so too.

## Revisit when

- The lawyer says no to holding the money: sections 6, 8 and 9 fall for paid work.
- Sides ask for one price over many parts, or staff often wish they could divide.
- Real requests show that the limits of section 2 are too tight or too wide.
