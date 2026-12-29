import { expect, test } from "../fixtures";
import {
  appReady,
  chooseProfile,
  createAccount,
  expectProfileHeader,
  expectTabs,
  expectWelcome,
  keepWayIn,
  newProfile,
  openAccount,
  openApp,
  openProfile,
} from "../support/app";
import { expectAccessible } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { stored } from "../support/storage";

test("creating an account leads through the profile step and recovery to the tabs, and survives a reload", async ({
  page,
  shoot,
}) => {
  const profile = newProfile("Robin Example");
  await openApp(page);
  await expectWelcome(page);
  await createAccount(page);
  await expect(page.getByRole("heading", { name: text("profileSetup.title") })).toBeVisible();
  await shoot(page, "profile step");
  await chooseProfile(page, profile);
  await expect(page.getByRole("heading", { name: text("recovery.title") })).toBeVisible();
  await keepWayIn(page);
  await expectTabs(page);
  await shoot(page, "home");
  await openProfile(page);
  await expectProfileHeader(page, profile);
  // The icons stay in one row, also where the pills before them leave no room for all.
  const icons = await page.getByTestId("profile-icons").getByRole("button").all();
  const tops = await Promise.all(icons.map(async (icon) => (await icon.boundingBox())?.y));
  expect(tops).toEqual(Array(3).fill(tops[0]));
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
  const heading = page.getByRole("heading", { name: text("footprint.title") });
  await expect(heading).toBeVisible();
  const back = page.getByRole("button", { name: text("common.back"), exact: true });
  const [arrow, line] = [await back.boundingBox(), await heading.boundingBox()];
  expect([arrow?.x, arrow?.width], "the arrow at the start").toEqual([line?.x, arrow?.height]);
  await expectAccessible(page, "footprint");
  await walkScreen(page, "footprint");
});
