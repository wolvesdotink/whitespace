// Comments: an author in a browser of their own and a writer in the test's
// process, a comment the test hub's stand-in reviewer publishes, and a
// reader who opens the post's comments from its control, reads the comment
// that verified, reports it and finds the report under "Your reports",
// while the author hides it and shows it again; and a writer in the
// browser who sends a comment, sees what became of it, and deletes it.

import type { Page } from "@playwright/test";
import { createApiClient } from "@whitespace/api-client";
import { fromHex, loadCrypto, sendComment, systemClock } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { expect, test } from "../fixtures";
import {
  followLink,
  isolated,
  newProfile,
  openAccount,
  openAccountPage,
  openApp,
  openProfile,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { ownAuthor, recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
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

test("a reader opens a post's comments from the post, reads the comment that verified, and reports it, which the author hides and shows again @desktop", async ({
  page,
  stack,
  shoot,
  newContext,
}) => {
  const crypto = await loadCrypto();
  const hub = { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") };
  const authorProfile = newProfile("Ada Author");
  const ada = await secondAccount(newContext, authorProfile);
  const author = await ownAuthor(ada.page, crypto, stack);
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
  let commentId = "";
  await expect
    .poll(async () => {
      const answer = await list.get("/comments/by-post/{post_id}", { path: { post_id: postId } });
      commentId = answer.ok ? (answer.data.comments[0]?.comment_id ?? "") : "";
      return commentId;
    })
    .not.toBe("");

  await signedInAccount(page, newProfile("Rita Reader"));
  await openAccountPage(page, authorProfile.handle);
  const sent = recordHubRequests(page);
  const timeline = page.getByTestId("account-timeline");
  await expect(timeline.getByText(BODY, { exact: true })).toBeVisible();
  const link = timeline.getByRole("link", { name: text("comments.open"), exact: true });
  await expect(link).toHaveAttribute("href", `/post-comments/${postId}?author=${author.account}`);
  await shoot(page, "account page with the way to comments");
  await walkScreen(page, "account page with the way to comments");
  await axe(page, "account page with the way to comments");
  const listRead = page.waitForRequest(
    (request) => new URL(request.url()).pathname === `/comments/by-post/${postId}`,
  );
  await followLink(
    page,
    link,
    () => link.click(),
    () => expect(page.getByRole("heading", { name: text("comments.title") })).toBeVisible(),
  );
  // The screen's address names the post's author: no request carries it.
  expect((await (await listRead).allHeaders())["referer"]).toBeUndefined();

  const comments = page.getByTestId("comments-timeline");
  const words = comments.getByText(COMMENT, { exact: true });
  await expect(words).toBeVisible();
  // The writer's words are text: the address in them is no link.
  await expect(comments.locator("a", { hasText: "example.org" })).toHaveCount(0);
  await expect(comments.getByText(writerProfile.name, { exact: true })).toBeVisible();
  await expect(page.getByTestId("comments-failed")).toHaveCount(0);
  await expect(page).toHaveTitle(text("comments.title"));
  // The list is the same for every reader, so the app asks for it
  // unsigned; the reader's own comments are theirs alone, and signed.
  expect(
    sent
      .filter(({ path }) => path.startsWith("/comments/"))
      .map(({ method, path, signed }) => `${method} ${path} ${signed ? "signed" : "unsigned"}`)
      .sort(),
  ).toEqual([`GET /comments/by-post/${postId} unsigned`, "GET /comments/mine?limit=50 signed"]);
  await expectNoHorizontalOverflow(page, "comments");
  await shoot(page, "comments");
  await walkScreen(page, "comments");
  await axe(page, "comments");

  // The author hides the comment from their own post's way in. The list
  // every reader asks for, unsigned, then lacks it, until the author shows
  // it again from the comments they hid.
  const publicIds = async () => {
    const answer = await list.get("/comments/by-post/{post_id}", { path: { post_id: postId } });
    return answer.ok ? answer.data.comments.map((entry) => entry.comment_id) : null;
  };
  const byWriter = { name: isolated(writerProfile.name) };
  await openProfile(ada.page);
  await ada.page
    .getByTestId("own-timeline")
    .getByRole("link", { name: text("comments.open"), exact: true })
    .click();
  const authorList = ada.page.getByTestId("comments-timeline");
  const hide = authorList.getByRole("button", { name: text("comments.hideName", byWriter) });
  await expect(hide).toBeVisible();
  // The author pins it: every reader's list says so, until they hide it.
  await authorList.getByRole("button", { name: text("comments.pinName", byWriter) }).click();
  await expect(authorList.getByTestId("pinned")).toBeVisible();
  await expectAnnounced(ada.page, "announcements", text("comments.pinnedNow"));
  await expect(authorList.getByTestId("timeline-start")).toBeFocused();
  const pinnedId = async () => {
    const answer = await list.get("/comments/by-post/{post_id}", { path: { post_id: postId } });
    return answer.ok ? (answer.data.pinned?.comment_id ?? null) : undefined;
  };
  expect(await pinnedId()).toBe(commentId);
  await shoot(ada.page, "a pinned comment");
  await walkScreen(ada.page, "comments of the own post");
  await hide.click();
  await ada.page
    .getByTestId("confirm")
    .getByRole("button", { name: text("comments.hide") })
    .click();
  await expect(authorList.getByText(COMMENT, { exact: true })).toHaveCount(0);
  await expect(authorList.getByTestId("timeline-start")).toBeFocused();
  expect(await publicIds()).toEqual([]);
  await ada.page.getByRole("link", { name: text("comments.hiddenTitle") }).click();
  const hidden = ada.page.getByTestId("hidden-comments-timeline");
  await expect(hidden.getByText(COMMENT, { exact: true })).toBeVisible();
  await walkScreen(ada.page, "hidden comments");
  await axe(ada.page, "hidden comments");
  await hidden.getByRole("button", { name: text("comments.showAgainName", byWriter) }).click();
  await expect(hidden.getByText(text("comments.hiddenEmptyTitle"))).toBeVisible();
  await expectAnnounced(ada.page, "announcements", text("comments.shownAgain"));
  expect(await publicIds()).toEqual([commentId]);
  expect(await pinnedId()).toBeNull();

  // The author sets who can comment on the comments screen, reached by going
  // back from the hidden comments. For followers, the reader reads so above
  // the field. For nobody, the closed notice takes the field's place.
  await ada.page.getByRole("button", { name: text("common.back") }).click();
  const from = (who: string) => ada.page.getByTestId(`comments-from-${who}`);
  await from("followers").click();
  await expectAnnounced(ada.page, "announcements", text("comments.nowFollowers"));
  await walkScreen(ada.page, "comments of an own post");
  await axe(ada.page, "comments of an own post");
  await openApp(page, `/post-comments/${postId}?author=${author.account}`);
  await expect(page.getByTestId("followers-notice")).toBeVisible();
  await expect(page.getByTestId("comment-writer")).toBeVisible();
  await from("nobody").click();
  await expect(ada.page.getByTestId("closed-notice")).toBeVisible();
  await expect(from("nobody")).toHaveAttribute("aria-pressed", "true");
  await expect(ada.page.getByTestId("comment-writer")).toHaveCount(0);
  await expectAnnounced(ada.page, "announcements", text("comments.nowNobody"));
  // The reader also sees the closed form.
  await openApp(page, `/post-comments/${postId}?author=${author.account}`);
  await expect(page.getByTestId("closed-notice")).toBeVisible();
  await expect(page.getByTestId("comment-writer")).toHaveCount(0);
  // The author lets everyone comment again.
  await from("everyone").click();
  await expect(ada.page.getByTestId("closed-notice")).toHaveCount(0);
  await expect(ada.page.getByTestId("comment-writer")).toBeVisible();
  await expectAnnounced(ada.page, "announcements", text("comments.nowEveryone"));

  // The writer's comment offers Report, named with whose comment it is.
  // Opening the form sends nothing; "Send report" one signed request
  // that names the comment beside its post.
  const report = comments.getByRole("link", {
    name: text("report.openCommentName", { name: isolated(writerProfile.name) }),
  });
  await expect(report).toHaveAttribute("href", `/report/${postId}?comment=${commentId}`);
  const reporting = recordHubRequests(page);
  await report.click();
  const form = page.getByTestId("report");
  await expect(page.locator(":focus")).toHaveText(text("report.commentTitle"));
  await expect(form.getByText(text("report.commentIntro"))).toBeVisible();
  await form.getByRole("button", { name: text("report.category.spam") }).click();
  await form.getByRole("button", { name: text("report.ground.guideline") }).click();
  await form.getByLabel(text("report.explanation")).fill("Advertises a site.");
  expect(reporting).toEqual([]);
  await walkScreen(page, "comment report form");
  await expectAccessible(page, "comment report form");
  const request = page.waitForRequest((r) => new URL(r.url()).pathname === "/moderation/reports");
  await form.getByRole("button", { name: text("report.send") }).click();
  expect((await request).postDataJSON()).toEqual({
    post_id: postId,
    comment_id: commentId,
    category: "spam",
    ground: "guideline",
    explanation: "Advertises a site.",
  });
  await expect(form.getByTestId("report-result")).toBeFocused();
  const reference = await form.getByTestId("report-reference").textContent();
  expect(reporting).toEqual([{ method: "POST", path: "/moderation/reports", signed: true }]);

  // "Your reports" shows it as a report of a comment, not decided yet.
  await openApp(page);
  await openProfile(page);
  // The profile has read its posts, so no request of its own follows.
  await expect(page.getByText(text("timeline.emptyTitle"))).toBeVisible();
  await openAccount(page);
  const reading = recordHubRequests(page);
  await page.getByRole("button", { name: text("reports.link") }).click();
  const entry = page.getByTestId("report");
  const reason = text("reports.category", { category: text("report.category.spam") });
  await expect(entry.getByText(reason, { exact: true })).toBeVisible();
  await expect(entry.getByRole("link", { name: text("comments.open") })).toHaveAttribute(
    "href",
    `/post-comments/${postId}`,
  );
  await expect(entry.getByText(text("reports.open"))).toBeVisible();
  await expect(entry.getByText(reference ?? "-", { exact: true })).toBeVisible();
  expect(reading).toEqual([{ method: "GET", path: "/moderation/reports", signed: true }]);
  await expectAccessible(page, "reports with a report of a comment");
});

test("a writer sends a comment, sees it wait or published, reads it in the list and deletes it @desktop", async ({
  page,
  stack,
  shoot,
}) => {
  const crypto = await loadCrypto();
  const hub = { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") };
  const author = await imageAuthor(crypto, hub, newProfile("Ada Author"));
  const published = await author.publish(BODY, []);
  if (published.kind !== "published")
    throw new Error(`the post was not published: ${published.kind}`);
  const address = `/post-comments/${published.postId}`;
  const words = "The harbour looks calm today.";

  const writer = await signedInAccount(page, newProfile("Wren Writer"));
  await openApp(page, address);
  const field = page.getByLabel(text("comments.label"));
  await expect(field).toBeVisible();
  await walkScreen(page, "comments with the field");
  await axe(page, "comments with the field");

  // The hub's answer waits until the test saw the control say that it sends.
  const sent = recordHubRequests(page);
  let answer = () => {};
  const answered = new Promise<void>((resolve) => {
    answer = resolve;
  });
  const isSend = (url: URL) => /^\/comments\/[0-9a-f]{66}$/.test(url.pathname);
  await page.route(
    isSend,
    async (route) => {
      await answered;
      await route.fallback();
    },
    { times: 1 },
  );
  await field.fill(words);
  await page.getByRole("button", { name: text("comments.send") }).click();
  await expect(page.getByRole("button", { name: text("comments.sending") })).toBeDisabled();
  const ownRead = page.waitForResponse((response) =>
    new URL(response.url()).pathname.startsWith("/comments/mine"),
  );
  answer();
  await expectAnnounced(page, "announcements", text("comments.sent"));
  await expect(field).toHaveValue("");
  await expect(field).toBeFocused();
  await ownRead;
  // The stand-in reviewer may have published it before the own comments
  // were read; until then it waits.
  const own = page.getByTestId("own-comment");
  if ((await own.count()) > 0) {
    await expect(own).toContainText(text("comments.state.waiting"));
    await expect(own).toContainText(words);
    await shoot(page, "comments with an own comment waiting");
  }
  expect(
    sent
      .filter(({ method }) => method === "PUT")
      .map(({ path, signed }) => `${path.replace(/[0-9a-f]{66}/, "<id>")} ${signed}`),
  ).toEqual(["/comments/<id> true"]);

  // Once published, it shows in the list by itself with its writer's name,
  // which only the list shows, and its menu, and no longer among the
  // comments others do not see.
  const list = page.getByTestId("comments-timeline");
  await expect(list.getByText(writer.name, { exact: true })).toBeVisible({ timeout: 20_000 });
  await expect(list.getByText(words, { exact: true })).toBeVisible();
  await expect(own).toHaveCount(0);
  await shoot(page, "comments with an own comment published");
  await walkScreen(page, "comments with an own comment published");
  await axe(page, "comments with an own comment published");

  await list.getByRole("button", { name: text("commentMenu.label") }).click();
  await list.getByRole("button", { name: text("commentMenu.delete") }).click();
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("commentMenu.delete") })
    .click();
  await expect(list.getByText(words, { exact: true })).toHaveCount(0);
  await expectAnnounced(page, "announcements", text("commentMenu.deleted"));
  await expect(page.getByTestId("timeline-start")).toBeFocused();
});
