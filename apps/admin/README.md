# The admin app

The web app the people who run the platform (staff) work in, for desks, on an origin of its own. It is the first cut of "Administration and moderation" in [docs/PLAN.md](../../docs/PLAN.md), and today it holds one path and one section to work in:

1. **A key on this device.** On a device without a staff key, the app offers to make one (`generateStaffKey` of `@whitespace/crypto`), keeps it, and shows its public text to copy and give to an owner, who enrols it and gives back a staff id.
2. **The staff id.** The member types it in. The app refuses anything but 32 lowercase hex digits before it sends a request, then reads `GET /staff/me` signed with the key. If the hub accepts, the app keeps the staff id and shows the member's roles. If the hub refuses, it says why in plain words, as far as the hub's code tells, and stays on this step.
3. **What the roles allow.** The navigation holds the overview and each section the member's permissions allow, computed from the answer of `GET /staff/me` and nothing else. Two sections exist: **Staff**, for `manage_staff`, the list of members with their roles and whether each is revoked (`GET /staff/members`), a change of a member's roles and their revocation, and the enrolment of a new member, below; and **Moderation**, for `moderate`, below. A member without that permission sees no link to it, and its address opened by hand says that their roles do not include it, with no request sent. The navigation is a convenience, not a guard: the hub checks the permission of every request.
4. **Forget this device.** After a question, the app removes the key and the staff id from the browser's storage and says that an owner should also revoke the key.

## Enrolling a member

An owner enrols the person who made a key on their own device (step 1) from the Staff section. The form takes the public text that person's app showed and at least one role. Each role shows its name and one sentence of what it can and cannot do, from `Role::permissions` of the staff module; `ROLES` in `src/staff/enrol.ts` lists them, and a test holds that list to the hub's set in `api/openapi.json` and asks for the name and the sentence of each in English and German, so a new role of the hub fails it.

Before any request the app checks the text's form against section 1 of [the staff protocol](../../docs/protocol/staff.md): 2604 characters of base64url that start with the key's tag. White space, as a mail that wraps the text brings, is dropped. The hub's parse stays the last word.

