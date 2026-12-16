import { expect, test } from "../fixtures";
import { expectTabs, expectWelcome, hubSignOut, newProfile, openApp } from "../support/app";
import { tabTo, walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

function exact(value: string): RegExp {
  return new RegExp(`"${value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}"$`);
}

test("every screen from onboarding to signing out works with the keyboard alone, with visible focus @desktop", async ({
  page,
  shoot,
}) => {
  const profile = newProfile("Kim Keys");
  await openApp(page);
  await expectWelcome(page);
  await expect(page.getByRole("button", { name: text("welcome.create") })).toBeEnabled();
  await walkScreen(page, "welcome");
  await tabTo(page, exact(text("welcome.create")));
  await shoot(page, "welcome focus");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("recovery")).toBeVisible({ timeout: 30_000 });

  await walkScreen(page, "recovery");
  await tabTo(page, exact(text("recovery.confirm")));
  await page.keyboard.press("Space");
  await expect(page.getByRole("checkbox", { name: text("recovery.confirm") })).toBeChecked();
  await shoot(page, "recovery focus");
  await walkScreen(page, "recovery ticked");
  await tabTo(page, exact(text("recovery.continue")));
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("profile-handle")).toBeVisible();

  await walkScreen(page, "profile step");
  await tabTo(page, exact(text("profileForm.handle")));
  await page.keyboard.type(profile.handle);
  await tabTo(page, exact(text("profileForm.name")));
  await page.keyboard.type(profile.name);
  await shoot(page, "profile step focus");
  await tabTo(page, exact(text("profileSetup.save")));
  await page.keyboard.press("Enter");
  await expectTabs(page);

  // The stories row and the empty feed come from the hub after the tabs show.
  await expect(page.getByTestId("story-own")).toBeVisible();
  await expect(page.getByRole("button", { name: text("feed.emptyAction") })).toBeVisible();
  await walkScreen(page, "home");
  // The tab bar is one stop; the arrow keys and End move within it.
  await tabTo(page, /^tab "/);
  await page.keyboard.press("End");
  await expect(
    page.getByRole("tab", { name: new RegExp(`^${text("tabs.profile")}`) }),
  ).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("profile-header")).toBeVisible();

  await expect(page.getByTestId("own-timeline")).toBeVisible();
  await walkScreen(page, "profile");
  await tabTo(page, exact(text("ownProfile.edit")));
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("profile-handle")).toBeVisible();
  await walkScreen(page, "edit profile");
  await tabTo(page, exact(text("common.cancel")));
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("profile-header")).toBeVisible();

  await tabTo(page, exact(text("ownProfile.device")));
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("account")).toBeVisible();
  await walkScreen(page, "device");

  // The app README: the question takes the place of the button, focus moves
  // to it, and back to the button on "Cancel".
  await tabTo(page, exact(text("account.signOut")));
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await shoot(page, "confirm focus");
  await walkScreen(page, "device confirm");
  await tabTo(page, exact(text("common.cancel")));
  await page.keyboard.press("Enter");
  await expect(page.getByRole("button", { name: text("account.signOut") })).toBeFocused();

  await page.keyboard.press("Enter");
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await tabTo(page, exact(text("account.signOut")));
  const atHub = hubSignOut(page);
  await page.keyboard.press("Enter");
  await atHub;
  await expect(page.getByTestId("signed-out")).toBeVisible({ timeout: 20_000 });
  await walkScreen(page, "signed out");
});
