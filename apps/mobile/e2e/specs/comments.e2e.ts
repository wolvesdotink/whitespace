// Comments: an author and a writer in the test's process, a comment the
// test hub's stand-in reviewer publishes, and a reader who opens the post's
// comments from its control and reads the comment that verified.

import type { Page } from "@playwright/test";
import { createApiClient } from "@whitespace/api-client";
import { fromHex, loadCrypto, sendComment, systemClock } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { expect, test } from "../fixtures";
import { followLink, newProfile, openAccountPage, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

test.use({ hubEnv: { WS_TEST_HUB_REVIEWER: "pass" } });

async function axe(page: Page, screen: string): Promise<void> {
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `${screen} (${scheme})`);
  }
  await showScheme(page, null);
}

const BODY = "A post to answer.";
/** A word longer than a phone is wide, and an address that must stay text. */
const COMMENT = `Seen from https://example.org: ${"Donaudampfschifffahrt".repeat(4)}.`;

test("a reader opens a post's comments from the post and reads the comment that verified @desktop", async ({
  page,
  stack,
  shoot,
}) => {
  const crypto = await loadCrypto();
  const hub = { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") };
  const authorProfile = newProfile("Ada Author");
  const author = await imageAuthor(crypto, hub, authorProfile);
  const writerProfile = newProfile("Wren Writer");
  const writer = await imageAuthor(crypto, hub, writerProfile);
  const published = await author.publish(BODY, []);
  if (published.kind !== "published")
    throw new Error(`the post was not published: ${published.kind}`);
  const { postId } = published;
  const comment = writer.session.signComment(fromHex(postId), COMMENT, {
    language: "en",
    createdAt: systemClock(),
  });
  expect(await sendComment({ client: writer.client, comment })).toMatchObject({ ok: true });
  // The stand-in reviewer publishes it in its own time.
  const list = createApiClient({ baseUrl: stack.hubUrl });
  await expect
    .poll(async () => {
      const answer = await list.get("/comments/by-post/{post_id}", { path: { post_id: postId } });
      return answer.ok ? answer.data.comments.length : -1;
    })
    .toBe(1);

  await signedInAccount(page, newProfile("Rita Reader"));
  await openAccountPage(page, authorProfile.handle);
  const sent = recordHubRequests(page);
  const timeline = page.getByTestId("account-timeline");
  await expect(timeline.getByText(BODY, { exact: true })).toBeVisible();
  const link = timeline.getByRole("link", { name: text("comments.open"), exact: true });
  await expect(link).toHaveAttribute("href", `/post-comments/${postId}`);
  await shoot(page, "account page with the way to comments");
  await walkScreen(page, "account page with the way to comments");
  await axe(page, "account page with the way to comments");
  await followLink(
    page,
    link,
    () => link.click(),
    () => expect(page.getByRole("heading", { name: text("comments.title") })).toBeVisible(),
  );

  const comments = page.getByTestId("comments-timeline");
  const words = comments.getByText(COMMENT, { exact: true });
  await expect(words).toBeVisible();
  // The writer's words are text: the address in them is no link.
  await expect(comments.locator("a", { hasText: "example.org" })).toHaveCount(0);
  await expect(comments.getByText(writerProfile.name, { exact: true })).toBeVisible();
  await expect(page.getByTestId("comments-failed")).toHaveCount(0);
  await expect(page).toHaveTitle(text("comments.title"));
  // The list is the same for every reader, so the app asks for it unsigned.
  expect(
    sent
      .filter(({ path }) => path.startsWith("/comments/"))
      .map(({ method, path, signed }) => `${method} ${path} ${signed ? "signed" : "unsigned"}`),
  ).toEqual([`GET /comments/by-post/${postId} unsigned`]);
  await expectNoHorizontalOverflow(page, "comments");
  await shoot(page, "comments");
  await walkScreen(page, "comments");
  await axe(page, "comments");
});
