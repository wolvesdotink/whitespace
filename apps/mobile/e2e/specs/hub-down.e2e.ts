import { expect, test } from "../fixtures";
import {
  appReady,
  expectProfileHeader,
  expectWelcome,
  openApp,
  signedInAccount,
} from "../support/app";
import { hubDown } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

test("a creation while the hub does not answer says so, and creating works once it is back", async ({
  page,
  shoot,
}) => {
  await openApp(page);
  await expectWelcome(page);
  // The button comes with the terms, which the hub must still answer.
  await expect(page.getByRole("button", { name: text("welcome.create") })).toBeVisible();
  const back = await hubDown(page);
  await page.getByRole("button", { name: text("welcome.create") }).click();
  await expect(page.getByText(text("problem.unreachable"))).toBeVisible();
  await expect(page.getByTestId("welcome")).toBeVisible();
  await shoot(page, "welcome hub did not answer");
  await walkScreen(page, "welcome, hub did not answer");

  await back();
  await page.getByRole("button", { name: text("welcome.create") }).click();
  await expect(page.getByTestId("recovery")).toBeVisible({ timeout: 30_000 });
});

test("the profile tab says the hub did not answer, and Try again works once it is back", async ({
  page,
  shoot,
}) => {
  const profile = await signedInAccount(page);
  const back = await hubDown(page);
  await page.reload();
  await appReady(page);
  await page.getByRole("tab", { name: new RegExp(`^${text("tabs.profile")}`) }).click();
  // The header, the organisations and the timeline each say it, each with its
  // own way to try again. The home tab says it too, but it is `inert` behind
  // this one, which Playwright's roles do not leave out.
  const screen = page.getByTestId("own-timeline");
  const notices = screen.getByRole("alert").filter({ hasText: text("problem.unreachable") });
  await expect(notices).toHaveCount(3);
  // The gear stays, so the device can still sign out.
  await expect(page.getByRole("button", { name: text("ownProfile.account") })).toBeVisible();
  await shoot(page, "profile hub did not answer");
  await walkScreen(page, "profile, hub did not answer");

  await back();
  const again = screen.getByRole("button", { name: text("common.tryAgain") });
  await again.first().click();
  await expectProfileHeader(page, profile);
  await expect(notices).toHaveCount(2);
  await again.first().click();
  await expect(notices).toHaveCount(1);
  await again.click();
  await expect(notices).toHaveCount(0);
  await expect(page.getByTestId("own-timeline")).toBeVisible();
});
