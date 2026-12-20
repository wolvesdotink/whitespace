# The admin app

The web app the people who run the platform (staff) work in, for desks, on an origin of its own. It is the first cut of "Administration and moderation" in [docs/PLAN.md](../../docs/PLAN.md), and today it holds one path and one section to work in:

1. **A key on this device.** On a device without a staff key, the app offers to make one (`generateStaffKey` of `@whitespace/crypto`), keeps it, and shows its public text to copy and give to an owner, who enrols it and gives back a staff id.
2. **The staff id.** The member types it in. The app refuses anything but 32 lowercase hex digits before it sends a request, then reads `GET /staff/me` signed with the key. If the hub accepts, the app keeps the staff id and shows the member's roles. If the hub refuses, it says why in plain words, as far as the hub's code tells, and stays on this step.
3. **What the roles allow.** The navigation holds the overview and each section the member's permissions allow, computed from the answer of `GET /staff/me` and nothing else. Two sections exist: **Staff**, for `manage_staff`, the list of members with their roles and whether each is revoked (`GET /staff/members`), read only; and **Moderation**, for `moderate`, below. A member without that permission sees no link to it, and its address opened by hand says that their roles do not include it, with no request sent. The navigation is a convenience, not a guard: the hub checks the permission of every request.
4. **Forget this device.** After a question, the app removes the key and the staff id from the browser's storage and says that an owner should also revoke the key.

## Moderation

The queue lists the open cases of `GET /moderation/cases` in the hub's order, which the app does not change: cases with a report that says illegal first, then oldest first. Each row says when the case opened, how many reports it holds and whether one says illegal, and opens the case. The number of reports shows only here. "Show more" reads the next page; "Read the queue again" reads it from the start; nothing else reads it.

Every case read writes `case_read` to the staff log. One sentence above the rows says so, so it is read before the first case opens.

A case (`GET /moderation/cases/{case_id}`) shows its state, when it opened, each report in the order received with its category, ground, explanation, time and, for an illegal report, the name and email address, and a closed case's decision, read only. Then the reported post: the app reads it unsigned through `GET /posts/{post_id}`, as anyone reads a post, and verifies it as the case's author's with `readPost` of `@whitespace/crypto` and the hub's root key of the build. It shows the author's account id and the text blocks. A post with images says how many and that this version shows none: no image is fetched, and the policy's `img-src 'none'` stays. A post the hub does not serve says it was deleted or withheld (the hub answers both alike; a removal decided in this case says withheld), and one that does not verify says so; the reports still show.

What a case holds is other people's words and, for some reports, a name and an email address:

- **Shown as text.** React renders each string as a text node, never as markup, and makes no link of an address. Each stands under a label of the app's own, so it cannot pose as the app's words. Control characters and the bidirectional marks, embeddings, overrides and isolates show as `[U+XXXX]`, so none can turn the text or the words beside it around, and react-native-web gives each text element the direction `auto`, which isolates it. A word longer than the line wraps.
- **Kept nowhere.** The case and its post live in the case screen's state and go with it. The address holds the case id only, the page title stays the app's name, and nothing of a case goes into storage or a cache: the read of the author's root key, which the hub lets a cache keep and whose address names the author, is sent so that the browser's HTTP cache does not store it. The queue, which holds ids, times and counts, stays while the section is open, so the way back keeps its pages and puts focus on the row left.

The app reads `GET /staff/me` every time it opens. A key the hub no longer accepts, revoked or enrolled under another staff id, leads back to step 2 with the reason, and changed roles change the navigation at the next open.

## Run it

The app runs from its export, the files it ships, because its content security policy names the hub, and the export writes that in. Build it for a hub, then serve the folder:

```sh
EXPO_PUBLIC_HUB_URL=https://hub.example.org EXPO_PUBLIC_HUB_ROOT_KEY=<root key, base64url> pnpm export:web
pnpm serve
```

`export:web` runs `expo export` and then `scripts/policy.js`, which writes the hub's origin into the policy. A hub over `http:` is accepted only on `localhost`, `127.0.0.1` or `[::1]`. The app has no `expo start` script: the development server would serve the page with the placeholder unfilled, which a browser reads as no allowed connection.

The test hub takes a first owner from `WS_STAFF_FIRST_OWNER_KEY`; `packages/crypto/test/staff.hub.test.ts` shows how an owner's key enrols another.

