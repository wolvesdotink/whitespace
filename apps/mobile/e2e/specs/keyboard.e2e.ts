import { expect, test } from "../fixtures";
import { expectTabs, newProfile, openApp } from "../support/app";
import { tabTo } from "../support/keyboard";
import { text } from "../support/messages";

function exact(value: string): RegExp {
  return new RegExp(`"${value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}"$`);
}

test("onboarding, the profile and signing out work with the keyboard alone, with visible focus @desktop", async ({
  page,
  shoot,
}) => {
  const profile = newProfile("Kim Keys");
  await openApp(page);
  await tabTo(page, exact(text("welcome.create")));
  await shoot(page, "welcome focus");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("recovery")).toBeVisible({ timeout: 30_000 });

  await tabTo(page, exact(text("recovery.confirm")));
  await page.keyboard.press("Space");
  await expect(page.getByRole("checkbox", { name: text("recovery.confirm") })).toBeChecked();
  await shoot(page, "recovery focus");
  await tabTo(page, exact(text("recovery.continue")));
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("profile-handle")).toBeVisible();

  await tabTo(page, exact(text("profileForm.handle")));
  await page.keyboard.type(profile.handle);
  await tabTo(page, exact(text("profileForm.name")));
  await page.keyboard.type(profile.name);
  await shoot(page, "profile step focus");
  await tabTo(page, exact(text("profileSetup.save")));
  await page.keyboard.press("Enter");
  await expectTabs(page);

  // The tab bar is one stop; the arrow keys and End move within it.
  await tabTo(page, /^tab "/);
  await page.keyboard.press("End");
  await expect(
    page.getByRole("tab", { name: new RegExp(`^${text("tabs.profile")}`) }),
  ).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("profile-header")).toBeVisible();
  await tabTo(page, exact(text("ownProfile.device")));
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("account")).toBeVisible();

  // The app README: the question takes the place of the button, focus moves
  // to it, and back to the button on "Cancel".
  const trigger = await tabTo(page, exact(text("account.signOut")));
  expect(trigger.length).toBeGreaterThan(0);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await shoot(page, "confirm focus");
  await tabTo(page, exact(text("common.cancel")));
  await page.keyboard.press("Enter");
  await expect(page.getByRole("button", { name: text("account.signOut") })).toBeFocused();

  await page.keyboard.press("Enter");
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await tabTo(page, exact(text("account.signOut")));
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("signed-out")).toBeVisible({ timeout: 20_000 });
});
