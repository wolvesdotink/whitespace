# Whitespace plan

Draft 6, 2026-12-16, with sentences corrected on 2026-12-28 to what the decisions since then say. Status: agreed. Open questions are listed at the end and do not block the build.

Whitespace is a social platform for photos, videos, audio, text and stories, built for phones first. Posting is free and there are no ads. People, organisations and projects each have a page, can work together and can receive support. People and organisations pay each other for collaborations and partnerships through the platform. A commission on that money and on support, set at cost, funds the platform. Users can keep their media on our hosted storage or on a storage provider they run themselves.

## Principles

These are rules the code enforces, and each one has a test, apart from the parts of 10 and 11 that say a review holds them.

1. **No ads, no paid reach.** Nobody can pay to place a post in front of anyone. Sponsored posts carry a paid-partnership label and reach people the same way any other post does.
2. **No engagement ranking.** No list in the app orders content by predicted or measured engagement. See "Feeds and discovery".
3. **No behavioural profile.** Our servers do not store what a user viewed, how long they looked, or what they scrolled past, in any table, log or metric. A server has to see a request to answer it. It keeps nothing that links a viewer to what they viewed. The one place such state may live is the user's own phone, for the two uses in the story row described under "Stories", drawing the ring and showing unopened previews first, and for the marker that ends the following feed, which needs one time and no list of posts. It never leaves the phone. The phone also keeps the main key of each organisation the user follows or belongs to, so the app notices if the server ever shows another one. That says nothing about what they viewed.
4. **Post-quantum only in everything we build.** See "Cryptography" for where the boundary sits.
5. **Open costs, no profit.** Anyone can see what the platform costs to run and what it earns. The commission covers costs and nothing more.
6. **Kind by rule.** A comment is published only when it is friendly or constructive. Disagreement is welcome, hostility is not.
7. **Open source.** All of it, under AGPL-3.0, from the first commit.
8. **Pluggable.** A new feature is a new module. It does not edit existing ones.
9. **Mobile first.** The phone app is the product. We design every screen for a phone held in one hand, and test it there before anywhere else. The web build exists and must keep working, but it never holds a mobile feature back.
10. **A small footprint.** Whitespace runs only on renewable energy, see "Hosting", and uses little of it. A file is sent when somebody is about to see it, in the smallest version that looks right at that size, and in the best one to who asks for it. Work is done once, on the device of whoever uploads where that saves energy overall. People see what their account stores and sends, and about how much electricity the storage and all servers take. A test of `infra/` holds the locations of the servers. A review holds the rest: it asks what a change costs in bytes, in computing time and in battery, and whether less would do.
11. **No tech giant behind it.** No large technology company, from the United States or anywhere else, owns, pays for or hosts Whitespace, and none gets what people write, show or read. Where a phone or a payment leaves no way around one, it learns as little as possible, and the person can do without that part. "Services of others" lists them all. A review holds this list: a new service comes only with a row there, and one from Europe or one we run ourselves comes first.

## Architecture

One monorepo with a Cargo workspace for Rust and a pnpm workspace for the app.

```
crates/
  ws-core         Module trait, migrations, outbox, problem details, signed request interface, staff permission interface
  ws-app          the list of modules
  ws-process      the process setup every binary shares
  ws-crypto       ML-KEM, ML-DSA, AEAD, hashing behind one interface
  ws-protocol     storage, identity and posts protocols: manifests, grants, device certificates, signed requests, posts
  ws-mls          MLS with the pure post-quantum suite
  ws-imaging      image inspection, display hints, previews, fingerprints and smaller versions (the package ws-media is the media module)
  ws-avif         the AVIF file of a photo, for the hub and the apps
  ws-video        MP4 and QuickTime: inspection, clean copies, pieces for streaming
  ws-qr           The QR code between two devices: drawing it, and reading it in a picture
  ws-storage      StorageBackend trait and the filesystem backend
  ws-s3           the backend for S3-compatible object storage
  ws-ffi          the client core behind one interface: WebAssembly for the web
  ws-native       the same core as a library for iOS and Android, through UniFFI, with libaom for photos
  ws-photo-web    libaom for photos on the web, as WebAssembly in a worker
  ws-fetch        the guarded fetcher for addresses that strangers name
  ...             one crate for each service outside: reviewer, transcoder, hosting provider, payment provider, push, list of known pictures
  modules/
    identity  directory  profiles  media  posts  stories  social  comments
    notifications  messaging  organisations  projects  collaborations
    payments  moderation  costs  staff
bins/
  ws-api          hosted hub
  ws-worker       background jobs
  ws-node         self-hostable storage provider
  ws-conformance  tests any storage provider against the protocol
  ws-ops          holds the hosting provider's token, serves the admin app's infrastructure views
  ws-transcode    converts one video for the hub, without a network
  ws-rootkey      makes and uses the root key, away from the hub
  ws-load         fills a hub and measures it
apps/
  mobile          Expo app for iOS, Android and web
  admin           web app for staff: moderation, infrastructure, costs, by role
packages/
  ui              design system, tokens, icons
  api-client      generated from the OpenAPI spec
  crypto          JS binding to ws-ffi
  i18n            the translation layer and the messages in English and German
docs/
infra/            the servers, declared with OpenTofu
deploy/           the release and the setup of the servers
```

| Part | Choice |
|---|---|
| API | Rust, axum, Postgres via sqlx, OpenAPI generated from code with utoipa |
| Jobs and events | Postgres outbox and queue. No Redis or Kafka until load demands it |
| App | Expo with dev builds, expo-router, typed client generated from the OpenAPI spec |
| Crypto | One Rust crate used by the server and, through UniFFI, by the app |
| Media | Pure Rust image decoders behind `ws-imaging`, see [decision 0003](decisions/0003-image-library.md). Smaller versions of photos in AVIF, from an encoder in a process of its own, and photos that come as AVIF, decoded in another, see [decision 0017](decisions/0017-modern-photo-formats.md). HLS for video and audio: a parser of our own in Rust, `ws-video`, cuts the upload into pieces without decoding it, and a server of its own makes the smaller versions with ffmpeg, see [decision 0004](decisions/0004-video-and-audio.md) and [decision 0008](decisions/0008-transcoding-service.md) |
| Search | Postgres full-text first. A trait comes with the second engine |
| Payments | Stripe Connect behind a trait |

### Pluggability

The backend is a modular monolith. Each feature is a crate that implements `Module`:

```rust
pub trait Module: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn migrations(&self) -> Vec<Migration> {
        Vec::new()
    }
    fn routes(&self) -> OpenApiRouter<AppState> {
        OpenApiRouter::default()
    }
    fn fixed_routes(&self) -> OpenApiRouter<AppState> {
        OpenApiRouter::default()
    }
    fn subscriptions(&self) -> Vec<Subscription> {
        Vec::new()
    }
    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        None
    }
    fn tasks(&self) -> Vec<Task> {
        Vec::new()
    }
}
```

Modules publish and consume events through the outbox. A module never reads another module's tables. An architecture test fails the build when one module crate depends on another directly.

External services sit behind traits: `StorageBackend`, `MediaProcessor`, `PaymentProvider`, `PushProvider`, `CommentReviewer`, `CostSource` and `ModerationScanner`, which asks a list of known pictures, see [decision 0010](decisions/0010-known-images.md).

On the client, a post is a list of typed blocks. A registry maps each block type to a composer and a renderer. The block types are text, image, video and audio. An unknown block type renders a neutral fallback card, so old app versions survive new content types. Stories reuse the same blocks with a full-screen renderer.

We do not build runtime plugin loading now. Compile-time modules cover what we need, and a public API with webhooks can come later.

## Cryptography

Rule: everything Whitespace designs uses post-quantum algorithms only, and no security property depends on TLS.

| Purpose | Algorithm |
|---|---|
| Signatures | ML-DSA-65, ML-DSA-87 for long-lived account root keys |
| Key encapsulation | ML-KEM-768, ML-KEM-1024 where the protocol asks for it |
| Symmetric encryption | AES-256-GCM or XChaCha20-Poly1305 |
| Content hashing | BLAKE3, 256-bit |
| Password-derived keys | None. Nothing we build makes a key from a password |

How this plays out:

