# 0009: Orders of authorities, and who is woken

Status: proposed, 2026-12-23. The decision that "Orders and suspicion of crimes" and "Illegal content" in [the plan](../PLAN.md) ask for. Applies to `crates/modules/moderation`, `bins/ws-api`, `apps/admin`, `apps/mobile` and `deploy/`. It builds on the copies of removed terrorist content (moderation migration 0029). All steps of section 10 are built.

Marks: **[R]** read in the linked source on 2026-12-23, **[code]** read in this repository at `7e8b5527`, **[?]** not checked. Everything else is a decision or follows from the marked facts. This is our reading of the law, not legal advice, and it assumes an operator in Germany. Section 11 is for a lawyer.

## Decision

Orders arrive by mail, in a mailbox that takes nothing else. A small script on the database server looks into it every minute and rings the phones of the people on call until the mail is dealt with. That is the whole on-call path.

A moderator enters an order against content by hand. It becomes a case like any other, stands first in the queue and shows its deadline. It opens only what everybody can read already. If the authority demands silence, the hub tells nobody and ends the silence by itself on the day the moderator entered.

An order for information about a user belongs to the owner alone. The answer comes from the export that exists, on the server, cut down to what the order names. The hub sends no mail about an order to anybody.

## 1. What the law asks

| Source | What it asks of us | When |
|---|---|---|
| [DSA](https://eur-lex.europa.eu/eli/reg/2022/2065/oj), article 9 [R] | On an order against specific content: tell the authority whether and when we acted (1). Tell the person of the order, with the reasons, how to contest it and where it holds (5). This takes the place of the statement of reasons (article 17(5)). National procedural law comes first and can delay telling the person (6, recital 34) | The authority: without undue delay. The person: at the latest when we act, or at the time the order sets |
| DSA, article 10 [R] | On an order for information about specific users: the same, with the same exception. It may only ask for what the service has collected already (2)(b) | The same |
| DSA, article 11 [R] | One published electronic contact point for authorities, with its languages | Always |
| DSA, article 15(1)(a) [R] | Yearly numbers of orders: by type of content and country, with the median times to confirm and to act. Micro and small enterprises are exempt (2); the plan publishes them anyway | Yearly |
| DSA, article 18 [R] | On a suspicion of a crime that threatens life or safety: tell the police or the courts of the country concerned, or if it is unclear those of our own country or Europol, with all relevant information available. No exemption for small providers | Promptly |
| [Regulation (EU) 2021/784](https://eur-lex.europa.eu/eli/reg/2021/784/oj), article 3 [R] | Remove terrorist content in all member states (3). Report it with the form of annex II (6). If the order is wrong, unclear or impossible to follow, say so with annex III; the hour then starts once that is cleared (7, 8). Before its first order to us an authority explains the procedure, 12 hours ahead, except in an emergency (2) | **One hour from receipt** |
| Article 4 [R] | An order of another country goes to our own authority too. We and the author can ask it to examine the order. If it finds a violation, we put the content back at once. So we must be able to | 48 hours for the request, 72 for the answer |
| Article 6 [R] | Keep what was removed, for six months | `terror-kept` does it |
| Article 11 [R] | Tell the author of the removal, and on request why and how to contest it. If the authority decides on silence, tell nothing | Silence: at most six weeks, once extended by six |
| Articles 7 and 14(5) [R] | A yearly report on such removals, also from small providers. On an imminent threat to life in such content: tell the police | Before 1 March; promptly |
| [TerrOIBG](https://www.gesetze-im-internet.de/terroibg/), sections 1 and 6 [R] | The Bundeskriminalamt orders and examines, the Bundesnetzagentur fines: up to 5 million euros for a missed hour, a broken silence or a missing report of a threat to life, also for negligence | |
| [TDDDG](https://www.gesetze-im-internet.de/ttdsg/), sections 22 and 24 [R] | German requests for account and usage data: in writing, naming the law that allows them, for the authorities listed there. A responsible person checks this form before anything is released. **Silence towards the person and everyone else, without an end** | Without undue delay |
| [Regulation (EU) 2023/1543](https://eur-lex.europa.eu/eli/reg/2023/1543/oj), articles 10, 11, 13, 34 [R] | Since 18 August 2026 courts and prosecutors of other member states order data of us directly. Preserve it on receipt, keep the order confidential. The authority tells the person, not we | 10 days, **8 hours in an emergency**; preservation 60 days and once 30 more |
| [GDPR](https://eur-lex.europa.eu/eli/reg/2016/679/oj), article 48 [R] | A foreign order from outside the Union counts only through a treaty | |

Four things follow that the plan does not say:

1. **The contact point must be reported, not only published.** The Bundesnetzagentur says it counts as public once the Bundeskriminalamt and the Bundesnetzagentur have the mail address. It then stands in Europol's system PERCI, which most member states use ([its page on terrorist content](https://www.bundesnetzagentur.de/EN/Areas/Digitalisation/Internet/TerrorOnlIn/start.html)) [R]. For Regulation 2023/1543 an operator names an addressee to the Bundesamt für Justiz, within six months of opening ([EBewMG](https://www.gesetze-im-internet.de/ebewmg/), sections 3 and 4) [R].
2. **Most mail will be referrals, not orders.** In 2025 the Bundeskriminalamt sent 29,792 non-binding requests and 245 orders, to all providers together ([report for 2025](https://www.bundesnetzagentur.de/EN/Areas/Digitalisation/Internet/TerrorOnlIn/_DL/Transparenzbericht2025_eng.pdf?__blob=publicationFile&v=4)) [R]. It checks a request after two working days and then may order. An order can also come at once.
3. **A silence without an end is what German law writes** for account data. Section 6 says how we keep it from being forgotten. We cannot rule it out.
4. **An order can hold in one country only.** Our removals reach everywhere. Section 4 says who decides.

How it was read: EUR-Lex answered our tool with an empty page, so the texts came from the Publications Office of the Union under the same numbers, as first published. Later corrections were not compared [?].

## 2. What we have

- One queue of cases, opened by reports. Urgent categories first, then reports of illegal content, then the oldest. A decision takes effect everywhere in its own transaction, and `lift` puts the content back [code].
- With `terror-kept`: the mark `terrorist` on a removal, a copy kept for 184 days that survives every deletion, and `--export-kept` for an authority.
- `deploy/cases.sh`: one line to `ALERT_URL` when a new case waits, and again a day later. It cannot see an order, because an order starts as mail.
- `ws-api --export-account` with an owner and a reason, in the staff log. It writes everything the hub exports about the account.
- **The gap for the hour today:** a mail at night wakes nobody. Once awake, a moderator can report the content in the app and remove it.
- **The gap for silence:** the author reads every removal at once, in the notification and the statement, and some of them in the export.

## 3. How an order comes in

**The mailbox.** The operator sets up one address for authorities alone, such as `orders@`, at a mail provider that offers IMAP. It stands in the contact text, and the operator reports it as section 1 says. The users' contact point is another address.

**Who enters it.** Whoever is on call and holds `moderate`, on the page "Orders" of the admin app. An order for information needs `manage_staff`, which only owners hold.

| Field | Rule |
|---|---|
| Kind | `terrorist`, `content` or `information` |
| Authority and country | Its name and two letters. The form asks for the office, never for an official's name |
| Reference, legal basis | As the order writes them |
| Received | The time the mail arrived, never in the future. The hour counts from here, not from the entry |
| Deadline | `terrorist`: the hub adds one hour. Otherwise the order's own, or none |
| Content | `terrorist` and `content` only: up to 50 links, a case for each. For `content` also one of the report categories, for the yearly numbers |
| Where it holds, how to contest it | Plain text for the person. A tick for an order of another country than ours |
| Silent until | A day, or empty. See section 4 |

**Is it real?** Anyone can write a mail that looks official. The Commission [lists the authorities](https://home-affairs.ec.europa.eu/policies/internal-security/counter-terrorism-and-radicalisation/prevention-radicalisation/terrorist-content-online/list-national-competent-authority-authorities-and-contact-points_en) for terrorist content with their mail addresses [R]. The form links there.

- **Content:** if the sender's address is on the list, remove first and call afterwards: a wrong removal can be undone. Any other sender: call the number you looked up yourself first.
- **Information:** always call first, however urgent. What is given away never comes back.

**A referral is not an order.** The moderator enters it as a report, and it gets a normal decision by our rules.

| Decision | Rejected |
|---|---|
| A person copies the order into a form | Reading the mail by program: a forged mail would then remove whatever it names |
| Mail stays the way in | A form on the hub for authorities: they use PERCI and their own templates, and an open form lets anyone ring us at night |
| An order names links to public content, by the same check as a report | Letting an order name any id: staff could open what nobody reported |
| Order and case are two records | Order fields in the case: one order can name 50 posts, and a case can have reports as well |
| The hub does not keep the mail or its attachment | An upload: a second copy of a confidential letter, and a file from a stranger in the admin app |

## 4. The order as a case

**Its place.** Orders stand before everything else, the nearest deadline first, those without one last among them. They pass even the urgent reports: a flood of false ones must not bury an order, and orders are rare. The case shows the time left. If the content has an open case already, the order joins it.

**What a moderator can decide.** The moderator does not judge whether the authority is right. That is for a court, afterwards.

- **Removed.** Ground `illegal`, with the order's legal basis as `law`. A removal of ordered content rests on the law of the order, never on the guideline. For a `terrorist` order the moderator says that it is terrorist content, so the copy is kept; the app has the box ticked, and the hub refuses a decision without it. Rejected: the hub sets the mark itself, since the stored decision would then say something the moderator did not send.
- **Not removed**, with one of five reasons: `gone` (nothing is there any more), `errors`, `unclear`, `impossible`, or `owner` (below). When the authority clears it up, the order is entered again with the new time of receipt, because the hour then starts anew.

  A sixth, `not_an_order`, says that no authority ordered this: the mail was forged, or the entry a mistake. It needs no answer and does not count in the yearly report. Because it can take out a real order too, a second moderator gives it, not the one who entered the order, and the order stays in the list of all orders with this reason. Rejected: closing it as `errors`, which would tell the public that an authority sent a wrong order.
- **Removed before.** If our own removal stands already, no case opens. The order is linked to that decision, and a `terrorist` one starts the keeping if it did not run. If the mail was forged, a second moderator says so of the whole order, and a copy that only this order started goes.

**Where the order holds.** We remove everywhere or not at all. For terrorist content that is what the law asks. If another order holds in one country only, the moderator hands it to the owner, who decides with a lawyer: remove everywhere, or answer that we cannot limit it and why we do not remove. A country must not decide alone what people in all others read. Rejected: hiding content by country, which needs the reader's location. The hub does not look for it, and a detour defeats it.

**No delisting of media with a `terrorist` order.** Our protocol has no way back from it, and article 4 can demand one within hours. The provider stops serving the media of removed content anyway, and the copy is kept.

**What the authority gets.** The admin app writes the answer, in German and English: the fields of annex II or III, or for other orders whether and when we acted. The operator's name and address are left open. The moderator pastes it into a mail reply and presses "Sent". An order without that press stays on the page "Orders", and after a day the alert says so. For an order of another country the page also shows until when we can ask the Bundeskriminalamt to examine it. Rejected: mail from the hub, a new way out for confidential data, for a few letters a year.

**What the person gets.** The same statement as for any removal, and in it: that an authority ordered it, which one, its reference and legal basis, where the order holds, and how to contest it there. For an order of another country it also names the 48 hours. The complaint to us stays possible, because we can have removed the wrong post. Rejected: no complaint, which leaves our own mistake without a way back.

**Silence.** With a day in "Silent until", from the decision on:

- the author gets no notification, no statement and no entry in the export. The hub answers the author about this content as it answers everyone: not found. Rejected: showing the author the post as if it were still public, which is a lie;
- a reporter of the same content reads "not decided yet";
- the removal does not count as a warning, and the decision cannot suspend or close the account, or delist the media, whose next upload would be refused as delisted: that would tell;
- who does the same again gets the ordinary answer: for the same words, the same picture, the same post or comment sent again.

On that day the worker tells everybody by itself. Nobody has to remember it, and the 184 days of the kept content count from then if that is longer. For `terrorist` the hub accepts at most 42 days from the order, and once 42 more. For others at most 184 days at a time, longer only with a new word of the authority. Each extension is in the staff log. If the authority lets us speak earlier, the moderator enters that day the same way, with the reference of its letter, today included. Rejected: an open field without a day, which is how a silence never ends.

**Money under silence.** The page of a removed organisation or project takes no new support, as for any removal, and the giver reads only that nothing can be given there. A payment begun before the removal can still be paid for its 35 minutes. That money, and what was paid before, is the recipient's and goes to them by the ordinary rules, also before the silence ends: holding it back would tell them, and nothing in an order against content takes money away.

**What still shows under silence.** The author can see that something is gone, and these things let them guess more:

- Whoever checks a website reads for any removal that no organisation can be verified with it now, but not why. The page was verified before, so its owners can guess.
- The members of a removed organisation or project still open its page, as for any removal. The hub says that it was public and is not now (`page_down`), and the app says the same: "The page is not public now", with no reason. It offers nothing that the hub would refuse. Rejected: the words for a public page, or for one that becomes public on a day that is over, which are false.
- A new post that names the photos of a silently removed one is refused as if that one had been deleted, which its author did not do.
- A story that was removed is gone for its author after its day, as every other. A post that waited for a look at its picture, and was removed for the order instead, waits no more and is not found.
- A highlight that was removed does not count towards the 50 of its author, since a refusal at 49 would tell them. If the order falls after they published others, their profile shows all of them, so 51 or more. Rejected: counting it, as after an ordinary removal.
- An author whose profile lost its handle does not find the old one among the handles kept for them.
- The words of a removed goal of support stay visible to their owner, as they wrote them, and those about the fund of a removed project to its members.
- Whoever sends a post or story for the members of a removed project alone hears that the project is public, as before the removal. The app does not send that while the page is down.
- The answer to somebody who asks us directly is a person's, not the hub's. Question 2 for the lawyer.

**When an order falls.** An authority or a court withdraws it, or ours finds a violation. The moderator presses "The order no longer holds", with the reason. The content comes back in the state it had, as after a successful complaint. The keeping ends too, unless the moderator still holds the content to be against the rules and says so in a report. The author is told, and the statement names the order and its end. Rules for the cases between:

- Content that another order names stays removed until that one falls too. What we removed before the order came is our own decision and stays.
- A mail that turns out to be forged takes its removals with it in the same way, and the statement then names no order. Nobody can say it of an order that somebody ended already: what was removed for it is back, and its author goes on reading of an order that ended. Rejected: leaving them to a complaint of the author, who cannot know that the mail was forged.
- A removal of a picture that a list of known pictures knows stays: the match stands without the order.
- Whether a removal rested on an order is written down when a moderator decides it, or when the order comes after it. Rejected: comparing the times of the decision, of the entry and of the end. They come from two clocks and in whole seconds, so an order could undo our own removal of the same second.
- The end of the order does not end the silence, since only the authority can. The content comes back at once, and the author reads why on that day.

## 5. Who is woken

"On call" means: a phone that rings at night, with the admin app and a staff key on it, or a computer beside it. There is a list of one to five people and an order in which they are rung. Nothing more.

**How it works.** `orders.sh` runs every minute on the database server. With `curl`, which can speak IMAP and is there already, it asks the mailbox for the number and the time of arrival of each mail in the inbox. It reads no sender and no word. Whoever has dealt with one moves it to another folder, and that ends the ringing. The new setting `WAKE_URLS` holds one address for each person, apart from `ALERT_URL`, so that a night call never looks like a full disk.

| After the mail arrived | What happens |
|---|---|
| 1 minute | The first person is rung: how many mails wait, and for how many minutes |
| 10 minutes | The first person again |
| 20 minutes | Everybody |
| 40 minutes | Everybody. This is the last call that helps: signing in, reading, entering and deciding take about 15 minutes [?] |
| 60 minutes | Everybody, and then every hour |

The same calls come from `cases.sh` for an order that is entered and not decided, counted from its receipt, beginning with the next one after its entry. It looks every four minutes. If the first person cannot be reached, the next one is rung at once. If the mailbox does not answer for ten minutes, the first person is rung, because then nobody would hear of an order.

**If nobody reacts,** the hour is missed. The hub removes nothing by itself. Whoever wakes first acts at once and tells the authority the true times. Penalties take size, fault and precautions into account (Regulation 2021/784, article 18(2)) [R], so the staff log and the list are worth something. They are not an excuse.

**What this cannot do.** One person sleeps, flies or is ill. **A hub run by one person cannot promise the hour.** Two people who are not away at the same time can hold it nearly always. The servers also cannot know whether a phone makes a sound. So once a month one person sends a test mail at an hour the others do not know, and the minutes until somebody opened it are written down. The first letter of an authority helps: it normally comes 12 hours before the first order, and it rings as well.

| Rejected | Why |
|---|---|
| Only the mail app on the phone, or only `cases.sh` | The first rings once and goes to nobody else. The second sees an order after somebody has entered it |
| A phone or on-call service | One more company that learns of every order. Take it if three drills in a row miss 20 minutes |
| Removing by itself after 50 minutes | A forged mail at night would take down any post |
| Ringing for urgent reports too | Anybody can choose "threat" in a report. After a week of false alarms nobody gets up. Question 3 for the owner |

**The costs:** the mailbox's password lies on the database server, readable to one user of its own. Whoever takes over that server can read the orders in it. Spam rings too. The provider's filter takes most of it, so the daily `check.sh` counts the spam folder: a real order can lie there.

## 6. Orders for information about a user

**What the hub can give.** Little, and an answer has to say so:

| Asked for | What there is |
|---|---|
| Name, address, birthday, phone | Nothing. At most what the person typed into a report of illegal content or a public legal notice |
| Email address | The confirmed address of the account, if it has one, on a hub that takes them ([decision 0016](0016-sign-in.md#7-the-email-address)). It is in the part `identity` of the export. The way from an address to an account does not exist: no command looks one up. At most also what the person typed into a report or a legal notice |
| Network addresses | Nothing. Caddy writes no access log, and the limiter keeps addresses in memory [code] |
| Account | Id, handles and devices with their dates, the accepted terms; posts, comments, stories, follows, likes and blocks with times |
| Ways to sign in | For each passkey and key file its kind, its name, the id by which a password manager finds the passkey, the days on which it was made, taken and first used, and the device that sent it. If a way back by mail runs, when it began. All of it is in the part `identity`. The hub has no password. It has the account's key only sealed, and cannot open it |
| Private messages | **Not readable, for nobody at the hub.** They are encrypted between the devices. There is: who is in which group, and for up to 30 days encrypted packets |
| Payments | Amounts, times and the account's id at the payment provider, which knows the person |
| Not in the export | The address at Apple, Google or a browser maker through which a device is woken. It can lead to a person. Question 6 for the lawyer |

**How it goes.**

1. The owner calls back, checks the form of the request, and enters it as `information`. The hub shows nothing about any account in reply, not even whether it exists.
2. The owner runs one command on the server: `ws-api --export-account <handle> --order <order id> --records identity,profiles --by <owner> --to <file>`. New are `--order` and `--records`, which writes only the named groups. Without `--order` the command asks for `--for-the-person` instead, so nobody exports for an authority by habit. The owner removes what the order does not name and sends the file encrypted, never as a plain attachment.
3. The staff log gets `account_export` with the account. The order keeps the account, the groups and the time, readable to owners alone, and loses the account when that is deleted.
4. **If the authority asks to preserve data first,** the owner exports at once and keeps the file offline and encrypted until the order for it comes or the 60 or 90 days are over. Rejected: a lock that stops the person from deleting their account. It is a power over accounts, and it would tell them.

**Telling the person.** If the law lets us, the owner presses "Tell the person", and the app shows who asked, on what basis, what was given, when, and how to contest it. If silence holds, the owner enters a day at most 184 days ahead. On that day the alert asks every day anew, until the owner either tells the person or enters the authority's written answer and a new day. The hub never tells by itself here: under German law that could be an offence. So this silence can last, but it cannot be forgotten. Rejected: telling on a fixed day, as in section 4, before the lawyer has answered question 1.

**Once answered, an order is closed.** The command then writes nothing more for it, and nobody can call it a mistake once something went out. The person reads which parts of their export the authority got at most: what the owner cut out of the file the hub does not know. An organisation's owners and admins read the same about the organisation.

**Nothing without an order.** Whoever has root can read the database anyway. The command prevents mistakes, and the log shows them. It is not a lock. Rejected: a route in the admin app, with which a stolen staff key could take every account.

## 7. When a life is in danger

**Where the moderator reads what to do.** On every case, folded out where a report says threat, self-harm or child abuse, a box in plain words:

1. Danger now: call the police where the person is, in Germany 110, or 112 for an ambulance. If you do not know where, call your own.
2. A suspicion of a crime against life or safety: report it today to the police of the country concerned. In Germany the Bundeskriminalamt takes these reports for all police (section 13 [DDG](https://www.gesetze-im-internet.de/ddg/)) [R]. If the country is unclear: there, or Europol.
3. Terrorist content and danger to life: the Bundeskriminalamt has a phone and an address for this day and night, on the Bundesnetzagentur's page above [R].
4. Send what the case shows: the link, the words, the times, the account id and the handle. Do not save or send images of child abuse. Give the link and the ids, and ask the police how they want to get it.
5. Do not tell the author.

The operator writes the numbers for its own country on a sheet that everybody on call has. Somebody who announces a suicide commits no crime. The Bundeskriminalamt takes such reports too ([report of the government for 2025](https://dserver.bundestag.de/btd/21/097/2109796.pdf)) [R], and point 1 comes first. The app's report form gets one sentence for the reporter as well: whoever sees somebody in danger calls the police first, since nobody here may be awake.

**What is kept.** The moderator notes on the case: which authority, when, its reference, what was sent. That is one entry `crime_report` in the staff log and one row beside the case, seen by staff alone. The content itself is not kept longer than its case needs: the authority has it. More about the account than the case shows goes out only on an order. In real danger the police can ask by phone and confirm in writing later (TDDDG, section 22(2)) [R]. The owner calls back first.

Rejected: a report to the police by the hub itself, which would send mistakes and pranks; and an extra text that only staff can read, for a few numbers that belong on paper at three in the morning.

## 8. What the yearly report counts

`authority_orders` leaves `not_counted`. In its place:

| Tally | Kinds | Also |
|---|---|---|
| `orders` | `terrorist`, `content_` with the category, `information` | |
| `order_countries` | The country of the authority | |
| `order_effects` | `removed`, `removed_before`, `not_removed_` with the reason, `given`, `nothing_to_give` | Median minutes from receipt to the removal or to what was given |
| `order_answers` | As in `orders` | Median minutes from receipt to the answer |
| `orders_ended` | `withdrawn`, `violation_found` | |
| `content_back` | none | A total: the removals that fell with an order |
| `crime_reports` | none | A total, of cases. No law asks for it. People may know how often we go to the police by ourselves |

**Zero is shown, and so are 1 to 4.** Our other numbers hide 1 to 4. The law asks for the number, and the Bundesnetzagentur wants a zero reported as well [R]. A bare count names nobody. The kinds, the countries and the medians stay hidden while a total is below 5. Staff read the exact ones.

**No order, no count.** An order whose every case ended as `not_an_order` is not counted, nor one that a second moderator called so as a whole.

**An order against content counts in the year a moderator entered it**, by the hub's own clock. By the day in the authority's mail, one that arrived on 31 December and was entered after the year was published would count nowhere.

**An order under silence counts in the year its silence ends.** The report says this every year, also when there was none. Otherwise a "1" in February could tell an author what article 11 forbids us to tell. The lawyer confirms it. An `information` order counts in the year of the answer.

## 9. What must never happen

| Never | What stops it |
|---|---|
| An order as a way to look at an account | It opens only public content, by the same check as a report. An `information` order shows nothing. There is no field to search with |
| Staff read what no case names | As today: a case opens its own content, and each reading is in the staff log |
| Somebody reads private messages | The hub has no key. An order cannot change that, and we build nothing that could |
| A silence nobody ends | Section 4: it ends by itself. Section 6: it asks every day |
| Data without an order | The command wants the order or the person. The staff log names the owner |
| One person invents an order | The form cannot prove an order. The staff log has who entered it and the order's id. The page of orders has the authority and the reference of each, and no route changes or removes one. The person concerned reads them too |

## 10. Build steps

Each is one change with its tests. The sizes are estimates. Before the hub opens to everybody: steps 1 to 7.

| Step | What | Needs | Tested by | Lines |
|---|---|---|---|---|
| 1 | **The waking. Done.** `orders.sh` with its unit and timer, `WAKE_URLS`, the mailbox's password through `keys.sh pack`; `docs/deploy.md` with the list, the drill and the calls; `docs/legal-texts.md` with the two notifications of section 1 | A mailbox | `deploy/prove/run.sh` with a real IMAP server: the calls at each time, silence once the mail is moved, a mailbox that is away | 400 |
| 2 | **Orders against content. Done.** A migration with the next free number, `POST` and `GET /moderation/orders`, the place in the queue, the decision's rules, `order_enter` and `order_answer` in the staff log, the late calls in `cases.sh`. | `terror-kept` merged | Postgres, through the routes; the calls in `deploy/prove/run.sh` | 700 |
| 3 | The page "Orders" in the admin app: the form, the time left, the texts for the authority | 2 | Component tests; one path in the browser suite | 600 |
| 4 | **Silence. Done.** One question, "may this be told", in every read that names a removal to its author or a reporter; the end by the worker. No event of its own: the present one goes out at the decision without an account, for the media module, and again with one at the end | 2 | One test that walks every such read, and fails for a new one that does not ask | 600 |
| 5 | **What the person reads. Done.** The order in the statement, in both languages; the order that falls | 2, 4 | Postgres; component tests | 450 |
| 6 | **Information. Done.** `--order`, `--records`, `--for-the-person`, telling the person, the day on which the alert asks | 2 | The command against Postgres | 600 |
| 7 | **The box and the note of section 7. Done.** | 2 | Postgres; component tests | 300 |
| 8 | **The numbers of section 8. Done.** | 2, 4 to 7 | As the present numbers | 400 |

**Step 1 comes first.** It waits for nothing, and it closes the gap that cannot be closed by hand: with it, a moderator who is awake can already remove the content within the hour, as section 2 says. Only silence would still be missing.

## 11. Questions

### For the owner

1. **Who is the second person on call?** Alone you cannot promise the hour. Recommendation: the hub does not open to everybody until two people are on the list and three drills in a row were answered within 20 minutes.
2. **An order that holds in one country only: do you decide each one yourself, with a lawyer?** Recommendation: yes. There is no way to hide something in one country alone.
3. **Should reports of a threat to life ring at night too?** Recommendation: no, they come as today, through `ALERT_URL`. The app tells people who report a danger to call the police themselves, which step 7 adds.
4. **May the yearly report show orders from 1 to 4 as they are?** Recommendation: yes.
5. **Who runs the mailbox?** Recommendation: a provider in the Union, with a password for this one mailbox.
6. **Does one owner alone answer an order for information, as section 6 says?** What is given away never comes back. Recommendation: yes while there are two people, since an order can come when the other sleeps, and the staff log names who did it. The alternative is a second person's yes before the command writes the file.

### For the lawyer

1. **Silence about account data (TDDDG, sections 22(5) and 24(4)).** Does it end, and when? May we tell the person once the authority has told them, or once it answers that nothing stands against it? How does it fit article 10(5) of the DSA? What do we answer somebody who asks under article 15 of the GDPR whether we gave their data away?
2. **Silence after a removal.** The author sees that the post is gone. Is "not found" without a reason lawful, and what may we answer to a direct question? May an order under article 9 of the DSA demand silence at all, and by which law (section 95a of the StPO is for a court alone)?
3. Is a missed hour excusable for a hub of two people with this on-call path, and what should they write down?
4. Is the order of section 3 right: remove first and check the sender afterwards, if the address is on the Commission's list?
5. May we decline an order that holds in one country because we cannot limit a removal to it?
6. Which of the hub's data are account data and which usage data? Does the push address belong to them? Do our messages make us a telecommunications service with duties of its own?
7. Which addressee do we name under the EBewMG, and what does its 8-hour deadline mean for a hub of two people?
8. Article 18: does "all relevant information available" ask for more than the case shows, without an order? May the account be deleted after we reported its threat? How do moderators pass on evidence of child abuse without committing an offence themselves?
9. Is the count by the end of the silence allowed under article 7 of Regulation 2021/784?
10. How long do we keep the entries about orders? Until the answer they stay as the cases do, without a limit.

## 12. Revisit when

- The lawyer answers question 1, or two orders for one country only have arrived.
- Three drills in a row miss 20 minutes, or spam rings more than once a week.
