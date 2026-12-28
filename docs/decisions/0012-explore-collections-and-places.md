# 0012: Explore, collections and places

Status: proposed, 2026-12-24. Built so far, by the table of section 5: all steps. We build what it recommends, and the owner confirms the questions of section 7 later.

The [plan](../PLAN.md) says that Explore "mixes editorial collections, topic and place browsing, and a random sample". The sample and the topics are built. This is about the other two.

Marks: **[code]** read in this repository on 2026-12-24, **[law]** read in a public copy of the text, **[data]** counted in the public data on that day, **[?]** not checked. Everything else is a decision. This is not legal advice.

## Decision

**A collection** is a short list of public posts with a title and a sentence, chosen and ordered by staff with a role of its own, for 30 days at most. Its authors are told and can leave with one tap. It holds no advertising.

**A place** is a country, a region or a town of a fixed list that ships with the hub. An author can say that a post is about it. Nothing suggests one, and taking it off leaves no trace in the hub's tables. The list holds no region or town with fewer than 100,000 people, except Nicosia, the capital of Cyprus.

Both are the same for every reader. The sample of recent posts stays as it is and asks for neither.

## 1. Where this meets what exists

| What exists | What follows |
|---|---|
| A moderator may not "browse accounts or content that no case names" (plan, roles) | Moderators cannot edit collections. A new role does |
| "Editor" is a role in an organisation **[code]** | The staff role is called `curator`, and the app says "the Whitespace team" |
| "Places" already means the pages where a post shows: `store/places.rs`, the member `places` of the export, `apps/mobile/src/places` **[code]** | In code and routes a place of this document is an `area`. People read "place", in German "Ort" |
| The first publication request is kept with its body until the post is deleted, so the first topic stays there and in the export after a change **[code]** | An area is personal data, so it must not be in that request. It has a request of its own, which the hub does not keep |
| An ordering function gets an `OrderingInput` with public attributes, follows and a seed (plan) | The order of a collection is none of these. It is a stored position, as the drawn sample is, under a rule with a name of its own. The plan gets a sentence |
| The staff log never holds content (plan) | It names the collection and the post by id. Titles and sentences are not in it |
| The admin app sends only signed requests, with listed exceptions (`AGENTS.md`) | The curator's reads are signed staff routes. To verify a post, the app also reads the root key of its author unsigned, as for a reported one, so the list of exceptions names that read for a curator's post too |
| The posts README lists "an account's choice to stay out of explore" as open | This decides it for collections only, not for the sample |

## 2. Collections

**Who.** A role `curator` with one permission, `curate`. An owner holds it too, as every permission. A curator sees no case, no payment and no staff list. Rejected: the moderator's role, because whoever decides about removals should not also hand out attention, and the plan keeps moderators away from content without a case. Rejected: owners alone, who would have to share their key for daily work.

**How a curator finds posts.** As a reader, in the app, with an account of their own or none. They paste the link of a post into the admin app. The hub gets no view that searches or browses for staff, and nothing shows a like, a view or a follower: the staff read answers what the public read of a post answers, which has no counts **[code]**. The curator reads there the author, the text, the alt texts and the labels, and sees the pictures in the app. Rejected: a feed for curators in the admin app, a second Explore for staff that would soon ask for figures.

**What one holds.**

| | Limit | Why |
|---|---|---|
| Title | 60 characters, in German and in English | Both are required, because a collection is the same for everybody |
| Sentence | 200 characters, in both languages | It says what the posts have in common |
| Posts | 3 to 20 | One page. Fewer than three is praise of one account |
| Posts of one account | 1 | As the sample limits an account, to 3 |
| Running at once | 6 | They stand above the topics and must not push the sample away |
| Time | An end is required, 30 days ahead at most | Nothing stays up because nobody looked |

Titles and sentences are plain text without links.

