import { expect, test } from "../fixtures";
import {
  appReady,
  chooseProfile,
  createAccount,
  expectProfileHeader,
  expectTabs,
  expectWelcome,
  newProfile,
  openAccount,
  openApp,
  openProfile,
} from "../support/app";
import { expectAccessible } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { stored } from "../support/storage";

test("creating an account leads through recovery and the profile step to the tabs, and survives a reload @desktop", async ({
  page,
  shoot,
}) => {
  const profile = newProfile("Robin Example");
  await openApp(page);
  await expectWelcome(page);
  await createAccount(page);
  await expect(page.getByRole("heading", { name: text("recovery.title") })).toBeVisible();
  const proceed = page.getByRole("button", { name: text("recovery.continue") });
  await expect(proceed, "Continue waits for the tick").toBeDisabled();
  await shoot(page, "recovery");
  await page.getByRole("checkbox", { name: text("recovery.confirm") }).click();
  await expect(page.getByRole("checkbox", { name: text("recovery.confirm") })).toBeChecked();
  await expect(proceed).toBeEnabled();
  await shoot(page, "recovery ticked");
  await proceed.click();
  await expect(page.getByRole("heading", { name: text("profileSetup.title") })).toBeVisible();
  await shoot(page, "profile step");
  await chooseProfile(page, profile);
  await shoot(page, "home");
  await openProfile(page);
  await expectProfileHeader(page, profile);
  await shoot(page, "profile");

  const saved = await stored(page);
  expect(saved.keys, "the account record in IndexedDB").toContain("whitespace/secrets/account");
  expect(saved.onboardingStep, "the onboarding step").toBe("done");

  await page.reload();
  await appReady(page);
  await expectTabs(page);
  await openProfile(page);
  await expectProfileHeader(page, profile);

  // The footprint screen opens from the account screen and shows its heading.
  await openAccount(page);
  await page.getByRole("button", { name: text("footprint.link") }).click();
  await expect(page.getByRole("heading", { name: text("footprint.title") })).toBeVisible();
  await expectAccessible(page, "footprint");
  await walkScreen(page, "footprint");
});