- Each account has a root signing key. Each device has its own signing key, certified by the root. The device key is a software key on every platform today: a phone keeps it sealed under a key of its Keychain or Keystore, and it is in the app's memory while it signs. On iOS 26 and later it is to live in the Secure Enclave. On Android it stays in software, sealed under a Keystore key, for the owner to confirm: the Keystore signs with ML-DSA from Android 17 on, but takes no context string, and everything our keys sign has one, so that a signature made for one purpose counts for no other. Rejected: a second form of our signatures without a context string, which every verifier would have to accept for the few phones that can use it.
- The app signs every API request with the device key. The server does not trust a request because it arrived over TLS.
- Creators sign their posts and media manifests, so neither the hub nor a storage node can alter them unnoticed.
- TLS prefers ML-KEM key exchange: Caddy in front of the hub, and rustls in our own programs.

What stays classical, because we do not control it: public TLS certificates, Stripe, the push services of Apple, Google, browsers and distributors, app store signing. Push messages carry a wake-up signal and no content. Code served to a browser, the web build and the admin app included, is only as trustworthy as the TLS that serves it, so a signing key in a browser depends on TLS. See "Staff and roles".

How somebody gets into their account, by [decision 0016](decisions/0016-sign-in.md) of 2026-12-28:

- **A passkey, a key file or a recovery phrase of 24 words gives the account's root key.** From a passkey or a key file the device makes an ML-KEM-1024 key, and the hub keeps the root key's secret sealed to it, which the hub cannot open. The device that created the account keeps that secret until a passkey has opened the account once or the person has confirmed the 24 words. Every other device holds its own key alone, and cannot add or block another one without one of the three.
- **A device that is signed in lets a new one in** with a QR code.
- **An email address, if the person gives one, brings notices and a way back that takes 14 days.** Every device of the account that is not blocked can stop it, and the person can switch it off.
- **If somebody else may have one of the three,** a device that signed in at least 14 days ago, or created the account, gives it a new root key. Only the passkeys and key files that the person picked open the account then.

The owner decided that the 24 words go. They stay at least until a passkey has opened an account on a real iPhone and a real Android phone.

What strict post-quantum rules out: Sign in with Apple and Sign in with Google, and every check that rests on the signature of a passkey, which is classical. So nothing checks that signature. A passkey that syncs is as strong as the encryption of Apple, Google or the password manager that syncs it, and that is not post-quantum. The owner accepted this, with security keys and key files for people who want more.

The library is libcrux, behind `ws-crypto`: of the three we compared, it alone met every criterion without changes, see [decision 0001](decisions/0001-crypto-library.md).

## Storage providers

Media is content-addressed by BLAKE3 hash.

- The hub stores the post, the creator-signed manifest that lists hashes and locations, a blurhash, a dominant colour and a small preview.
- The bytes live on our hosted storage or on a `ws-node`, one Rust binary anyone can run.
- Uploads go straight from the app to the storage provider using a short-lived grant the hub signs.
- The app verifies every download against its hash.
- When a node is slow or offline, the feed still shows the preview the hub holds.
- `ws-conformance` tests any implementation of the protocol, ours included. It runs in CI.

Two constraints we accept:

1. Node operators can see the IP addresses of people who load media from them directly. So the app loads media from a self-hosted node through Whitespace. A person can choose for each account to load directly, and the app first says what the operator then sees.
2. We remain legally responsible for what the app displays. The hub fetches and scans media at publish time, and can delist any hash.

A story's manifest carries an expiry time. Expiry ends that reference, not the bytes behind it: the same content hash can also belong to a post, a highlight or another story. A storage provider deletes an object once no live reference to it remains, and the conformance suite checks that it does. See "Stories" for what expiry can and cannot promise.

S3-compatible buckets are a third option, for now only in `ws-node`: its operator names a bucket in place of a directory. The hub's own storage can follow once this ran against a real service.

## Hosting

Whitespace runs only on hosting powered by renewable energy. Hetzner is the first choice for the start: the hub, the worker, the database, the hosted storage and the reviewer's model server would run in its data centres in Germany and Finland, which Hetzner states run on electricity from renewable sources. The owner confirms the provider's current statement before launch. The cost page names the provider and links its statement. A later provider must document the same.

The rule covers what the platform hosts. It does not reach storage providers that users connect, which are their own choice; services of others that the platform uses but does not host on, such as payments, the app stores, push delivery, email and DNS; or the phones. Backups, and a content delivery network if one is ever used, hold the platform's content, so the rule covers them.

The servers are declared in the repository, see "Infrastructure in the admin app".

### Services of others

What the platform cannot do alone, by principle 11. Mail, payments, pushes and the list of known pictures each stand behind an interface of ours, so another can take their place. The servers are declared for Hetzner, and a move means new declarations.

| Service | From | What for, and what it learns | Without it |
|---|---|---|---|
| Hetzner | Germany | Servers, storage and backups: everything the hub holds, messages only encrypted | Any provider that documents renewable energy |
| A mail provider, not chosen yet | To be from the EU | The emails of the hub: addresses and the texts of the mails. Also the mailbox for authorities | No emails, and no way back by mail. The mailbox has to exist before the public launch |
| Stripe | United States, with a company in Ireland | Payments and payouts: who pays whom and how much, and who a recipient is | No money. Before the first live payment the owner compares it with providers from Europe, such as Mollie and Adyen |
| Apple, Google, Mozilla and Microsoft | United States | Push to phones and browsers: that a device was woken and when, and never what happened or who wrote. Apple and Google also see whether an account asked for news or messages, and on Android Google learns the version of the app and the days on which it was opened, see [the phone apps in the stores](app-stores.md) | On an Android phone a distributor of the person's choice, see the next row. Elsewhere pushes stay off, and everything shows in the app |
| A distributor for Android, an app that the person picks | The person's choice | Push to an Android phone without Google, through UnifiedPush: that the phone was woken, when and by which hub. The hub learns the address of the distributor's server, which can name a person who runs their own, see [decision 0020](decisions/0020-android-push-without-google.md) | Google's way, or pushes stay off |
| The app stores of Apple and Google | United States | Who installed the app | The web app |
| Passkeys of Apple, Google or a password manager | The person's choice | Keeps the passkey, encrypted. On Android 13 and below Google learns the host and the handle | A security key, a key file or the recovery phrase |
| Shield, of the Canadian Centre for Child Protection | Canada | Fingerprints of uploaded pictures, to find known pictures of child abuse, see [decision 0010](decisions/0010-known-images.md) | No comparison with a list |
| DNS, and Let's Encrypt for certificates | The owner's choice, United States | The names of our servers. Nothing of people | Another registrar or issuer |
| The addresses that tell the operator and call the people on call | The owner's choice | That something waits or is overdue, in one sentence without data of a person | Nobody hears in time of an order of an authority |
| GitHub, of Microsoft | United States | The public source and its tests. No data of people who use Whitespace | Any other host of Git |

The model that reviews comments is no service: its weights run on our servers, whoever trained it.

## Feeds and discovery

The goal is that users leave when they are done, and that nobody gets sorted into a bubble.

**Following feed.** The posts of the people, organisations and projects the user follows, strictly newest first. A post that reaches the user by more than one of them appears once. When one account posts many times in a row, the feed collapses the run into one card, so frequent posters cannot crowd out everyone else. A marker says where the user has seen everything new. Nothing recommended gets inserted.

**Explore.** Identical for every user. It mixes editorial collections, topic and place browsing, and a random sample of recent posts that draws equally from every topic. Because nothing is personalised, there is no bubble to build.

**Search.** The user picks the sort order. The default is newest.

**It ends.** No list loads more because somebody scrolled. The next page comes only when the person asks for it, with the button below the list, so each page is a place to stop. Rejected: the next page on its own near the end of the list, as it was until January 2027. It saves a press, and is what keeps people scrolling who meant to stop.

**Every list states its rule.** Each feed, search result and suggestion list has a "How this is sorted" line the user can open. The rules live in one documented place in the code.

**Enforced in the type system.** Ordering functions receive an `OrderingInput` that contains only public post attributes, the follow graph and a random seed. It has no fields for likes, comments, views or dwell time, so engagement ranking cannot compile. The order of a collection comes from no function: curators choose it by hand, and the staff log says who did. Principle 3 means the per-user data to build such a ranking never exists.

**No pull-back mechanics.** No streaks, no "you haven't posted in a while", no autoplay into the next video or the next account's story. Notifications cover direct interactions, decisions about a person's own content, reports and complaints, and messages. A push for them goes only to who turned it on, as things happen, at most one an hour, or batched into a daily digest. A push for messages is turned on by itself. It comes at once, and the next one only after the device looked at its messages, or after an hour. In the quiet hours that a person chose neither comes, and what is still new then is told once when they end.

