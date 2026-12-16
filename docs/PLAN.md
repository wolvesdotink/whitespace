# Whitespace plan

Draft 5, 2026-12-11. Status: agreed. Open questions are listed at the end and do not block the build.

Whitespace is a social platform for photos, videos, text and stories, built for phones first. Posting is free and there are no ads. Brands pay creators for collaborations through the platform, and the commission on those payments funds it. Users can keep their media on our hosted storage or on a storage provider they run themselves.

## Principles

These are rules the code enforces, and each one has a test.

1. **No ads, no paid reach.** Nobody can pay to place a post in front of anyone. Sponsored posts carry a paid-partnership label and reach people the same way any other post does.
2. **No engagement ranking.** No list in the app orders content by predicted or measured engagement. See "Feeds and discovery".
3. **No behavioural profile.** Our servers do not store what a user viewed, how long they looked, or what they scrolled past, in any table, log or metric. A server has to see a request to answer it. It keeps nothing that links a viewer to what they viewed. The one place such state may live is the user's own phone, for the two uses in the story row described under "Stories": drawing the ring and showing unopened previews first. It never leaves the phone.
4. **Post-quantum only in everything we build.** See "Cryptography" for where the boundary sits.
5. **Open costs, no profit.** Anyone can see what the platform costs to run and what it earns. The commission covers costs and nothing more.
6. **Kind by rule.** A comment is published only when it is friendly or constructive. Disagreement is welcome, hostility is not.
7. **Open source.** All of it, under AGPL-3.0, from the first commit.
8. **Pluggable.** A new feature is a new module. It does not edit existing ones.
9. **Mobile first.** The phone app is the product. We design every screen for a phone held in one hand, and test it there before anywhere else. The web build exists and must keep working, but it never holds a mobile feature back.

## Architecture

One monorepo with a Cargo workspace for Rust and a pnpm workspace for the app.

```
crates/
  ws-core         Module trait, migrations, outbox, problem details, signed request interface
  ws-app          the list of modules and the process setup both binaries share
  ws-crypto       ML-KEM, ML-DSA, AEAD, hashing behind one interface
  ws-protocol     storage, identity and posts protocols: manifests, grants, device certificates, signed requests, posts
  ws-mls          spike: MLS with the pure post-quantum suite
  ws-imaging      image inspection, display hints and previews (the package ws-media is the media module)
  ws-storage      StorageBackend trait, filesystem and S3 backends
  ws-ffi          UniFFI bindings for the app
  modules/
    identity  profiles  media  posts  stories  feed  social  comments
    notifications  messaging  brands  collabs  payments  moderation  costs
bins/
  ws-api          hosted hub
  ws-worker       background jobs
  ws-node         self-hostable storage provider
  ws-conformance  tests any storage provider against the protocol
apps/
  mobile          Expo app for iOS, Android and web
packages/
  ui              design system, tokens, icons
  api-client      generated from the OpenAPI spec
  crypto          JS binding to ws-ffi
docs/
```

