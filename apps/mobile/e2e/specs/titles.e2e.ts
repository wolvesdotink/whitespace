import type { Page } from "@playwright/test";
import type { Locale, MessageId } from "@whitespace/i18n";
import { expect, test } from "../fixtures";
import {
  appReady,
  expectWelcome,
  openAccount,
  openApp,
  openEditProfile,
  openProfile,
  openTab,
  secondAccount,
  signedInAccount,
  type TabLabel,
} from "../support/app";
import { text } from "../support/messages";

// app/_layout.tsx: "A screen's `title` option still names the browser tab
// on the web." `DocumentTitle` writes it, for every screen of the stack and
// of the tabs.

const TABS: readonly TabLabel[] = [
  "tabs.home",
  "tabs.explore",
  "tabs.create",
  "tabs.messages",
  "tabs.profile",
];

async function expectTitle(page: Page, id: MessageId, locale: Locale = "en") {
  await expect(page).toHaveTitle(text(id, undefined, locale));
}

test("the browser tab names the screen on screen, on every screen", async ({
  page,
  newContext,
}) => {
  const other = await secondAccount(newContext);
  await openApp(page);
  await expectWelcome(page);
  await expectTitle(page, "welcome.tabTitle");
  await signedInAccount(page);
  for (const tab of TABS) {
    await openTab(page, tab);
    await expectTitle(page, tab);
  }
  await openProfile(page);
  await openEditProfile(page);
  await expectTitle(page, "editProfile.title");
  await page.goBack();
  await expectTitle(page, "tabs.profile");
  await openAccount(page);
  await expectTitle(page, "account.title");
  await page.goBack();
  await page.getByRole("link", { name: text("ownProfile.followersLink") }).click();
  await expectTitle(page, "people.followersTitle");
  await page.goBack();
  await page.getByRole("link", { name: text("ownProfile.followingLink") }).click();
  await expectTitle(page, "people.followingTitle");
  await page.goBack();
  await expectTitle(page, "tabs.profile");

  await page.goto(`/u/${other.profile.handle}`);
  await appReady(page);
  await expectTitle(page, "accountPage.tabTitle");
  await page.goto("/no/such/page");
  await appReady(page);
  await expectTitle(page, "notFound.title");
});

test.describe("in German", () => {
  test.use({ locale: "de-DE" });

  test("the browser tab names the screen in German", async ({ page }) => {
    const de = "de" as const;
    await openApp(page);
    await expectTitle(page, "welcome.tabTitle", de);
    await page.goto("/no/such/page");
    await appReady(page);
    await expectTitle(page, "notFound.title", de);
  });
});
