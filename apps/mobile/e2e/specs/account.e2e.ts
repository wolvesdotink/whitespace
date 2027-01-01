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
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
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
  // The hub serves a day once it is over, so an answer stands in for one with 5 GB kept.
  await page.route("**/costs/usage*", (route) =>
    route.fulfill({
      json: {
        days: [
          {
            day: "2026-11-30",
            stored_byte_seconds: "432000000000000",
            served_bytes: "52428800",
            transcode_milliseconds: "0",
          },
        ],
        next_before: null,
      },
    }),
  );
  await openAccount(page);
  await page.getByRole("button", { name: text("footprint.link") }).click();
  const heading = page.getByRole("heading", { name: text("footprint.title") });
  await expect(heading).toBeVisible();
  const back = page.getByRole("button", { name: text("common.back"), exact: true });
  const [arrow, line] = [await back.boundingBox(), await heading.boundingBox()];
  expect([arrow?.x, arrow?.width], "the arrow at the start").toEqual([line?.x, arrow?.height]);
  const summary = page.getByTestId("footprint-summary");
  await summary.getByRole("button", { name: text("electricity.how") }).click();
  await expect(summary).toContainText("in 1 to 10 hours");
  await expect(summary.getByText(text("footprint.electricityWhySent"))).toBeVisible();
  await expectAccessible(page, "footprint");
  await walkScreen(page, "footprint");
  await shoot(page, "footprint");
  // 200 percent zoom of 360.
  await page.setViewportSize({ width: 180, height: 780 });
  await expectNoHorizontalOverflow(page, "footprint at 180");
  await shoot(page, "footprint at 180");
});