Search for creators, organisations and projects follows the same rule: each list says how it is sorted, and nobody pays for a place. The directory of creators has filters too. No list anywhere orders by money raised or by followers.

## Stories

A story is a photo, a video or a text card that fills the screen and disappears 24 hours after it is posted. Stories are how people share the small moments that do not belong on their profile.

**How it looks.** A row of round story previews sits above the following feed, as in the first design reference. Tapping one opens that account's stories full screen in 9:16. Tap right for the next item, left for the previous one, swipe down to close. Text stories use the same typographic layouts as text posts.

**Making one.** The composer offers the camera and the library. It opens the camera only when somebody presses for it, so nobody is asked for access to the camera before they want to use it. A story can carry text and a mention of one other person. It cannot carry anything that asks for engagement, such as polls with public results or countdowns.

Stories follow every principle above. That shapes them in five ways:

- **Order.** The server returns the people, organisations and projects you follow that have a live story, newest story first. That is the whole ordering rule, and it uses nothing the `OrderingInput` type does not already have. No closeness score, no ranking by how often you watch someone.
- **Seen state stays on the phone.** The app remembers locally which stories you opened. It uses that for two things only: to draw the ring around a preview, and to show the unopened previews before the opened ones, each group still newest first. The state never reaches the server, as principle 3 allows: a view that is reported adds one to a number, and the server forgets who reported it. A second device therefore does not know what the first one saw.
- **No viewer list.** A creator sees how many times a story was viewed, as one number, and not who viewed it. Showing names would mean recording who watched what, which principle 3 forbids.
- **It stops.** Stories advance on their own within one account. When that account's stories end, the viewer goes back to the row. The app does not roll on into the next account.
- **No ads in between.** A sponsored story is a creator's own story with the paid-partnership label. Nothing gets inserted between stories.

**Replies and likes.** A viewer can like a story, and only the creator sees the likes. A reply to a story is a direct message, end-to-end encrypted like any other. The comment review does not run on them, because the server cannot read them. Reporting works as it does for any message.

**After 24 hours.** The story's reference expires. The hub stops listing it, refuses access to it and deletes the preview and renditions it held for it. The storage provider deletes each object once no live reference to it remains.

Three things can keep a reference alive, each with its own access rule:

- The creator's private archive, off by default and readable only by the creator. The app keeps it on the device.
- A highlight. Pinning a story to the profile makes it ordinary public media.
- A collaboration record, readable only by the members of that collaboration's project. See below.

**What expiry cannot promise.** Anyone who saw a story can have taken a screenshot. A self-hosted storage provider that ignores the protocol can keep the bytes. The app says this plainly the first time someone posts a story. Expiry means we stop showing the story and delete what nothing else refers to. It does not mean no copy exists.

**Moderation.** Story media is scanned at publish time like any other media, and the hub can delist it by hash.

**Organisations and projects.** Both can post stories. An organisation's editors, admins and owners post them in its voice, and a project's members post them in the project's name. They appear in the story row of each page's followers, under the same rules as any story. Whoever posts a project's story signs it, a member or an organisation, so readers see which. Its view count belongs to who signed it, like the counts of a post.

**Collaborations.** A story can be a deliverable, and the collaboration flow treats it like a post: the other side approves a draft, and the story goes live with the mandatory paid-partnership label. Approval names a version: the draft that side approved. A story is signed when it runs, so at publication the platform compares what the two show: the photo or video by its content hash, the text, the words, the language, the label and the mentioned account. A story that shows something else does not count as the deliverable. The approved draft stays in the record for 191 days after the story ran, so both sides can see what ran. Counts follow the rule for all counts. The other side sees none unless the terms that both signed say that figures are shared, in a report the server signs. The server does not count views of a story from the moment it expires. The count is final once the views from before that moment are written, about half a minute later, and the server issues the signed report only after that.

## Audio

An audio post is an uploaded audio file with a title, an optional cover image and a waveform player. It can be music, a podcast or a voice recording, and it has no length limit. Its size counts in the account's footprint like any media, and the limit the hub's storage sets on what one account may keep applies to it. Audio uses the same parser and the same pieces as video. It needs no smaller versions.

The uploader confirms that they hold the rights to what they upload. How we handle music licensing is an open question, see the end.

## Likes, counts and comments

### Counts

Likes, follower counts and view counts are visible to the account they belong to and to nobody else. Money from support is an exception, and only by the choice of its recipient or, for a project's split, the project's owner, see "Support". The others are what a sender attaches to a request to work together, and the figures of a part of that work, both below.

- The API returns counts only to the owner. The exceptions are the figures in a request and the figures of a part, each for its two sides, a raised total or goal bar that its recipient made public, a project's split and the record of its fund when the split is public, and the band of followers of a person who joined the collaboration directory, which is no number (see below). A test calls every endpoint as a stranger and fails if any other count or amount appears.
- A page that is not one account has its members as owner. The follower count of an organisation and the likes of posts in its voice are visible to its members, and the views of its posts and stories to its editors, admins and owners. The follower count of a project is visible to its members. The counts of a post stay with the post's author.
- View counts are a plain counter per post or story. They count views, not distinct viewers, because telling viewers apart would mean remembering them.
- The request that reports a view is signed like every other request, so the server sees which device sent it while it handles it. It adds one to the counter and stores nothing else. A short-lived in-memory limit per device stops one device from inflating a count, and it is never written to disk.
- Request logs and metrics for reading content and for reporting views carry no account or device identifier. The privacy test checks the database, the logs and the metrics for any pair of viewer and content.
- A liker sees their own like. The creator sees the total and who liked.

The other side of a collaboration still needs to judge reach, so creators decide what to share. A creator who joins the collaboration directory shows an audience band, for example 1k to 10k. It changes once a month, and begins up to a tenth above the round number, so that nobody can work out the number. Exact figures go to the other side only when the creator attaches them to a request. After a sponsored post, the creator can share a signed report with that post's counts.

### Comments

Every post can have comments. They appear oldest first, and the creator can pin one.

A comment goes through review before anyone else sees it:

1. The app sends the comment to the `comments` module.
2. A `CommentReviewer` judges the manner of the comment against the published guideline. It returns pass, rephrase with a reason, or hold.
3. Pass publishes the comment.
4. Rephrase shows the writer the reason and lets them edit and resend.
5. A writer who disagrees can appeal. The comment then goes to a platform moderator, never to the creator. A creator should not have to read abuse to decide whether it is abuse.
6. If the reviewer is unavailable, comments wait as pending and publish once it passes them.

The guideline in short: say what you think of the work, including that you dislike it and why. Do not attack the person, mock them, or pile on. The reviewer judges tone and never the opinion. This matters for principle 2 as well. A rule that only let praise through would build the echo chamber we are trying to avoid.

The first `CommentReviewer` is a language model, because telling blunt criticism from hostility across many languages is beyond keyword filters and small classifiers. We run the model ourselves, on our own servers in the EU. Comment text never goes to a third party.

- The model is an open-weights multilingual model served by a small inference service. `ws-worker` reaches it through the `CommentReviewer` trait over HTTP. The review runs after the hub has received the comment, never inside the request, so a slow or absent reviewer delays a comment and never refuses it.
- We pick the model by benchmark. Candidates run against the labelled corpus, and the smallest one that meets the accuracy limits wins. The same benchmark tells us whether a CPU server answers one comment fast enough. How many it answers at once is measured separately, before we decide on a GPU.
- The model's licence must allow this use. Weights stay out of the repo, and the repo records which model and version is live.
- Target: a verdict in under a second for a typical comment.
- The guideline, the prompt and the test corpus live in the repo. The server cost appears on the cost page as its own line.

Known limits: the reviewer will get sarcasm, dialect and in-group language wrong some of the time. So every hold and rephrase carries a stated reason and an appeal path, which EU law requires anyway. We track the share of appeals that moderators overturn and publish it.

Creators also get their own controls: hide a comment, block an account, limit comments to followers, or turn comments off for a post.

## Cost transparency

A `costs` module with two parts.

**Metering.** Storage backends, the media pipeline and the delivery layer emit usage events: bytes stored, bytes served, transcode seconds. The module aggregates them per account and per day. It stores totals only, never who viewed what.

