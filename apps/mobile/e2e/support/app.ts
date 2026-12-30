// Helpers that drive the app the way a person does. Each takes a page and
// waits for what the person would see next, so they compose:
//
//   const account = await signedInAccount(page);
//   await openProfile(page);
//
// Locale-dependent text comes from the app's own messages through `text`.

import { randomBytes } from "node:crypto";
import { type BrowserContext, expect, type Locator, type Page } from "@playwright/test";
import type { Locale } from "@whitespace/i18n";
import { text } from "./messages";

export interface Profile {
  readonly handle: string;
  readonly name: string;
}

/** A handle no other test uses: `prefix` and eight hex digits. */
export function uniqueHandle(prefix = "e2e"): string {
  return `${prefix}_${randomBytes(4).toString("hex")}`;
}

/** A made-up profile with a unique handle. */
export function newProfile(name = "Robin Example"): Profile {
  return { handle: uniqueHandle(), name };
}

/**
 * Opens `path` and waits until the launch screen, the opening and the
 * loading cover are gone, so the screen under them is what a person sees
 * and can use.
 */
export async function openApp(page: Page, path = "/"): Promise<void> {
  await page.goto(path);
  await appReady(page);
}

/**
 * Waits until the launch screen, the opening (the logo's first 850 ms) and
 * the loading cover are gone, and nothing on the page is `inert`, so the
 * keyboard reaches the screen. On failure the message also says whether the
 * app mounted and whether the page still answers.
 */
export async function appReady(page: Page): Promise<void> {
  try {
    await expect(page.locator("#launch"), "the launch screen stays").toHaveCount(0);
    await expect(page.getByTestId("opening"), "the opening stays").toHaveCount(0);
    await expect(page.getByTestId("session-loading"), "the loading cover stays").toHaveCount(0);
    await expect(page.locator("[inert]"), "part of the page stays inert").toHaveCount(0);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    throw new Error(`${message}\n\n${await pageState(page)}`);
  }
}

/**
 * Whether the app mounted (`#root`'s child count) and how long the page
 * has run, or that it did not answer within 2 seconds: a starved or hung
 * page cannot run the script.
 */
async function pageState(page: Page): Promise<string> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<null>((resolve) => {
    // check-allow(test-clock): bounds a read of a page that may hang, for the failure message.
    timer = setTimeout(() => resolve(null), 2_000);
  });
  try {
    const state = await Promise.race([
      page.evaluate(() => ({
        children: document.getElementById("root")?.childElementCount ?? null,
        // check-allow(test-clock): the page's own running time, for the failure message.
        now: performance.now(),
      })),
      late,
    ]);
    if (state === null) return "The page did not answer page.evaluate within 2 seconds.";
    return (
      `The page answered: #root.childElementCount ${state.children ?? "(no #root)"}, ` +
      `performance.now() ${Math.round(state.now)} ms.`
    );
  } catch (error) {
    return `page.evaluate failed: ${error instanceof Error ? error.message : String(error)}`;
  } finally {
    clearTimeout(timer);
  }
}

/** The welcome screen, with its button. */
export async function expectWelcome(page: Page, locale: Locale = "en"): Promise<void> {
  await expect(page.getByTestId("welcome")).toBeVisible();
  await expect(
    page.getByRole("heading", { name: text("welcome.title", undefined, locale) }),
  ).toBeVisible();
}

/** From the welcome screen: opens the field for the 24 words. */
export async function openWords(page: Page): Promise<void> {
  await page.getByRole("link", { name: text("welcome.signIn") }).click();
  await page.getByRole("link", { name: text("passkey.signIn.words") }).click();
  await expect(page.getByTestId("sign-in")).toBeVisible();
}

/** From the welcome screen: creates the account and waits for the profile step's form. */
export async function createAccount(page: Page, locale: Locale = "en"): Promise<void> {
  await page.getByRole("button", { name: text("welcome.create", undefined, locale) }).click();
  await expect(page.getByTestId("profile-handle"), "the profile form did not show").toBeVisible({
    timeout: 30_000,
  });
}

