# What the operator must write

Whoever runs a hub owes its readers five texts. This page says where they go, what each has to contain for this platform, and which facts of the code it has to state. It is a list to take to a lawyer. It is not legal advice, no lawyer has checked it, and it holds no text to copy.

## The files

`WS_API_LEGAL_TEXTS_DIR` is required: `ws-api` does not start without it, and `ws-worker` needs the same texts to charge monthly support. It names a folder that holds, for each document, a file in English, in German or in both:

| Document | English | German |
|---|---|---|
| Legal notice | `legal-notice.en.md` | `legal-notice.de.md` |
| Privacy statement | `privacy.en.md` | `privacy.de.md` |
| Terms | `terms.en.md` | `terms.de.md` |
| Community guidelines | `guidelines.en.md` | `guidelines.de.md` |
| Contact points for users and for authorities | `contact.en.md` | `contact.de.md` |
| Terms for people who give money, only on a hub that takes payments | `support.en.md` | `support.de.md` |

The first line of a file is the day from which the text applies, and the rest is text:

```text
Applies from: 2027-01-01

# A heading

## A smaller heading

A paragraph. A line break
in it stays, so a postal address keeps its lines.

- An item of a list
- An item with [a link](https://example.org/page)
```

- A link goes to an `https://`, `mailto:` or `tel:` address in ASCII, without spaces, backslashes or a user name before the host. A `)` in it is written `%29`.
- Everything else, HTML included, shows as it is written.
- The app puts the document's name above the text, so a file needs no heading with it.
- The hub reads the folder once, at start, and so does its worker. A changed text needs a restart of both. Readers can see the old one for five more minutes, except the terms and the terms for supporters, which the app reads past every cache.
- The hub does not start when one of the first five has no file, when the name of a `.md` file is none of these, or when a file has no date, no text or a link to another kind of address. Its message names the file and the reason.
- When a document exists in one language only, readers of the other get it with a sentence that says so. The welcome screen says the same about the terms.
- The word `none` in place of the folder is for development and tests: the hub publishes no texts, takes new accounts without an acceptance and records none. It logs one warning at start, and the app says that this server publishes none of the five.
- A hub without the terms for supporters takes no support: nobody sees "Support", as if it had no payment provider.

The app shows the texts at `/legal-texts/legal-notice`, `/legal-texts/privacy`, `/legal-texts/terms`, `/legal-texts/guidelines`, `/legal-texts/contact` and `/legal-texts/support`, to anyone, without an account.

**Keep every earlier version with its dates.** The hub keeps the terms somebody accepted and the terms for supporters somebody agreed to, see the next two sections, and of every other text only the current one.

## Which terms a person accepted

An account is created only with the acceptance of the terms, in the language the person was shown. The hub writes it down in the same transaction as the account: the version of the text, the age the person confirmed, the time by the hub's clock, and the request that said so, with its signature.

**The version is the SHA-256 of the hub's whole answer to `GET /legal/terms/{language}`,** so each language and each change of a word or of the date has its own. The app computes it from the text it shows. The operator gets the same number with:

```sh
curl -s "$HUB/legal/terms/de" | sha256sum
```

**Which text a version stands for** is in the table `identity.terms_texts`: the hub keeps the answer itself, once, when the first person accepts it. The table names no account and keeps its texts for good.

**When the terms change,** the hub takes the new ones from its restart on. Whoever still reads the old ones and presses the button gets no account, now or later from that request: the app reads the terms again, says that they changed, and offers the button under the new ones.

**Everybody with an account is told of the change.** While the hub serves none of the terms the account was made under, a notice above the app's screens says that the terms changed and leads to them, until the person dismisses it on that device. The next change shows it again. Every changed word counts, also a small one, and so do the first terms of a hub that had none.

**Nobody is asked twice.** The notice asks for no consent and blocks nothing, and signing in to an account that exists accepts nothing. The record names the terms the account was made under, and no later ones. Whether that is enough is for the lawyer, see the questions below.

## Terms for supporters

A person agrees to them with each payment, and the hub keeps the version with it, computed as for the terms and with the text in `payments.terms_texts`. They have to say at least:

- That support is a gift to a person who gives nothing for it, and that a payment is final except after fraud or a technical error.
- That the operator takes the payment, keeps a commission and passes the rest on after seven days at the earliest.
- When the money goes back: the recipient's account is deleted before that day, or they still cannot receive it 60 days after the payment.
- Which rights of a consumer apply, which is question 7 for the lawyer in [decision 0006](decisions/0006-money.md).

## Legal notice

A receipt for support holds this text as the name of who took the payment. The text has to name at least:

- Who runs the server: name, legal form, address, who represents it, register and number, VAT id where there is one.
- An email address and a second fast way to reach the operator.
- Who answers for editorial content, where the law asks for a person. The collections in Explore may be such content: the operator's staff choose the posts, order them and write a title. So the text names a person before the first collection opens, unless the lawyer says that it need not.

## Privacy statement

- The controller, the data protection officer where there is one, the purposes, the legal basis of each, the rights of the person and the supervisory authority.
- **What the hub stores and for how long.** [Data export and account deletion](data-export-and-deletion.md) lists it, with what stays after a deletion. The statement has to name at least these:
  - Which terms the person accepted and when, with the signed request that says so, until the account is deleted.
  - The account id with the time of its deletion, and the ids of its device keys, stay for good.
  - A handle stays reserved for 30 days after a deletion.
  - The email address of the account, if the person confirmed one, sealed under a key that is not in the database, with its language and the day. It goes with the account, but for one last mail, which keeps it for an hour at most. An address that the person removes or replaces gets one more mail, which keeps it for three days at most. Beside it lies what the person allowed: notices only, or the way back into the account too, with the day the hub took it, and how often the person switched that way back on or off on the last day they did. This stays when the address goes, until the account has a new key or is deleted. While somebody asks for a way back, the hub keeps when it began and the key of the device that asked, for 44 days at most, and nothing once it ended. When an account came back by mail, the signed record of it, with the time, stays in the history of the account's keys until the account is deleted, and everybody can read it there. The app shows it for 90 days on the profile and beside what the account publishes. In private messages it asks the people who knew the account, until they say that it is the same person. Whoever asks for a code for an address, also without an account, leaves the sealed address for up to 11 minutes, and a keyed hash of it for a day. Leave this out where your hub keeps no addresses.
  - For each passkey and key file that opens the account: its kind, a name and a day that the app chose when it made it, the id by which the person's password manager finds the passkey, the day the hub got it, the device that sent it and the day it first opened the account. With it lies the key to the account, sealed so that only that passkey or file opens it and the hub cannot. All of it goes when the person removes the passkey or the file, and with the account. A device that asks the others to let in a passkey of its own leaves that request for seven days at most.
  - When one device lets in another by a QR code, both leave sealed messages with the hub for ten minutes. They name no account, and the hub cannot read them.
  - Encrypted messages wait for a device for at most 30 days. The hub cannot read them, but it knows which accounts are in a group.
  - A photo, a video or a recording that somebody uploaded for a post and never published goes seven days after the hub registered it, or some days later where many wait. Until then it counts as their storage, and whoever kept its id can fetch the file. One for a story can be fetched only until the story would have ended, after 24 hours at the latest, and stops counting then. The file is deleted within two days after that, and the signed list that names it goes after the same seven days.
  - A story ends after 24 hours. One that somebody reported stays with its photo while its case is open, for 184 days after the decision, and while a complaint is open. Only moderators can see it then.
  - In a collaboration the other side approves a draft of a post or a story before it is published. The hub keeps the draft of a story, with its photo or video, for 191 days after the story was published, and both sides can see it. Whoever kept the id of the photo or video can fetch the file for as long. A draft that was not published goes 60 days after the last day of its part.
  - The members of an organisation can share drafts of posts. The hub keeps a draft with its photos, its video or its sound until a post is published from it, until an editor, an admin or an owner deletes it, or until 184 days after its last save. Every member can read it, and the operator could. Whoever kept the id of a file can fetch it for as long.
  - The place that a post is about, if its author chose one from the list. It is public like the post until they take it off or delete the post, and backups hold it until they expire. The platform takes no position from a device, a photo or a connection.
  - A post that a moderator removed stays while the removal stands. Moderators can see it with its photos, and its author can read its text. It goes with the account.
  - A post, a comment or a story that its author deletes is gone for everybody else at once, and so are the comments under a deleted post. If somebody reported it, moderators can still see its text and photos while its case or a complaint is open, and after a removal for 184 days. The export does not show it. It goes with the account.
  - Of what a moderator removed as terrorist content, or what an authority ordered removed as such, the hub keeps a copy with the account id and the handle for 184 days after the decision, or longer if an authority or a court asks for it, also when the author deletes it or the account. EU law asks for that (article 6 of Regulation (EU) 2021/784).
  - Reports, complaints and decisions stay without a limit today. So do the record about an account at the payment provider and the records of payments. The operator has to decide a limit.
  - The name and email address in a report of illegal content, whether it came with an account or without, go `WS_REPORTER_CONTACT_DAYS` days after the last decision about it, 184 by default, once no complaint in Whitespace is open. A complaint that somebody who lost the code of a report sends to your contact address does not stop that: keep what you need to answer it with your correspondence. The form says "at the earliest 184 days" and points here for the exact time.
