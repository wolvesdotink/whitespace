// Deleting an own post: the question takes the button's place and focus,
// Cancel keeps the post, Delete removes it from the timeline and the hub.
// While the deletion runs and after it fails, focus stays in the menu.

import type { Route } from "@playwright/test";
import { expect, test } from "../fixtures";
import { appReady, openProfile, ownPost, signedInAccount, writePost } from "../support/app";
import { hubAccountOf, hubPostIds, isHubRequest } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

test("a post is deleted only after its question, from the timeline and the hub @desktop", async ({
  page,
  stack,
  shoot,
}) => {
  const profile = await signedInAccount(page);
  const account = await hubAccountOf(stack.hubUrl, profile.handle);
  await writePost(page, "A post that stays.");
  await writePost(page, "A post to delete.");
  const [doomedId, keptId] = await hubPostIds(stack.hubUrl, account);

  // Newest first: the first menu is the newer post's.
  const menu = page
    .getByTestId("own-timeline")
    .getByRole("button", { name: text("postMenu.label") })
    .first();
  await menu.click();
  await expect(menu).toHaveAttribute("aria-expanded", "true");
  const remove = page.getByRole("button", { name: text("postMenu.delete") });
  await remove.click();
  const question = page.getByTestId("confirm-question");
  await expect(question).toBeFocused();
  await expect(question).toHaveText(text("postMenu.confirm"));
  await shoot(page, "delete question");
  await walkScreen(page, "profile with the delete question");

  // Cancel keeps the post and gives focus back to the button that asked.
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("common.cancel") })
    .click();
  await expect(remove).toBeFocused();
  await expect(ownPost(page, "A post to delete.")).toBeVisible();
  expect(await hubPostIds(stack.hubUrl, account)).toEqual([doomedId, keptId]);

  await remove.click();
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("postMenu.delete") })
    .click();
  await expect(ownPost(page, "A post to delete.")).toHaveCount(0);
  await expect(ownPost(page, "A post that stays.")).toBeVisible();
  // The focused menu left with its post: focus moves to the start of the list.
  await expect(page.getByTestId("own-timeline").getByTestId("timeline-start")).toBeFocused();
  await expectAnnounced(page, "announcements", text("postMenu.deleted"));
  expect(await hubPostIds(stack.hubUrl, account)).toEqual([keptId]);
  await shoot(page, "after the deletion");

  // A reload reads the hub again.
  await page.reload();
  await appReady(page);
  await openProfile(page);
  await expect(ownPost(page, "A post that stays.")).toBeVisible();
  await expect(ownPost(page, "A post to delete.")).toHaveCount(0);
});

test("focus stays on the question while a deletion runs, and moves to Try again when it fails", async ({
  page,
  stack,
}) => {
  const profile = await signedInAccount(page);
  const account = await hubAccountOf(stack.hubUrl, profile.handle);
  await writePost(page, "A post that stays.");
  // The deletion waits until the test lets it fail, as on a lost connection.
  let fail = () => {};
  const failing = new Promise<void>((resolve) => {
    fail = resolve;
  });
  await page.route(isHubRequest, async (route: Route) => {
    if (route.request().method() !== "DELETE") return route.fallback();
    await failing;
    await route.abort("connectionreset");
  });

  const menu = page
    .getByTestId("own-timeline")
    .getByRole("button", { name: text("postMenu.label") });
  await menu.click();
  await page.getByRole("button", { name: text("postMenu.delete") }).click();
  const confirm = page
    .getByTestId("confirm")
    .getByRole("button", { name: text("postMenu.delete") });
  await confirm.focus();
  await page.keyboard.press("Enter");
  // The question's buttons are disabled while it runs; focus stays in it.
  await expect(confirm).toBeDisabled();
  await expect(page.getByTestId("confirm-question")).toBeFocused();

  fail();
  const retry = page.getByRole("button", { name: text("common.tryAgain") });
  await expect(retry).toBeFocused();
  // So Escape closes the menu again, with focus on its button.
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("post-menu")).toHaveCount(0);
  await expect(menu).toBeFocused();
  expect(await hubPostIds(stack.hubUrl, account)).toHaveLength(1);
});