**Which posts.** Those that Explore could show: published, not withheld, not a highlight, read by everyone by the same check as every public read (`places::shown` **[code]**). So a post in a private project is refused. A post whose author shows it to signed-in people only is taken, and a reader without a reading pass does not find it, as in Explore.

**No advertising.** A post with the paid-partnership label is refused, and so is one with the hub's mark of an advertisement. If a moderator marks it later, it leaves at once. This does not contradict principle 1, by which a labelled post reaches people like any other: a collection is not reach that posts have by themselves, it is a gift of the platform, and no payment may lead into one. The hub cannot see that somebody paid a curator in private, nor that a curator chose their own post, because staff ids are tied to no account. The guide for curators forbids both, and the log shows who chose. Rejected: taking labelled posts, which would make a collection worth paying for.

**Order.** Posts stand as the curator put them. Collections stand by their start, the newest first. The line "How this is sorted" says: "Chosen and ordered by the Whitespace team. Nobody can pay for it, and the numbers of likes and views play no part. Everyone sees the same."

**The author.** When a post goes into a collection, its author gets one notification, which names the post. The app reads the title and the end from the hub, so a change by a curator leaves no wrong copy, and lists for the author which collections show a post of theirs. For a post of an organisation its editors, admins and owners get it. Two switches, both open at first:

- "Not this post": it leaves every collection at once, and no curator can add it again.
- "None of my posts", in the account settings: the same for all, also later ones. A page has its own, for its admins and owners.

Nobody is told when a curator takes a post out or a collection ends. Rejected: asking the author first. It is the more careful way, but a post waits for days, a "no" must be explained to the curator, and the post is public already. The owner and the lawyer decide (questions 2 and C).

**What changes underneath.**

| What happens | What follows |
|---|---|
| The author deletes the post or the account | The entry goes in the same transaction as the post |
| A moderator removes the post | It is gone at once, and back in its place after a reversal |
| The account is closed, or the page is not shown | Its post is left out while that lasts |
| The post moves into a private project | It is left out while the project is private |
| Fewer than 3 posts are left for a reader | The collection does not show to them |
| A reader blocked the author | Their device leaves the post out, as in Explore. The hub does not learn who reads |

**Comments and likes** are those of the post, and its author closes them as always. A collection has none of its own, and nobody can follow it.

**The staff log.** One entry for each act: `collection_open`, `collection_edit` for words or the end, `collection_add` and `collection_take` for each post, `collection_order`, `collection_close`. The first two and the last two name the collection, the other two the collection and the post. For that `StaffResource` gets two kinds. It holds single ids today **[code]**.

**One request holds the whole collection.** The curator prepares it on their device, and `PUT` sends words, end and posts in order, with the number of the version they read. The hub works out what changed and logs that, and refuses a version that is not the newest, so two curators do not overwrite each other. A repeat changes and logs nothing. Rejected: drafts on the hub with their own states, and a route for each change, which shows readers half a collection. Rejected: a start in the future, until somebody misses it.

**Kept.** An ended collection answers 404 to readers at once. Its rows stay for 184 days, so that a complaint or a court can be answered, and curators can read them. Then the worker deletes them. The log keeps the ids. The author's export names each collection of a post with title, start and end, and both switches.

## 3. Places

**What it says.** "This post is about Leipzig", not "I am in Leipzig". The question in the composer is "Which place is this about?", it starts empty, and under it stands: "Everyone can read this. It need not be where you are." The app does not remember the last choice. Rejected: a position from the device, from the photo or from the address of the connection, however coarse. The hub refuses photos with GPS data already **[code]**.

**The list.** Three kinds, each inside the one before:

| Kind | Which | Entries |
|---|---|---|
| Country | Every country and territory with an ISO code | 250 |
| Region | The first level of division, from 100,000 people, in 32 European countries: the EU, the EEA, Switzerland and the United Kingdom | 372 |
| Town | From 100,000 people in the town or in the municipality of its name, in the same 32 countries. Nicosia is in as a capital, although its municipality alone has fewer | 516 |

