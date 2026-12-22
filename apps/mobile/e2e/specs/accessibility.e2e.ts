import { expect, test } from "../fixtures";
import {
  chooseProfile,
  confirmRecovery,
  createAccount,
  expectWelcome,
  newProfile,
  openAccount,
  openApp,
  openEditProfile,
  openProfile,
  putPhraseOff,
} from "../support/app";
import { expectAccessible, seriousViolations } from "../support/checks";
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
  await expect(page.getByTestId("confirm-question")).toBeVisible();
  await check("account confirm");
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("account.signOut") })
    .click();
  await expect(page.getByTestId("signed-out")).toBeVisible({ timeout: 20_000 });
  await check("signed out");
});

test("the handle field asks the browser for a username with a valid token, and axe takes it", async ({
  page,
}) => {
  // The field asks Android for a new username (`username-new`), which is no
  // token on the web; TextField gives the web its own token.
  await openApp(page);
  await createAccount(page);
  await confirmRecovery(page);
  const handle = page.getByTestId("profile-handle");
  await expect(handle).toHaveAttribute("autocomplete", "username");
  expect(await seriousViolations(page, '[data-testid="profile-handle"]')).toEqual([]);
});
