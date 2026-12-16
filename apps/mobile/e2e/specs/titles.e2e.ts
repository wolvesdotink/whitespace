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

// app/_layout.tsx and app/(tabs)/_layout.tsx: "A screen's `title` option
// still names the browser tab on the web."
test("each screen names the browser tab", async ({ page }) => {
  test.fail(
    true,
    'The browser tab says "Whitespace" on every screen: expo-router does not pass the ' +
      "screens' title option to document.title in the exported build.",
  );
  await openApp(page);
  await expectWelcome(page);
  await expect(page).toHaveTitle(text("welcome.tabTitle"), { timeout: 2_000 });
  await signedInAccount(page);
  await openProfile(page);
  await expect(page).toHaveTitle(text("tabs.profile"), { timeout: 2_000 });
  await openEditProfile(page);
  await expect(page).toHaveTitle(text("editProfile.title"), { timeout: 2_000 });
  await page.goBack();
  await openDevice(page);
  await expect(page).toHaveTitle(text("account.title"), { timeout: 2_000 });
});
