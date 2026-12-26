import { expect, test } from "../fixtures";
import {
  chooseProfile,
  createAccount,
  expectWelcome,
  newProfile,
  openAccount,
  openApp,
  openEditProfile,
  openProfile,
  putPhraseOff,
  signOutConfirm,
} from "../support/app";
import { expectAccessible } from "../support/checks";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

test("every screen of the account flow passes axe in light and dark @desktop", async ({ page }) => {
  const check = async (screen: string) => {
    for (const scheme of ["light", "dark"] as const) {
      await showScheme(page, scheme);
      await expectAccessible(page, `${screen} (${scheme})`);
    }
    await showScheme(page, null);
  };
  await openApp(page);
  await expectWelcome(page);
  await check("welcome");
  await createAccount(page);
  await page.getByRole("button", { name: text("recovery.show") }).click();
  await check("recovery");
  await page.getByRole("button", { name: text("recovery.written") }).click();
  await check("recovery check");
  await page.getByRole("button", { name: text("recovery.again") }).click();
  // The signed-out screen shows only while this browser holds the phrase.
  await putPhraseOff(page);
  await expect(page.getByTestId("profile-handle")).toBeVisible();
  await expect(page.getByTestId("profile-handle")).toHaveAttribute("autocomplete", "username");
  await check("profile step");
  await chooseProfile(page, newProfile());
  await check("home");
  await openProfile(page);
  await check("profile");
  await openEditProfile(page);
  await check("edit profile");
  await page.getByRole("button", { name: text("common.cancel") }).click();
  await openAccount(page);
  await check("account");
  await page.getByRole("button", { name: text("account.signOut") }).click();
  await expect(signOutConfirm(page)).toBeVisible();
  await check("account confirm");
  await signOutConfirm(page).click();
  await expect(page.getByTestId("signed-out")).toBeVisible({ timeout: 20_000 });
  await check("signed out");
});