**Ledger.** Real costs enter through a `CostSource`. The only one so far is what staff enter by hand, such as the hosting provider's bill, which its interface does not give. The fees of payments come from the payments module. Salaries are included as their own category. Revenue comes from the payments module: the commission, and support given to the platform itself.

What users see:

- A public page, in the app and on the web, with one row per month: total cost, breakdown by category, revenue from commissions, support given to the platform, the difference, cost per active account, and the share of accounts with a storage node of their own. How much media comes from such nodes nobody can measure, since a viewer's app fetches it there directly. It names where the platform runs, see "Hosting", and says about how much electricity its servers take.
- A personal "Your footprint" screen: storage used, data served, and the estimated monthly cost of the account, from its storage and traffic and what the operator pays for each. It shows what connecting a storage provider would take off the platform's bill, and about how much electricity the storage takes. For traffic it gives no electricity, because no figure for it holds up, see [decision 0019](decisions/0019-electricity.md).
- The same numbers through a public API endpoint.

### Commission at cost

The commission exists to cover what the platform costs to run, salaries included. It is calculated, not chosen. The same rate applies to collaborations, partnerships and support to people, organisations and projects. Support given to the platform carries no commission.

- Payment processing fees pass through to each payout at cost. The platform bears the fee that the provider keeps when money goes back, and the fee of a payout to a bank.
- Once per quarter the `costs` module sets the rate: the last quarter's costs plus a fourth of what the reserve lacks, less the support given to the platform, divided by the last quarter's volume of collaborations, partnerships and support to people, organisations and projects. The rate never goes below zero.
- A surplus goes into a reserve until it holds a set number of months of costs. Beyond that, a surplus lowers the next quarter's rate. Support to the platform beyond costs and the reserve is shown on the cost page and carried into the next quarter.
- The rate has a ceiling. In the early months volume will be small and costs will not, so the formula would produce an absurd rate. During that time the rate sits at the ceiling, the founders cover the gap, and the cost page shows that gap as founder funding.
- The cost page shows the current rate and the numbers that produced it.

The numbers: the ceiling is 10 percent, the rate starts at the ceiling, and the reserve holds six months of costs. All three are fixed in the code, so that every server uses the same ones, and appear on the cost page.

## Messaging

Direct and group messages, end-to-end encrypted from the first release.

- Protocol: MLS, RFC 9420, with the pure post-quantum suite `MLS_256_MLKEM1024_AES256GCM_SHA384_MLDSA87` from the IETF draft. MLS covers one-to-one chats, groups and multiple devices with one design. We do not write our own ratchet.
- Implementation: OpenMLS with its libcrux provider, running in the app through `ws-ffi`. Keys of `ws-crypto` sign. The fallback is a provider of our own, see [decision 0002](decisions/0002-mls.md).
- The server stores and forwards ciphertext. It knows who belongs to a conversation, and not what they say.
- Attachments are encrypted on the device and stored as ordinary blobs in the hub's storage, also for a person who has a node: whoever opens the conversation would show that person's computer their address.
- Backups are encrypted to a key derived from the secret of the account's root key, so a passkey, a key file or the recovery phrase opens them.
- Reporting abuse: the reporter's app sends the reported messages to moderation. Nothing else is readable by us.

## Organisations, projects and collaborations

People, organisations and projects are the three kinds of page. Each has a name, a picture or logo, a description, links and one timeline of its posts, newest first. Each can be followed, and each can receive support, see "Support".

A post has one author, who signs it. For a post in an organisation's voice, the author is the organisation. A post can belong to one project, and its author can attach it to one organisation they are a member of. A post reaches the followers of every page it shows on, and someone who follows several of them sees it once.

Nobody sells goods, files or access on Whitespace, and there are no downloads to buy. Collaborations and partnerships are paid work between their parties. Support is a gift.

### Organisations

An organisation is any company, studio, label, association or other group, whether it pays creators or not. It replaces what earlier drafts called a brand.

- **Members and roles.** A person becomes a member when the organisation invites them and they accept. Each member has one role. A member belongs to the organisation and can attach their own posts to it. An editor publishes in the organisation's voice. An admin manages members, requests and the page. An owner can do everything, including handling money and closing the organisation. Each role includes the rights of the roles below it. A member can show a title, such as "Photographer".
- **Who sees a membership.** It shows on the organisation's page and on the person's profile. The person can hide it from both. The organisation's owners and admins always see every member. A member who hides their membership can still attach posts. An attached post shows under their name, and the app says so before they attach it.
- **Voice.** An editor, admin or owner can publish posts and stories as the organisation. Readers can verify that the organisation published such a post, and cannot tell which member did. The organisation has an account and a signing key of its own, which the devices of its editors, admins and owners pass to each other encrypted, so the hub never holds it, see [decision 0007](decisions/0007-organisation-voice.md). The hub records which member published each one, and the organisation's owners and admins can see that.
- **Timeline.** An organisation's timeline holds what it publishes in its voice and the posts its members attach to it, each attached post under its member's name. Both reach the organisation's followers. Belonging to a project does not bring the project's posts onto the organisation's timeline. A project post shows there only when the organisation published it or a member attached it.
- **Verification.** An organisation's page is private until it is verified. The organisation proves that it controls its website, with a code on the site or in its DNS, and adds a legal notice with its name, address and contact. Then the page goes public with a "website verified" mark. Before an organisation can pay or receive money, the payment provider checks the legal entity.
- **Before verification.** The owner can set up the page, invite members and draft posts. All of it is visible only to the organisation's members. An unverified organisation cannot be followed, cannot own or join a project, and cannot send requests. Its members cannot attach posts to it, and it posts no stories, until it is verified. Its members' profiles do not show the membership until then.
- **Closing.** If the account of an organisation's last owner is deleted, the admin who has been a member longest becomes owner. With no admin, the organisation closes. Closing removes its page and the posts in its voice. Attached posts stay on their authors' profiles. A project it owns passes on as under "Leaving" below, and it leaves the projects it belongs to.

### Projects

A project is work that people and organisations do together: one creator with one organisation, several creators, several organisations, or any mix.

- **Creating and joining.** Any person can create a project, and so can a verified organisation through its owner or an admin. The person or organisation that creates it becomes its owner. A project needs no verification of its own. Its owner or an admin invites people and organisations, and an invitee becomes a member by accepting. For an organisation, its owner or an admin accepts.
- **Members and roles.** A member is a person or an organisation. A project has one owner, who is responsible for the project and its money. An organisation can own a project. An admin manages members and content. A contributor posts into the project. Each role includes the rights of the roles below it. When an organisation is a member, its owners and admins act for it, and it can name other members of its own to act for it there. Only the people who act for it see a private project as its members do.
- **Private and public.** A new project is private: only its members see its page, its members and its posts and stories, and its posts stay off their authors' timelines. The owner publishes it. Once public, a project stays public or is archived.
- **Posts.** A post in a public project shows in the project's timeline and in its author's, and it reaches the followers of both. The author can keep a project post off their own timeline; it then reaches the project's followers, and the followers of the organisation it is attached to, if any. A contributor's post appears in the project at once. An owner or admin can detach a post from the project. It stays on its author's profile, unless the author kept it off their timeline; then only the author sees it, on no page, until they place it on their timeline.
- **People.** While a project is public, everyone in it is listed with their role. Supporters should see who is behind a project.
- **Leaving.** An owner hands the project to another member before they leave. If an owner's account is deleted without that, the admin who has been in the project longest becomes owner, one whose account a moderator closed, or an organisation whose page is not public, only if there is no other admin. With no admin, the project is archived: whoever could read it before still can, and it takes no new posts and no new support. When a contributor leaves, their posts stay in the project unless they detach them, and a detached post follows the rule under "Posts". When an account is deleted, its posts go, as in any deletion.

### Requests and collaborations

Any person or verified organisation can send a project request to anyone: an organisation to a creator, a creator to an organisation, one creator to another, one organisation to another. Only a verified organisation pays for work. Each person and each organisation chooses who may send them requests: everyone, verified organisations, accounts they follow, or nobody.

The flow:

