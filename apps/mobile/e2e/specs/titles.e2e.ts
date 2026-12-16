import { expect, test } from "../fixtures";
import {
  expectWelcome,
  openApp,
  openDevice,
  openEditProfile,
  openProfile,
  signedInAccount,
} from "../support/app";
import { text } from "../support/messages";

/** The app's name from app.json, which the export writes into `<title>`. */
const APP_NAME = "Whitespace";

// app/_layout.tsx and app/(tabs)/_layout.tsx: "A screen's `title` option
// still names the browser tab on the web." Today it does not: the browser
// tab says the app's name on every screen (the app README, Known gaps,
// "The browser tab's title"). This test pins today's behaviour so that any
// other failure stays a failure; once the screens name the tab, it fails,
// and the expectations become each screen's title (in the comments).
test("the browser tab says the app's name on every screen, not the screen's title", async ({
  page,
}) => {
  await openApp(page);
  await expectWelcome(page);
  expect(await page.title()).toBe(APP_NAME); // text("welcome.tabTitle")
  await signedInAccount(page);
  await openProfile(page);
  expect(await page.title()).toBe(APP_NAME); // text("tabs.profile")
  await openEditProfile(page);
  await expect(page.getByRole("heading", { name: text("editProfile.title") })).toBeVisible();
  expect(await page.title()).toBe(APP_NAME); // text("editProfile.title")
  await page.goBack();
  await openDevice(page);
  expect(await page.title()).toBe(APP_NAME); // text("account.title")
});