- **Reports without an account.** Anyone can send one. The hub stores the report, the digest of the code that reads it, and for illegal content the name and email address, and with a complaint about the decision its text and that digest; it stores no network address and sends no email. The statement says who reads them, why, and for how long, to people who never made an account.
- **Network addresses.** The hub counts requests per address in memory and writes no address to its logs. What a proxy in front of it logs is the operator's to state.
- **The comment review.** The text and the language of every comment go to a model, without the writer's name. The statement says who runs the model's server. This platform's promise is that the operator does, on their own servers: check that `WS_REVIEWER_URL` points there.
- **Known pictures of child abuse**, only on a hub with `WS_SHIELD_USER`. The hub sends one to four fingerprints of each new picture to Shield, a service of the Canadian Centre for Child Protection in Canada: 32 bytes each, without the picture, the account or an address. The hub keeps with the picture's id that it was asked about. If Shield knows the picture, nobody sees the post or the story until a moderator decides, and the hub keeps a copy with the account id and the handle from then until 184 days after the decision, also when the author deletes it.
- **Who else gets data:** the hosting company, the payment provider where payments are on, the storage nodes people connect, and the mail provider once the hub writes emails. It reads the address and the text of each, and its own logs can name them for a while. No text names the account.
- **What the app keeps on the device:** the account's keys and the app's own state, and no cookie or tracker.
- What a person does when a device is lost, or when somebody else may have a passkey, a key file or the 24 words of theirs: the app lists the devices of the account and blocks one. On the device that made the account or on one signed in for 14 days, it also gives the account a new key. The person picks which passkeys and key files open the account afterwards. The others and the old words open nothing any more. A new key does not take back what somebody already read.
- Who keeps a passkey: the person's phone, password manager or security key, and not the operator. A password manager can copy it to the maker's servers, with the handle and the name of the web app's host.
- How a person gets a copy of their data and deletes the account: both are in the app, on the account screen (the deletion needs a passkey, a key file or the 24 words, on the device that made the account or on one signed in for 14 days), and somebody who has none of these asks at the contact point, where the operator has to be sure who they are.

## Terms

- Who may have an account: people of 16 or older. The app says so before an account is made and does not check it.
- What a person may not publish, with a reference to the community guidelines.
- That whoever publishes a video or a sound holds the rights to it: everything in it is their own, or everybody whose music, voice or picture is in it allows them to publish it. The app has the person tick this for each file. The hub does not learn of the tick and stores nothing about it, so only the terms bind the person to it.
- **How moderation works**, in plain words:
  - A model reviews each comment before anyone else sees it. It judges the manner, never the opinion, and lets a comment pass, sends it back to be rephrased or holds it.
  - The writer of a comment that was held or sent back can ask once for a person to look again. No further complaint follows.
  - Posts, profiles, stories and the public pages of organisations are not reviewed before they show. A moderator looks at them after a report and decides.
  - A removed post, comment, story, profile or public page of an organisation comes with a statement of reasons, in the app. For the page of an organisation every owner reads it.
  - The hub cannot take a private message back. After a report a moderator can warn whoever sent it. The person reads the messages at fault and the reasons, and that a report started it.