1. One side finds the other through search with filters, or on their page.
2. It sends a request with a brief.
3. Both sides negotiate in an encrypted thread. That thread is an MLS group of the people involved. For an organisation these are its owners, its admins and the members it names.
4. They agree on terms: deliverables, deadlines, and a price for each part or a fee for each month. Terms are structured data on the server, signed by both parties. The platform has to read them to handle payment and disputes.
5. The agreement creates a project with both sides as members. Every collaboration is a project. It stays private to its members until its owner publishes it. When the terms carry a price, it becomes public at the latest when its first deliverable goes live, or up to 7 days later if others were members before there was a price, so that anyone can see who was involved in a paid post.
6. The side that pays, always a verified organisation, pays for a part or a month before the work on it begins. Stripe holds the funds.
7. The side that delivers submits drafts in the project. The other side approves or asks for changes.
8. The post goes live with a mandatory paid-partnership label. The app proposes the project as its place, and the author can leave it out.
9. Stripe releases the payout, minus the platform commission.

Terms can have no price, for people who team up without payment. Steps 6 and 9 and the label then do not apply.

### Partnerships

A partnership is a standing paid agreement between a creator and an organisation.

- Signed terms name a monthly fee and what the creator delivers each month.
- The organisation pays each month in advance. Stripe holds the money and releases it when the organisation confirms the month's work. A dispute goes to the platform, which reads the terms.
- Either side can end the partnership to the end of the paid month.
- The creator marks every post that is part of the partnership or names the partner. A marked post carries the paid-partnership label, names the partner and counts as that month's work. Anyone can report a missing label.
- The creator and the organisation each choose whether their own page shows the partnership while it runs. The fee is never shown.

Payments for collaborations, partnerships and support run on Stripe Connect with separate charges and transfers. Stripe handles identity checks and payouts. The aim is that we never become a payment institution. The lawyer confirms that this setup meets that aim before the first live payment, including partnership fees that wait for the month's confirmation. We also confirm how long Stripe lets a platform keep funds before it transfers them. The commission rate comes from the cost ledger, see "Commission at cost".

Job listings and applications are left out for now.

## Support

People can give money to a creator, an organisation, a project or the platform itself. Support is a gift. The supporter gets nothing in return: no supporter-only posts, no perks, no downloads.

- **Kinds.** One-off, monthly, and towards a goal. A goal states an amount and what it is for, and shows a bar. Every payment is for the recipient, whether or not the goal is reached. The platform sends it on after seven days, which leaves time to stop fraud. A goal has no deadline and no countdown, for the same reason the app has no streaks.
- **Paying.** Support is paid on the payment provider's page in a browser. The app asks for the amount and opens that page. Support for the platform is offered on the website alone. As far as we know, paying inside the app would mean the stores' purchase systems, which keep 15 to 30 percent, or giving up the commission. We check the stores' current rules before support opens.
- **Commission.** The at-cost rate applies to support for people, organisations and projects, as it does to collaborations and partnerships. Payment processing fees pass through at cost. Support given to the platform carries no commission. It appears as its own line on the cost page and lowers what the commission has to cover.
- **Cancelling.** A supporter can stop monthly support at any time for the future. A payment is final, except after fraud or a technical error, or when the recipient's account is deleted before the money was sent on. A chargeback by the supporter's bank is outside our control.
- **What others see.** The recipient chooses whether the total raised and the goal bar are public. They are hidden until the recipient shows them, and then in steps, since an exact sum can give away a single gift. No list anywhere orders by money raised.
- **Who learns of a supporter.** The supporter decides. By default the recipient sees the supporter's name and nobody else does. A supporter can stay unnamed to the recipient too, or choose to be listed publicly where the recipient shows such a list. The name stands there from the next month on.
- **Who can give and receive.** Giving and receiving money needs an adult. To receive, a person or an organisation must have passed the payment provider's checks, in a country where it can pay out.

### A project's money

A project is not a legal person, so its money always goes to its members.

- The owner sets the split: a share for each member, and a share for the project's own purpose if it has one.
- The platform pays each member's share straight to that member. The owner never holds money from a share another member has accepted.
- A member's share counts once that member has accepted it. Until then that share goes to the project's fund. A change applies only to money that arrives after it.
- Every member sees the whole split at all times. The owner chooses whether supporters see it. It is public unless the owner hides it.
- The share for the project's purpose is paid to the owner, marked as the project's fund. Whenever the split gives the fund a share, or a share waits there for acceptance, the owner states what the fund is for, and records what it was spent on, as a plain list of entries with a date, an amount and what it was for. Members see those records, and so does everyone when the split is public.

## Design system

A light, warm canvas with lighter panels on it, corner radii of 28 to 36px, one grotesk typeface and a monochrome UI. What floats or acts is ink: the tab bar, the main button, a playing sound and one's own messages are near black in both themes. The UI has no colour of its own, so the content supplies it. Photos fill their panel to its edges.

Decision, December 2026: the light theme has a light canvas, and near black is for chrome. Rejected: the first look, with a near-black frame round off-white panels in both themes. It put the strongest contrast of the screen between two empty surfaces, so neither the photos nor the main action stood out. The dark theme keeps that frame, with dark panels, so that no large light surface remains at night.

The logo appears only at startup. Nature and equality guide one gesture. The open ring widens like a ripple and settles into a level horizon. Both ends move together around a fixed centre. The launch screen is near black in both themes, and the canvas of the theme appears under it as it lifts.

Show the same centred mark from launch through the first app frame. Mount the screen and tabs underneath immediately. Aim for fully visible content within 600 to 900 ms of JavaScript starting. Shorten or skip the opening as startup uses that time, and lift every launch layer at the deadline, once the root has mounted, even if the opening never runs or its animation stops. A root that replaces the first one keeps the launch screen until its first layout, and without one until the deadline or 250 ms after it mounts, whichever is later. A touch ends it and reaches the screen. Never replay it on resume or navigation. Use only opacity and transforms on the native driver or browser compositor. With reduced motion, keep the mark still and fade within 150 ms.

Rules that make it work with real uploads:

- The composer crops to a fixed set of aspect ratios.
- The server extracts dominant colour and luminance per image. Overlays choose their scrim and text colour from those values, so pills stay readable on any photo.
- Text posts get typographic layouts by length. Short ones render in display type. Long ones become an article card with an excerpt.
- Users choose nothing about fonts or colours.
- A fixture set of worst-case content runs through visual regression on every component: low-contrast photos, 60-character names, RTL text, missing avatars, panoramas, screenshots.
- Light and dark themes from the same tokens.
- Phone first. Layouts start at a 360 pt wide screen. Primary actions sit within thumb reach at the bottom. Gestures have a visible alternative, and touch targets are at least 44 pt.
- Content first. In a post the photo or the words come first, and the date and the controls stand under them. The author stands on the photo when it is large enough and nothing has to be said about the post. A post with a mark, such as a paid partnership or a new key by email, keeps its author and the marks above the photo: a mark never lies over a picture, where it could be missed.
- Controls over a picture stand in one dark capsule at its edge: the place of an image in its set with the way to the next, or the button, the slider and the length of a video. A video with several versions has the button for its quality in the corner above. The rest of the picture stays free. A picture too low for them has them below it.
- What a text says is short in sight and whole in speech. A post says "3 h" and a screen reader hears the date and the time.
- One panel for things that belong together, such as the comments of a post or the notifications of a day, with room between them. Rejected: a panel for each, which gave every line the weight of a post.
- A page to write on is the page: the words stand in the type that others will read, with no box round them. The settings are rows below.
- An explanation waits behind one line that already says its core, such as "Newest first, from accounts you follow". What a person must know before they act, such as what the end of a story cannot promise, stands open the first time.
- One surface per element. A panel does not sit inside a panel. Three small shapes may stand on a surface: a round or pill-shaped control with a soft fill, the tile behind the icon of a row that leads somewhere, and the disc behind the icon of a selected tab or an empty state. Rejected: outlines round every control, which made a row of quiet actions louder than the post above them.
- One main action per screen, filled with the darkest colour of its surface. Everything else is soft. What is rarely needed, such as to block or report an account, waits until "more" in the corner of the page opens it in the bar at the bottom.
- Rows that lead somewhere stand in groups under a heading, each with an icon, its title, a short line where the title does not say enough, and an arrow. The settings and the own profile are built from them.
- A row that goes on past the edge shows that it does: its last item is cut by the edge of the screen. A list always stays reachable by keyboard, and nothing is found only by swiping.
- No number of likes, views, followers or comments stands on a post or a page for others, also not where a reference shows one. The owner sees the own numbers as tiles on the own profile, with the sentence that only they see them.
- Liquid Glass on iOS 26 and later, for chrome that floats over content only: the tab bar now, later a floating header. Content (posts, text, photos) never goes on glass. Glass is tinted with ink, strong enough that its icons stay readable over a white or a black photo in both themes. With Reduce Transparency on, on older iOS, on Android and on the web the same chrome is solid ink with a hairline edge and a soft shadow. One primitive in `packages/ui` makes that choice.
- The tab bar is a capsule with Home, Explore and Profile, and Create on a disc of its own beside it, since it starts something and the others go somewhere. The selected tab has a filled icon on a light disc, so the choice shows in shape as well as in colour. Below 240 pt of width all tabs share one capsule. Rejected: Create between the others in one capsule, where it read as a fourth place to go.
- The tab bar gets smaller while the user scrolls down a list and comes back when they scroll up, reach either end, switch tabs, press it or use the keyboard in it, and when the tabs return from a pushed screen or the app from the background. It keeps all its tabs, shrinks and lowers by transform alone, and keeps 44 pt targets in a layer the transform does not scale; on iOS and Android it stays full while a screen reader runs, on every platform it stays full with Reduce Motion, and turning either on takes the full form at once. Browsers do not say whether a screen reader runs, so on the web the bar grows on keyboard use in the tab list and stays full until focus leaves it; a screen reader that moves without focus or key events can meet the compact bar, which keeps the same tabs, roles and names.