A town that is its own region, such as Berlin or Wien, stands once, as a region.

*Why 100,000.* A place with few people points at a person. The official first level is no protection: Slovenia has 212 municipalities there, some with a few hundred people, of which 2 pass the limit, and 8 Swiss cantons do not **[data]**. Whoever writes about a smaller place says the region, or the country. Countries are the one exception, or Liechtenstein could not be said at all. Rejected: a limit of 15,000, which has several times as many entries, most of them empty for years, and points at smaller groups. Rejected: districts of large towns.

*Why these 32 countries first.* Somebody has to read the list line by line, because the data has mistakes (below). About 1,200 lines can be read, the 7,500 of the whole world cannot. Each further country is a small change of the file. Rejected: Germany, Austria and Switzerland alone, which tells everyone else that this is not for them.

**Where the names come from.**

| Source | Licence | Found **[data]** |
|---|---|---|
| Unicode CLDR | Unicode-3.0, in `deny.toml` already. The notice must ship with it | Regions by ISO code, 3,590 worldwide, German names for all but 47, English for all. Usual names, "Zürich" and not "Kanton Zürich". No populations |
| Wikidata | CC0, no notice needed | Populations, and towns with both names. For Germany 81 towns, of which one, Altona, is a part of Hamburg today. For the Netherlands none, because their towns are of another class there. A name in all languages alike often stands under the language `mul` alone |
| GeoNames | CC BY 4.0, attribution needed | 5,885 towns from 100,000 people, 80 of them in Germany. German names only in a second file, not opened **[?]** |
| Natural Earth | Public domain by its terms, which we read in copies only **[?]** | 7,342 towns with both names, but 32 of the 80 German ones are missing, among them Bochum and Aachen |

**We take CLDR for countries and regions, and Wikidata for populations and towns.** A script in the repository makes the file from saved answers and a person reads what changed. The build and the hub read only the committed file, about 60 KB. Neither ever asks a source. Rejected: GeoNames as the source. It is more complete, but its attribution would have to follow the names into every client and copy. It serves to notice a missing town.

Which country a region belongs to follows ISO 3166 as CLDR has it, and the document of the file says so. With regions in these 32 countries only, few disputed borders are touched.

**An id never changes its meaning.** It is the ISO code for a country and a region (`de`, `de-sn`) and the Wikidata number for a town (`q2079`), so a renamed town keeps its posts. An id that left the list reads as no place, like a topic.

**Whose.** Posts of people and organisations, also in a project. In a private project its members read it, and no list of a place has the post until the project is public, as with topics **[code]**. A post has one place at most.

- **Stories: no.** A story is about now, so its place is where somebody is at this moment.
- **Pages of people, organisations and projects: no.** A town on a page is a place of residence or business. That is another question, with other answers.
- No list shows one account's posts by place, and there is no map. Either would draw a picture of somebody's movements.

**Saying it.** `PUT /posts/{post_id}/area` with `{"area": "de-sn"}` or `null`, signed, for the author, and for an organisation its editors, admins and owners. The composer sends it right after the publication. If that fails, the post stands without a place, and the app says so and offers to try again. After a lost answer the hub may have it, and the app says that it does not know. No signature of the post covers it, so it can go: it is the hub's word, as the topic is. The hub keeps the current word alone, and backups keep an old one until they expire. Rejected: a member of the publication, as the topic is, because the hub keeps that request. Rejected: inside the signed post, where nobody could take it back.

**Browsing.** Under the topics Explore has one button, "Places". It opens the countries, then the regions and towns of one, by name, with a field that filters. A place shows its posts, the newest first, and those of all places inside it. "How this is sorted" says: "Posts whose authors chose this place or one inside it, the newest first. Nothing else decides the order."

The app fetches the whole list and searches in it on the device, so the hub never learns what somebody typed. It learns which place is opened, by an unsigned request, as with topics. Rejected: a search route.

