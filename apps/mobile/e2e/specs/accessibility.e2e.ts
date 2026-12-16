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
  signedInAccount,
  signOut,
} from "../support/app";
import { expectAccessible, seriousViolations } from "../support/checks";
import { text } from "../support/messages";

test("every screen of the account flow passes axe in light and dark @desktop", async ({ page }) => {
  const check = async (screen: string) => {
    for (const scheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await expectAccessible(page, `${screen} (${scheme})`);
    }
    await page.emulateMedia({ colorScheme: null });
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

test("the handle field's autocomplete token is valid on the web", async ({ page }) => {
  test.fail(
    true,
    'The handle field sets autoComplete "username-new", an Android autofill hint. On the web ' +
      "react-native-web writes it into the autocomplete attribute, where it is no valid token " +
      "(axe: autocomplete-valid, serious). The web wants a token such as username or off.",
  );
  await openApp(page);
  await createAccount(page);
  await page.getByRole("checkbox", { name: text("recovery.confirm") }).click();
  await page.getByRole("button", { name: text("recovery.continue") }).click();
  await expect(page.getByTestId("profile-handle")).toBeVisible();
  expect(await seriousViolations(page, '[data-testid="profile-handle"]')).toEqual([]);
});

test("the stories row holds list items", async ({ page }) => {
  test.fail(
    true,
    "StoryRow in packages/ui gives its FlatList role list, but each story is a button in a " +
      "plain cell, with no listitem between (axe: aria-required-children, critical). Screen " +
      "readers then announce a list with no items.",
  );
  await signedInAccount(page);
  expect(await seriousViolations(page, '[role="list"]:has([data-testid="story-own"])')).toEqual([]);
});