Tests: `pnpm test` runs the logic with cases (the staff id's form, the sentence for each refusal, the navigation from permissions, what a queue row says, the sentence for each state of a reported post, how hostile text shows). `pnpm test:e2e` makes a first owner's key, starts a test hub with it, exports and serves the app on its own origin, and walks the whole path in Chromium. It needs what the browser suite of the app people post with needs ([apps/mobile/e2e/README.md](../mobile/e2e/README.md)), whose harness it imports: the gate that refuses every origin but the app's and the hub's, the checks for the keyboard and axe, and the screenshots, which land in `apps/mobile/e2e/output/screens/setup`.

## Where the key lives

The stored form of the staff key and the staff id live in the IndexedDB database `whitespace-admin` of the app's origin, in software. No browser offers a store for ML-DSA keys that keeps the key in, so the key is only as safe as the browser and as the TLS that serves the app's code: any script that runs on this origin, or code served in the app's place, can read the key and sign as the member until an owner revokes it. The policy below keeps out scripts of others; it cannot help against code served in the app's place. The secret never shows on a screen and is in no URL, log, error or announcement. Clearing the site's data in the browser removes the key as "Forget this device" does. Revoke it as well.

## Content security policy

The page carries the policy in a `meta` element (`public/index.html`), so it travels with the files:

```text
default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=' 'sha256-Rpmxwltlfme8WzVMuwiKY7VgrlVoM5dc8GMiTqaLo3M='; font-src 'self'; img-src 'none'; connect-src <the hub's origin>; base-uri 'none'; form-action 'none'
```

- `wasm-unsafe-eval` lets the page compile the client core's WebAssembly. It allows no JavaScript `eval`.
- The two hashes each allow one exact inline style element. The first is the empty one that react-native-web and expo-font create before they add rules through the CSS object model; the second is the fixed sheet `expo-image` writes when it loads, which the design system imports. A new version of either library can change its text, and then the browser test fails on the violation.
- No script or style of another origin, no `unsafe-inline`, no images, and connections only to the hub.

A `meta` element cannot carry `frame-ancestors`, `report-uri` or `report-to`, and `sandbox` does not work there either. The server that serves the app must send the policy as a header with `frame-ancestors 'none'` added, so no other site can frame the app. Serving it is a later change. Trusted Types (`require-trusted-types-for 'script'`) does not fit yet: Metro's loader sets the `src` of the scripts it adds, which needs a policy in the bundle.

The browser test fails on any violation the page reports.

## Decisions

- **The same stack as the app people post with.** Expo's web export with expo-router, `packages/ui`, `packages/i18n` and `packages/crypto`, for the web only. Rejected: a second interface stack, such as Vite with plain React DOM, which would need components, tests and accessibility work of its own. The owner may decide otherwise.
- **The hub on its own origin.** The page calls the hub's address, which the policy names, as a deployment on two origins would. Rejected: forwarding the hub's routes through the admin app's origin, which would make `connect-src 'self'` but puts a proxy in front of every staff request.
- **The messages in `packages/i18n`, apart.** `packages/i18n/messages/admin` holds them, and `@whitespace/i18n/admin` loads them, so the app people post with does not ship them. The two string tests of `apps/mobile` cover this app too. Rejected: copies of the two tests here, which would drift.
- **A key made on request, not on opening.** The app makes a key when the member asks, so opening the page leaves nothing behind. Rejected: a key made on the first visit, which every visitor would leave in the browser.
- **The staff id kept after a refusal at opening.** A refusal can be a passing one (no answer, the clock), so the id stays and fills the field again. Rejected: dropping it, which would make the member ask the owner again.
- **The sentence about the staff log once, above the queue.** It stands where every way to a case passes. Rejected: a question before each case opens, which a moderator would learn to click through, and the sentence on every row, which would be read past.
- **The post read unsigned.** `GET /posts/{post_id}` and the author's root key statement are public, so the app sends them unsigned, as anyone would; the staff log already records which case the member read. These are the only unsigned requests the app sends. Rejected: signing them with the staff key, which tells the hub nothing it needs.
- **Hidden characters shown, not removed.** A moderator sees that a text holds an override or a control character, which can matter to the decision. Rejected: removing them, which would show a text other than the one reported.
- **One column.** The screens use `Screen` of the design system, a centred column of readable width that also works at 360 wide. Rejected for now: a layout of its own for wide windows, a new component that one section does not need.

## Not here

Each is a later change: enrolling staff, setting roles and revoking from the app; the staff log's view; deciding a case; a reported post's images and video, its author's profile and other posts; reports of comments, profiles and stories; filters, search and sorting of the queue, live updates and assigning cases; infrastructure and costs; a second device key for the same member and key rotation; an invitation flow; a session that locks after a time; a store for ML-DSA keys in hardware; deploying the app and the headers of its server; `ws-ops`.