**Icons.** coolicons v5, MIT licensed, 1,918 icons in five styles and three corner radii. We use Line with Round corners as the default and Fill with Round corners for active states. The source is `@coolicons/svg`. A build step turns the icons we use into `react-native-svg` components in `packages/ui`, so the app does not depend on whether `@coolicons/react` runs on native.

**Logo.** The tilted ring leaves the planet out. The asset and app draw one filled path on the original 796 by 198 grid. In the app it appears only at startup. The app icon centres the light ring on near black at 60 % of the icon's width.

## Open source

The whole codebase is public from the first commit.

- One licence for everything: AGPL-3.0. Anyone can use, change and self-host Whitespace. Whoever runs a changed version as a service must publish the changes, so nobody can add ads and close the code.
- One exception: the JPEG decoder of `ws-imaging` follows libjpeg-turbo and carries the IJG licence's conditions, see `crates/ws-imaging/licenses/libjpeg-turbo`. So does a part of `jpeg-encoder`, which it uses. Its fingerprints follow PDQ's C++ under the BSD licence, see `crates/ws-imaging/licenses/pdq`. The word list of the recovery phrase is an unaltered MIT file, see `crates/ws-ffi/third_party/bip39`.
- The storage protocol is also written up as a plain specification in `docs/`. Someone who wants a storage provider under another licence can implement it from the spec without touching our crates.
- Apple's store terms conflict with the AGPL for code we do not own. Contributors sign a short [agreement](../CONTRIBUTOR_AGREEMENT.md) that lets us ship their code through the app stores.
- `cargo deny` checks every dependency's licence in CI.
- No secrets in the repo, ever. CI runs a secret scanner on each push.
- `SECURITY.md` with a private way to report, `CONTRIBUTING.md`, and a [code of conduct](../CODE_OF_CONDUCT.md) that matches the comment guideline.
- The sorting rules, the comment guideline and the reviewer prompt are part of the repo, so anyone can read how the platform decides things.

## Germany as base, global reach

The operating company is a German UG and the platform is open to the world. None of this replaces a lawyer and a tax adviser, and both should review before the first live payment. The legal notice and the website verification of organisations get a short legal check before organisations open.

**Legal form.** The UG runs the platform for now. Becoming non-profit later is worth pursuing, because it turns "costs only" from a promise into a legal duty. Two things to raise with the tax adviser early. First, a UG can apply for non-profit status itself by changing its articles, without first becoming a GmbH. Second, whether a social platform funded by commissions counts as a non-profit purpose is the tax office's call, and the answer shapes how the commission and the reserve are set up. Until then we keep the books as if the status already applied: the cost ledger is complete, and no money leaves except as recorded costs.

**Data protection.** GDPR applies to all users we serve from the EU and is the standard we apply everywhere. Primary hosting is in the EU, see "Hosting". The app offers data export and account deletion from the first release. Principle 3 removes most of the tracking questions.

**Platform law.** The EU Digital Services Act sets the baseline. "Administration and moderation" says how the platform meets it. Germany adds a legal notice page and youth protection rules. The minimum age is 16.

**Illegal content.** The hub scans media at publish time and can delist by hash. Terrorist content must come down within one hour of an order from an authority, so moderation needs an on-call path before public launch.

**Legal notice.** An organisation's page carries a legal notice. So does the page of anyone who receives money through the platform, where the law asks for one.

**Advertising labels.** German law requires sponsored posts to be marked as advertising, and other countries have their own wording. The paid-partnership label is mandatory and the app localises its text per country.

**Tax.** The commission is a service a German company sells. Where the buyer is a business, invoices need VAT handling and VAT ID checks. Many people who receive support are private persons, and VAT on the commission they pay may follow other rules. The tax adviser confirms this before phase 7. EU rules also oblige platforms to report what creators earn through them to the tax office. The payments module stores what that report needs.

**Payout coverage.** Posting works everywhere. Collaborations with payment, partnerships and support open country by country, limited to where Stripe can pay out from a German platform.

**Languages.** German and English at launch. All text goes through a translation layer from the first screen, layouts are tested right-to-left, and prices carry their currency.

**Export rules.** The app stores ask for an encryption declaration at submission. Published open-source cryptography is generally exempt, and we confirm that before the first store build.

## Administration and moderation

The people who run the platform work in a second app, `apps/admin`: a web app for desks, on its own origin. It is not part of the app people post with, and principle 9 is about that app, not this one. The admin app shows each person only what their role allows.

### Staff and roles

Staff are not user accounts. An owner enrols a staff member, and the staff member signs every request with a device key, by the same signed-request scheme the app uses (see "Cryptography"). Staff access depends on no password, and the hub does not trust a request because it arrived over TLS. The key does depend on the browser: the admin app keeps the key in its origin's storage, in software unless the browser offers a store for ML-DSA keys that does not give the key out, and the code that uses it is served over TLS. The admin app therefore runs on its own origin with a strict content security policy and no scripts of others, and an owner can revoke a staff device key at once. Rejected: passwords with a second factor, because a password can be phished and reused, and passkeys whose signature the hub checks, because that signature is not post-quantum. This sign-in is a proposal, see open question 9.

A role is a named set of permissions. The `staff` module holds enrolment, device keys, roles and the staff log. The `moderation` module holds reports, cases, decisions and complaints. A module asks whether a staff member holds a permission through one `ws-core` interface, on every request, and each staff action writes its entry to the log in the transaction of the change, so neither exists without the other. `ws-ops` runs apart from the hub. As built, it checks each staff request itself against the hub's database (see `bins/ws-ops/README.md`). The alternative, a short-lived grant of a staff member's roles that the hub signs, would keep the service off the hub's database. Open question 9 holds the choice. The first roles:

| Role | May | May not |
|---|---|---|
| Owner | Enrol staff, give and take roles, answer an authority's order for information about a user, everything the other roles may | Act without a record in the admin app: every action there is logged like anyone's. Their shell and database access sits outside the staff log, see below |
| Moderator | Work the moderation queue: reports, appeals, complaints, orders to act against content; decide and write the statement of reasons; answer the users' contact point | See or change infrastructure, costs or staff; browse accounts or content that no case names |
| Operator | See and act on infrastructure, deployments and the reviewer's model server | Open a moderation case or see what it holds |
| Finance | Enter and correct costs; refund payments and hold back transfers; later, the tax reports | Moderation and infrastructure |
| Auditor | Read the staff log and the transparency numbers | Change anything |
| Curator | Choose the posts of the collections in Explore, their order and their words | See cases, payments, costs, infrastructure, staff or any count; act on the posts themselves |

A customer support person, for example, gets the moderator role and has no access to the technical side. That access is by role is decided. The roles' names and cut are a proposal, see open question 9.

The roles bind the admin app and the hub's API. Shell and database access to the servers sit outside them: only owners hold it, and the operator role deploys only reviewed builds.

Every staff action writes an entry to the staff log: who, what, when, on which case or resource, never the content itself. No role can edit it through the admin app. It is a hash chain whose head is copied outside the database, to a place the implementation names, so an edit made by other means shows. An owner with shell access to both places could change both: the log guards against everyone else. Principle 3 protects users from staff too: no staff view shows who viewed what, and counts stay with their owner.

