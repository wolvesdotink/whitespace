// The author of a post a moderator removed reads the statement of reasons
// with the law, the explanation, the redress and the post's text, and the
// page sends nothing but its two signed reads; the author lodges a
// complaint, which the hub holds and staff read; a moderator reverses it,
// and the page says so with the reasons, offers no complaint and reads no
// withheld post; the complainant's notification leads to the decisions;
// another account's page holds no statement. The account page marks the
// link to the notifications after the removal, the notifications page
// leads to the statements, and then the mark is gone. The writer of a
// comment a moderator removed follows its notification to the statement
// with the comment's text and complains, and its reporter reads the
// removal. The author of a removed story reads the whole decision.

import { createApiClient } from "@whitespace/api-client";
import {
  fromHex,
  loadCrypto,
  publishStory,
  StaffClient,
  type StaffKey,
  sendComment,
  systemClock,
} from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { MESSAGES, type MessageId } from "@whitespace/i18n";
import { createIntl } from "react-intl";
import { test as base, expect } from "../fixtures";
import type { Stack } from "../harness/stack";
import {
  isolated,
  newProfile,
  openAccount,
  openApp,
  openProfile,
  secondAccount,
  signedInAccount,
  writePost,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import {
  decideComplaint,
  hubAccountOf,
  hubPostIds,
  ownAuthor,
  recordHubRequests,
} from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

/** A hub of this file's own, whose first owner, a key made here, decides the case. */
const test = base.extend<object, { ownerKey: StaffKey }>({
  ownerKey: [
    // biome-ignore lint/correctness/noEmptyPattern: Playwright reads what a fixture needs from this pattern.
    async ({}, use) => use((await loadCrypto()).generateStaffKey()),
    { scope: "worker" },
  ],
  hubEnv: [
    // The stand-in reviewer publishes every comment, so a person can report one.
    async ({ ownerKey }, use) =>
      use({ WS_STAFF_FIRST_OWNER_KEY: ownerKey.verifyingKeyText, WS_TEST_HUB_REVIEWER: "pass" }),
    { scope: "worker" },
  ],
  // The notifications module writes a removal's notification in its handler.
  hubHandlers: [true, { scope: "worker" }],
});

const BODY = "A post a moderator will remove.";
const LAW = "Section 130 of the Criminal Code";
const EXPLANATION = "The post calls for violence against a group.";
const REASONS = "The post quotes the call in order to criticise it.";

/** The sentence `id` for the day of `seconds`, in the browser's zone. */
function onDay(id: MessageId, seconds: number): string {
  const intl = createIntl({ locale: "en-GB", messages: MESSAGES.en, timeZone: "UTC" });
  return intl.formatMessage({ id }, { date: new Date(seconds * 1000), content: "post" });
}
const lodgedOn = (seconds: number) => onDay("statements.complaintLodged", seconds);
const REVERSAL = "The post quotes the call in order to criticise it, which the law allows.";

/**
 * Someone reports the post or story `id`, and the hub's first owner removes
 * it as illegal. Returns the case id and the owner's client and signer.
 */
async function removeAsOwner(
  stack: Stack,
  ownerKey: StaffKey,
  id: string,
  member: "post_id" | "story_id" = "post_id",
) {
  const crypto = await loadCrypto();
  const rootKey = Buffer.from(stack.hubRootKey, "base64url");
  const reporter = await imageAuthor(crypto, { url: stack.hubUrl, rootKey }, newProfile("Rae"));
  const report = await reporter.client.post("/moderation/reports", {
    body: { [member]: id, category: "hate", ground: "guideline", explanation: "Hateful." },
  });
  if (!report.ok) throw new Error(report.error.message);
  if (stack.firstOwner === undefined) throw new Error("the hub enrolled no first owner");
  const signer = ownerKey.staffSigner({ hubRootKey: rootKey, staffId: stack.firstOwner });
  const owner = new StaffClient({ baseUrl: stack.hubUrl, signer, allowCleartextSigning: true });
  const queue = await owner.cases();
  if (!queue.ok) throw new Error(queue.error.message);
  const caseId = queue.data.cases.find((open) => open.content[member] === id)?.case_id ?? "";
  const decided = await owner.decide(caseId, {
    outcome: "removed",
    ground: "illegal",
    law: LAW,
    explanation: EXPLANATION,
  });
  if (!decided.ok) throw new Error(decided.error.message);
  return { caseId, owner, signer };
}

test("the author reads why a moderator removed their post, with the redress and the post", async ({
  page,
  newContext,
  stack,
  ownerKey,
  shoot,
}) => {
  const profile = await signedInAccount(page);
  await writePost(page, BODY);
  const author = await hubAccountOf(stack.hubUrl, profile.handle);
  const [postId] = await hubPostIds(stack.hubUrl, author);
  if (postId === undefined) throw new Error("the hub holds no post of the author");

  const { caseId, owner, signer } = await removeAsOwner(stack, ownerKey, postId);

  // The post is gone from the author's profile.
  await openApp(page, "/profile");
  await expect(page.getByText(text("timeline.emptyTitle"))).toBeVisible();

  await openAccount(page);
  const sent = recordHubRequests(page);
  await page.getByRole("button", { name: text("statements.link") }).click();
  const statement = page.getByTestId("statement");
  await expect(statement.getByText(BODY, { exact: true })).toBeVisible();
  for (const sentence of [
    text("statements.illegal", { law: isolated(LAW), content: "post" }),
    EXPLANATION,
    text("statements.startedByReport"),
    text("statements.complaintPossible"),
    text("statements.disputeBody"),
    text("statements.courts"),
    text("statements.reference", { caseId }),
  ]) {
    await expect(statement.getByText(sentence, { exact: true })).toBeVisible();
  }
  // The moderator's language is not known: no language of the app's.
  await expect(page.getByTestId("statement-explanation")).toHaveAttribute("lang", "");
  expect(sent).toEqual([
    { method: "GET", path: "/moderation/statements", signed: true },
    { method: "GET", path: "/moderation/held", signed: true },
    { method: "GET", path: `/posts/withheld/${postId}`, signed: true },
    { method: "GET", path: "/moderation/disclosures", signed: true },
  ]);
  await expectNoHorizontalOverflow(page, "statements");
  await shoot(page, "statements");
  await walkScreen(page, "statements");
  await expectAccessible(page, "statements");

  // The form opens in place with focus in its field, says that complaints
  // wait before anything is sent, and Cancel gives focus back and keeps
  // the text.
  const complain = statement.getByRole("button", {
    name: new RegExp(`^${text("complaint.open")} of `),
  });
  await complain.click();
  const field = statement.getByLabel(text("complaint.label"));
  await expect(field).toBeFocused();
  await expect(statement.getByText(text("complaint.waits"), { exact: true })).toBeVisible();
  await field.fill(REASONS);
  await expectNoHorizontalOverflow(page, "complaint form");
  await shoot(page, "complaint form");
  await walkScreen(page, "complaint form");
  await expectAccessible(page, "complaint form");
  await statement.getByRole("button", { name: text("common.cancel") }).click();
  await expect(complain).toBeFocused();
  await complain.click();
  await expect(field).toHaveValue(REASONS);

  // Sending, with the hub's answer held: the button says so and is off.
  let arrived = () => {};
  const held = new Promise<void>((resolve) => {
    arrived = resolve;
  });
  let release = () => {};
  const released = new Promise<void>((resolve) => {
    release = resolve;
  });
  const isComplaint = (url: URL) => url.pathname === "/moderation/complaints";
  await page.route(
    isComplaint,
    async (route) => {
      arrived();
      await released;
      await route.fallback();
    },
    { times: 1 },
  );
  const answer = page.waitForResponse((response) => isComplaint(new URL(response.url())));
  await statement.getByRole("button", { name: text("complaint.send") }).click();
  await held;
  await expect(statement.getByRole("button", { name: text("complaint.sending") })).toBeDisabled();
  release();
  const confirmation = await (await answer).json();
  const received: unknown = confirmation.received_at;
  const complaintId: unknown = confirmation.complaint_id;
  if (typeof complaintId !== "string") throw new Error("the hub answered no complaint id");
  if (typeof received !== "number") throw new Error("the hub answered no time");
  const lodged = statement.getByTestId("statement-complaint");
  await expect(lodged).toHaveText(lodgedOn(received));
  await expect(lodged).toBeFocused();
  await expect(complain).toHaveCount(0);
  expect(sent).toEqual([
    { method: "GET", path: "/moderation/statements", signed: true },
    { method: "GET", path: "/moderation/held", signed: true },
    { method: "GET", path: `/posts/withheld/${postId}`, signed: true },
    { method: "GET", path: "/moderation/disclosures", signed: true },
    { method: "POST", path: "/moderation/complaints", signed: true },
  ]);

  // The hub holds the complaint: a new page says lodged, and staff read
  // its text in the case.
  await openApp(page, "/profile");
  await openAccount(page);
  await page.getByRole("button", { name: text("statements.link") }).click();
  await expect(statement.getByTestId("statement-complaint")).toHaveText(lodgedOn(received));
  const read = await owner.readCase(caseId);
  if (!read.ok) throw new Error(read.error.message);
  expect(read.data.complaints.map(({ party, explanation }) => ({ party, explanation }))).toEqual([
    { party: "author", explanation: REASONS },
  ]);

  // The owner reverses the complaint: the page says the removal was
  // reversed, with the reasons, offers no complaint and reads no post.
  const reversal = await decideComplaint(stack.hubUrl, signer, complaintId, {
    outcome: "reversed",
    reasons: REVERSAL,
  });
  await openApp(page, "/profile");
  await openAccount(page);
  const afterReversal = recordHubRequests(page);
  await page.getByRole("button", { name: text("statements.link") }).click();
  for (const sentence of [
    onDay("statements.reversed", reversal.decided_at),
    text("statements.reversedPost", { content: "post" }),
    text("statements.illegal", { law: isolated(LAW), content: "post" }),
    onDay("statements.complaintReversed", reversal.decided_at),
    REVERSAL,
    text("statements.complaintFinal"),
    text("statements.disputeBody"),
    text("statements.courts"),
  ]) {
    await expect(statement.getByText(sentence, { exact: true })).toBeVisible();
  }
  await expect(statement.getByText(text("statements.postTitle"))).toHaveCount(0);
  await expect(statement.getByText(text("statements.incomplete"))).toHaveCount(0);
  await expect(complain).toHaveCount(0);
  expect(afterReversal).toEqual([
    { method: "GET", path: "/moderation/statements", signed: true },
    { method: "GET", path: "/moderation/held", signed: true },
    { method: "GET", path: "/moderation/disclosures", signed: true },
  ]);
  await expectAccessible(page, "reversed statement");

  // The complainant's notification of the decided complaint leads to the decisions.
  const complainant = await ownAuthor(page, await loadCrypto(), stack);
  await expect
    .poll(async () => {
      const answer = await complainant.client.get("/notifications/mine");
      return answer.ok ? answer.data.notifications.length : answer.error.message;
    })
    .toBe(2);
  await openApp(page, "/profile");
  await openAccount(page);
  await page.getByRole("link", { name: text("notifications.linkNew"), exact: true }).click();
  const decided = page.getByTestId("notification").first();
  await expect(
    decided.getByText(text("notifications.complaintReversed"), { exact: true }),
  ).toBeVisible();
  await expect(decided.getByRole("link", { name: text("reports.link") })).toBeVisible();
  await decided.getByRole("link", { name: text("statements.link") }).click();
  await expect(page.getByTestId("statement")).toBeVisible();

  const other = await secondAccount(newContext);
  await openProfile(other.page);
  await openAccount(other.page);
  await other.page.getByRole("button", { name: text("statements.link") }).click();
  await expect(other.page.getByTestId("statements-empty")).toHaveText(text("statements.empty"));
});

test("the account page marks a notification of a removal until the author opened the notifications", async ({
  page,
  stack,
  ownerKey,
}) => {
  const profile = await signedInAccount(page);
  await writePost(page, BODY);
  const account = await hubAccountOf(stack.hubUrl, profile.handle);
  const [postId] = await hubPostIds(stack.hubUrl, account);
  if (postId === undefined) throw new Error("the hub holds no post of the author");
  await removeAsOwner(stack, ownerKey, postId);
  // The handler writes the notification after the decision commits.
  const author = await ownAuthor(page, await loadCrypto(), stack);
  const notifications = async () => {
    const answer = await author.client.get("/notifications/mine");
    return answer.ok ? answer.data.notifications.length : answer.error.message;
  };
  await expect.poll(notifications).toBe(1);

  const mine = { method: "GET", path: "/notifications/mine", signed: true };
  const link = (id: MessageId) => page.getByRole("link", { name: text(id), exact: true });
  // The page can be used before it asks for its posts and stories.
  const openWholeProfile = async () => {
    const asked = ["posts", "stories"].map((list) =>
      page.waitForRequest((request) => request.url().includes(`/${list}/by-account/${account}`)),
    );
    await openApp(page, "/profile");
    await Promise.all(asked);
  };
  await openWholeProfile();
  // The tab bar asked as it opened: the tab and the link beside the gear say so.
  await expect(
    page.getByRole("tab", { name: new RegExp(`^${text("tabs.profileNew")}`) }),
  ).toBeVisible();
  await expect(
    page.getByTestId("profile-actions").getByRole("link", { name: text("notifications.linkNew") }),
  ).toBeVisible();
  await expectAccessible(page, "own profile with the mark");
  const onAccount = recordHubRequests(page);
  await openAccount(page);
  await expect(link("notifications.linkNew")).toBeVisible();
  expect(onAccount).not.toContainEqual(mine);

  const onPage = recordHubRequests(page);
  await link("notifications.linkNew").click();
  const entry = page.getByTestId("notification");
  await expect(entry.getByText(text("notifications.postRemoved"), { exact: true })).toBeVisible();
  expect(onPage).toEqual([mine]);
  await expectAccessible(page, "notifications");
  await walkScreen(page, "notifications");
  await entry.getByRole("link", { name: text("statements.link") }).click();
  await expect(page.getByTestId("statement")).toBeVisible();

  // The page moved the remembered id: the hub holds nothing newer.
  const answered = page.waitForResponse((r) => new URL(r.url()).pathname === mine.path);
  await openWholeProfile();
  expect(new URL((await answered).url()).search).toBe("?newer_than=1");
  await openAccount(page);
  await expect(link("notifications.link")).toBeVisible();
});

test("the writer of a removed comment reads the statement with the comment and complains, and the reporter reads the removal", async ({
  page,
  newContext,
  stack,
  ownerKey,
}) => {
  const crypto = await loadCrypto();
  const rootKey = Buffer.from(stack.hubRootKey, "base64url");
  const author = await imageAuthor(crypto, { url: stack.hubUrl, rootKey }, newProfile("Ada"));
  const posted = await author.publish("A post to answer.", []);
  if (posted.kind !== "published") throw new Error("the hub did not publish the post");
  const { postId } = posted;

  // The writer's comment, signed with the key of the app's device.
  await signedInAccount(page);
  const writer = await ownAuthor(page, crypto, stack);
  const words = "A comment a moderator will remove.";
  const comment = writer.session.signComment(fromHex(postId), words, {
    language: "en",
    createdAt: systemClock(),
  });
  expect(await sendComment({ client: writer.client, comment })).toMatchObject({ ok: true });
  const commentId = comment.commentIdText;
  const list = createApiClient({ baseUrl: stack.hubUrl });
  await expect
    .poll(async () => {
      const answer = await list.get("/comments/by-post/{post_id}", { path: { post_id: postId } });
      return answer.ok && answer.data.comments.some((shown) => shown.comment_id === commentId);
    })
    .toBe(true);

  const reporter = await secondAccount(newContext, newProfile("Rae"));
  const reporterApi = await ownAuthor(reporter.page, crypto, stack);
  const report = await reporterApi.client.post("/moderation/reports", {
    body: {
      post_id: postId,
      comment_id: commentId,
      category: "harassment",
      ground: "guideline",
      explanation: "A personal attack.",
    },
  });
  if (!report.ok) throw new Error(report.error.message);
  if (stack.firstOwner === undefined) throw new Error("the hub enrolled no first owner");
  const signer = ownerKey.staffSigner({ hubRootKey: rootKey, staffId: stack.firstOwner });
  const owner = new StaffClient({ baseUrl: stack.hubUrl, signer, allowCleartextSigning: true });
  const queue = await owner.cases();
  if (!queue.ok) throw new Error(queue.error.message);
  const caseId =
    queue.data.cases.find((open) => open.content.comment_id === commentId)?.case_id ?? "";
  const decided = await owner.decide(caseId, {
    outcome: "removed",
    ground: "guideline",
    rule: "harassment",
    explanation: "The comment attacks a person.",
  });
  if (!decided.ok) throw new Error(decided.error.message);
  const decidedAt = decided.data.decided_at;
  const named = (id: MessageId) =>
    createIntl({ locale: "en-GB", messages: MESSAGES.en, timeZone: "UTC" }).formatMessage(
      { id },
      { date: new Date(decidedAt * 1000), content: "comment" },
    );

  // The handler writes the writer's notification after the decision commits.
  await expect
    .poll(async () => {
      const answer = await writer.client.get("/notifications/mine");
      return answer.ok ? answer.data.notifications.length : answer.error.message;
    })
    .toBe(1);
  await openApp(page, "/profile");
  await openAccount(page);
  await page.getByRole("link", { name: text("notifications.linkNew"), exact: true }).click();
  const notice = page.getByTestId("notification");
  await expect(
    notice.getByText(text("notifications.commentRemoved"), { exact: true }),
  ).toBeVisible();
  const sent = recordHubRequests(page);
  await notice.getByRole("link", { name: text("statements.link") }).click();
  const statement = page.getByTestId("statement");
  await expect(statement.getByTestId("statement-comment-text")).toHaveText(words);
  for (const sentence of [
    text("statements.commentTitle"),
    named("statements.removed"),
    named("statements.rule.harassment"),
    "The comment attacks a person.",
    text("statements.reference", { caseId }),
  ]) {
    await expect(statement.getByText(sentence, { exact: true })).toBeVisible();
  }
  await expect(statement.getByText(text("statements.incomplete"))).toHaveCount(0);
  await expectAccessible(page, "statement about a comment");

  await statement
    .getByRole("button", { name: new RegExp(`^${text("complaint.open")} of `) })
    .click();
  await statement.getByLabel(text("complaint.label")).fill(REASONS);
  const answer = page.waitForResponse(
    (response) => new URL(response.url()).pathname === "/moderation/complaints",
  );
  await statement.getByRole("button", { name: text("complaint.send") }).click();
  const received: unknown = (await (await answer).json()).received_at;
  if (typeof received !== "number") throw new Error("the hub answered no time");
  await expect(statement.getByTestId("statement-complaint")).toHaveText(lodgedOn(received));
  expect(sent).toEqual([
    { method: "GET", path: "/moderation/statements", signed: true },
    { method: "GET", path: "/moderation/held", signed: true },
    { method: "GET", path: `/comments/withheld/${commentId}`, signed: true },
    { method: "GET", path: "/moderation/disclosures", signed: true },
    { method: "POST", path: "/moderation/complaints", signed: true },
  ]);
  const read = await owner.readCase(caseId);
  if (!read.ok) throw new Error(read.error.message);
  expect(read.data.complaints.map(({ party, explanation }) => ({ party, explanation }))).toEqual([
    { party: "author", explanation: REASONS },
  ]);

  await openProfile(reporter.page);
  await openAccount(reporter.page);
  await reporter.page.getByRole("button", { name: text("reports.link") }).click();
  const entry = reporter.page.getByTestId("report");
  await expect(entry.getByText(named("reports.removed"), { exact: true })).toBeVisible();
  await expect(entry.getByText(text("statements.incomplete"))).toHaveCount(0);
});

test("the author of a removed story follows the notification to the whole decision", async ({
  page,
  stack,
  ownerKey,
  shoot,
}) => {
  await signedInAccount(page);
  const author = await ownAuthor(page, await loadCrypto(), stack);
  const story = author.session.signStory("A story a moderator will remove.", {
    language: "en",
    createdAt: systemClock(),
  });
  expect(await publishStory({ client: author.client, story })).toEqual({ ok: true });
  await removeAsOwner(stack, ownerKey, story.storyIdText, "story_id");
  await expect
    .poll(async () => {
      const answer = await author.client.get("/notifications/mine");
      return answer.ok ? answer.data.notifications.length : answer.error.message;
    })
    .toBe(1);
  await openApp(page, "/profile");
  await openAccount(page);
  await page.getByRole("link", { name: text("notifications.linkNew"), exact: true }).click();
  await page
    .getByTestId("notification")
    .getByRole("link", { name: text("statements.link") })
    .click();
  const statement = page.getByTestId("statement");
  for (const sentence of [
    text("statements.storyEnd"),
    text("statements.illegal", { law: isolated(LAW), content: "story" }),
    EXPLANATION,
    text("statements.storyNotShown"),
    text("statements.complaintPossible"),
  ]) {
    await expect(statement.getByText(sentence, { exact: true })).toBeVisible();
  }
  await expect(statement.getByText(text("statements.incomplete"))).toHaveCount(0);
  await shoot(page, "statement about a story");
  await expectAccessible(page, "statement about a story");
});
