# What the operator must write

Whoever runs a hub owes its readers five texts. This page says where they go, what each has to contain for this platform, and which facts of the code it has to state. It is a list to take to a lawyer. It is not legal advice, no lawyer has checked it, and it holds no text to copy.

## The files

`WS_API_LEGAL_TEXTS_DIR` names a folder that holds, for each document, a file in English, in German or in both:

| Document | English | German |
|---|---|---|
| Legal notice | `legal-notice.en.md` | `legal-notice.de.md` |
| Privacy statement | `privacy.en.md` | `privacy.de.md` |
| Terms | `terms.en.md` | `terms.de.md` |
| Community guidelines | `guidelines.en.md` | `guidelines.de.md` |
| Contact points for users and for authorities | `contact.en.md` | `contact.de.md` |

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
- The hub reads the folder once, at start. A changed text needs a restart, and readers can see the old one for five more minutes.
- The hub does not start when a document has no file, when the name of a `.md` file is none of the ten, or when a file has no date, no text or a link to another kind of address. Its message names the file and the reason.
- When a document exists in one language only, readers of the other get it with a sentence that says so. The welcome screen says the same about the terms.
- With the setting unset, the hub logs one warning at start, and the app says that this server publishes none of the five.

The app shows the texts at `/legal-texts/legal-notice`, `/legal-texts/privacy`, `/legal-texts/terms`, `/legal-texts/guidelines` and `/legal-texts/contact`, to anyone, without an account.

**Keep every earlier version with its dates.** The hub holds only the current one and does not record who accepted which (see "Questions for the lawyer").

## Legal notice

- Who runs the server: name, legal form, address, who represents it, register and number, VAT id where there is one.
- An email address and a second fast way to reach the operator.
- Who answers for editorial content, where the law asks for a person.

## Privacy statement

- The controller, the data protection officer where there is one, the purposes, the legal basis of each, the rights of the person and the supervisory authority.
- **What the hub stores and for how long.** [Data export and account deletion](data-export-and-deletion.md) lists it, with what stays after a deletion. The statement has to name at least these:
  - The account id with the time of its deletion, and the ids of its device keys, stay for good.
  - A handle stays reserved for 30 days after a deletion.
  - Encrypted messages wait for a device for at most 30 days. The hub cannot read them, but it knows which accounts are in a group.
  - A story ends after 24 hours. One that somebody reported stays while its case is open, for 184 days after the decision, and while a complaint is open.
  - A post that a moderator removed stays while the removal stands, also after its author deleted it, and moderators can read it. It goes with the account.
  - Reports, complaints and decisions stay without a limit today, with the name and email address in a report of illegal content, whether it came with an account or without. So do the record about an account at the payment provider and the records of payments. The operator has to decide a limit.
- **Reports without an account.** Anyone can send one. The hub stores the report, the digest of the code that reads it, and for illegal content the name and email address; it stores no network address and sends no email. The statement says who reads them, why, and for how long, to people who never made an account.
- **Network addresses.** The hub counts requests per address in memory and writes no address to its logs. What a proxy in front of it logs is the operator's to state.
- **The comment review.** The text and the language of every comment go to a model, without the writer's name. The statement says who runs the model's server. This platform's promise is that the operator does, on their own servers: check that `WS_REVIEWER_URL` points there.
- **Who else gets data:** the hosting company, the payment provider where payments are on, and the storage nodes people connect.
- **What the app keeps on the device:** the account's keys and the app's own state, and no cookie or tracker.
- How a person gets a copy of their data and deletes the account: both are in the app, on the account screen.

## Terms

- Who may have an account: people of 16 or older. The app says so before an account is made and does not check it.
- What a person may not publish, with a reference to the community guidelines.
- **How moderation works**, in plain words:
  - A model reviews each comment before anyone else sees it. It judges the manner, never the opinion, and lets a comment pass, sends it back to be rephrased or holds it.
  - The writer of a comment that was held or sent back can ask once for a person to look again. No further complaint follows.
  - Posts, profiles and stories are not reviewed before they show. A moderator looks at them after a report and decides.
  - A removed post, comment, story or profile comes with a statement of reasons, in the app.