- **How the app orders what it shows.** Article 27 of the Digital Services Act asks for the main parameters of a recommender system in the terms. The app says the same beside each list. In Explore everyone sees the same, and neither likes nor views nor what a person did before play a part:
  - The sample draws posts of the last 24 hours at random, equally from every topic and at most three of each account. While there are few, it draws from the newest of any age.
  - The posts of a topic, and those about a place or one inside it, stand the newest first. Their authors choose the topic and the place.
  - The operator's staff choose the posts of a collection by hand, and their order. A collection runs for 30 days at most, nobody can pay for a place in it, and it takes no post that is marked as advertising.
- **That staff can choose a public post for a collection** and show it under a title of theirs. The author is told as it happens, and can take the post out or keep all of theirs out, in the app.
- **How a complaint works.** The person affected, and the person who reported, can contest a decision in the app, free of charge. Whoever reported without an account does so with the code of the report, at `/report-content`. A person decides, not a model. The code sets no last day for it. The law may ask for at least six months, so the terms must not promise less.
- **What happens to an account that breaks the terms.** The code holds two measures for what a person publishes, and the terms must name both, the numbers below and when each comes. For each, what the person sent before a measure is no breach after it: only content sent after the removal, the warning or the suspension it rests on can lead to the next one. In what follows a warning for private messages counts as a removal does.
  - A suspension for 1 to 184 days for illegal content, after an earlier removal of illegal content that stands, or after two earlier removals that count as in the next point.
  - The same suspension for a breach of the community guidelines, after two earlier removals of the person's content that stand, for either reason, each decided within the last 184 days. What was sent before a removal counts with it, not once more.
  - What a suspension stops and leaves. The person cannot publish, comment, like, follow, upload, start a conversation or change their profile, organisations and projects. They can still read, report, write in the conversations they are in, contest decisions, export their data and delete the account, and what they published stays. A reversal of an earlier removal does not end a later suspension by itself, so the person must contest the suspension too. A suspension is contested once. When that complaint is rejected first and a removal it rested on is reversed later, a moderator can end the suspension before its time, with reasons the person reads.
  - Closing the account for good, after an earlier suspension that stands and that no moderator ended early, for either reason, or without one where illegal content is so grave that no warning is due, whenever it was sent. The terms must say what counts as grave, because the moderator's word is all the code asks for.
  - What closing means: nobody sees the profile, posts, comments and stories any more, and the handle stays taken. The person can still sign in, read the decision and those on their own reports, contest them, export their data and delete the account. The closing itself deletes nothing. If it is reversed, the account shows again, except stories whose 24 hours are over and images the decision blocked, and unless another decision keeps it closed.
  - How long the operator keeps the data of a closed account that its owner does not delete. The code sets no time.
- **What happens to somebody whose reports are manifestly unfounded** (article 23(4) of the Digital Services Act asks for this in the terms, with examples). A moderator can call a report so when anybody can see that it has no ground, never one that was wrong in good faith. After a first one within 184 days can come a warning, and after a warning the hub can take no report from the account for 30 days. Reports of child sexual abuse, of violence or a threat, and of self-harm are always taken and never count. A person decides each step, and the reporter can contest it.
- **On a hub whose organisations have a voice** (`WS_OPEN_VOICES`): who may act for an organisation and that its owners answer for what it publishes, that an organisation whose owners all lose its main key and cannot prove its website can only be closed, and that nobody uses it for themselves after they left. The privacy statement then says that an organisation's owners and admins see which member published a post.
- **On a hub where organisations pay for work** (`WS_OPEN_PAID_WORK`): who the contract of the payer and the recipient is with, that the operator holds the money until the work is done and for how long, that silence after the agreed days is a yes, how an objection is decided and by whom, the commission, and who writes which invoice. The questions in section 12 of [decision 0011](decisions/0011-collaborations.md) and question 2 of [decision 0014](decisions/0014-vat-on-the-commission.md) need their answers first.
- An account's keys live on the person's devices, and a passkey, a key file or the 24 words bring them to a new one. Whoever loses all their devices and all of these loses the account, unless it allows the way back by an email address. The operator cannot restore it.
- What creators and supporters agree to where payments are on. [Decision 0006](decisions/0006-money.md) holds the open questions.
- How the terms change, and from when new ones hold for somebody who has an account. The app tells them with a notice and asks for no new consent, and the hub records only the acceptance an account was made with. Nobody gets an email or a push about it.

## Community guidelines