/** The recovery phrase the screen shows, its words separated by spaces. */
export async function shownPhrase(page: Page): Promise<string> {
  const items = page.getByTestId("recovery-words").getByRole("listitem");
  await expect(items, "the words did not show").toHaveCount(24);
  const words = await items.allInnerTexts();
  return words.map((word) => word.replace(/[^a-z]/g, "")).join(" ");
}

/**
 * On the recovery screen: keeps the phrase as a person with a note does,
 * which ends onboarding on the home tab. Returns the phrase.
 */
export async function confirmRecovery(page: Page, locale: Locale = "en"): Promise<string> {
  const phrase = await writeWordsDown(page, locale);
  await expectTabs(page, locale);
  return phrase;
}

/** The same, up to what comes after the words. */
export async function writeWordsDown(page: Page, locale: Locale = "en"): Promise<string> {
  await page.getByRole("button", { name: text("recovery.show", undefined, locale) }).click();
  const phrase = await shownPhrase(page);
  await page.getByRole("button", { name: text("recovery.written", undefined, locale) }).click();
  await page.getByTestId("phrase").fill(phrase);
  await page.getByRole("button", { name: text("recovery.finish", undefined, locale) }).click();
  return phrase;
}

/**
 * How a test account gets back in. A spec that is not about that keeps this in
 * one piece and hands it to the helpers below, the only ones that know what is
 * in it. Today it is the 24 words.
 */
export interface WayIn {
  readonly words: string;
}

/** The path of a key file that is on the list of its account. */
export interface KeyFile {
  readonly keyFile: string;
}

/** On the recovery screen: keeps the way back in. Ends at what comes after it. */
export async function keepWayIn(page: Page, locale: Locale = "en"): Promise<WayIn> {
  return { words: await writeWordsDown(page, locale) };
}

/** Where a page asks for what opens the account: gives it, then `press` sends it. */
export async function confirmWith(
  page: Page,
  way: WayIn,
  press: () => Promise<void>,
): Promise<void> {
  await page.getByTestId("phrase").fill(way.words);
  await press();
}

/** Chooses the file at `path` in the dialog that the button `id` opens. */
export async function chooseFile(
  page: Page,
  id: Parameters<typeof text>[0],
  path: string,
): Promise<void> {
  const dialog = page.waitForEvent("filechooser");
  await page.getByRole("button", { name: text(id), exact: true }).click();
  await (await dialog).setFiles(path);
}

/** On the page that asks how to sign in: signs in, and waits for nothing after. */
export async function signInWith(page: Page, way: WayIn | KeyFile): Promise<void> {
  if ("keyFile" in way) {
    await chooseFile(page, "keyFile.signIn", way.keyFile);
    return;
  }
  await page.getByRole("link", { name: text("passkey.signIn.words") }).click();
  await page.getByTestId("phrase").fill(way.words);
  await page.getByRole("button", { name: text("signIn.submit") }).click();
}

/** Signs in to the account of `way` in a browser that knows nothing. Ends on the home tab. */
export async function secondBrowser(
  newContext: () => Promise<BrowserContext>,
  way: WayIn | KeyFile,
  url?: string,
): Promise<Page> {
  const page = await (await newContext()).newPage();
  await openApp(page, url);
  await page.getByRole("link", { name: text("welcome.signIn") }).click();
  await signInWith(page, way);
  await expectTabs(page);
  return page;
}

/** On the recovery screen: goes on without the words, so this browser keeps the root key. */
export async function putPhraseOff(page: Page): Promise<void> {
  await page.getByRole("button", { name: text("recovery.later") }).click();
  await page.getByRole("button", { name: text("recovery.confirmGoOn") }).click();
  await expect(page.getByTestId("recovery"), "the recovery screen stays").toHaveCount(0);
}