- **How a complaint works.** The person affected, and the person who reported, can contest a decision in the app, free of charge. A person decides, not a model. The code sets no last day for it. The law may ask for at least six months, so the terms must not promise less.
- **What happens to an account that breaks the terms.** The code holds two measures, both only for content that breaks the law, and the terms must name both and when each comes:
  - A suspension for 1 to 184 days, after an earlier removal of illegal content that stands.
  - Closing the account for good, after an earlier suspension that stands, or without one where the content is so grave that no warning is due. The terms must say what counts as grave, because the moderator's word is all the code asks for.
  - What closing means: nobody sees the profile, posts, comments and stories any more, and the handle stays taken. The person can still sign in, read the decision, contest it, export their data and delete the account. The closing itself deletes nothing. If it is reversed, the account shows again, except stories whose 24 hours are over and images the decision blocked, and unless another decision keeps it closed.
  - How long the operator keeps the data of a closed account that its owner does not delete. The code sets no time.
- An account's keys live on the person's device. Whoever loses them loses the account, and the operator cannot restore it.
- What creators and supporters agree to where payments are on. [Decision 0006](decisions/0006-money.md) holds the open questions.
- How the terms change. The app has no step for a new consent yet.

## Community guidelines

- What is welcome, and what a moderator removes.
- The five reasons of the comment review, in the sense of [the comment guideline](comment-guideline.md), which is what the model reads: personal attack, mockery, demeaning language, threat, sexual remark. A change there needs the same change here.
- The categories the app offers in a report, and what happens after one.
- That the person reported does not learn who reported.

## Contact points

- **For users:** an electronic way to reach a person directly, not only a machine.
- **For authorities,** the European Commission and the European Board for Digital Services: an electronic address, and the languages it takes, at least one of them an official language of the country where the operator sits.
- For orders to remove terrorist content, which leave one hour: an address that somebody reads at any hour.
- **For a report without an account.** The app takes one at `/report-content`, and the contact page links there. The page still has to name an address for a complaint about the decision, for a story, which cannot be reported there yet, and for people who cannot use the app. It should ask for the reference of the report and never for its code.

## Questions for the lawyer

1. **Must the operator be able to prove that a person accepted the terms, and which version?** The hub records neither. It knows when each account was made, until the account is deleted, and the app makes one only by the button beside the sentence that accepts the terms. With the operator's own archive of dated texts, that shows which version applied. Another client of the hub can make an account without that sentence. Is this enough?
2. Is the sentence "you must be at least 16" enough, or does the law ask for a check of age?
3. Is it enough to show a person the terms in a language other than the app's, with a sentence that says so?
4. How long may or must reports, complaints and decisions be kept?
5. Does the sentence beside the button point to the privacy statement clearly enough, given that the person does not accept it but is told of it?
6. The hub sends no email. Somebody who reports illegal content without an account gets the confirmation and later the decision on a page, with a code shown once. Is that enough for article 16, paragraphs 4 and 5, given that they left an email address?
7. How long may or must the name and address in such a report be kept, given that its sender cannot delete an account to end it?
8. **Is the reservation of text and data mining valid?** The hub and the app say it in `robots.txt`, in a header and in the page ([what the hub and the app ask of crawlers](../README.md#what-the-hub-and-the-app-ask-of-crawlers)). Article 4(3) of Directive (EU) 2019/790 asks for a reservation by the rightholders, who are the people who publish, not the operator. Do the terms have to let the operator reserve it for them, are these forms "appropriate" and machine-readable in the sense of the article, and does a photo that a storage node serves without the header need its own?

## Decisions

- **The texts are files in a folder, read at start.** The operator can keep them in version control, and the hub needs no table, no staff route and no editor. Rejected: texts in the database, written in the admin app.
- **All five or none.** A hub with a missing text does not start, so an operator learns of it before a reader does. Rejected: publishing a part, where a page and the sign-up would each need words for one missing text.
- **The hub reads the files into headings, paragraphs, lists and links.** No text can bring markup or code into a page, and an error shows at start. Rejected: HTML; and reading the format in the app, where the first reader would find the error.
- **The reader's language is part of the address, `GET /legal/{document}/{language}`,** so any cache can hold the answer. Rejected: choosing by `Accept-Language`, which is the browser's language and not the one the person chose in the app.
- **A missing language is answered with the other one, and the answer names it.** Rejected: a 404, which leaves the reader with nothing to read.
- **The hub does not record which terms a person accepted.** Rejected until a lawyer says it is needed: a version and a time for each account.
