import { expect, test } from "../fixtures";
import {
  expectTabs,
  expectWelcome,
  hubSignOut,
  newProfile,
  openApp,
  shownPhrase,
} from "../support/app";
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
  await expect(page.getByTestId("profile-handle")).toBeVisible({ timeout: 30_000 });

  await walkScreen(page, "profile step");
  await tabTo(page, exact(text("profileForm.handle")));
  await page.keyboard.type(profile.handle);
  await tabTo(page, exact(text("profileForm.name")));
  await page.keyboard.type(profile.name);
  await shoot(page, "profile step focus");
  await tabTo(page, exact(text("profileSetup.save")));
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("recovery")).toBeVisible();

  await walkScreen(page, "recovery");
  await tabTo(page, exact(text("recovery.later")));
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await tabTo(page, exact(text("common.cancel")));
  await page.keyboard.press("Enter");
  // The grey button says why it is grey, also to somebody who only tabs.
  await tabTo(page, exact(text("recovery.written")));
  await expect(page.locator(":focus")).toHaveAccessibleDescription(
    text("recovery.showFirst", { button: text("recovery.show") }),
  );
  await tabTo(page, exact(text("recovery.show")));
  await page.keyboard.press("Enter");
  const phrase = await shownPhrase(page);
  await walkScreen(page, "recovery words");
  await tabTo(page, exact(text("recovery.written")));
  await page.keyboard.press("Enter");
  await tabTo(page, exact(text("phrase.field")));
  await page.keyboard.type(phrase);
  await walkScreen(page, "recovery check");
  await tabTo(page, exact(text("recovery.finish")));
  await page.keyboard.press("Enter");
  await expectTabs(page);

  // The empty feed comes from the hub after the tabs show.
  await expect(page.getByRole("button", { name: text("feed.emptyAction") })).toBeVisible();
  await walkScreen(page, "home");
  // The tab bar is one stop; the arrow keys and End move within it.
  await tabTo(page, /^tab "/);
  await page.keyboard.press("End");
  await page.keyboard.press("ArrowLeft");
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

  await tabTo(page, exact(text("ownProfile.account")));
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("account")).toBeVisible();
  await walkScreen(page, "account");

  // The app README: the question takes the place of the button, focus moves
  // to it, and back to the button on "Cancel".
  await tabTo(page, exact(text("account.signOut")), 30);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await shoot(page, "confirm focus");
  await walkScreen(page, "account confirm");
  await tabTo(page, exact(text("common.cancel")), 40);
  await page.keyboard.press("Enter");
  await expect(page.getByRole("button", { name: text("account.signOut") })).toBeFocused();

  await page.keyboard.press("Enter");
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await tabTo(page, exact(text("account.signOut")));
  const atHub = hubSignOut(page);
  await page.keyboard.press("Enter");
  await atHub;
  await expect(page.getByTestId("welcome-ended")).toBeVisible({ timeout: 20_000 });
});
