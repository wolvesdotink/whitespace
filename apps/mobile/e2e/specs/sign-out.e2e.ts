import { expect, test } from "../fixtures";
import { appReady, openDevice, openProfile, signedInAccount } from "../support/app";
import { text } from "../support/messages";
import { stored } from "../support/storage";

test("signing out on the device screen ends on the signed-out screen, also after a reload @desktop", async ({
  page,
  shoot,
}) => {
  await signedInAccount(page);
  await openProfile(page);
  await openDevice(page);
  await expect(page.getByRole("heading", { name: text("account.title") })).toBeVisible();
  await shoot(page, "device");
  await page.getByRole("button", { name: text("account.signOut") }).click();
  await expect(page.getByTestId("confirm-question")).toContainText(text("account.confirm"));
  await shoot(page, "device confirm");
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("account.signOut") })
    .click();
  await expect(page.getByTestId("signed-out")).toBeVisible({ timeout: 20_000 });
  await expect(page.getByRole("heading", { name: text("signedOut.title") })).toBeVisible();
  await expect(page.getByText(text("signedOut.body"))).toBeVisible();
  await shoot(page, "signed out");

  // The root key stays in this browser, as the identity protocol asks.
  expect((await stored(page)).keys).toContain("whitespace/secrets/account");

  await page.reload();
  await appReady(page);
  await expect(page.getByTestId("signed-out")).toBeVisible();
  await expect(page.getByRole("button", { name: text("signedOut.remove") })).toBeVisible();
});
