// The page for an address the app does not have.

import { expect, test } from "../fixtures";
import { openApp, signedInAccount } from "../support/app";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

test("an address the app does not have says so and leads home", async ({ page, shoot }) => {
  await signedInAccount(page);
  await openApp(page, "/no/such/page");
  await expect(page.getByRole("heading", { name: text("notFound.body") })).toBeVisible();
  await shoot(page, "not found");
  await walkScreen(page, "not found");
  await page.getByRole("link", { name: text("notFound.home") }).click();
  // The link pushes the home screen; the page below it stays in the stack,
  // inert, as every screen under another does.
  await expect(page.getByRole("heading", { name: text("feed.title") })).toBeVisible();
});
