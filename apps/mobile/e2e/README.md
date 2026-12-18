# The browser suite

These tests run the exported web build of the app in a real browser, against a real test hub. They prove what the Jest tests cannot: that the exported bundle loads, that the client core's chunk arrives and its WebAssembly compiles, that real IndexedDB keeps the account across a reload, that two real tabs follow each other over the `BroadcastChannel`, that the app works with the hub on another origin, that Tab reaches every enabled control of each screen the suite opens and focus shows on each, and how the screens look at a phone's width.

Use it to prove a change in the running app, not only in a test of its parts.

## What you need

- Rust, to build and run the test hub (`bins/ws-api/examples/test_hub.rs`).
- Postgres, with `DATABASE_URL` set, as the root README says under "Build and test". The test hub creates a database of its own there and drops it when it stops.
- The browser, once per Playwright version, from `apps/mobile`:

  ```sh
  pnpm exec playwright install chromium-headless-shell
  ```

  On Linux the browser needs some system libraries. `pnpm exec playwright install-deps chromium-headless-shell` installs them with `sudo`. To keep the browser inside a folder of your choice, set `PLAYWRIGHT_BROWSERS_PATH` for both the install and the run.

## Run it

From `apps/mobile`, one command builds the test hub if needed, starts it, builds the export for it, serves it, runs every spec in Chromium and stops everything again:

```sh
pnpm test:e2e
```

From the repository root: `pnpm --filter @whitespace/mobile test:e2e`.

No one has timed it on an idle machine yet. On a 16-core machine busy with other work (a load of 35 to 58), a whole run took 103 to 115 seconds once the hub was built, and 88 seconds with `--workers 8`; the `client-e2e` job of CI shows its time there. Pass Playwright's own options after the command:

```sh
pnpm test:e2e specs/edit-profile.e2e.ts      # one file
pnpm test:e2e -g "taken handle"              # tests whose title matches
pnpm test:e2e --project phone                # only the 360 by 780 viewport
pnpm test:e2e --headed --workers 1           # watch it in a window
pnpm test:e2e --repeat-each 5                # look for a test that passes only sometimes
```

A run leaves no process behind, also when a test fails or you press Ctrl-C: the hub and the server stop in the global teardown, and if the runner dies without one, the hub sees its stdin close, stops and drops its database.

One run at a time per checkout: a run takes a lock in `e2e/output/run.lock` and deletes the last run's builds and screenshots. A second run in the same checkout stops while Playwright reads `playwright.config.ts`, before Playwright empties `results/`, and names the process that holds the lock, so the first run keeps its traces and its report. That holds for every command that reads the configuration, `--list` included; the processes Playwright starts for the run (its workers, and the process that loads the tests in UI mode and for an editor's test panel) pass; a process that a test starts does not. A lock whose process is gone is taken over, and so is one whose process id now names another process: on Linux the lock keeps the owner's start time from `/proc` and compares it. Elsewhere a running process with that id counts as the owner. A lock folder that has held no process id for 5 seconds lost its owner before it wrote one, and is taken over too. The process that took the lock keeps it until it exits: a run from the terminal frees it after Playwright wrote the report, and UI mode or an editor's test server keeps it while it runs, through as many runs and global setups as it is asked for, so a run from the terminal in the same checkout stops meanwhile. Two runs that find the same stale lock at the same moment can both take it: the lock guards against a second run by mistake, not against a race (see Decisions). To run two suites at once, use two checkouts.

## What it writes

Everything goes to `apps/mobile/e2e/output/`, which git ignores. A new run deletes the screenshots and builds of the last one.

- `screens/<project>/<spec>/<test>/NN-<screen>-light.png` and `-dark.png`: every screen a spec reached, in both schemes, as the viewport shows it. Where the screen holds more than the viewport, `-light-full.png` and `-dark-full.png` show all of it, taken with the viewport made tall enough that nothing scrolls. Chromium's emulated screen grows with the viewport, and a photo in a post takes its height from the screen, so the viewport grows again by what is still hidden, up to four times. CI uploads this folder as the artifact `web-e2e`.
- `results/`: for a failed test, its trace (`trace.zip`, open it with `pnpm exec playwright show-trace <path>`), a screenshot and the page's state. CI uploads it too.
- `report/`: the HTML report. Open it with `pnpm exec playwright show-report e2e/output/report`.
- `builds/`: the exported web builds, one per hub root key and hub address.

