// Helpers that drive the app the way a person does. Each takes a page and
// waits for what the person would see next, so they compose:
//
//   const account = await signedInAccount(page);
//   await openProfile(page);
//
// Locale-dependent text comes from the app's own messages through `text`.

import { randomBytes } from "node:crypto";
import { type BrowserContext, expect, type Page } from "@playwright/test";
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

/** From the welcome screen: creates the account and waits for the recovery screen. */
export async function createAccount(page: Page, locale: Locale = "en"): Promise<void> {
  await page.getByRole("button", { name: text("welcome.create", undefined, locale) }).click();
  await expect(page.getByTestId("recovery"), "the recovery screen did not open").toBeVisible({
    timeout: 30_000,
  });
}

/** On the recovery screen: ticks the box and goes on to the profile step's form. */
export async function confirmRecovery(page: Page, locale: Locale = "en"): Promise<void> {
  await page.getByRole("checkbox", { name: text("recovery.confirm", undefined, locale) }).click();
  await page.getByRole("button", { name: text("recovery.continue", undefined, locale) }).click();
  await expect(page.getByTestId("profile-handle"), "the profile form did not show").toBeVisible();
}

/** On the profile step: fills in the handle and the name and saves. Ends on the home tab. */
export async function chooseProfile(
  page: Page,
  profile: Profile,
  locale: Locale = "en",
): Promise<void> {
  await page.getByTestId("profile-handle").fill(profile.handle);
  await page.getByTestId("profile-name").fill(profile.name);
  await page.getByRole("button", { name: text("profileSetup.save", undefined, locale) }).click();
  await expectTabs(page, locale);
}

/** The tab bar shows, so onboarding is over. */
export async function expectTabs(page: Page, locale: Locale = "en"): Promise<void> {
  await expect(
    page.getByRole("tab", { name: new RegExp(`^${text("tabs.profile", undefined, locale)}`) }),
    "the tabs did not open",
  ).toBeVisible({ timeout: 20_000 });
}

/**
 * A signed-in account with a profile, made through onboarding in `page`'s
 * browser profile. Ends on the home tab.
 */
export async function signedInAccount(page: Page, profile = newProfile()): Promise<Profile> {
  await openApp(page);
  await expectWelcome(page);
  await createAccount(page);
  await confirmRecovery(page);
  await chooseProfile(page, profile);
  return profile;
}

/** Opens the profile tab and waits for the account's header. */
export async function openProfile(page: Page, locale: Locale = "en"): Promise<void> {
  await page
    .getByRole("tab", { name: new RegExp(`^${text("tabs.profile", undefined, locale)}`) })
    .click();
  await expect(page.getByTestId("profile-header")).toBeVisible();
}

/** The profile header shows `profile`. */
export async function expectProfileHeader(page: Page, profile: Profile): Promise<void> {
  const header = page.getByTestId("profile-header");
  await expect(header.getByText(profile.name, { exact: true })).toBeVisible();
  await expect(header.getByText(`@${profile.handle}`, { exact: true })).toBeVisible();
}

/** From the profile tab: opens the device screen with the gear. */
export async function openDevice(page: Page): Promise<void> {
  await page.getByRole("button", { name: text("ownProfile.device") }).click();
  await expect(page.getByTestId("account")).toBeVisible();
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

/**
 * On the device screen: signs out, confirming the question, and checks that
 * the hub took the sign-out. Ends on the signed-out screen.
 */
export async function signOut(page: Page): Promise<HubSignOut> {
  await page.getByRole("button", { name: text("account.signOut") }).click();
  const atHub = hubSignOut(page);
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("account.signOut") })
    .click();
  const answered = await atHub;
  await expect(page.getByTestId("signed-out")).toBeVisible({ timeout: 20_000 });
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
