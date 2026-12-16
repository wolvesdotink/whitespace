// The screens with little on them: the Messages tab and the page for an
// address the app does not have.

import { expect, test } from "../fixtures";
import { openApp, openTab, signedInAccount } from "../support/app";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

test("the Messages tab says that messages are not built yet", async ({ page, shoot }) => {
  await signedInAccount(page);
  await openTab(page, "tabs.messages");
  await expect(page.getByRole("heading", { name: text("messages.title") })).toBeVisible();
  await expect(page.getByText(text("messages.body"))).toBeVisible();
  await shoot(page, "messages");
  await walkScreen(page, "messages");
});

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