The button asks a question first that names the roles with their sentences, says that the person holding the key can act with them from their next request on, and that an owner takes it back by revoking the member in the list. Confirming sends `{"key": ..., "roles": [...]}` to `POST /staff/members` once, and the button says so while the answer is out. After a lost answer (as for a decision: none, one that is not the hub's, or a server error with no code) the form keeps the body as sent, says the member may already be enrolled, and "Try again" sends the same body, which the hub answers with the member. `key_unavailable` (the key, or the member who held it, was revoked; a key that is current for another member answers that member, as any key enrolled already) and `malformed` at `/key` show at the key's field; every other refusal gets the sentence of any staff request. Each keeps what was typed.

The answer holds the staff id alone. The app shows it under a heading that takes focus, announces the enrolment once, and says to give the id to the new member, whose app asks for it, and that it is not a secret. The list is read again, so it shows the new member with the roles the hub holds. A key that was enrolled already answers its member, whose roles the hub keeps: when the roles in the list differ from those sent, the app says so. The form is empty again.

The key and the roles live in the form's state, the staff id shown in the section's; both go when the section is left, and nothing of them reaches storage, the address or a cache. "Copy the staff id" puts the id on the clipboard only when the owner presses it.

## Changing a member's roles and revoking

Each current member's row offers "Change roles" and "Revoke", whose names for screen readers carry the member's staff id; a revoked member's row offers neither. The buttons sit under the row's line and wrap at 360 wide. One row's form is open at a time, and while it is, no row offers its actions, so an answer still out is never dropped by opening another.

"Change roles" shows the role list of the enrolment form (`src/staff/RoleChoice.tsx`), with the roles the list read last says the member holds ticked. "Save the roles" with nothing changed sends nothing and says so. Otherwise the question names the roles the member gains, with the sentence of each, the roles they lose, that they will hold none if so, and that the change holds from their next request on. Confirming sends `{"roles": [...]}`, every role the member holds afterwards, to `PUT /staff/members/{staff}/roles`.

"Revoke" asks first: who, by staff id; that every key of the member stops working with their next request; that their entries in the staff log and their decisions stay; and that it cannot be undone, since the hub never takes a revoked key again: the person forgets the device in their admin app, makes a new key, and an owner enrols it as a new member with a new staff id, which the owner tells them. Confirming sends `DELETE /staff/members/{staff}`.

On the owner's own row the question says one more thing: after revoking themselves this device can do nothing more, and after dropping their own owner role they cannot give it back. After such a change the app reads `GET /staff/me` again: the hub answers `not_staff` to a revoked member, which leads back to step 2, where the app says that the member or the key is revoked and that the way on is to forget this device and make a new key; and a member without `manage_staff` sees the Staff section closed, with its heading taking focus. If that read fails in any other way, the member stays signed in as they were, and the row says that the change holds but the app could not read their roles again; the hub checks every request anyway. The same read follows every refusal with `missing_permission` or `not_staff`, of a change, an enrolment or the list's read, so an owner who lost the role meanwhile no longer sees the forms.

While the answer is out the button says so and is off. After a lost answer (as for an enrolment) the form keeps the change, says it may already hold, and "Try again" sends the same request, which the hub answers the same way when nothing changed in between. `last_owner` says that the change would leave the platform without an owner. `member_revoked` (someone revoked the member meanwhile) and `not_found` close the form, read the list again and say so at the row. Every other refusal gets the sentence of any staff request, and the question stays.

Once the change stands the app announces it, reads the list again and puts focus on the member's row, which keeps its place across the read. What the form holds lives in its state and goes with it; nothing reaches storage, the address or a cache.

## Moderation

The queue lists the open cases of `GET /moderation/cases` in the hub's order, which the app does not change: cases with a report that says illegal first, then oldest first. Each row says when the case opened, how many reports it holds and whether one says illegal, and opens the case. The number of reports shows only here. "Show more" reads the next page; "Read the queue again" reads it from the start; nothing else reads it.

Every case read writes `case_read` to the staff log. One sentence above the rows says so, so it is read before the first case opens.

A case (`GET /moderation/cases/{case_id}`) shows its state, when it opened, each report in the order received with its category, ground, explanation, time and, for an illegal report, the name and email address, and a closed case's decision, read only. Then the reported post: the app reads it unsigned through `GET /posts/{post_id}`, as anyone reads a post, and verifies it as the case's author's with `readPost` of `@whitespace/crypto` and the hub's root key of the build. It shows the author's account id, the text blocks and each image, covered (below). A post the hub does not serve says it was deleted or withheld (the hub answers both alike; a removal decided in this case says withheld), and one that does not verify says so; the reports still show. Such a post shows no image either.

### Images of the reported post

Each image block of the verified post gets a frame in the ratio its author signed, in the post's order, covered by a plain tone of the surface, with the author's alt text beside it as text, since it is part of what was posted, or a sentence that they gave none. Nothing of an image is fetched before the moderator presses "Show image 2 of 3" below its frame: no bytes, no preview, no location. The press looks up the provider's entry in the hub's directory, verified with the viewer state that verified the post, and downloads the original with `downloadImage` of `@whitespace/crypto`, which hands out bytes only once their size and content id match the manifest the author signed. The app then reads the header as the signed type and refuses more pixels than the hub's scan accepts (`@whitespace/crypto/image-header`), and the browser decodes the bytes from an object address the page made (`@whitespace/crypto/web-decoder`), as the app people post with does. While it loads, and when it fails, the frame says so in a polite live region; only a provider that could not be reached offers "Try again". An image the hub names delisted (`delisted` of `GET /posts/{post_id}`) says so and has no button, and nothing of it is fetched. Each image opens by its own press; there is no "show all". The same button covers the image again and keeps focus.

The shown image carries the author's alt text as its name, marked as theirs. Its bytes live in the case screen's memory while the image shows: the object address is revoked when it is covered again, when a decision of this case delists the post's media, and when the case is left. Nothing goes to storage, and every read below is sent with `cache: "no-store"`.

| What | When | What it tells the hub |
| --- | --- | --- |
| The post, `GET /posts/{post_id}`, unsigned | the case opens | the post's id, from the moderator's address, at the time of the signed case read |
| The author's root key statement, unsigned | the case opens, once per author | the author's account id, likewise |
| The provider's entry, `GET /directory/providers/{provider_id}`, unsigned | the first "Show" of an image of that provider, once per visit | that an image of the post was opened |
| The original, `GET /v1/objects/{content_id}` at the provider, unsigned | each "Show" and "Try again" | which image was opened, and when |

The hub can tie each of these to the moderator's signed case read by time and address, as it already could for the post read. Today every storage provider is the hub itself, so all of them go to the hub's origin.

A known gap: the page connects to the hub's origin alone (`connect-src`), so an image whose provider lies on another origin is not fetched, and its frame says that this app cannot fetch it. Showing it would need that provider's origin in the policy, which the export writes before any post is known, or the hub fetching for the app, which would see every image a moderator opens.

### Deciding a case

An open case shows a form below the post: the outcome, no action or removal; for a removal the ground, against the law with the law named in one line, or against the guideline with a rule from the hub's closed set, the report categories; and for every outcome an explanation for the person who will read it. The form shows only the fields the choices take and sends only those members (`src/moderation/decision.ts`), since the hub refuses a member that does not belong. The limits of section 4 of [the moderation protocol](../../docs/protocol/moderation.md) live in that file, as neither the generated client nor `@whitespace/crypto` exports them; the hub's refusal stays the last word.

A removal against the law offers one more choice, off until the moderator turns it on: delisting the post's media. Beside it stand the two facts: it cannot be undone, and it takes the same pictures out of every other post that shows them, of any account. When the post has images the moderator has not seen in this visit of the case, the form says beside it how many. When such images or parts this version cannot show remain, or the post did not verify or could not be read, one sentence above the button names what was not seen; once every image showed, the image part goes. An image that failed to show counts as not seen.

The button asks a question first that repeats the decision in words and says that a case is decided once: this version cannot change or lift a decision. Confirming sends it, and the button says so while the answer is out. After a lost answer (none at all, one that is not the hub's, such as a gateway's timeout page, or a server error with no code the app knows, such as the hub's own timeout, which can come after the decision was recorded) the form keeps the body as sent, says the decision may already stand, and "Try again" sends the same body, which the hub answers with the first decision. A refusal with a pointer shows at its field and keeps what was typed. `case_closed` means another moderator decided first: the app says so and reads the case again, a second logged read, to show their decision. Every other refusal gets the sentence of any staff request.

Once the decision stands, the case shows it from the hub's answer, without a second read, announces it once and puts focus on its heading. A closed case's decision says whether it withheld the post; a removal of a post already gone says that nothing was withheld or delisted. The queue drops the row of a case the case screen finds closed, so the way back no longer lists it without reading the queue again. What the form holds lives in its state and goes with the screen: leaving the case drops a half filled form without asking.

What a case holds is other people's words and, for some reports, a name and an email address:

- **Shown as text.** React renders each string as a text node, never as markup, and makes no link of an address. Each stands under a label of the app's own, so it cannot pose as the app's words. Control characters and the bidirectional marks, embeddings, overrides and isolates show as `[U+XXXX]`, so none can turn the text or the words beside it around, and react-native-web gives each text element the direction `auto`, which isolates it. A word longer than the line wraps.
- **Kept nowhere.** The case, its post and the images shown live in the case screen's state, and what the moderator chooses and types in the decision form in the form's state; both go with the screen, and the form sends its text as text to the hub alone. The address holds the case id only, the page title stays the app's name, and nothing of a case goes into storage or a cache: the read of the author's root key, which the hub lets a cache keep and whose address names the author, is sent so that the browser's HTTP cache does not store it. The queue, which holds ids, times and counts, stays while the section is open, so the way back keeps its pages and puts focus on the row left.

The app reads `GET /staff/me` every time it opens, after a change of the owner's own row, and after a refusal that says the member's roles or keys changed. A key the hub no longer accepts, revoked or enrolled under another staff id, leads back to step 2 with the reason, and changed roles change the navigation at the next such read. When a read while signed in fails for any reason but `not_staff`, the member stays signed in.

## Run it

The app runs from its export, the files it ships, because its content security policy names the hub, and the export writes that in. Build it for a hub, then serve the folder:

```sh
EXPO_PUBLIC_HUB_URL=https://hub.example.org EXPO_PUBLIC_HUB_ROOT_KEY=<root key, base64url> pnpm export:web
pnpm serve
```

`export:web` runs `expo export` and then `scripts/policy.js`, which writes the hub's origin into the policy. A hub over `http:` is accepted only on `localhost`, `127.0.0.1` or `[::1]`. The app has no `expo start` script: the development server would serve the page with the placeholder unfilled, which a browser reads as no allowed connection.

The test hub takes a first owner from `WS_STAFF_FIRST_OWNER_KEY`; `packages/crypto/test/staff.hub.test.ts` shows how an owner's key enrols another.

Tests: `pnpm test` runs the logic with cases (the staff id's form, the sentence for each refusal, the roles of an enrolment and their sentences, a staff key's form, the body of an enrolment, its question, what each answer to it means, roles that differ, the roles a change gains and loses and its question, the question of a revocation, what each answer to a change means, which refusals and which changes read who the member is again, which failures of that read end the sign-in, the names of a row's actions, the navigation from permissions, what a queue row says, the sentence for each state of a reported post, how hostile text shows, the body of a decision for each choice, the question, the sentence for each refusal of a decision, what the moderator has not seen by images opened, the frame for each answer of an image's download and which images count as delisted). `pnpm test:e2e` makes a first owner's key, starts a test hub with it, exports and serves the app on its own origin, and walks the whole path in Chromium. It needs what the browser suite of the app people post with needs ([apps/mobile/e2e/README.md](../mobile/e2e/README.md)), whose harness it imports: the gate that refuses every origin but the app's and the hub's, the checks for the keyboard and axe, and the screenshots, which land in `apps/mobile/e2e/output/screens/setup`.

## Where the key lives

The stored form of the staff key and the staff id live in the IndexedDB database `whitespace-admin` of the app's origin, in software. No browser offers a store for ML-DSA keys that keeps the key in, so the key is only as safe as the browser and as the TLS that serves the app's code: any script that runs on this origin, or code served in the app's place, can read the key and sign as the member until an owner revokes it. The policy below keeps out scripts of others; it cannot help against code served in the app's place. The secret never shows on a screen and is in no URL, log, error or announcement. Clearing the site's data in the browser removes the key as "Forget this device" does. Revoke it as well.

## Content security policy

The page carries the policy in a `meta` element (`public/index.html`), so it travels with the files:

```text
default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=' 'sha256-Rpmxwltlfme8WzVMuwiKY7VgrlVoM5dc8GMiTqaLo3M='; font-src 'self'; img-src blob:; connect-src <the hub's origin>; base-uri 'none'; form-action 'none'
```

- `wasm-unsafe-eval` lets the page compile the client core's WebAssembly. It allows no JavaScript `eval`.
- The two hashes each allow one exact inline style element. The first is the empty one that react-native-web and expo-font create before they add rules through the CSS object model; the second is the fixed sheet `expo-image` writes when it loads, which the design system imports. A new version of either library can change its text, and then the browser test fails on the violation.
- `img-src blob:` allows only images from object addresses the page made itself, which it does for verified bytes alone. No image of another origin, not even the hub's, and no `data:` image, so the placeholder blur of the design system cannot draw here.
- No script or style of another origin, no `unsafe-inline`, and connections only to the hub.

A `meta` element cannot carry `frame-ancestors`, `report-uri` or `report-to`, and `sandbox` does not work there either. The server that serves the app must send the policy as a header with `frame-ancestors 'none'` added, so no other site can frame the app. Serving it is a later change. Trusted Types (`require-trusted-types-for 'script'`) does not fit yet: Metro's loader sets the `src` of the scripts it adds, which needs a policy in the bundle.

The browser test fails on any violation the page reports.

## Decisions

- **The same stack as the app people post with.** Expo's web export with expo-router, `packages/ui`, `packages/i18n` and `packages/crypto`, for the web only. Rejected: a second interface stack, such as Vite with plain React DOM, which would need components, tests and accessibility work of its own. The owner may decide otherwise.
- **The hub on its own origin.** The page calls the hub's address, which the policy names, as a deployment on two origins would. Rejected: forwarding the hub's routes through the admin app's origin, which would make `connect-src 'self'` but puts a proxy in front of every staff request.
- **The messages in `packages/i18n`, apart.** `packages/i18n/messages/admin` holds them, and `@whitespace/i18n/admin` loads them, so the app people post with does not ship them. The two string tests of `apps/mobile` cover this app too. Rejected: copies of the two tests here, which would drift.
- **A key made on request, not on opening.** The app makes a key when the member asks, so opening the page leaves nothing behind. Rejected: a key made on the first visit, which every visitor would leave in the browser.
- **The staff id kept after a refusal at opening.** A refusal can be a passing one (no answer, the clock), so the id stays and fills the field again. Rejected: dropping it, which would make the member ask the owner again.
- **The sentence about the staff log once, above the queue.** It stands where every way to a case passes. Rejected: a question before each case opens, which a moderator would learn to click through, and the sentence on every row, which would be read past.
- **The post read unsigned.** `GET /posts/{post_id}`, the author's root key statement, the provider's entry and the image's bytes are public, so the app sends them unsigned, as anyone would; the staff log already records which case the member read. These are the only unsigned requests the app sends. Rejected: signing them with the staff key, which tells the hub nothing it needs.
- **Hidden characters shown, not removed.** A moderator sees that a text holds an override or a control character, which can matter to the decision. Rejected: removing them, which would show a text other than the one reported.
- **A decision on less than the whole post is allowed.** The form says what the moderator has not seen and still lets them decide, since they may have seen the post elsewhere. Rejected: requiring every image opened before a decision, which would make a moderator look at material the text already decides.
- **Images covered until pressed, one by one.** A moderator chooses what to look at, after the text, as "Care for moderators" in the plan asks. Rejected: fetching every image when the case opens and blurring it on screen, which loads material the moderator may not need to see and costs bytes for every case opened.
- **A plain tone on the cover.** The cover shows the surface's own tone, not the hub's blurhash or dominant colour. Those hints are unsigned, come from the hub, and a blur of a violent picture still shows its colours. Rejected: the blurhash, as the feed of the app people post with draws it.
- **The queue drops a closed case's row.** It knows the hub lists open cases only. Rejected: reading the queue again on the way back, which would lose the pages read and the focus on the row left.
- **The fields stay as sent after a lost answer.** The hub gives the first decision back only for the same body. Rejected: letting the moderator change the form and send another body, which the hub would refuse with `case_closed` if the first one stood.
- **The rule and the other choices as pressed pill buttons.** `PillButton` with `active`, as the composer's photo frames, so no component is added. Rejected: a radio group component in `packages/ui`, which one form does not need yet.
- **An enrolment needs a role.** The hub takes one with none, but such a member could do nothing until an owner gave them a role, so the key would be enrolled for nothing. Rejected: allowing it, as the hub does.
- **A change may leave a member with no role.** Such a member can sign in and do nothing, and an owner can give roles back without a new key and a new staff id, which a revocation cannot. The question says so. Rejected: refusing it as the enrolment does, which would leave revoking as the only way to take everything from a member.
- **The owner's own change reads `GET /staff/me` again.** The hub's answer is the one place that says what this device may do. Rejected: signing the device out of its sections after any change of the own row, which would also close them after a change that kept the owner role.
- **A failed read of `GET /staff/me` while signed in keeps the member signed in, unless it is `not_staff`.** The hub checks every request, so the next one is refused or allowed by it. Rejected: going back to step 2 on any failure, which would throw an owner out of their sections, and drop what they typed, on a dropped connection.
- **Focus on the member's row after a change.** The row shows the result and stays where it was. Rejected: the section's heading, which would send a keyboard user back past every row.
- **No way out of a lost answer but "Try again".** As for an enrolment: the change may hold, and leaving the section drops the form. Rejected: a cancel there, which would leave the list showing what the hub may no longer hold.
- **The list read again after an enrolment.** The answer holds only the staff id, and the roles the hub holds are what tells a key enrolled earlier with other roles. Rejected: adding the answer to the list read before, which would show the roles sent, not those the hub holds.
- **The staff key's form checked by length and tag.** `@whitespace/crypto` exports no reader of a staff key's text, and a form check is enough to keep a wrong paste from the hub. Rejected: a parser of the key in that package, which would be a second copy of the hub's rules for one field.
- **One column.** The screens use `Screen` of the design system, a centred column of readable width that also works at 360 wide. Rejected for now: a layout of its own for wide windows, a new component that one section does not need.

## Not here

Each is a later change: revoking a single key; names for members; the staff log's view; a question before leaving a half filled decision; a notification to the author or the reporter; complaints and lifting a decision; templates for explanations; a second moderator's confirmation; decisions on comments, profiles and stories; a reported post's video, zoom or a full-screen view of an image, images at providers on other origins, its author's profile and other posts; reporting an image to an authority; reports of comments, profiles and stories; filters, search and sorting of the queue, live updates and assigning cases; infrastructure and costs; a second device key for the same member and key rotation; an invitation flow; a session that locks after a time; a store for ML-DSA keys in hardware; deploying the app and the headers of its server; `ws-ops`.
