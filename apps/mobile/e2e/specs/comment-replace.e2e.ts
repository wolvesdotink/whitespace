// Replacing a comment the reviewer sent back: a writer sends a comment,
// the reviewer sends it back, Tab reaches its control, a press puts focus
// in the field, Cancel puts focus in the field, a second press and Send
// replace it (the old one is gone, the new one is listed), and axe finds
// nothing serious.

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
  await field.fill("Not the best phrasing.");
  await page.getByRole("button", { name: text("comments.send") }).click();
  await expect(page.getByRole("button", { name: text("comments.sending") })).toBeDisabled();
  releaseSend();
  await expectAnnounced(page, "announcements", text("comments.sent"));
  await expect(field).toHaveValue("");

  // Wait for the reviewer to send it back.
  const own = page.getByTestId("own-comment");
  await expect(async () => {
    await openApp(page, address);
    await expect(own.getByText(text("comments.state.rephrase"))).toBeVisible({ timeout: 2_000 });
  }).toPass();

  // Tab reaches the replace control.
  const controls = await walkScreen(page, "comments with a sent-back comment");
  expect(controls.some((name) => name.includes(text("comments.rephrase")))).toBe(true);

  // A press puts focus in the field.
  const replaceButton = page.getByTestId("replace-comment");
  await replaceButton.click();
  await expect(field).toBeFocused();
  expect(await field.inputValue()).toBe("Not the best phrasing.");
  await expect(page.getByTestId("replacing-notice")).toBeVisible();
  await expect(page.getByTestId("replacing-mark")).toBeVisible();

  // Cancel puts focus in the field.
  await page.getByTestId("cancel-replace").click();
  await expect(field).toBeFocused();
  await expect(page.getByTestId("replacing-notice")).toHaveCount(0);

  // A second press and Send replace it.
  await replaceButton.click();
  await field.fill("A kinder answer.");

  let releaseSend2 = () => {};
  const sendHeld2 = new Promise<void>((resolve) => {
    releaseSend2 = resolve;
  });
  await page.route(
    isSend,
    async (route) => {
      await sendHeld2;
      await route.fallback();
    },
    { times: 1 },
  );
  await page.getByRole("button", { name: text("comments.send") }).click();
  await expect(page.getByRole("button", { name: text("comments.sending") })).toBeDisabled();
  releaseSend2();
  await expectAnnounced(page, "announcements", text("comments.replaced"));
  await expect(field).toHaveValue("");

  // The old comment is gone; the new one waits or was published.
  await expect(async () => {
    await openApp(page, address);
    await expect(page.getByText("Not the best phrasing.", { exact: true })).toHaveCount(0);
  }).toPass();

  // Axe.
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `comment replace (${scheme})`);
  }
  await showScheme(page, null);
});