### Moderation

"Platform law" names the EU Digital Services Act, Regulation (EU) 2022/2065, as the baseline. This is how the platform meets it, article by article. The reading of the law is a proposal that no lawyer has checked yet. A lawyer confirms it before the public launch, see open question 10.

- **Reports (article 16).** Anyone, with or without an account, can report a post, a comment, a story, a profile, or the page of an organisation or a project. A report gives the exact content, a category, whether the reporter holds it to be illegal or against the guideline, and an explanation. A report of illegal content also asks for the reporter's name and email address (not for child sexual abuse material) and a statement that the reporter believes it accurate and complete in good faith. The reporter gets a confirmation, and later the decision with how to contest it, without an account by a code on a page and not by email. The reported person does not learn who reported, unless the law requires it.
- **Cases.** Every report, every appeal against the comment reviewer, every complaint, every hit of the media scan and every order of an authority (articles 9 and 10) is a case in one queue. A moderator sees the content, its author and the case's history, and nothing else about anyone.
- **Decisions and the statement of reasons (article 17).** A moderator decides: no action, the content is no longer shown, the account is suspended, or the account is closed for good. Repeated, manifestly illegal content leads to a suspension for a reasonable time after a prior warning, repeated breaches of the guidelines do after two, and a person who often sends manifestly unfounded reports has their reports set aside for a time (article 23, which we follow although article 19 exempts a company of our size). Closing an account for good rests on the terms: it follows an earlier suspension, or comes at once for content so grave that no warning is due, and hides everything the account published without deleting it. The person affected gets a statement of reasons: what was decided, how far it reaches and for how long; the facts it rests on, including whether a report or the platform's own check started it; whether automated means were used; the guideline rule or the law it rests on, and why the content breaks it; and how to contest it. The comment reviewer's hold and rephrase are such decisions, made by automated means. Each carries a full statement, built from its reason in the closed set and the guideline rule behind it.
- **Complaints and appeals (article 20).** The person affected, and the reporter, can contest a decision for six months, free of charge. A person decides it, never a model, and once there is a second moderator, not the one who made the first decision. Staff can also take a decision back without a complaint, with reasons the person reads. The comment appeal, step 5 of "Comments", is this path. Article 19 exempts micro and small enterprises from article 20. We build it anyway, because the plan promises an appeal.
- **Orders and suspicion of crimes.** An order of an authority is a case with its deadline. The platform tells the authority what it did and, as the order allows, the person affected. An order against terrorist content must be met within one hour (Regulation (EU) 2021/784), which the on-call path of "Illegal content" serves. That regulation also asks for a contact point for such orders, a notice to the person who posted, and that the removed content is kept for six months, which account deletion must not cut short: the hub keeps what a moderator removes as terrorist content for 184 days, whether or not an authority ordered it. Once the platform learns of a suspicion of a crime that threatens life or safety, it promptly tells the authorities of the member state concerned, or Europol when that is unclear (article 18). Orders of courts and prosecutors of other member states for data (Regulation (EU) 2023/1543, since 18 August 2026) go to an addressee that the operator names, in Germany to the Bundesamt für Justiz within six months of opening. [Decision 0009](decisions/0009-orders-of-authorities.md) says how all of this is met.
- **Contact points (articles 11 and 12).** One for authorities and one for users, both published. The operator writes them, with the legal notice, the privacy statement, the terms and the community guidelines, as files the hub serves and the app shows to everyone. The operator also reports the address for orders against terrorist content to the authorities of its country, in Germany to the Bundeskriminalamt and the Bundesnetzagentur. [What the operator must write](legal-texts.md) lists the contents.
- **The transparency report (articles 15 and 24).** The numbers come from the cases: orders and reports received, decisions by kind and ground and whether a report or the platform's own check started them, time to decide, complaints and how many were upheld, and the share of comment appeals that moderators overturned, which is one indicator of the reviewer's accuracy, beside its results on the labelled corpus. We publish them yearly beside the cost page, also while the law exempts a company of our size.
- **The terms (article 14).** The terms say in plain words how moderation works: that a model reviews comments, that a person decides appeals, and how a complaint is handled.
- **What moderators cannot see.** End-to-end encrypted messages. A report of a message carries what the reporter chooses to forward, as "Messaging" says.
- **Care for moderators.** Text comes first, and media stays blurred until a moderator opens it. A creator never has to read abuse to decide whether it is abuse: that stays with moderators.
- **Signed objects.** The author signs a post, and the hub cannot alter it. A moderation decision changes what the hub serves, not the object, and it is a record of its own. The decision's transaction changes what the module that serves the content serves, through a `ws-core` interface that module implements, so the change commits with the decision or not at all; an event through the outbox tells the modules that act on it later, such as the media module, which delists media.

### Infrastructure in the admin app

Operators see the servers in the admin app. The first version shows them and changes none, so no stolen staff session can change or delete a server, a volume or a backup. [Decision 0013](decisions/0013-operating-from-the-admin-app.md) gives the reasons and says what each later part needs.

1. **The servers are declared in the repository.** `infra/` declares them with OpenTofu and its provider for Hetzner Cloud, as far as that provider reaches. What it does not reach is written down beside it, and so is whether the provider's API gives the bill. The open source promise then covers how the platform runs, and anyone can run their own.
2. **A service of its own holds the provider's API token.** That service is `ws-ops`. The hub never holds the token, and no browser ever sees it. The admin app reaches `ws-ops` with the same staff sign-in and roles, and only operators and owners get through.
3. **What the admin app does:**
   - **It shows** servers and storage, their state and load, and which version runs where. The provider's interface gives prices but no bill (see `infra/README.md`), so finance enters each invoice in the ledger.
   - **It changes nothing in the first version.** Owners restart, reboot and resize with the commands of the [deployment guide](deploy.md). The service's token may only read. Actions come once somebody operates the platform who is not an owner, and with them the second operator of decision 0013.
   - **New servers, sizes, networks and deletions** are a reviewed change to the repository. An owner applies it with a token that exists only for that, after a second person has read the plan. A pipeline follows once more than two people apply changes.

Rejected: an admin app that creates and deletes any resource directly. It bypasses review and puts the whole platform behind one session.

## Testing

- Rust unit tests in every crate.
- Property tests with proptest on protocol and crypto code.
- NIST known-answer vectors for ML-KEM and ML-DSA on every target, including iOS, Android and wasm builds.
- Fuzzing with cargo-fuzz on every parser that reads untrusted input: manifests, grants, media headers, MLS messages.
- Integration tests against a real Postgres.
- `ws-conformance` against `ws-node` and the hosted backend.
- Architecture tests: module boundaries, the `OrderingInput` rule, and no counts in any response to a non-owner, except raised totals their recipient made public and a project's split and fund record when the split is public.
- A labelled comment corpus in several languages, with friendly, critical, sarcastic and hostile examples. A benchmark (`crates/ws-reviewer-http`) runs each candidate model against it and fails if criticism gets blocked more often than the agreed limit. CI has no model, so it checks the labels and the benchmark's arithmetic.
- App: component tests with React Native Testing Library, Maestro end-to-end flows on an Android emulator and an iOS simulator, visual regression with the worst-case fixtures at phone sizes.
- CI fails on OpenAPI drift, `cargo deny` findings, clippy warnings, or coverage below the agreed floor on `ws-crypto` and `ws-protocol`.
- External review of the crypto and messaging design before launch.

## Phases

The code of phases 1 to 7 is written, apart from what "What nobody has built yet" lists. Much of it is closed, see "Built, and closed until the owner opens it".

1. **Foundations.** Public repo and licences, workspaces, CI, `Module` trait and outbox, crypto spike, MLS spike, translation layer, design tokens, icon pipeline, logo, Android and iOS development builds in CI.
2. **Core social.** Accounts and device keys, profiles, photo and text posts, following feed, hosted storage, usage metering, data export and deletion.
3. **Video, audio, stories and interaction.** Video and audio pipeline, stories with camera capture, expiry and its tests on hosted storage, likes, reviewed comments with appeals, notifications, Explore, search, public cost page. Reporting, staff and roles, the admin app with the moderation queue, decisions with a statement of reasons, complaints and the staff log. The servers declared in `infra/`, `ws-ops`, and the admin app's view of infrastructure.
4. **Organisations and projects.** Organisation pages with members, roles, website verification and legal notice. Project pages with members and roles. Posts and stories in an organisation's voice and in projects. Following organisations and projects. No money yet.
5. **Storage nodes.** Protocol hardening, `ws-node`, conformance suite including story expiry on self-hosted nodes, connect flow, footprint screen.
6. **Messaging.** MLS, direct and group chats, encrypted attachments, backups, story replies.
7. **Money.** Requests, terms and collaborations as projects, partnerships, story and post deliverables, creator directory with audience bands, support for people, organisations, projects and the platform, splits and project funds, Stripe Connect, payouts, commission calculation, tax reporting data.
8. **Hardening.** Load tests, external crypto review, legal review, moderation on-call, store submission. The first transparency report.