**Empty places.** Most will be empty at first. The list therefore names the places that have at least 10 posts from at least 4 accounts that everyone reads, worked out once an hour. The app shows those first, under "With posts", and the rest below. It is a yes or no about a place, and no count of a person. Rejected: the number of posts, which would rank places by size.

**A moderator** can take a place off a post that it does not fit, or that says of somebody else where they are, as an outcome of a case, `area_removed`. It works as `topic_removed` does **[code]**: the post stays, the author gets the reasons and can complain, the same place is refused while the decision stands, and it counts for no suspension. For that the hub keeps the removed id until the post is deleted or the decision reversed. Rejected: removal of the whole post as the only answer, which is too much for a wrong town. An address or a street in the text is a matter for that removal.

**Export and deletion.** The export of a post has `area` with the id, the place around it and both names, and no such member without a place. Deleting the post clears it. The search of posts does not look at it.

## 4. Routes and tables

Those of a step that is built stand as they were built.

- `GET /posts/collections`, unsigned, with a reading pass: the running ones: id, both titles and sentences, end.
- `GET /posts/collections/{id}`, unsigned, with a reading pass: one with its posts in order, rule `chosen_by_staff`, no pages.
- `GET /posts/collections/mine`, signed by the account: which of its posts are in which, and both switches.
- `PUT /posts/{post_id}/collections`, signed by the author, `organisation` as elsewhere: "Not this post", on or off. `GET` of the same path says which.
- `PUT /posts/collections/mine`, signed by the account, for a page its admins: "None of my posts", on or off.
- `GET /posts/staff/collections`, signed by staff, `curate`: all that are kept, each with its posts and with who changed them last as staff id.
- `GET /posts/staff/candidates/{post_id}`, signed by staff, `curate`: the post as readers get it, and why it would be refused.
- `PUT /posts/staff/collections/{id}`, signed by staff, `curate`: the whole collection. `DELETE` of the same path closes it.
- `GET /posts/areas`, unsigned: the list, and the ids of those with posts.
- `GET /posts/by-area/{area}`, unsigned, with a reading pass: the posts, `newest_first`, cursor kind 09.
- `PUT /posts/{post_id}/area`, signed by the author, `organisation` as elsewhere: sets or clears it.

Each new unsigned read of posts joins the test `every_unsigned_read_of_content_asks_who_may_read_it`, and each route that names a post joins the test for private projects.

Both live in the posts module. Rejected: a module of their own. It would have to ask posts for every page, and could not leave a collection in the transaction that deletes a post. The list of areas is a type in `ws-core` beside `Topic`, because the moderation module names an area too.

Tables, all in the schema of posts: `collections` (words, start, end, version), `collection_posts` (collection, post, position), `kept_out` (accounts), and on `posts` the columns `area`, `areas_removed` and `not_in_collections`. "Has posts" is one row for each area that has them, renewed every hour. `GET /posts/by-area` walks one index for each place inside the asked one, as the feed does for each account it follows **[code]**. Germany has 93, and a test of the query's plan holds each to one batch.

**Migrations:** posts 6 (collections, the switches, the area, its index on its own, "has posts", the removed ids), staff 1 (the role is in a `CHECK` **[code]**), notifications 2 and moderation 1 (new words).

## 5. Building it

Lines of source without tests, from what the topics took: 750 with tests in the app, 1,200 with tests in the hub **[code]**. The data file is not counted.

| Step | What | Needs | Lines |
|---|---|---|---|
| 1 | The role `curator`, its permission and the words of the log, in the hub and in the admin app's lists | Nothing | 200 |
| 2 | Hub: tables, the staff routes, limits, versions, log | 1 | 500 |
| 3 | Hub: the public reads, what is left out, deletion, export, the end after 184 days | 2 | 400 |
| 4 | Hub: telling the author, both switches | 3 | 350 |
| 5 | Admin app: the section of collections | 2 | 450 |
| 6 | App: collections in Explore, one collection, the notification, both switches | 4 | 450 |
| 7 | The script, the file of places, the type in `ws-core`, the notice of CLDR | Nothing | 300 |
| 8 | Hub: setting a place, the list, posts by place, export | 7 | 450 |
| 9 | App: the choice in the composer and under a post, browsing | 8 | 500 |
| 10 | Hub: which places have posts | 8 | 200 |
| 11 | Hub: `area_removed` with statement, complaint and reversal | 8 | 350 |
| 12 | Both apps: the same | 9, 11 | 200 |
| | Together | | 4,350 |

