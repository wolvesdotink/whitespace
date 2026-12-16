# The browser suite

These tests run the exported web build of the app in a real browser, against a real test hub. They prove what the Jest tests cannot: that the exported bundle loads, that the client core's chunk arrives and its WebAssembly compiles, that real IndexedDB keeps the account across a reload, that two real tabs follow each other over the `BroadcastChannel`, that the keyboard reaches every control with visible focus, and how the screens look at a phone's width.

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

It takes under a minute on a 16-core machine once the hub is built. Pass Playwright's own options after the command:

```sh
pnpm test:e2e specs/edit-profile.e2e.ts      # one file
pnpm test:e2e -g "taken handle"              # tests whose title matches
pnpm test:e2e --project phone                # only the 360 by 780 viewport
pnpm test:e2e --headed --workers 1           # watch it in a window
pnpm test:e2e --repeat-each 5                # look for a test that passes only sometimes
```

A run leaves no process behind, also when a test fails or you press Ctrl-C: the hub and the server stop in the global teardown, and if the runner dies without one, the hub sees its stdin close, stops and drops its database.

## What it writes

Everything goes to `apps/mobile/e2e/output/`, which git ignores. A new run deletes the screenshots and builds of the last one.

- `screens/<project>/<spec>/<test>/NN-<screen>-light.png` and `-dark.png`: every screen a spec reached, in both schemes. CI uploads this folder as the artifact `web-e2e`.
- `results/`: for a failed test, its trace (`trace.zip`, open it with `pnpm exec playwright show-trace <path>`), a screenshot and the page's state. CI uploads it too.
- `report/`: the HTML report. Open it with `pnpm exec playwright show-report e2e/output/report`.
- `builds/`: the exported web builds, one per hub root key.

To clean up by hand: `rm -rf apps/mobile/e2e/output`. If a run was killed with SIGKILL and a test hub database stayed, `cargo run -p ws-api --example test_hub -- --drop <name> <owner>` drops it, as `test_hub.rs` describes.

## How it works

- `global-setup.ts` starts one stack for the whole run: a test hub (through `startHub` of `@whitespace/crypto/test-hub`), the export built with `EXPO_PUBLIC_HUB_URL=/` and that hub's root key, and a server on a free port of 127.0.0.1 that serves the export and forwards the hub's routes by the rules of `../hubProxy.js`, the same code the dev server uses. App and hub share one origin, so the page calls its own origin and the browser sends no preflight.
- `playwright.config.ts` has two projects: `phone` (360 by 780, touch) runs every spec, `desktop` (1280 by 800) runs the tests tagged `@desktop`.
- `fixtures.ts` gives every spec its `test`. After each test it fails if any request left for an origin other than the app's own, or if a script error reached the page.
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