The public launch needs reports, decisions with a statement of reasons, the on-call path and the published contact points, whichever phase it falls in.

## Built, and closed until the owner opens it

A part of the platform is open to people only once its switch is on. None of these is on by default.

| Part | What opens it |
|---|---|
| Private messages, one to one and in groups | `EXPO_PUBLIC_MESSAGES` in the build of the app |
| Videos and sound in posts | `EXPO_PUBLIC_RECORDINGS` in the build. As stories also `EXPO_PUBLIC_VIDEO_STORIES`, and `WS_API_VIDEO_STORIES` at the hub |
| Emails, and the way back into an account by mail | `WS_MAIL_HOST`, `WS_MAIL_USER` and `WS_MAIL_FROM` at the hub ([what they need](deploy.md#emails)) |
| Requests, terms, work without a price and the directory of creators | `EXPO_PUBLIC_COLLABORATIONS` in the build |
| Following organisations and posting as one, public projects, paid work and partnerships | `WS_OPEN_PROJECTS`, `WS_OPEN_VOICES` and `WS_OPEN_PAID_WORK`, in this order ([what has to be true before each](deploy.md#open-the-closed-parts)). After each, `EXPO_PUBLIC_PROJECTS`, `EXPO_PUBLIC_VOICES` and, for paid work, `EXPO_PUBLIC_COLLABORATIONS` in the build |
| Support | `WS_STRIPE_KEY` opens one-off gifts to people, `WS_PAYMENTS_ALSO` each other kind. Nothing has been sent to Stripe yet |
| Photos, videos and sound on a person's own storage node | `WS_API_STORAGE_NODES` at the hub, then `EXPO_PUBLIC_OWN_COMPUTER` in the build. Videos there also need `WS_TRANSCODER_URLS`. `WS_API_MEDIA_RELAY` brings all three to viewers through Whitespace |
| The review of comments | `WS_REVIEWER_URL`. No model is chosen yet, and without one every comment waits |
| The list of known pictures of child abuse | `WS_SHIELD_USER` |
| Smaller versions of videos | `WS_TRANSCODER_URLS`, once a server for it is rented |
| Pushes to phones | The owner's accounts at Apple and Google |
| An account without an invitation | `WS_API_SIGN_UP` |
| The reboot in the admin app | `WS_OPS_ACTIONS` |

## What nobody has built yet

This plan describes these as if they were there. No code does them.

- **Keys:** the device key in the chip of an iPhone, see "Cryptography". It is a software key that the phone's key store seals.
- **Sign-in:** an account without the 24 words. The recovery phrase is still there, see "Cryptography".
- **Money:** invoices with VAT, the check of VAT IDs, and the report to the tax office.
- **Servers:** no server has been rented. Changing servers from the admin app comes after the first version, see "Infrastructure in the admin app".
- **Tests:** flows on an iOS simulator, and a walk through the app on real phones, with their own recordings.

## Decided

- Post-quantum only in what we build, classical TLS certificates tolerated as an outer layer.
- coolicons v5.
- Encrypted direct and group messaging.
- Money flows through the platform.
- Collaborations come after the social core, storage nodes and messaging.
- Counts are visible only to their owner.
- Comments are reviewed for tone before they publish.
- The comment reviewer is a model we host ourselves.
- The cost page includes salaries.
- Commission covers costs only. Ceiling 10 percent, start at the ceiling, reserve of six months.
- AGPL-3.0 for the whole codebase.
- Based in Germany as a UG, open globally.
- Mobile first.
- Stories that last 24 hours.
- Organisations replace brands. Their roles are owner, admin, editor and member, and each role includes the rights of the ones below it.
- Projects, with owner, admin and contributor roles that each include the rights of the ones below, and with people and organisations as members.
- One timeline per page. A project post also shows under its author unless the author opts out. A post can belong to one project and be attached to one organisation.
- A project starts private and its owner publishes it. Any person or verified organisation can create one, and people and organisations join by invitation.
- An organisation's and a project's counts are visible to its members.
- Organisations are verified by their website before their page goes public, and by legal entity before any money. Until then an organisation can only prepare its page.
- Any person or verified organisation can send a project request to anyone, and the recipient controls who may. Every accepted request becomes a project. A paid one is public at the latest when its first deliverable goes live, or up to 7 days later if others were members before there was a price.
- Partnerships are monthly paid agreements for stated work. Each side chooses whether its page shows one.
- Support comes one-off, monthly and towards goals. It is a gift with nothing in return, paid on the website, and final (see open question 5).
- Nobody sells goods, files or access on Whitespace. Paid work between the parties of a collaboration or partnership is not a sale of goods.
- One at-cost commission rate for collaborations, partnerships and support. Support given to the platform carries none.
- A project's owner sets the split of its money, and the platform pays each member directly.
- Raised totals are public unless the recipient hides them. The supporter decides who learns their name.
- People can support the platform itself, and that lowers the commission.
- Audio posts, with no length limit.
- No job listings for now.
- An admin app for staff, with access by role. A moderator has no access to the technical side.
- Hosting powered by renewable energy only. Hetzner is the first choice for the start.
- The first version of the admin app shows the servers and changes none ([decision 0013](decisions/0013-operating-from-the-admin-app.md)).

## Open questions

1. Non-profit status for the company. Not needed to start building. Take it to the tax adviser before the first live payment.
2. Stories: the "Stories" section describes what gets built. One of its choices is a proposal the owner has not yet confirmed, and it can change without touching the rest: unopened previews come first, from state kept on the phone. Two others are not proposals. The missing viewer list follows from principle 3. Playback that stops at the end of one account's stories follows from the rule against pull-back mechanics, which bans autoplay into the next account. Changing either choice means first changing the principle or rule it follows from.
3. Signed iOS builds for devices and the stores need an Apple developer account, which only the owner can open. A script on a Mac then makes them, see [the phone apps in the stores](app-stores.md).
4. Support and the app stores. As far as we know, the stores allow a gift from one person to another outside their purchase system only when all of it reaches the receiver, which our commission rules out. That is why support is paid on the website. Confirm the stores' current rules, and whether the app may link out in every country, before support opens.
5. Support and the law. Take to the lawyer and the tax adviser before the first live payment: whether a gift through the platform can be final, how support is taxed for the person who receives it, and what the platform must report.
6. Music licensing for audio posts. Settle before audio opens to the public.
7. Four choices are proposals the owner has not yet confirmed: until a member accepts their share of a project's money, that share goes to the project's fund; giving and receiving money needs an adult; the record of a project's fund is a plain list of entries, which its owner can take back but not change, and which the hub does not compare with the money; support to the platform beyond costs and the reserve is carried into the next quarter.
8. Settled: the protocol texts say "organisation", and the storage protocol quotes the access rule for a collaboration record as this plan has it. The handle "brands" stays reserved, so that nobody can pose with it.
9. Four choices in "Administration and moderation" are proposals the owner has not yet confirmed: the admin app is a web app for desks, outside principle 9; the names and cut of the staff roles; staff sign-in by an enrolled device key; and whether `ws-ops` checks staff requests against the hub's database or accepts a grant of roles the hub signs.
10. The moderation part of "Administration and moderation" is our reading of the Digital Services Act and the regulation on terrorist content, not a lawyer's. A lawyer confirms it before the public launch.
11. The hub records which version of the terms a person accepted when they created the account, and deletes that record with the account. When the terms change, the app shows a notice to people who have an account and asks for no new consent. Whether the notice and the record are enough is for the lawyer before the public launch, with the other questions in [What the operator must write](legal-texts.md#questions-for-the-lawyer).
12. The words of the advertising label. The app shows "Advertisement" or "Anzeige" by the app's language, not by country, and asks an author to set it when somebody paid them or gave them something. The owner and a lawyer confirm the words, that sentence, and whether going by language is enough, before the public launch.