The two halves need nothing of each other. The app offers a place only once step 11 is in, so that nobody receives a kind of content that moderators cannot act on. Collections open to readers with step 6, not before authors can leave.

## 6. Texts that change

The plan (role table, Explore, the sentence about `OrderingInput`), the staff protocol and README, the posts and moderation READMEs, `docs/data-export-and-deletion.md`, and `docs/legal-texts.md`: the privacy statement names the place of a post, the terms name how Explore orders, the guidelines say that a place has to fit, and the legal notice names who answers for collections. A short guide for curators is new: read the whole post, whose rights and which people are in the picture, no post of your own, no gifts.

## 7. Questions for the owner

1. **Is `curator` a role of its own?** Recommendation: yes. One person can hold it beside another role.
2. **Are authors told and can leave, or asked first?** Recommendation: told. If the lawyer says otherwise, step 4 becomes a question to the author.
3. **Is advertising kept out of collections, although it is labelled?** Recommendation: yes.
4. **Are the limits right:** 6 at once, 20 posts, one for each account, 30 days? Recommendation: start so. They are constants.
5. **Is 100,000 people the smallest place?** Recommendation: yes. A lower limit can follow, a higher one takes places off posts. It holds for regions and towns, Nicosia apart, and not for countries: the list has the Pitcairn Islands, Tokelau, Niue and Vatican City, where a place can point at a person, and territories where nobody lives for good, such as Bouvet Island.
6. **The EU, the EEA, Switzerland and the United Kingdom in detail and the rest of the world by country at first?** Recommendation: yes.
7. **No place on stories and on pages?** Recommendation: yes, for the reasons in section 3.
8. **May the app say which places have posts?** Recommendation: yes, as yes or no.

## 8. Questions for the lawyer

A. **Does the operator answer for a post in a collection as for its own content?** The Digital Services Act frees a host that stays neutral (article 6 and recital 18 **[?]**, read in secondary sources only). Choosing, praising and ordering may end that for these posts. Recommendation until then: assume yes, so a curator checks each post like something we publish.

B. **Who must be named?** Section 18(2) of the Medienstaatsvertrag asks journalistic-editorial services for a responsible person **[law, its first sentence]**. Are collections that, and do the duties of care and the right of reply (sections 19 and 20) follow? Recommendation: name a person in the legal notice from the first collection on.

C. **Does the licence in the terms cover showing a post under our title, and is telling the author enough?** Recommendation: a sentence in the terms, and both switches.

D. **Are collections and the sample a recommender system?** Then the terms must state the main parameters (article 27 of the Digital Services Act **[law]**). Recommendation: state them anyway, they are short. The duties of the Medienstaatsvertrag for intermediaries start at one million users a month in Germany (section 91 **[law]**).

E. **The place of a post:** which legal basis, and can place and topic together say something about belief or politics that needs consent? Recommendation: it is optional and public by the author's own act, and the statement says so.

F. **May we take a list from Wikidata under CC0,** given the European right in databases? Recommendation: yes, with the sources named in the file.

## 9. Not checked

Whether the counts for Italy, the Netherlands and the United Kingdom hold in Wikidata, where two queries ran out of time and one found nothing. The 550 towns are counted in GeoNames. How large the list is as an answer of the hub. How the notices script takes a data file. Which staff exist and whether somebody can do this work.

## Revisit when

Somebody asks for places in the whole world, a collection has to start at a given time, or the lawyer answers A or C with a no.