- `support/app.ts`: `openApp`, `appReady` (launch screen, opening and cover gone, nothing `inert`), `expectWelcome`, `createAccount`, `confirmRecovery`, `chooseProfile`, `signedInAccount` (all of onboarding), `secondAccount` (an account in a browser profile of its own), `openProfile`, `expectProfileHeader`, `openEditProfile`, `openDevice`, `signOut`, `newProfile`, `uniqueHandle`.
- `support/messages.ts`: `text(id, values, locale)`, the app's own sentence for a message id. Find elements by these, never by a sentence typed into the spec.
- `support/storage.ts`: `stored(page)`, the keys in IndexedDB and the onboarding entry in local storage.
- `support/hub.ts`: `hubDown(page)` makes the hub unreachable for one page and returns a function that brings it back; `holdCore(page, stack.coreChunk)` holds back the client core until you release it.
- `support/checks.ts`: `expectAccessible(page, screen)` runs axe; `expectNoHorizontalOverflow(page, screen)` compares `scrollWidth` with `clientWidth` of the page and every vertical scroller.
- `support/keyboard.ts`: `tabTo(page, /label/)` presses Tab until focus reaches a control and checks that focus is visible on every stop; `focused(page)`.
- Fixtures: `shoot(page, name)`, `newContext()` for another browser profile, `requests` (every URL the test's pages asked for), `stack` (the app's URL and the core chunk's path).

A hub with other settings, such as a rate limit, is one line at the top of a file. The file then gets a hub, an export and a server of its own:

```ts
test.use({ hubEnv: { WS_API_RATE_LIMIT_PROFILE_WRITE: "account=1/600" } });
```

Rules:

- No fixed sleeps. Wait for what you expect with `expect(...).toBeVisible()` and the like. Where time matters, control it with `page.clock`, as `slow-core.e2e.ts` does.
- Make data unique: `newProfile()` and `uniqueHandle()` pick a fresh handle, since every spec of a run shares one hub.
- Call `shoot` on every screen the spec reaches.
- Where a spec shows a defect in the app, do not bend it. Write it to what the README promises and mark it with `test.fail(true, "<the reason in one sentence>")`. When the app is fixed, Playwright reports the test as passing unexpectedly; remove the mark then.

For the screens that come next (the following feed, writing a post, other accounts' pages, following), add helpers to `support/app.ts` beside the ones above, such as `openAccountPage(page, handle)` or `follow(page, handle)`, and use `secondAccount` for the other person.

## Feature map

| Feature | Spec | Proof |
|---|---|---|
| The shell paints, the cover lifts, the welcome screen shows | `first-visit` | The welcome heading and an enabled "Create an account", once the launch screen, the opening and the cover are gone; the client core chunk was requested on its own |
| No request leaves the app's origin | every spec (`fixtures.ts`) | The network log of every page holds only the app's own origin and `data:` or `blob:` URLs |
| No script error | every spec (`fixtures.ts`) | No `weberror` during the test |
| Account creation, the recovery screen and its tick, a handle and a name | `account` | "Continue" is off until the box is ticked; the tabs open; the profile tab shows the name and `@handle` |
| The account survives a reload in real IndexedDB | `account` | IndexedDB holds `whitespace/secrets/account`, the onboarding step is `done`, and after a reload the tabs and the profile show again |
| Editing the profile, with the hub's refusal at the field | `edit-profile` | A handle a second account holds gets "Someone else has this handle" under the field, the field is `aria-invalid` and points at the error; then name and bio save and show, also after a reload |
| Signing out | `sign-out` | The question takes the button's place; the signed-out screen shows, also after a reload, and the root key stays in IndexedDB |
| Two tabs follow each other | `two-tabs` | A creation in one tab moves the other from the welcome screen to the recovery screen without a reload; a sign-out in one moves the other to the signed-out screen |
| A slow client core | `slow-core` | With the core held back and the browser's clock moved on, the cover stays at 14 seconds, is gone after 15, the profile tab says "Still loading" with "Try again", and the welcome screen shows once the core arrives |
| A hub that does not answer | `hub-down` | Creating says "Whitespace did not answer…" and works once the hub is back; the profile tab says it in the header and the timeline, keeps the gear, and "Try again" brings the header and the timeline back |
| The hub's rate limit | `rate-limit` | With one profile write per account every 10 minutes, the second save says "Try again in 10 minutes." |
| Keyboard only | `keyboard` | Tab reaches every control of onboarding, the tab bar (with End), the gear and signing out, with visible focus at every stop; Space ticks the box; the confirm question takes focus, and "Cancel" gives it back to the button |
| Accessibility | `accessibility` | axe finds no serious or critical WCAG 2.2 A or AA violation on welcome, recovery, the profile step, home, profile, edit, device, its question and signed out, in light and dark, apart from the two defects below |
| German and a right-to-left name | `languages` | Onboarding in German and a profile with an Arabic name, with no horizontal overflow at 360 wide |
| Each screen names the browser tab | `titles` | Expected failure, see below |

### Expected failures

Each is a defect in the app, marked with `test.fail` and a reason:

- `titles.e2e.ts`: the browser tab says "Whitespace" on every screen, although `app/_layout.tsx` says each screen's title names it.
- `accessibility.e2e.ts`, the handle field's autocomplete token: the field sets `autoComplete="username-new"`, an Android autofill hint, which the web writes into `autocomplete`, where it is no valid token.
- `accessibility.e2e.ts`, the stories row: the row is a `role="list"` whose stories are buttons with no `listitem` between.

The axe check of every screen skips exactly these two elements for these two rules (`KNOWN_DEFECTS` in `support/checks.ts`), so the other screens stay checked meanwhile. Delete an entry when its expected failure starts to pass.

### What axe excludes

`AXE_EXCLUSIONS` in `support/checks.ts` is empty: no rule is turned off.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which export the suite runs | One built for each hub, with that hub's root key, by `expo export` in the run. About 10 seconds with a cold Metro cache on 16 cores, 18 in CI | One build with a placeholder key that the server swaps for the hub's key: the bytes the browser runs would differ from what `expo export` wrote. A fixed key for the test hub: `test_hub.rs` makes its keys at start, and changing that was outside this change |
| Browsers | Chromium (the headless shell) only | WebKit: it needs system libraries (libevent, libavif, libmanette, gstreamer-libav) that only a system-wide install provides, so it could not run on the machine this suite was written on and would have gone into CI unchecked. Safari's storage rules matter to this app, so WebKit should follow once someone can run it; the CI job then adds `webkit` to the install and a project to the config |
| The desktop width | The tests tagged `@desktop` (first visit, account, edit, sign-out, keyboard, accessibility) also run at 1280 by 800 | Every test twice: it doubles the time, and the hub, rate limit, slow core, two-tab and language tests do not depend on the width |
| A hub that is down | `hubDown(page)` aborts the page's hub requests as refused connections | Stopping the shared hub: tests run in parallel on it. A hub of its own per test: a slower start for the same answer from `fetch` |
| A hub with a rate limit | `test.use({ hubEnv })` starts a hub, an export and a server for that file | One hub with the limit for every spec: the limit would hit the other specs' writes |
| Where the forwarding lives | `forwardToHub` and `hubTarget` moved from `metro.config.js` into `hubProxy.js`, and both servers use them | A copy in the harness: two places to keep in step |
| Where CI runs it | In the `client-e2e` job, after the Jest hub tests, so it reuses the Rust cache, the Postgres service and the built test hub. The job's limit went from 20 to 30 minutes, the suite has 10 of its own | A job of its own: it would build the test hub again |
| The browser cache in CI | `actions/cache` keyed by the Playwright version from the lock file, so a new version downloads its own browser | No cache: a download on every run |
| Retries | None, locally and in CI | Retries hide a test that passes only sometimes |
| Known axe defects | Skipped by element, each tracked by an expected failure | Turning the rule off: it would hide the same defect on any other element |
| The output folder | `e2e/output/`, ignored by git | `e2e/.output/`: `actions/upload-artifact` leaves out hidden folders |
| The recovery checkbox and Space | Fixed in `packages/ui` (`Checkbox.tsx`), as the tab bar already does for its tabs: react-native-web presses a pressable on Space only for buttons | Leaving it as an expected failure: the fix is a few lines, and the tab bar has the same one |

## Pixel comparison later

The suite saves screenshots but compares none, because fonts and rendering differ between machines. To add baselines: run the suite in Playwright's container image of the same version (`mcr.microsoft.com/playwright:v<version>-noble`) locally and in CI, so both render alike; replace `shoot` calls you want to guard with `await expect(page).toHaveScreenshot(name)` with a small `maxDiffPixelRatio`; mask what changes on every run, such as the handle (`mask: [page.getByText(/@e2e_/)]`); create the baselines with `--update-snapshots` and commit them beside the specs.

## Telemetry

None of the tools sends any. Playwright and axe have no telemetry. The harness sets `EXPO_NO_TELEMETRY=1` for `expo export`. Playwright starts Chromium with background networking, component updates and metrics reporting turned off.
