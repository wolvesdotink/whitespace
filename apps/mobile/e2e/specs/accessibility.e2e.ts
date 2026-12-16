import { expect, test } from "../fixtures";
import {
  chooseProfile,
  createAccount,
  expectWelcome,
  newProfile,
  openApp,
  openDevice,
  openEditProfile,
  openProfile,
  signOut,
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
  await check("recovery");
  await page.getByRole("checkbox", { name: text("recovery.confirm") }).click();
  await page.getByRole("button", { name: text("recovery.continue") }).click();
  await expect(page.getByTestId("profile-handle")).toBeVisible();
  await check("profile step");
  await chooseProfile(page, newProfile());
  await check("home");
  await openProfile(page);
  await check("profile");
  await openEditProfile(page);
  await check("edit profile");
  await page.getByRole("button", { name: text("common.cancel") }).click();
  await openDevice(page);
  await check("device");
  await page.getByRole("button", { name: text("account.signOut") }).click();
  await expect(page.getByTestId("confirm-question")).toBeVisible();
  await check("device confirm");
  await page.getByRole("button", { name: text("common.cancel") }).click();
  await signOut(page);
  await check("signed out");
});

// The test below pins a defect of today (the app README, Known gaps), so
// that any other failure stays a failure. When the defect is fixed, the
// test fails: then delete it and its entry in KNOWN_DEFECTS.

test("the handle field sets autocomplete username-new, which axe refuses", async ({ page }) => {
  // The field sets autoComplete "username-new", an Android autofill hint.
  // On the web react-native-web writes it into the autocomplete attribute,
  // where it is no valid token. The web wants a token such as username.
  await openApp(page);
  await createAccount(page);
  await page.getByRole("checkbox", { name: text("recovery.confirm") }).click();
  await page.getByRole("button", { name: text("recovery.continue") }).click();
  const handle = page.getByTestId("profile-handle");
  await expect(handle).toBeVisible();
  await expect(handle).toHaveAttribute("autocomplete", "username-new");
  const found = await seriousViolations(page, '[data-testid="profile-handle"]');
  expect(found.map(({ rule }) => rule)).toEqual(["autocomplete-valid"]);
});