/**
 * On the profile step: fills in the handle and the name and saves. Ends on the
 * recovery screen, since the stacks serve the app on an address in numbers,
 * where a browser has no passkeys (`specs/passkey.e2e.ts` has them).
 */
export async function chooseProfile(
  page: Page,
  profile: Profile,
  locale: Locale = "en",
): Promise<void> {
  await page.getByTestId("profile-handle").fill(profile.handle);
  await page.getByTestId("profile-name").fill(profile.name);
  await page.getByRole("button", { name: text("profileSetup.save", undefined, locale) }).click();
  await expect(page.getByTestId("recovery"), "the recovery screen did not open").toBeVisible();
}

/** The tab bar shows, so onboarding is over. */
export async function expectTabs(page: Page, locale: Locale = "en"): Promise<void> {
  await expect(
    page.getByRole("tab", { name: new RegExp(`^${text("tabs.profile", undefined, locale)}`) }),
    "the tabs did not open",
  ).toBeVisible({ timeout: 20_000 });
}

/**
 * Makes an account with `profile` through onboarding in `page`'s browser
 * profile, and returns its way back in. Ends on the home tab.
 */
export async function signUp(page: Page, profile: Profile, locale: Locale = "en"): Promise<WayIn> {
  await openApp(page);
  await expectWelcome(page, locale);
  await createAccount(page, locale);
  await chooseProfile(page, profile, locale);
  const way = await keepWayIn(page, locale);
  await expectTabs(page, locale);
  return way;
}

/** The same for a spec that needs no way back in. Returns the profile. */
export async function signedInAccount(page: Page, profile = newProfile()): Promise<Profile> {
  await signUp(page, profile);
  return profile;
}

/** Opens the profile tab and waits for the account's header. */
export async function openProfile(page: Page, locale: Locale = "en"): Promise<void> {
  await page
    .getByRole("tab", { name: new RegExp(`^${text("tabs.profile", undefined, locale)}`) })
    .click();
  await expect(page.getByTestId("profile-header")).toBeVisible();
}

/**
 * From the profile tab: opens the story writer. The feed has a button of the
 * same name, which `getByRole` finds too: the tab out of view is inert, and it
 * does not look at that.
 */
export async function openStoryWriter(page: Page): Promise<void> {
  await page
    .getByTestId("profile-actions")
    .getByRole("button", { name: text("ownProfile.newStory") })
    .click();
}

/** The profile header shows `profile`. */
export async function expectProfileHeader(page: Page, profile: Profile): Promise<void> {
  const header = page.getByTestId("profile-header");
  await expect(header.getByText(profile.name, { exact: true })).toBeVisible();
  await expect(header.getByText(`@${profile.handle}`, { exact: true })).toBeVisible();
}

/** From the profile tab: opens the account screen with the gear. */
export async function openAccount(page: Page): Promise<void> {
  // The page asks for the email address by itself, and a test may record what comes after.
  const address = page.waitForRequest((r) => new URL(r.url()).pathname === "/identity/email");
  await page.getByRole("button", { name: text("ownProfile.account") }).click();
  await expect(page.getByTestId("account")).toBeVisible();
  await address;
}

/** On the page of another account: opens what one can do about it, to block and to report. */
export async function openMore(page: Page): Promise<void> {
  await page.getByRole("button", { name: text("accountPage.more") }).click();
  await expect(page.getByTestId("account-more")).toBeVisible();
}

/** This device's sign-out as the hub received and answered it. */
export interface HubSignOut {
  readonly url: string;
  /** The request body, the signed sign-out statement. */
  readonly body: string;
  readonly status: number;
  /** The hub's receipt. */
  readonly receipt: unknown;
}

const SIGN_OUT_PATH = /^\/identity\/accounts\/[0-9a-f]{32}\/sign-outs$/;

/**
 * Watches `page` for its next `POST /identity/accounts/{account}/sign-outs`.
 * Start it before the action that signs out and await it after; it fails
 * unless the hub answered 2xx.
 */