| Part | Choice |
|---|---|
| API | Rust, axum, Postgres via sqlx, OpenAPI generated from code with utoipa |
| Jobs and events | Postgres outbox and queue. No Redis or Kafka until load demands it |
| App | Expo with dev builds, expo-router, typed client generated from the OpenAPI spec |
| Crypto | One Rust crate used by the server and, through UniFFI, by the app |
| Media | Pure Rust image decoders behind `ws-imaging`, see [decision 0003](decisions/0003-image-library.md). ffmpeg for video. AVIF and WebP renditions, HLS for video |
| Search | Postgres full-text first, behind a trait |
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
    fn subscriptions(&self) -> Vec<Subscription> {
        Vec::new()
    }
}
```

Modules publish and consume events through the outbox. A module never reads another module's tables. An architecture test fails the build when one module crate depends on another directly.

External services sit behind traits: `StorageBackend`, `MediaProcessor`, `SearchIndex`, `PaymentProvider`, `PushProvider`, `ModerationScanner`, `CommentReviewer`, `CostSource`.

On the client, a post is a list of typed blocks. A registry maps each block type to a composer and a renderer. The first block types are image, video and text. An unknown block type renders a neutral fallback card, so old app versions survive new content types. Stories reuse the same blocks with a full-screen renderer.

We do not build runtime plugin loading now. Compile-time modules cover what we need, and a public API with webhooks can come later.

## Cryptography

Rule: everything Whitespace designs uses post-quantum algorithms only, and no security property depends on TLS.

| Purpose | Algorithm |
|---|---|
| Signatures | ML-DSA-65, ML-DSA-87 for long-lived account root keys |
| Key encapsulation | ML-KEM-768, ML-KEM-1024 where the protocol asks for it |
| Symmetric encryption | AES-256-GCM or XChaCha20-Poly1305 |
| Content hashing | BLAKE3, 256-bit |
| Password-derived keys | Argon2id |

How this plays out:

- Each account has a root signing key. Each device has its own signing key, certified by the root. On iOS 26 and later the device key lives in the Secure Enclave. On Android it lives in Keystore where the device supports ML-DSA, and in software wrapped by a Keystore key elsewhere.
- The app signs every API request with the device key. The server does not trust a request because it arrived over TLS.
- Creators sign their posts and media manifests, so neither the hub nor a storage node can alter them unnoticed.
- Servers run rustls with ML-KEM key exchange preferred.

What stays classical, because we do not control it: public TLS certificates, Stripe, Apple and Google push services, app store signing. Push messages carry a wake-up signal and no content.

What strict post-quantum rules out: passkeys, Sign in with Apple, Sign in with Google. Login is email plus a device key. Recovery uses a recovery phrase or a second signed-in device.

Library choice is open. aws-lc-rs and libcrux are the candidates. A spike in phase 1 picks one based on clean cross-compilation to iOS, Android and wasm, and on passing the NIST known-answer vectors on each target.

## Storage providers

Media is content-addressed by BLAKE3 hash.

- The hub stores the post, the creator-signed manifest that lists hashes and locations, a blurhash, a dominant colour and a small preview.
- The bytes live on our hosted storage or on a `ws-node`, one Rust binary anyone can run.
- Uploads go straight from the app to the storage provider using a short-lived grant the hub signs.
- The app verifies every download against its hash.
- When a node is slow or offline, the feed still shows the preview the hub holds.
- `ws-conformance` tests any implementation of the protocol, ours included. It runs in CI.

Two constraints we accept:

1. Node operators can see the IP addresses of people who load media from them. The app tells users this when they follow someone who self-hosts, and offers a setting to route such media through our proxy.
2. We remain legally responsible for what the app displays. The hub fetches and scans media at publish time, and can delist any hash.

A story's manifest carries an expiry time. Expiry ends that reference, not the bytes behind it: the same content hash can also belong to a post, a highlight or another story. A storage provider deletes an object once no live reference to it remains, and the conformance suite checks that it does. See "Stories" for what expiry can and cannot promise.

S3-compatible buckets as a third option come after `ws-node` works.

## Feeds and discovery

The goal is that users leave when they are done, and that nobody gets sorted into a bubble.

**Following feed.** Strictly newest first. When one account posts many times in a row, the feed collapses the run into one card, so frequent posters cannot crowd out everyone else. The feed ends with a marker when the user has seen everything new. Nothing recommended gets inserted.

**Explore.** Identical for every user. It mixes editorial collections, topic and place browsing, and a random sample of recent posts that draws equally from every topic. Because nothing is personalised, there is no bubble to build.

**Search.** The user picks the sort order. The default is newest.

**Every list states its rule.** Each feed, search result and suggestion list has a "How this is sorted" line the user can open. The rules live in one documented place in the code.

**Enforced in the type system.** Ordering functions receive an `OrderingInput` that contains only public post attributes, the follow graph and a random seed. It has no fields for likes, comments, views or dwell time, so engagement ranking cannot compile. Principle 3 means the per-user data to build such a ranking never exists.

**No pull-back mechanics.** No streaks, no "you haven't posted in a while", no autoplay into the next video or the next account's story. Notifications cover direct interactions and messages, and users can batch them into a daily digest.

Creator search for brands follows the same rule: filters and an explicit sort, never paid placement.

## Stories

A story is a photo, a video or a text card that fills the screen and disappears 24 hours after it is posted. Stories are how people share the small moments that do not belong on their profile.

**How it looks.** A row of round story previews sits above the following feed, as in the first design reference. Tapping one opens that account's stories full screen in 9:16. Tap right for the next item, left for the previous one, swipe down to close. Text stories use the same typographic layouts as text posts.

**Making one.** The composer opens on the camera, since this is a phone app first. It also takes photos and videos from the library. A story can carry text and a mention of another account. It cannot carry anything that asks for engagement, such as polls with public results or countdowns.

Stories follow every principle above. That shapes them in five ways:

- **Order.** The server returns the accounts you follow that have a live story, newest story first. That is the whole ordering rule, and it uses nothing the `OrderingInput` type does not already have. No closeness score, no ranking by how often you watch someone.
- **Seen state stays on the phone.** The app remembers locally which stories you opened. It uses that for two things only: to draw the ring around a preview, and to show the unopened previews before the opened ones, each group still newest first. The state never reaches the server, as principle 3 allows. A second device therefore does not know what the first one saw.
- **No viewer list.** A creator sees how many times a story was viewed, as one number, and not who viewed it. Showing names would mean recording who watched what, which principle 3 forbids.
- **It stops.** Stories advance on their own within one account. When that account's stories end, the viewer goes back to the row. The app does not roll on into the next account.
- **No ads in between.** A sponsored story is a creator's own story with the paid-partnership label. Nothing gets inserted between stories.

**Replies and likes.** A viewer can like a story, and only the creator sees the likes. A reply to a story is a direct message, so replies arrive with messaging in phase 5 and are end-to-end encrypted like any other message. The comment review does not run on them, because the server cannot read them. Reporting works as it does for any message.

**After 24 hours.** The story's reference expires. The hub stops listing it, refuses access to it and deletes the preview and renditions it held for it. The storage provider deletes each object once no live reference to it remains.

Three things can keep a reference alive, each with its own access rule:

- The creator's private archive, off by default and readable only by the creator.
- A highlight. Pinning a story to the profile makes it ordinary public media.
- A collaboration record, readable only by the creator and that brand. See below.

**What expiry cannot promise.** Anyone who saw a story can have taken a screenshot. A self-hosted storage provider that ignores the protocol can keep the bytes. The app says this plainly the first time someone posts a story. Expiry means we stop showing the story and delete what nothing else refers to. It does not mean no copy exists.

**Moderation.** Story media is scanned at publish time like any other media, and the hub can delist it by hash.

**Collaborations.** A story can be a deliverable, and the collaboration flow treats it like a post: the brand approves a draft, and the story goes live with the mandatory paid-partnership label. Approval names a version: the collaboration record stores the content hash of the draft the brand approved. At publication the platform checks that the story's hash equals the approved one. A story with a different hash does not count as the deliverable. The platform keeps the published version in the record, so both sides can see what ran. Counts follow the rule for all counts. The brand sees none unless the creator shares a signed report. The server rejects view reports for a story from the moment it expires, which freezes the count, and issues the signed report only after that.

## Likes, counts and comments

### Counts

Likes, follower counts and view counts are visible to the account they belong to and to nobody else.

- The API returns counts only to the owner. A test calls every endpoint as a stranger and fails if a count appears.
- View counts are a plain counter per post or story. They count views, not distinct viewers, because telling viewers apart would mean remembering them.
- The request that reports a view is signed like every other request, so the server sees which device sent it while it handles it. It adds one to the counter and stores nothing else. A short-lived in-memory limit per device stops one device from inflating a count, and it is never written to disk.
- Request logs and metrics for reading content and for reporting views carry no account or device identifier. The privacy test checks the database, the logs and the metrics for any pair of viewer and content.
- A liker sees their own like. The creator sees the total and who liked.

Brands still need to judge reach, so creators decide what to share. A creator who joins the collaboration directory shows an audience band, for example 1k to 10k. Exact figures go to a brand only when the creator attaches them to a request. After a sponsored post, the creator can share a signed report with that post's counts.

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

- The model is an open-weights multilingual model served by a small inference service. `ws-api` reaches it through the `CommentReviewer` trait over HTTP.
- We pick the model by benchmark. Candidates run against the labelled corpus, and the smallest one that meets the accuracy limits wins. The same benchmark tells us whether a CPU server is enough at launch volume or a GPU is needed from the start.
- The model's licence must allow this use. Weights stay out of the repo, and the repo records which model and version is live.
- Target: a verdict in under a second for a typical comment.
- The guideline, the prompt and the test corpus live in the repo. The server cost appears on the cost page as its own line.

Known limits: the reviewer will get sarcasm, dialect and in-group language wrong some of the time. So every hold and rephrase carries a stated reason and an appeal path, which EU law requires anyway. We track the share of appeals that moderators overturn and publish it.

Creators also get their own controls: hide a comment, block an account, limit comments to followers, or turn comments off for a post.

## Cost transparency

A `costs` module with two parts.

**Metering.** Storage backends, the media pipeline and the delivery layer emit usage events: bytes stored, bytes served, transcode seconds. The module aggregates them per account and per day. It stores totals only, never who viewed what. Metering starts in phase 2, because backfilling it later is not possible.

**Ledger.** Real costs enter through `CostSource` adapters: cloud invoices, Stripe fees, app store fees, plus manual entries for everything else. Salaries are included as their own category. Revenue comes from the payments module.

What users see:

- A public page, in the app and on the web, with one row per month: total cost, breakdown by category, revenue from commissions, the difference, cost per active account, and the share of media served from self-hosted nodes.
- A personal "Your footprint" screen: storage used, data served, and the estimated monthly cost of the account. It shows what connecting a storage provider would take off the platform's bill.
- The same numbers through a public API endpoint.

### Commission at cost

The commission exists to cover what the platform costs to run, salaries included. It is calculated, not chosen.

- Payment processing fees pass through to each payout at cost.
- Once per quarter the `costs` module sets the rate: the last quarter's costs plus any reserve top-up, divided by the last quarter's collaboration volume.
- A surplus goes into a reserve until it holds a set number of months of costs. Beyond that, a surplus lowers the next quarter's rate.
- The rate has a ceiling. In the early months volume will be small and costs will not, so the formula would produce an absurd rate. During that time the rate sits at the ceiling, the founders cover the gap, and the cost page shows that gap as founder funding.
- The cost page shows the current rate and the numbers that produced it.

The numbers: the ceiling is 10 percent, the rate starts at the ceiling, and the reserve holds six months of costs. All three are config values and appear on the cost page.

## Messaging

Direct and group messages, end-to-end encrypted from the first release.

- Protocol: MLS, RFC 9420, with the pure post-quantum suite `MLS_256_MLKEM1024_AES256GCM_SHA384_MLDSA87` from the IETF draft. MLS covers one-to-one chats, groups and multiple devices with one design. We do not write our own ratchet.
- Implementation: OpenMLS with our `ws-crypto` as its crypto provider, running in the app through `ws-ffi`. A phase 1 spike confirms OpenMLS can run that suite. The fallback is to add the suite ourselves through its provider interface.
- The server stores and forwards ciphertext. It knows who belongs to a conversation, and not what they say.
- Attachments are encrypted on the device and stored as ordinary blobs, so they can live on a self-hosted node.
- Backups are encrypted with a key derived from the recovery phrase.
- Reporting abuse: the reporter's app sends the reported messages to moderation. Nothing else is readable by us.

## Brands and collaborations

Brand profiles are organisation accounts with team seats and roles.

The flow:

1. A brand finds creators through search with filters.
2. The brand sends a request with a brief.
3. Both sides negotiate in an encrypted thread. That thread is an MLS group of the brand's seats and the creator.
4. They agree on terms: deliverables, deadlines, price. Terms are structured data on the server, signed by both parties. The platform has to read them to handle payment and disputes.
5. The brand pays. Stripe holds the funds.
6. The creator submits drafts. The brand approves or asks for changes.
7. The post goes live with a mandatory paid-partnership label.
8. Stripe releases the payout, minus the platform commission.

Payments run on Stripe Connect with separate charges and transfers. Stripe handles creator identity checks and payouts, so we do not become a payment institution. The commission rate comes from the cost ledger, see "Commission at cost".

## Design system

Taken from the two references: near-black frame, warm off-white panels, corner radii of 28 to 36px, one grotesk typeface, monochrome UI, translucent pills over full-bleed photos. The UI has no colour of its own, so the content supplies it.

The logo appears only at startup. Nature and equality guide one gesture. The open ring widens like a ripple and settles into a level horizon. Both ends move together around a fixed centre. The frame stays near black in both themes.

Show the same centred mark from launch through the first app frame. Mount the screen and tabs underneath immediately. Aim for fully visible content within 600 to 900 ms of JavaScript starting. Shorten or skip the opening as startup uses that time, and lift every launch layer at the deadline, once the root has mounted, even if the opening never runs or its animation stops. A root that replaces the first one keeps the launch screen until its first layout, and without one until the deadline or 250 ms after it mounts, whichever is later. A touch ends it and reaches the screen. Never replay it on resume or navigation. Use only opacity and transforms on the native driver or browser compositor. With reduced motion, keep the mark still and fade within 150 ms.

Rules that make it work with real uploads:

- The composer crops to a fixed set of aspect ratios.
- The server extracts dominant colour and luminance per image. Overlays choose their scrim and text colour from those values, so pills stay readable on any photo.
- Text posts get typographic layouts by length. Short ones render in display type. Long ones become an article card with an excerpt.
- Users choose nothing about fonts or colours.
- A fixture set of worst-case content runs through visual regression on every component: low-contrast photos, 60-character names, RTL text, missing avatars, panoramas, screenshots.
- Light and dark themes from the same tokens.
- Phone first. Layouts start at a 360 pt wide screen. Primary actions sit within thumb reach at the bottom. Gestures have a visible alternative, and touch targets are at least 44 pt.
- One surface per element. A surface does not sit inside another surface unless it is a photo. A selected tab shows its filled icon, not a box behind it, and an empty state is text on its panel, not a panel holding an illustration box.
- Liquid Glass on iOS 26 and later, for chrome that floats over content only: the tab bar now, later a floating header or round buttons over a full-screen photo. Content (posts, text, photos) never goes on glass. Glass is tinted with the panel colour, strong enough that its icons stay readable over a white or a black photo in both themes. With Reduce Transparency on, on older iOS, on Android and on the web the same chrome is a solid panel with a hairline edge and a soft shadow. One primitive in `packages/ui` makes that choice.
- The tab bar gets smaller while the user scrolls down a list and comes back when they scroll up, reach either end, switch tabs, press it or use the keyboard in it, and when the tabs return from a pushed screen or the app from the background. It stays one surface with all five tabs, shrinks and lowers by transform alone, and keeps 44 pt targets in a layer the transform does not scale; on iOS and Android it stays full while a screen reader runs, on every platform it stays full with Reduce Motion, and turning either on takes the full form at once. Browsers do not say whether a screen reader runs, so on the web the bar grows on keyboard use in the tab list and stays full until focus leaves it; a screen reader that moves without focus or key events can meet the compact bar, which keeps the same tabs, roles and names.

**Icons.** coolicons v5, MIT licensed, 1,918 icons in five styles and three corner radii. We use Line with Round corners as the default and Fill with Round corners for active states. The source is `@coolicons/svg`. A build step turns the icons we use into `react-native-svg` components in `packages/ui`, so the app does not depend on whether `@coolicons/react` runs on native.

**Logo.** The tilted ring leaves the planet out. The asset and app draw one filled path on the original 796 by 198 grid. In the app it is a quiet mark, 44 pt wide at the top of the home screen. The app icon centres the light ring on the near-black frame at 60 % of the icon's width.

## Open source

The whole codebase is public from the first commit.

- One licence for everything: AGPL-3.0. Anyone can use, change and self-host Whitespace. Whoever runs a changed version as a service must publish the changes, so nobody can add ads and close the code.
- The storage protocol is also written up as a plain specification in `docs/`. Someone who wants a storage provider under another licence can implement it from the spec without touching our crates.
- Apple's store terms conflict with the AGPL for code we do not own. Contributors sign a short agreement that lets us ship their code through the app stores.
- `cargo deny` checks every dependency's licence in CI.
- No secrets in the repo, ever. CI runs a secret scanner on each push.
- `SECURITY.md` with a private reporting address, `CONTRIBUTING.md`, and a code of conduct that matches the comment guideline.
- The sorting rules, the comment guideline and the reviewer prompt are part of the repo, so anyone can read how the platform decides things.

## Germany as base, global reach

The operating company is a German UG and the platform is open to the world. None of this replaces a lawyer and a tax adviser, and both should review before phase 6.

**Legal form.** The UG runs the platform for now. Becoming non-profit later is worth pursuing, because it turns "costs only" from a promise into a legal duty. Two things to raise with the tax adviser early. First, a UG can apply for non-profit status itself by changing its articles, without first becoming a GmbH. Second, whether a social platform funded by commissions counts as a non-profit purpose is the tax office's call, and the answer shapes how the commission and the reserve are set up. Until then we keep the books as if the status already applied: the cost ledger is complete, and no money leaves except as recorded costs.

**Data protection.** GDPR applies to all users we serve from the EU and is the standard we apply everywhere. Primary hosting is in the EU. The app offers data export and account deletion from the first release. Principle 3 removes most of the tracking questions.

**Platform law.** The EU Digital Services Act sets the baseline: a way to report content, a stated reason for every moderation decision, an appeal path, a public contact point and a yearly transparency report. The comment flow above is built to that shape. Germany adds a legal notice page and youth protection rules. The minimum age is 16.

**Illegal content.** The hub scans media at publish time and can delist by hash. Terrorist content must come down within one hour of an order from an authority, so moderation needs an on-call path before public launch.

**Advertising labels.** German law requires sponsored posts to be marked as advertising, and other countries have their own wording. The paid-partnership label is mandatory and the app localises its text per country.

**Tax.** The commission is a service a German company sells to businesses, so invoices need VAT handling and VAT ID checks. EU rules also oblige platforms to report what creators earn through them to the tax office. The payments module stores what that report needs.

**Payout coverage.** Posting works everywhere. Collaborations with payment open country by country, limited to where Stripe can pay out from a German platform.

**Languages.** German and English at launch. All text goes through a translation layer from the first screen, layouts are tested right-to-left, and prices carry their currency.

**Export rules.** The app stores ask for an encryption declaration at submission. Published open-source cryptography is generally exempt, and we confirm that before the first store build.

## Testing

- Rust unit tests in every crate.
- Property tests with proptest on protocol and crypto code.
- NIST known-answer vectors for ML-KEM and ML-DSA on every target, including iOS, Android and wasm builds.
- Fuzzing with cargo-fuzz on every parser that reads untrusted input: manifests, grants, media headers, MLS messages.
- Integration tests against a real Postgres.
- `ws-conformance` against `ws-node` and the hosted backend.
- Architecture tests: module boundaries, the `OrderingInput` rule, and no counts in any response to a non-owner.
- A labelled comment corpus in several languages, with friendly, critical, sarcastic and hostile examples. CI runs the reviewer against it and fails if criticism gets blocked more often than the agreed limit.
- App: component tests with React Native Testing Library, Maestro end-to-end flows on an Android emulator and an iOS simulator, visual regression with the worst-case fixtures at phone sizes.
- CI fails on OpenAPI drift, `cargo deny` findings, clippy warnings, or coverage below the agreed floor on `ws-crypto` and `ws-protocol`.
- External review of the crypto and messaging design before launch.

## Phases

1. **Foundations.** Public repo and licences, workspaces, CI, `Module` trait and outbox, crypto spike, MLS spike, translation layer, design tokens, icon pipeline, logo, Android and iOS development builds in CI.
2. **Core social.** Accounts and device keys, profiles, photo and text posts, following feed, hosted storage, usage metering, data export and deletion.
3. **Video, stories and interaction.** Video pipeline, stories with camera capture, expiry and its tests on hosted storage, likes, reviewed comments with appeals, notifications, Explore, search, reporting and moderation tools, public cost page.
4. **Storage nodes.** Protocol hardening, `ws-node`, conformance suite including story expiry on self-hosted nodes, connect flow, footprint screen.
5. **Messaging.** MLS, direct and group chats, encrypted attachments, backups, story replies.
6. **Brands and collaborations.** Brand accounts, creator directory with audience bands, requests, terms, story and post deliverables, Stripe Connect, payouts, commission calculation, tax reporting data.
7. **Hardening.** Load tests, external crypto review, legal review, moderation on-call, store submission.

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

## Open questions

1. Non-profit status for the company. Not needed to start building. Take it to the tax adviser before phase 6, when money starts to flow.
2. Stories: the "Stories" section describes what gets built. One of its choices is a proposal the owner has not yet confirmed, and it can change without touching the rest: unopened previews come first, from state kept on the phone. Two others are not proposals. The missing viewer list follows from principle 3. Playback that stops at the end of one account's stories follows from the rule against pull-back mechanics, which bans autoplay into the next account. Changing either choice means first changing the principle or rule it follows from.
3. iOS builds need an Apple developer account and macOS build machines. Decide between Expo's build service and macOS runners on GitHub, which cost ten times the Linux minutes.
