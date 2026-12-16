import { expect, test } from "../fixtures";
import {
  appReady,
  expectProfileHeader,
  newProfile,
  openProfile,
  uniqueHandle,
} from "../support/app";
import { expectNoHorizontalOverflow } from "../support/checks";
import { text } from "../support/messages";

test.describe("in German", () => {
  test.use({ locale: "de-DE" });

  test("onboarding reads in German and fits 360 wide", async ({ page, shoot }) => {
    const de = "de" as const;
    await page.goto("/");
    await appReady(page);
    await expect(page.locator("html")).toHaveAttribute("lang", "de");
    await expect(
      page.getByRole("heading", { name: text("welcome.title", undefined, de) }),
    ).toBeVisible();
    await expectNoHorizontalOverflow(page, "welcome");
    await shoot(page, "welcome");
    await page.getByRole("button", { name: text("welcome.create", undefined, de) }).click();
    await expect(page.getByTestId("recovery")).toBeVisible({ timeout: 30_000 });
    await expectNoHorizontalOverflow(page, "recovery");
    await shoot(page, "recovery");
    await page.getByRole("checkbox", { name: text("recovery.confirm", undefined, de) }).click();
    await page.getByRole("button", { name: text("recovery.continue", undefined, de) }).click();
    await expect(page.getByTestId("profile-handle")).toBeVisible();
    await expectNoHorizontalOverflow(page, "profile step");
    await shoot(page, "profile step");
    const profile = newProfile("Jördis Übermaß-Beispielname");
    await page.getByTestId("profile-handle").fill(profile.handle);
    await page.getByTestId("profile-name").fill(profile.name);
    await page.getByRole("button", { name: text("profileSetup.save", undefined, de) }).click();
    await openProfile(page, de);
    await expectProfileHeader(page, profile);
    await expectNoHorizontalOverflow(page, "profile");
    await shoot(page, "profile");
  });
});

test("a right-to-left name shows in full and fits 360 wide", async ({ page, shoot }) => {
  const profile = { handle: uniqueHandle(), name: "ليلى نموذج من مدينة بعيدة جداً" };
  await page.goto("/");
  await appReady(page);
  await page.getByRole("button", { name: text("welcome.create") }).click();
  await expect(page.getByTestId("recovery")).toBeVisible({ timeout: 30_000 });
  await page.getByRole("checkbox", { name: text("recovery.confirm") }).click();
  await page.getByRole("button", { name: text("recovery.continue") }).click();
  await page.getByTestId("profile-handle").fill(profile.handle);
  await page.getByTestId("profile-name").fill(profile.name);
  await expectNoHorizontalOverflow(page, "profile step");
  await shoot(page, "profile step");
  await page.getByRole("button", { name: text("profileSetup.save") }).click();
  await openProfile(page);
  await expectProfileHeader(page, profile);
  await expectNoHorizontalOverflow(page, "profile");
  await shoot(page, "profile");
});