export async function hubSignOut(page: Page): Promise<HubSignOut> {
  const response = await page.waitForResponse(
    (candidate) =>
      candidate.request().method() === "POST" &&
      SIGN_OUT_PATH.test(new URL(candidate.url()).pathname),
    { timeout: 20_000 },
  );
  const status = response.status();
  expect(status, "the hub's answer to the sign-out").toBeGreaterThanOrEqual(200);
  expect(status, "the hub's answer to the sign-out").toBeLessThan(300);
  const receipt: unknown = await response.json();
  return { url: response.url(), body: response.request().postData() ?? "", status, receipt };
}

/** The button that confirms the open sign-out question. */
export function signOutConfirm(page: Page): Locator {
  return page.getByTestId("confirm").getByRole("button", { name: text("account.signOut") });
}

/**
 * On the account screen: signs out, confirming the question, and checks that
 * the hub took the sign-out. Ends on the welcome screen, as the person has
 * the words.
 */
export async function signOut(page: Page): Promise<HubSignOut> {
  await page.getByRole("button", { name: text("account.signOut") }).click();
  const atHub = hubSignOut(page);
  await signOutConfirm(page).click();
  const answered = await atHub;
  await expect(page.getByTestId("welcome-ended")).toBeVisible({ timeout: 20_000 });
  return answered;
}

/**
 * A second account with a profile, in a browser profile of its own, for
 * specs that need someone else on the hub.
 */
export async function secondAccount(
  newContext: () => Promise<BrowserContext>,
  profile = newProfile("Sam Sample"),
): Promise<{ page: Page; profile: Profile }> {
  const context = await newContext();
  const page = await context.newPage();
  await signedInAccount(page, profile);
  return { page, profile };
}

/** From the profile tab: opens the edit screen and waits for its form. */
export async function openEditProfile(page: Page): Promise<void> {
  await page.getByRole("button", { name: text("ownProfile.edit") }).click();
  await expect(page.getByTestId("profile-handle")).toBeVisible();
}

/** The tabs of the tab bar, by the message of their label. */
export type TabLabel = "tabs.home" | "tabs.explore" | "tabs.create" | "tabs.profile";

/** Opens a tab of the tab bar. */
export async function openTab(page: Page, tab: TabLabel, locale: Locale = "en"): Promise<void> {
  await page.getByRole("tab", { name: new RegExp(`^${text(tab, undefined, locale)}`) }).click();
}

/** Opens the create tab and waits for the composer's field. */
export async function openComposer(page: Page): Promise<void> {
  await openTab(page, "tabs.create");
  await expect(page.getByTestId("compose-text")).toBeVisible();
}

/** The composer's Post button, by its label in each state that is not "Send again". */
export function postButton(page: Page, label: "compose.post" | "compose.posting" = "compose.post") {
  return page.getByTestId("compose").getByRole("button", { name: text(label), exact: true });
}

/**
 * Writes `body` on the create tab and posts it. The profile tab opens with
 * the post first, once the hub took it.
 */
export async function writePost(page: Page, body: string): Promise<void> {
  await openComposer(page);
  await page.getByTestId("compose-text").fill(body);
  await postButton(page).click();
  await expect(ownPost(page, body), "the post did not show on the profile tab").toBeVisible({
    timeout: 20_000,
  });
}

/** A post of the own profile's timeline, by its whole text. */
export function ownPost(page: Page, body: string) {
  return page.getByTestId("own-timeline").getByText(body, { exact: true });
}

/** Opens `/u/<handle>` by its address, as a typed or shared link does, and waits for the page. */
export async function openAccountPage(page: Page, handle: string): Promise<void> {
  await openApp(page, `/u/${handle}`);
  await expectAccountPage(page, handle);
}

