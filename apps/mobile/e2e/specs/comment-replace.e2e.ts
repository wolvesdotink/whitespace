// Replacing a comment the reviewer sent back: a writer sends a comment,
// the reviewer sends it back, Tab reaches its control, the writer appeals
// it and sees the open sentence, a press puts focus in the field, Cancel
// puts focus in the field, a second press and Send replace it (the old
// one is gone, the new one is listed), and axe finds nothing serious.

import type { Page } from "@playwright/test";
import { loadCrypto } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { expect, test } from "../fixtures";
import { newProfile, openApp, signedInAccount } from "../support/app";
import { expectAccessible } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

test.use({ hubEnv: { WS_TEST_HUB_REVIEWER: "rephrase" } });

/**
 * Holds the reads of the person's own comments. The reviewer can be done
 * before the first of them, and the page then says its result in place of
 * what it said about the sending.
 */
async function holdOwnComments(page: Page): Promise<() => void> {
  let release = () => {};
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route(
    (url) => url.pathname === "/comments/mine",
    async (route) => {
      await held;
      await route.fallback();
    },
  );
  return release;
}

test("a writer replaces a comment the reviewer sent back @desktop", async ({ page, stack }) => {
  const crypto = await loadCrypto();
  const hub = { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") };
  const author = await imageAuthor(crypto, hub, newProfile("Ada Author"));
  const published = await author.publish("A post to answer.", []);
  if (published.kind !== "published")
    throw new Error(`the post was not published: ${published.kind}`);
  const address = `/post-comments/${published.postId}`;

  await signedInAccount(page, newProfile("Wren Writer"));
  await openApp(page, address);
  const field = page.getByLabel(text("comments.label"));
  await expect(field).toBeVisible();

  // Send a comment; the reviewer sends it back.
  await field.fill("Not the best phrasing.");
  const showSentBack = await holdOwnComments(page);
  await page.getByRole("button", { name: text("comments.send") }).click();
  await expectAnnounced(page, "announcements", text("comments.sent"));
  showSentBack();
  await expect(field).toHaveValue("");

  // The page says by itself that the reviewer sent it back.
  const own = page.getByTestId("own-comment");
  await expect(own.getByText(text("comments.state.rephrase"))).toBeVisible({ timeout: 20_000 });

  // The menu ends the row of the state, whatever room the buttons take.
  const menu = await own.getByRole("button", { name: text("commentMenu.label") }).boundingBox();
  const button = await page.getByTestId("replace-comment").boundingBox();
  expect(menu && button && menu.y + menu.height <= button.y).toBe(true);

  // Tab reaches the replace control.
  const controls = await walkScreen(page, "comments with a sent-back comment");
  expect(controls.some((name) => name.includes(text("comments.rephrase")))).toBe(true);

  // The writer appeals the sent-back comment by keyboard.
  await page.getByTestId("appeal-comment").focus();
  await page.keyboard.press("Enter");
  const confirmButton = page.getByTestId("confirm").getByRole("button", {
    name: text("comments.appeal"),
  });
  await expect(confirmButton).toBeVisible();
  await confirmButton.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("appeal-open")).toBeVisible();
  await expectAnnounced(page, "announcements", text("comments.appealOpen"));

  // A press puts focus in the field.
  const replaceButton = page.getByTestId("replace-comment");
  await replaceButton.click();
  await expect(field).toBeFocused();
  expect(await field.inputValue()).toBe("Not the best phrasing.");
  await expect(page.getByTestId("replacing-notice")).toBeVisible();
  await expect(page.getByTestId("replacing-mark")).toBeVisible();

  // Axe while replacing mode is on screen.
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `comment replace (${scheme})`);
  }
  await showScheme(page, null);

  // Cancel puts focus in the field.
  await page.getByTestId("cancel-replace").click();
  await expect(field).toBeFocused();
  await expect(page.getByTestId("replacing-notice")).toHaveCount(0);

  // A second press and Send replace it.
  await replaceButton.click();
  await field.fill("A kinder answer.");
  const showReplaced = await holdOwnComments(page);

  const isSend = (url: URL) => /^\/comments\/[0-9a-f]{66}$/.test(url.pathname);
  let releaseSend = () => {};
  const sendHeld = new Promise<void>((resolve) => {
    releaseSend = resolve;
  });
  await page.route(
    isSend,
    async (route) => {
      await sendHeld;
      await route.fallback();
    },
    { times: 1 },
  );
  await page.getByRole("button", { name: text("comments.send") }).click();
  await expect(page.getByRole("button", { name: text("comments.sending") })).toBeDisabled();
  await expect(page.getByTestId("cancel-replace")).toBeDisabled();
  releaseSend();
  await expectAnnounced(page, "announcements", text("comments.replaced"));
  showReplaced();
  await expect(field).toHaveValue("");

  // The old comment is gone; the new one is listed.
  await expect(own.getByText("A kinder answer.")).toBeVisible();
  await expect(page.getByText("Not the best phrasing.", { exact: true })).toHaveCount(0);
});