- What is welcome, and what a moderator removes.
- That the topic of a post has to fit it, and that a moderator can take a wrong one off while the post stays. A decision about a topic rests on this sentence, so the guidelines need it before the first one.
- That the place of a post has to fit it, that it does not say of somebody else where they are, and that a moderator can take such a place off while the post stays. A decision about a place rests on this sentence, so the guidelines need it before the first one.
- That whoever is paid for a post or a story, with money or in another way, sets the label for paid partnerships, and that a moderator can mark one that lacks it as advertising while it stays. A decision about a missing label rests on this sentence, so the guidelines need it before the first one. What counts as advertising is question 4 for the lawyer.
- That repeated breaches lead to a suspension and then to a closed account, with a reference to the terms, which hold the numbers. The hub does not check that either text says it.
- The five reasons of the comment review, in the sense of [the comment guideline](comment-guideline.md), which is what the model reads: personal attack, mockery, demeaning language, threat, sexual remark. A change there needs the same change here.
- That the review is a model and gets sarcasm wrong now and then: it can send back a joke that was fair, and let mockery through that sounds kind. Whoever's comment was stopped can ask for a person, and anyone can report one that got through.
- The categories the app offers in a report, and what happens after one.
- That the person reported does not learn who reported.

## Contact points

- **For users:** an electronic way to reach a person directly, not only a machine. Reports under the [code of conduct](../CODE_OF_CONDUCT.md) of the repository arrive here too.
- **For authorities,** the European Commission and the European Board for Digital Services: an electronic address, and the languages it takes, at least one of them an official language of the country where the operator sits.
- For orders to remove terrorist content, which leave one hour: an address that somebody reads at any hour. [The mailbox for authorities](deploy.md#the-mailbox-for-authorities) calls people when a mail arrives there.
- **Two reports to German authorities, before the hub opens and after each change.** To publish the address is not enough. An operator in Germany sends the address for orders against terrorist content to the Bundeskriminalamt and the Bundesnetzagentur. It also names an addressee for orders for data by Regulation (EU) 2023/1543 to the Bundesamt für Justiz, at the latest six months after the opening. [Decision 0009](decisions/0009-orders-of-authorities.md) names the sources.
- **For a report without an account.** The app takes one at `/report-content`, and the contact page links there. The complaint about the decision goes there too, with the code. The page still has to name an address for the complaint of somebody who lost the code, which nobody can give again, for a profile shown to signed-in people only, which cannot be reported there, and for people who cannot use the app. It should ask for the reference of the report and never for its code.

## Questions for the lawyer

1. **Is the record of the accepted terms enough, and may it go with the account?** The hub records what "Which terms a person accepted" says, and deletes it with the account. It shows that the key of that account signed the acceptance of that text. It does not show who held the device, or that another client of the hub showed the text.
2. Is the sentence "you must be at least 16" enough, or does the law ask for a check of age?
3. Is it enough to show a person the terms in a language other than the app's, with a sentence that says so?
4. **What may the platform say about a post or a story that it holds to be advertising without a label?** The words below are neutral proposals. Do they say too much about the author, and are they enough for the duties of the platform? When must the author set the label: only for money, or also for a product they got for free, and for their own shop?
   - The mark beside the content, as the platform's word: "Whitespace considers this advertising", in German "Whitespace hält das für Werbung".
   - The category of the report: "Advertising without a label", in German "Werbung ohne Kennzeichnung".
4. How long may or must reports, complaints and decisions be kept?
5. Does the sentence beside the button point to the privacy statement clearly enough, given that the person does not accept it but is told of it?
6. The hub sends no email about a report to somebody without an account. Somebody who reports illegal content without an account gets the confirmation and later the decision on a page, with a code shown once. Is that enough for article 16, paragraphs 4 and 5, given that they left an email address?
7. The name and address in a report of illegal content go 184 days after the last decision about it, once no complaint is open (`WS_REPORTER_CONTACT_DAYS`, which can be longer and not shorter). The reason is that a decision can be contested for six months. Is that long enough for a dispute in court or before a settlement body, and may it be that long, given that somebody without an account cannot end it sooner?
8. **Is the reservation of text and data mining valid?** The hub and the app say it in `robots.txt`, in a header and in the page ([what the hub and the app ask of crawlers](../README.md#what-the-hub-and-the-app-ask-of-crawlers)). Article 4(3) of Directive (EU) 2019/790 asks for a reservation by the rightholders, who are the people who publish, not the operator. Do the terms have to let the operator reserve it for them, are these forms "appropriate" and machine-readable in the sense of the article, and does a photo need its own when a storage node with other software serves it without the header?
9. Somebody who lost their keys asks for a copy of an account's data or for its deletion. The hub knows no name of theirs, and an email address only if they gave one. What proof is enough, may the operator refuse without it, and what do a parent, an heir and an authority have to show? [The guide](deploy.md#when-somebody-who-cannot-sign-in-asks) says what can be checked.
10. **Is a notice enough when the terms change?** Article 14(2) of the Digital Services Act asks to inform the users of a significant change. The app shows the notice at the next start and does not record who saw or dismissed it. Does a change also need a new consent, a time before it holds, or a record of the notice?
11. **May the export be silent about a deleted post, comment or story that the hub still keeps for a case?** To the person, the export shows it as deleted, like every other, and leaves out a story that ended and a comment that went with its post. If it showed the content, or said that something is missing, the author would learn that somebody reported them. Is article 15(4) of the GDPR, the rights of others, a sufficient reason, and is it enough that the question before the deletion, the privacy statement and nothing else says that this can happen?
12. **What follows from collections in Explore?** The operator's staff choose, order and praise posts of others. [Decision 0012](decisions/0012-explore-collections-and-places.md#8-questions-for-the-lawyer) asks whether the operator then answers for these posts as for its own, who must be named, and whether telling the author is enough.
13. **Is the box for the rights to a video or a sound enough?** The app does not publish the file before the person ticks "Everything in this file is my own, or everybody whose music, voice or picture is in it allows me to publish it", in German "Alles in dieser Datei ist von mir, oder alle, deren Musik, Stimme oder Bild darin vorkommt, erlauben mir, sie zu veröffentlichen". It asks nothing for photos and text, and there is no record of the tick. In a draft that the members of an organisation share, whoever adds the file ticks it before the others see it, and whoever posts the draft ticks it again. Do the terms need more than the sentence above, and does the operator need a record?
14. **May the hub keep shared drafts of an organisation that nobody can report?** Its members read them, at most 184 days after the last save, and nobody else does. The app offers no report of a draft, and staff have no route that shows one. Where the operator uses a list of known pictures, the hub shows nobody a photo that the list knows, but it opens a case only once somebody publishes the photo. Is that enough for content that is stored and not published, and what must the operator do when a member writes to it about a draft?

## Decisions

- **The texts are files in a folder, read at start.** The operator can keep them in version control, and the hub needs no table, no staff route and no editor. Rejected: texts in the database, written in the admin app.
- **All five or none.** A hub with a missing text does not start, so an operator learns of it before a reader does. Rejected: publishing a part, where a page and the sign-up would each need words for one missing text.
- **The hub reads the files into headings, paragraphs, lists and links.** No text can bring markup or code into a page, and an error shows at start. Rejected: HTML; and reading the format in the app, where the first reader would find the error.
- **The reader's language is part of the address, `GET /legal/{document}/{language}`,** so any cache can hold the answer. Rejected: choosing by `Accept-Language`, which is the browser's language and not the one the person chose in the app.
- **A missing language is answered with the other one, and the answer names it.** Rejected: a 404, which leaves the reader with nothing to read.
- **The app computes the version from the text it shows.** The hub cannot give a text another text's version, and a person's request names what was on their screen. Rejected: a version the hub or the operator names, which the app would pass on unchecked; and a hash of the operator's file, which no reader sees.
- **The hub says that the terms changed in the list of the account's devices,** which the app reads at each start anyway, and the app keeps the dismissed versions with its other notices. Rejected: a read of its own at each start; and comparing the versions in the app, which would have to know what the account accepted.
- **The hub keeps each accepted text.** Rejected: only the operator's archive, where a lost file leaves a number that says nothing.
- **The device signs the acceptance, and the hub keeps that request.** It is part of the request that creates the account, which the device key signs anyway, so the hub cannot claim later that somebody accepted another text. Rejected: a row the hub writes on its own word; and a statement by the root key, a new signed structure that proves no more.
- **A hub without texts needs the word `none`.** Rejected: a warning alone, which an operator who opens the hub to people can miss; and refusing accounts on such a hub, which stops development and tests.