/** On the Explore tab: searches for `handle` and opens its result. */
export async function findByHandle(page: Page, handle: string): Promise<void> {
  const bare = handle.replace(/^@/, "");
  await openTab(page, "tabs.explore");
  await page.getByTestId("search-field").fill(bare);
  await page.getByRole("button", { name: text("search.go"), exact: true }).click();
  await page.getByTestId("search-results").waitFor();
  await page.getByTestId("search-results").getByText(`@${bare}`, { exact: true }).click();
}

/** Another account's page shows its header with `@handle`, and its follow control is ready. */
export async function expectAccountPage(page: Page, handle: string): Promise<void> {
  const header = page.getByTestId("account-header");
  await expect(header.getByText(`@${handle}`, { exact: true })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByTestId("follow-control")).toBeVisible();
}

/** On another account's page: follows it and waits until the hub took it. */
export async function follow(page: Page, profile: Profile): Promise<void> {
  await page.getByRole("button", { name: text("follow.follow"), exact: true }).click();
  await expect(page.getByTestId("announcements")).toHaveText(
    text("follow.youFollow", { name: isolated(profile.name) }),
  );
  await expect(
    page.getByRole("button", { name: text("follow.unfollow"), exact: true }),
  ).toBeEnabled();
}

/** On another account's page: stops following it and waits until the hub took it. */
export async function unfollow(page: Page, profile: Profile): Promise<void> {
  await page.getByRole("button", { name: text("follow.unfollow"), exact: true }).click();
  await expect(page.getByTestId("announcements")).toHaveText(
    text("follow.youUnfollowed", { name: isolated(profile.name) }),
  );
  await expect(
    page.getByRole("button", { name: text("follow.follow"), exact: true }),
  ).toBeEnabled();
}

/** A name or handle as the app puts it inside a sentence: between U+2068 and U+2069. */
export function isolated(value: string): string {
  return `⁨${value}⁩`;
}

/** Opens the home tab and waits until its first page is read. */
export async function openFeed(page: Page): Promise<void> {
  await openTab(page, "tabs.home");
  await expect(page.getByTestId("home-feed")).toBeVisible();
}

/** A post of the home feed, by its whole text. */
export function feedPost(page: Page, body: string) {
  return page.getByTestId("home-feed").getByText(body, { exact: true });
}

/**
 * Deletes the newest own post on the profile tab, after its question, and
 * checks first that it is `body`.
 */
export async function deleteNewestPost(page: Page, body: string): Promise<void> {
  await openProfile(page);
  const timeline = page.getByTestId("own-timeline");
  await expect(ownPost(page, body)).toBeVisible();
  // The newest post's menu comes first, before any other post's text.
  const first = timeline.getByRole("button", { name: text("postMenu.label") }).first();
  await first.click();
  await page.getByRole("button", { name: text("postMenu.delete") }).click();
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("postMenu.delete") })
    .click();
  await expect(ownPost(page, body)).toHaveCount(0);
}

/**
 * Runs `step` and checks that the page did not load again: the app's router
 * moved, and what the page held, such as the open session, stayed.
 */
export async function withoutPageLoad(page: Page, step: () => Promise<void>): Promise<void> {
  const mark = randomBytes(8).toString("hex");
  await page.evaluate((value) => Reflect.set(window, "e2eMark", value), mark);
  await step();
  expect(await page.evaluate(() => Reflect.get(window, "e2eMark")), "the page loaded again").toBe(
    mark,
  );
}

/**
 * Follows `link` with `step`, a click or Enter, and checks what a link
 * promises: `arrived` sees the screen it opens, the page did not load again,
 * and the app's address afterwards is the link's own `href`, the one a new
 * tab would open.
 */
export async function followLink(
  page: Page,
  link: Locator,
  step: () => Promise<void>,
  arrived: () => Promise<void>,
): Promise<void> {
  const href = await link.getAttribute("href");
  expect(href, "the link has an address").not.toBeNull();
  await withoutPageLoad(page, async () => {
    await step();
    await arrived();
  });
  const url = new URL(page.url());
  expect(`${url.pathname}${url.search}`, "where the link went").toBe(href);
}