To clean up by hand: `rm -rf apps/mobile/e2e/output`. If a run was killed with SIGKILL and a test hub database stayed, drop it with `cargo run -p ws-api --example test_hub -- --drop <name> <owner>`, as `test_hub.rs` describes. The owner token is the database's comment:

```sh
psql "$DATABASE_URL" -c "SELECT datname, shobj_description(oid, 'pg_database') FROM pg_database WHERE datname LIKE 'ws_test_hub_%'"
```

## How it works

- `global-setup.ts` takes the run lock and starts one stack for the whole run: a test hub (through `startHub` of `@whitespace/crypto/test-hub`), the export built with `EXPO_PUBLIC_HUB_URL=/` and that hub's root key, and a server on a free port of 127.0.0.1 that serves the export and forwards the hub's routes by the rules of `../hubProxy.js`, the same code the dev server uses. App and hub share one origin, so the page calls its own origin and the browser sends no preflight.
- A stack has two shapes. The one above, with the hub on the app's origin, is the default. With `test.use({ hubOrigin: "other" })` a file gets a stack of its own in the other shape: the export built with `EXPO_PUBLIC_HUB_URL` naming the hub's own address, `http://127.0.0.1:<hub port>`, served by a server that forwards nothing, so every hub request crosses origins with the hub's CORS answers. `cross-origin.e2e.ts` uses it.
- `playwright.config.ts` has two projects: `phone` (360 by 780, touch) runs every spec, `desktop` (1280 by 800) runs the tests tagged `@desktop`.
- `fixtures.ts` gives every spec its `test` and its guard. Every browser profile of a test, its own and those from `newContext()`, sends through the gate (`harness/gate.ts`): an HTTP proxy on 127.0.0.1 that Chromium uses for every address, loopback included. The gate forwards requests, each on a connection of its own, and tunnels (`CONNECT`, which a WebSocket and Playwright's `page.request` use) to the app's and the hub's origins and refuses and records everything else: a request or a tunnel to any other origin, and every upgrade sent as a plain request. Two launch flags in `playwright.config.ts` cover what a proxy cannot see: WebRTC may send no UDP, and Chromium resolves no host name but 127.0.0.1. After the test the guard closes every page, so nothing can send later, and the test fails on a refused request, on a script error that reached a page, and on a `console.error`. Chromium's own log line for a failed request or a 4xx or 5xx answer is allowed for three kinds of request only: a hub request on the app's or the hub's origin, such as the hub's 404 for `GET /profiles/me` before a profile exists, the 429 of the provider the hub runs under `/hosted-storage/` for an upload while another upload of the account runs, and a request the gate refused, which the guard reports itself. For any other, such as a file of the app that is missing, the test fails. The gate is a proxy, not a Playwright route, so the hub's own answers to preflights reach the page in the file with the hub on another origin.
- `harness/` starts and stops the parts. `support/` holds the helpers specs use. `specs/` holds the specs.

## Write a spec

A spec is a file `specs/<name>.e2e.ts`. Import `test` and `expect` from `../fixtures`, never from `@playwright/test`, so the checks and fixtures apply.

```ts
import { expect, test } from "../fixtures";
import { openProfile, secondAccount, signedInAccount } from "../support/app";
import { text } from "../support/messages";

test("what a person sees, in one sentence @desktop", async ({ page, newContext, shoot }) => {
  const other = await secondAccount(newContext); // someone else on the hub
  const own = await signedInAccount(page); // onboarding done, on the home tab
  await openProfile(page);
  await shoot(page, "profile"); // light and dark into output/screens
  await expect(page.getByText(text("ownProfile.edit"))).toBeVisible();
});
```

The helpers, each small and waiting for what a person would see next:

- `support/app.ts`: `openApp`, `appReady` (launch screen, opening and cover gone, nothing `inert`; on failure it adds `#root`'s child count and `performance.now()`, or that the page did not answer within 2 seconds), `expectWelcome`, `createAccount`, `confirmRecovery`, `chooseProfile`, `signedInAccount` (all of onboarding), `secondAccount` (an account in a browser profile of its own), `openProfile`, `expectProfileHeader`, `openEditProfile`, `openAccount`, `signOut`, `newProfile`, `uniqueHandle`.
- `support/messages.ts`: `text(id, values, locale)`, the app's own sentence for a message id. Find elements by these, never by a sentence typed into the spec.
- `support/storage.ts`: `stored(page)`, the keys in IndexedDB and the onboarding entry in local storage.
- `support/hub.ts`: `hubDown(page)` makes the hub unreachable for one page and returns a function that brings it back; `holdCore(page, stack.coreChunk)` holds back the client core and says whether the page asked for it, until you release it.
- `support/app.ts` also has `hubSignOut(page)`: start it before the action that signs out and await it after; it returns the request and the hub's answer and fails unless the answer is 2xx. `signOut` uses it.
- `support/checks.ts`: `expectAccessible(page, screen)` runs axe; `expectNoHorizontalOverflow(page, screen)` compares `scrollWidth` with `clientWidth` of the page and every vertical scroller.
- `support/scheme.ts`: `showScheme(page, scheme)` switches `prefers-color-scheme` and waits until no panel keeps the other scheme's colour. `shoot` and the axe spec use it, since the app redraws after the switch, not with it.
- `support/keyboard.ts`: `walkScreen(page, screen)` presses Tab until focus comes back to the first stop, fails if Chromium's accessibility tree reports an enabled control that Tab never reached, also one that cannot take focus at all (the tabs of a tab list count as one, since the arrow keys move within it), and checks at every stop that focus shows: focused, the element has a drawn outline (a style other than `none`, a width above 0, a colour that is not transparent) or a box shadow that it does not have unfocused. A change of border or background alone does not count. `tabTo(page, /label/)` presses Tab until focus reaches a control, with the same check at every stop.
- Fixtures: `shoot(page, name)`, `newContext()` for another browser profile, `requests` (every URL the test's pages asked for), `stack` (the app's URL, the hub's URL, the core chunk's path and the hub root key), `gate` (the proxy every browser profile of the test sends through), `guard` (`settle()` closes the pages and returns what the guard found, with what the gate refused; `guard.e2e.ts` uses it to probe the guard).

A hub with other settings, such as a rate limit, is one line at the top of a file. The file then gets a hub, an export and a server of its own:

```ts
test.use({ hubEnv: { WS_API_RATE_LIMIT_PROFILE_WRITE: "account=1/600" } });
```

Rules:

- No fixed sleeps. Wait for what you expect with `expect(...).toBeVisible()` and the like. Where time matters, control it with `page.clock`, as `slow-core.e2e.ts` does. The rule `test-clock` of `pnpm check` reads this folder; a place that must read the clock or wait a bounded time (the lock's age, the proof in `guard.e2e.ts` that a closed page sends nothing) carries a `check-allow(test-clock)` marker with its reason.
- Make data unique: `newProfile()` and `uniqueHandle()` pick a fresh handle, since every spec of a run shares one hub.
- Call `shoot` and `walkScreen` on every screen the spec reaches.
- Where a spec shows a defect in the app, do not bend the spec that tests the promise, and do not use `test.fail`: it counts any failure as expected, so a request to another origin or a script error in that test would pass. Write a test that asserts today's behaviour directly, such as `await expect(field).toHaveAttribute("autocomplete", "off")` for a wrong attribute, with a comment that names the entry in the app README's Known gaps. When the app is fixed, that test fails; then turn it into the test of the promise.

For the feed screens, `support/app.ts` has `openComposer`, `writePost`, `openAccountPage`, `follow`, `unfollow`, `openFeed` and `deleteNewestPost`; use `secondAccount` for the other person. `support/hub.ts` reads an account's posts from the hub (`hubAccountOf`, `hubPostIds`), loses or holds the answer to a post (`loseAnswers`, `holdPublications`) and records the page's hub requests (`recordHubRequests`). `support/live.ts` reads a live region from Chromium's accessibility tree (`expectAnnounced`), as a screen reader would find it.

## Feature map

| Feature | Spec | Proof |
|---|---|---|
| The shell paints, the cover lifts, the welcome screen shows | `first-visit` | The welcome heading and an enabled "Create an account", once the launch screen, the opening and the cover are gone; the client core chunk was requested on its own |
| No request leaves the app's origin | every spec (`fixtures.ts`, `harness/gate.ts`), probed by `guard` | Each browser profile of the test reaches the network only through the gate, which refuses and records every request and tunnel to another origin than the app's and the hub's, from every page and worker; the guard closes the pages before it reports. `guard.e2e.ts` proves that `fetch`, `sendBeacon`, `<link rel=prefetch>`, an image, a worker's `fetch`, a WebSocket, a worker's WebSocket, a second page and a second profile are refused, reach nothing and are reported, that WebRTC sends no packet to a STUN server, and that a request timed for after the test is neither sent nor reported. Not probed: a DNS prefetch, since only a DNS server would see the lookup (Chromium resolves no name but 127.0.0.1, so it asks none); a preconnect, since Chromium as Playwright starts it opened no connection for one, with or without the gate, so a probe could not fail (were it to open one, the gate's address is the only one it could reach) |
| No script error, no console error | every spec (`fixtures.ts`), probed by `guard` | No `weberror` and no `console.error` but Chromium's log of a failed hub request, of the provider's 429 for an upload, or of a request the gate refused; `guard.e2e.ts` proves that a missing file of the app fails a test, and `media.e2e.ts` that a provider's 404 and another failed status of an upload do |
| Account creation, the recovery screen and its tick, a handle and a name | `account` | "Continue" is off until the box is ticked; the tabs open; the profile tab shows the name and `@handle` |
| The account survives a reload in real IndexedDB | `account` | IndexedDB holds `whitespace/secrets/account`, the onboarding step is `done`, and after a reload the tabs and the profile show again |
| Editing the profile, with the hub's refusal at the field | `edit-profile` | A handle a second account holds gets "Someone else has this handle" under the field, the field is `aria-invalid` and points at the error; then name and bio save and show, also after a reload |
| Signing out | `sign-out` | The question takes the button's place; the hub answers the sign-out with 201 and a `sign_out` receipt; the signed-out screen shows, also after a reload, and the root key stays in IndexedDB; the same statement sent again gets 200 and the same receipt, the hub's answer for a key it already revoked. `two-tabs`, `keyboard` and `accessibility` check the hub's 2xx too |
| A hub on another origin | `cross-origin` | With the export built for the hub's own address and nothing forwarded: creation through to the tabs, the taken handle's sentence (so the problem body is readable across origins), an edit, a reload and signing out. Chromium's network events show a preflight answered 204 by the hub (with `Access-Control-Max-Age: 7200` and no `Access-Control-Allow-Credentials`) for the address and method of every request that needed one, and `Access-Control-Allow-Origin: *` on every answer. The guard allows exactly the app's and the hub's origins |
| Exporting and deleting the account | `account-data` | The export downloads one file named `whitespace-export-<account>-<date>.jsonl`, whose header names the account and which holds the account's post, the screen says the file's name and its record count and announces it, IndexedDB, local and session storage and the Cache API hold the same as before, and the download's address is revoked one minute after it was made, by the page's clock. The account and deletion screens have one `h1` and an `h2` for each part, and the deletion lists what goes and what stays as `ul` lists, one fact per item. The deletion's question takes focus, its button stays off until the handle is typed (in another case, with `@`), Enter in the field sends nothing and keeps the focus, the hub answers the unsigned `POST .../deletion` with 202 and gets it once, the end screen says that the person asked to delete the account and that Whitespace answered that it is deleted, a second tab follows, the root key stays in IndexedDB, and a reload shows the same. The account, export, deletion and question screens in German fit 360 wide, and the profile step offers the account screen. Tab and axe on the account, export, saved, deletion, question and deleted screens |
| Two tabs follow each other | `two-tabs` | A creation in one tab moves the other from the welcome screen to the recovery screen without a reload; a sign-out in one moves the other to the signed-out screen |
| A slow client core | `slow-core` | With the core held back and the browser's clock paused, moved only by `runFor`: the cover still shows 14.8 seconds after the end of the 100 ms step in which the page asked for the core, so a limit of 14 seconds fails, and is gone at 15; the profile tab says "Still loading" with "Try again", and the welcome screen shows once the core arrives |
| A hub that does not answer | `hub-down` | Creating says "Whitespace did not answer…" and works once the hub is back; the profile tab says it in the header and the timeline, keeps the gear, and "Try again" brings the header and the timeline back |
| The hub's rate limit | `rate-limit` | With one profile write per account every 10 minutes, the second save says "Try again in 10 minutes." |
| Keyboard only | `keyboard`, and `walkScreen` in `hub-down`, `slow-core`, `rate-limit`; the walk itself in `walk` | On welcome, recovery (before and after the tick), the profile step, home, profile, edit, account, its question and signed out, and on the hub-down, still-loading and rate-limited screens: Tab reaches every enabled control the accessibility tree reports until focus wraps, and every stop gains a drawn outline or a box shadow with focus. Space ticks the box; End moves in the tab bar; the confirm question takes focus, and "Cancel" gives it back to the button. `walk` proves on pages it builds that the walk fails on a control Tab cannot reach and on focus that shows only as a faint background or a transparent outline |
| Accessibility | `accessibility` | axe finds no serious or critical WCAG 2.2 A or AA violation on welcome, recovery, the profile step, home, profile, edit, account, its question and signed out, in light and dark; the handle field's `autocomplete` is the web's `username` |
| German and right-to-left text | `languages` | Onboarding in German and a profile with an Arabic name, with no horizontal overflow at 360 wide; the composer, a post on the profile tab, Explore, Messages, the empty feed and the followers list in German, with no horizontal overflow, and the German tab titles of home and the followers list; a long Arabic post shows as an excerpt with "Read more", opens in full with "Show less", and fits 360 wide |
| Each screen names the browser tab | `titles` | `document.title` is the screen's title on welcome, each tab, edit, account, both lists, an account page and the not-found page, also after going back; in German on welcome and the not-found page |
| Writing a post | `compose` | The post shows first on the profile tab, and the hub holds exactly the ids of the two posts the page sent, newest first. The room left shows from 499 characters left on, not at 500; past 5000 the field is `aria-invalid`, says how far over it is, and Post is off. After a lost answer the text locks, and "Send again" sends the same `PUT /posts/{id}` once more, with no other write and no read of a post by its id: the page sends exactly two such requests, and the hub holds that id alone. After a lost answer to a post that arrived, "Edit the post" sends one unsigned `GET /posts/{id}` and no write, finds it published and says so; after a request that never arrived, it sends the same one read, opens the text and says so, and the edited post goes out as one `PUT` with a new id, the only post on the hub. With the browser's clock paused and the hub holding the post, the button says "Posting…" 34.9 seconds after the send and offers "Send again" at 35. A post the hub takes while the person is on the Messages tab is announced, and the Messages tab stays selected |
| Deleting a post | `delete-post` | The question takes focus; "Cancel" gives it back to the post's delete button and keeps the post; "Delete" removes the post from the timeline and the hub, moves focus to the timeline's start and is announced; a reload shows it gone. While a deletion runs, focus stays on the question; when it fails, focus moves to "Try again", and Escape closes the menu with focus on "Post options" |
| Another account's page and following | `account-page` | Typing in Explore sends no request; opening the page sends exactly the unsigned reads of the profile, the posts and the root key and the signed read of whether the viewer follows the account, each once; no digit shows in the page's text or in any `aria-label`, `title`, `alt` or other name attribute on it, before and after the follow, once the handle, the name, the post and its date are taken out, and the date line holds a date alone; nor does a digit show in a byline of the feed; following is announced in the follow line, the feed shows the account's earlier post and, after a refresh, its new one first; unfollowing from the page empties the feed, and the page says Follow after a reload. A page opened by its address shows the account, an unknown handle says so, the own handle opens the profile tab, and Explore marks a malformed handle `aria-invalid`, after a click on "Open page" and after Enter in the field, and the address stays on Explore |
| The feed | `feed` | With two followed accounts and 21 posts: newest first across both authors, one feed read for the first page, "Show older posts" reads the next page with the cursor and shows the oldest post, and a refresh shows a new post first. A post its author deleted stays until the feed reads again and is gone after a refresh. Tab reaches a byline's link once, and Enter on it opens the author's page at the link's address without a page load; a tap on the initials opens the page too |
| The followers and following lists | `people` | The own numbers on the profile; Tab reaches "Who follows you" and Enter opens the list, a click opens "Who you follow", both without a page load; followers newest first, each row a link to the page; after each link the address is the link's `href`; the remove question takes focus, the removal is announced, and the removed follower's page shows Follow again; the following list drops an account unfollowed from its page at once and then says it is empty |
| Likes | `likes` | A reader who follows the author sees the post in the feed with a like toggle at least 44 by 44, `aria-pressed` false; a click makes it true and announces it, a second click makes it false and announces that. The page sends exactly one signed `GET /social/post-likes?post_ids=<id>`, then one signed `PUT` and one signed `DELETE` of `/social/post-likes/<id>`, and never a request for the author's list; no digit shows in the control or its name. The own post's card holds no way to the list until its menu opens; the menu then holds the link "Who likes this post" above "Delete post". Escape closes the menu from its link and puts focus on "Post options", and Enter opens it again. The author reaches the link with Tab from the menu's button and opens it with Enter, without a page load and at the link's `href`, and sees the reader with "1 person likes this post." and that only the author sees it; Back leads to the profile with the menu closed and focus on "Post options"; opened again by its address after the unlike, the list holds no one. After a reload the reader's feed shows the post not liked. In German at 360 wide: the toggle "Gefällt mir" on an account page, the profile with the post's menu open and the author's list, opened with a click without a page load, with one liker and, after the unlike, with none and no total line, with no horizontal overflow and no like control on the own post. Tab and axe on the feed with a liked post, on the profile with the post's menu open and on the author's list |
| The Messages tab and an unknown address | `screens` | The Messages tab says messages are not built yet; an address the app does not have says so, and its link leads home |
| Accessibility of the feed screens | `feed-accessibility` | axe finds no serious or critical violation in light and dark on an account page before and after a follow, the feed, Explore with an invalid handle, the composer empty, over the limit and with its language list, the profile with a post and its delete question, both lists and the remove question |
| The suite's server and run lock | `harness` | A path that is not valid percent-encoding gets 400, a missing `index.html` 500, a missing file with an extension 404, and the server keeps serving; a run lock names a running owner, is taken over when its process id names a process with another start time or when its owner never wrote one, a second run started in this checkout during the suite stops with the lock's message, and a process the run started passes that check; with the probe configuration in `harness/probe/`, which takes a lock of its own with the same code: a run from the terminal still holds its lock in its reporters' `onExit`, after the report, and frees it when it exits, and `playwright test-server`, spoken to over its WebSocket as an editor does while the suite's run lock is held, lists the tests, runs them twice, runs global setup a second time and keeps its lock until the editor disconnects and it exits; a request through the gate gets its answer from an origin that closes a connection once it has answered on it |
| A post's images on an account page and in the feed | `post-images` | An author in the test's process publishes, with `publishPost`, a post of one 4:5 image and a set of three (1:1, 16:9 without alt text, 3:4), generated in code. The reader finds the author through Explore, sees each image drawn from a decoded `blob:` address and named by its alt text, the image without alt text named as one, and moves through the set with the buttons, round from the first to the last, with "Image N of 3" beside them; then follows and sees the images in the feed. No content id is read twice from the provider across both screens. In the feed the post with one image has the like control in its header, above its image: a click makes it pressed and announces it, a second takes it back. Its byline is a link: Tab reaches it after the feed's own control and Enter opens the author's page without a page load, at the link's address. A second test starts a new account that follows nobody and publishes a post with an image as the account the app stored; after a new start the empty feed shows first, and then the profile draws the image of the own post, which has no like control and whose menu holds "Who likes this post" above "Delete post". Tab and axe on each screen in light and dark, on a phone and @desktop, with no horizontal overflow. The hub runs on its own origin, where its hosted provider answers, so the guard lets exactly the app's and the hub's origins through. A third test holds the provider's answers for a wide image and a 64 by 64 one back through `page.route` and changes the last byte of another: the first frame shows the hub's blur and no bytes, the second says the image was altered with no "Try again", axe passes, the screenshot shows both, and once the held answers go through the images draw, and the post below, the like control in the waiting post's header and the small image's frame sit exactly where they sat. The wide image fills its frame; the small one is drawn at 64 by 64, centred, on the hub's colour without the blur |
| Publishing and downloading images from a page, with the hub on another origin | `media` | The client's own `publishPost`, `abandonPost`, `directoryAddresses` and `downloadImage` run in the test's process and send every request through the page's `fetch`: grant, upload with its preflight and `Whitespace-Grant`, the `HEAD` after a lost upload answer, registration, post, the reads of a viewer, the download, an abandon (`GET /posts/{id}` 404, `DELETE` of the manifest), the abandon of a text post sent without an answer, which answers `in_flight` by the `Date` of the hub's 404, an upload the provider refuses with 429 while another upload of the account runs, and a grant refused with 429. None is blocked, each request that needs a preflight had one that allowed it, `Content-Type` and `Retry-After` reach the client where the hub or the provider sent them, and `Date` where the hub sent it (the wait of each 429 comes from its `Retry-After`), and no request carries the page host's cookie; the reads and the download carry no signature, and the download no referrer |

Not covered by any browser spec yet:

- a feed or a list loading its next page on scrolling alone, and "Show older posts" pressed the way a person does: Playwright's `click` scrolls the button into view, the list reads the next page on reaching its end first, and the test cannot tell which of the two loaded it (see Decisions). The feed spec presses the button where it is;
- the next page of the followers and following lists;
- a follow or unfollow the hub refuses, and its "Try again";
- a like the hub refuses or whose answer is lost, a like of a deleted post, and the next page of the author's list (the Jest tests cover each against the account API in memory);
- the refresh button of another account's page;
- the post language a person chooses reaching the hub;
- the "Checking" state of "Edit the post" while its read is under way;
- Escape on a question, such as the one before deleting a post: the app handles none.

`pnpm test:hub` covers following, a post on an account's page and in the feed, and unfollowing, through the screens in Jest as well.

### Today's defects, asserted

Each is a defect in the app, listed in the app README's Known gaps. A test asserts today's behaviour directly, so any other failure in it stays a failure and a fix of the defect makes it fail:

None today.

When a spec finds an axe violation the app cannot fix in the same change, the axe check of every screen skips exactly that element for that rule (`KNOWN_DEFECTS` in `support/checks.ts`), so the other screens stay checked meanwhile. Delete an entry when the test that asserts its defect starts to fail.

### What axe checks

`AXE_EXCLUSIONS` in `support/checks.ts` is empty: no rule is turned off. Only violations that axe rates serious or critical fail a test; moderate and minor ones are not checked.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which export the suite runs | One built for each hub, with that hub's root key, by `expo export` in the run. About 10 seconds with a cold Metro cache on 16 cores, 18 in CI | One build with a placeholder key that the server swaps for the hub's key: the bytes the browser runs would differ from what `expo export` wrote. A fixed key for the test hub: `test_hub.rs` makes its keys at start, and changing that was outside this change |
| Browsers | Chromium (the headless shell) only | WebKit: it needs system libraries (libevent, libavif, libmanette, gstreamer-libav) that only a system-wide install provides, so it could not run on the machine this suite was written on and would have gone into CI unchecked. Safari's storage rules matter to this app, so WebKit should follow once someone can run it; the CI job then adds `webkit` to the install and a project to the config |
| The desktop width | The tests tagged `@desktop` (first visit, account, account page, account data, edit profile, sign-out, keyboard, accessibility, compose, delete post, feed, people, likes, feed accessibility, post images) also run at 1280 by 800 | Every test twice: it doubles the time, and the hub, rate limit, slow core, two-tab and language tests do not depend on the width. `feed-accessibility` takes about 30 seconds and stays tagged: at 1280 wide the content is centred at its maximum width, which changes the spacing between targets that axe's `target-size` rule measures and what lies under the bottom bars for its contrast checks |
| A hub that is down | `hubDown(page)` aborts the page's hub requests as refused connections | Stopping the shared hub: tests run in parallel on it. A hub of its own per test: a slower start for the same answer from `fetch` |
| A hub with a rate limit | `test.use({ hubEnv })` starts a hub, an export and a server for that file | One hub with the limit for every spec: the limit would hit the other specs' writes |
| Where the forwarding lives | `forwardToHub` and `hubTarget` moved from `metro.config.js` into `hubProxy.js`, and both servers use them | A copy in the harness: two places to keep in step |
| Where CI runs it | In the `client-e2e` job, after the Jest hub tests, so it reuses the Rust cache, the Postgres service and the built test hub. The job's limit went from 20 to 30 minutes. The step has 10, and the suite's `globalTimeout` stops it at 8, so Playwright still writes its report | A job of its own: it would build the test hub again |
| The browser cache in CI | `actions/cache` keyed by the Playwright version from the lock file, so a new version downloads its own browser | No cache: a download on every run |
| Retries | None, locally and in CI | Retries hide a test that passes only sometimes |
| Known axe defects | Skipped by element, each asserted by a test of today's defect | Turning the rule off: it would hide the same defect on any other element |
| The output folder | `e2e/output/`, ignored by git | `e2e/.output/`: `actions/upload-artifact` leaves out hidden folders |
| The recovery checkbox and its keys | Fixed in `packages/ui` (`Checkbox.tsx`), web only: Space toggles once per press, also when held, and Enter does nothing, as for a native checkbox and as the ARIA practices ask. The handler runs in the capture phase, so react-native-web's press handling, which presses on Enter for every pressable and on Space only for buttons, never sees Enter. Nor does any other bubbling listener, such as a form's submit or a shortcut handler on the document. `checkbox.web.test.tsx` covers it | Toggling on keyup: a keyup after focus moved would toggle a box the person never pressed. Leaving Enter as it was: a person who presses Enter on a form expects no box to change |
| Two runs in one checkout | A run lock with a clear message | A build folder per run: the screenshots and the report would still collide, and so would CI's upload of them |
| Checking an announcement | `expectAnnounced` in `support/live.ts` reads the live region's node from Chromium's accessibility tree (`Accessibility.getFullAXTree`), with its `live` value and the text a screen reader would get | The region's `textContent`: it also holds text the accessibility tree ignores, and passes when `aria-live` is gone |
| Losing a post's answer | `loseAnswers` routes the `PUT` of a post: it sends the request on and drops the answer, or drops the request, then aborts the page's request as a reset connection | Stopping the hub: every spec shares it. A hub of its own per test: a slower start for the same answer the app sees |
| The 35 second limit | `page.clock` paused at the page's own time, moved by `runFor` while the hub holds the post; the pause point carries a `check-allow(test-clock)` marker, since the hub checks a signature's time against the system clock | `page.clock.install` with a fixed time: the hub would refuse every signed request as too old |
| "Show older posts" in the feed spec | Pressed through `element.click()` in the page, without scrolling to it | Playwright's `click`: it scrolls the button into view, the list's `onEndReached` reads the next page first, and the test could not tell which of the two loaded it |
| What a page view sends | The page's hub requests as a sorted list of method, path and whether signed, compared exactly, so each request must come exactly once | Counting requests: a new request of the same count, such as a lookup while typing, would pass. A set: a request sent twice would pass |
| When the run lock is freed | When the process that took it exits (`holdUntilExit` in `harness/lock.ts`), so after the HTML report is written. In UI mode and in an editor's test server that is when they end, not after each run | In global teardown: Playwright writes the report about 60 ms later, so a second run could empty the folder the report goes to. In a reporter's `onExit`: UI mode and the test server use their own reporters, so the lock would stay taken after they end |
| Speaking to the test server in `harness.e2e.ts` | JSON over the WebSocket `playwright test-server` prints, the protocol editors such as the VS Code extension speak to every version they support | `TestServerConnection` from `playwright/lib/runner`: the package exports that path, but it is bundled internal code with no types and no documentation, and can change in any release |
| Two runs taking the same stale lock at once | Left open, and said so | A takeover that renames the stale folder away before it makes a new one: the file system offers no compare-and-swap, so a slow taker can still rename the folder the fast one just made, and making that safe needs a lock around the takeover, which can go stale in turn. A kernel lock such as `flock` closes it, but Node has none without a native dependency. The race needs two runs started in one checkout within milliseconds of each other after a crash |
| Probing the guard | `guard.e2e.ts` calls `guard.settle()` and asserts what it reports | `test.fail` on a probe: it would pass for any failure, also the wrong one |
| Where the guard refuses | The gate, a proxy in `harness/gate.ts` set as every browser profile's `proxy` for every address, loopback included, and two Chromium flags for UDP and DNS | Playwright's `route` and `routeWebSocket`: a worker's WebSocket passes them, since `routeWebSocket` acts in pages only, and while a route is active Playwright answers every CORS preflight itself, so the file with the hub on another origin could only record. A proxy only for addresses off this machine, with routes for the other ports of 127.0.0.1: the probes' other origin and the hub are both on 127.0.0.1, so it would keep both gaps |
| How the gate connects to an origin | A new connection for each forwarded request | Connections kept alive: an origin closes an idle connection (Node's server 6 seconds after its last answer, though it announces 5; the hub after its header read limit, 30 seconds by default), a request sent on it at that moment is lost, and the page sees a failed request that no browser without the gate would see. Once in CI that failed a spec with `net::ERR_EMPTY_RESPONSE`. Kept alive with a second try: only a request without a body can be sent again |

## How the harness differs from a deployment

- One process serves the app with Node's `http`: HTTP/1.1, no TLS, no compression, `Cache-Control: no-store` on everything.
- The browser reaches every address through the gate, an HTTP/1.1 proxy. A person's browser usually has none.
- The app and the hub share one origin unless a file asks for the hub on its own (`hubOrigin: "other"`). There both are on 127.0.0.1 with different ports, so they are different origins but the same site.
- A path with no file extension that names no file gets `index.html`, as the export's single-page output expects. A real host may answer it differently.
- Every rate limit of the test hub is off unless a file sets one with `hubEnv`.
- Service workers are blocked in every browser profile.

## Pixel comparison later

The suite saves screenshots but compares none, because fonts and rendering differ between machines. To add baselines: run the suite in Playwright's container image of the same version (`mcr.microsoft.com/playwright:v<version>-noble`) locally and in CI, so both render alike; replace `shoot` calls you want to guard with `await expect(page).toHaveScreenshot(name)` with a small `maxDiffPixelRatio`; mask what changes on every run, such as the handle (`mask: [page.getByText(/@e2e_/)]`); create the baselines with `--update-snapshots` and commit them beside the specs.

## Telemetry

None of the tools sends any. Playwright and axe have no telemetry. The harness sets `EXPO_NO_TELEMETRY=1` for `expo export`. Playwright starts Chromium with background networking, component updates and metrics reporting turned off.
