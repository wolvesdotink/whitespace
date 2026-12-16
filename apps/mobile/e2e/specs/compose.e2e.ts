// The create tab: writing a post, its limits, and what it offers when the
// hub's answer is lost (the app README, "A post whose answer was lost").

import { expect, test } from "../fixtures";
import {
  openComposer,
  openProfile,
  openTab,
  ownPost,
  postButton,
  signedInAccount,
  writePost,
} from "../support/app";
import { expectNoHorizontalOverflow } from "../support/checks";
import { holdPublications, hubAccountOf, hubPostIds, loseAnswers } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

test("a post written on the create tab opens the profile tab with the post first, and the hub holds it @desktop", async ({
  page,
  stack,
  shoot,
}) => {
  const profile = await signedInAccount(page);
  const account = await hubAccountOf(stack.hubUrl, profile.handle);
  await openComposer(page);
  await expect(page.getByRole("heading", { name: text("compose.title") })).toBeVisible();
  // Nothing to post yet.
  await expect(postButton(page)).toBeDisabled();
  await shoot(page, "composer empty");
  await walkScreen(page, "composer");

  await writePost(page, "A first post from the browser suite.");
  await shoot(page, "profile with one post");
  await writePost(page, "A second post, which shows above the first.");
  const timeline = page.getByTestId("own-timeline");
  await expect(timeline.getByText(/post/)).toHaveText([
    "A second post, which shows above the first.",
    "A first post from the browser suite.",
  ]);
  await walkScreen(page, "profile with posts");
  expect(await hubPostIds(stack.hubUrl, account)).toHaveLength(2);

  // The composer is empty again and says nothing about the last post once typed in.
  await openComposer(page);
  await expect(page.getByTestId("compose-text")).toHaveValue("");
  await expect(page.getByTestId("compose").getByText(text("compose.published"))).toBeVisible();
});

test("the composer says the room left only below 500 characters left, and refuses a post over 5000", async ({
  page,
  shoot,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  const field = page.getByTestId("compose-text");
  const room = (left: number) => page.getByText(text("compose.left", { left }), { exact: true });

  // The app README: shown only below 500 characters left.
  await field.fill("x".repeat(4500));
  await expect(page.getByTestId("compose").getByText(/^Room for/)).toHaveCount(0);
  await expect(postButton(page)).toBeEnabled();

  await field.fill("x".repeat(4501));
  await expect(room(499)).toBeVisible();
  await field.fill("x".repeat(4999));
  await expect(room(1)).toBeVisible();
  await field.fill("x".repeat(5000));
  await expect(room(0)).toBeVisible();
  await expect(postButton(page)).toBeEnabled();

  await field.fill("x".repeat(5003));
  const over = page.getByText(text("compose.over", { over: 3 }), { exact: true });
  await expect(over).toBeVisible();
  await expect(field).toHaveAttribute("aria-invalid", "true");
  await expect(postButton(page)).toBeDisabled();
  await expectNoHorizontalOverflow(page, "composer over the limit");
  await shoot(page, "composer over the limit");

  // Only white space is no post.
  await field.fill("   \n  ");
  await expect(postButton(page)).toBeDisabled();
});

test("after a lost answer the text locks, and Send again publishes the same post once", async ({
  page,
  stack,
  shoot,
}) => {
  const profile = await signedInAccount(page);
  const account = await hubAccountOf(stack.hubUrl, profile.handle);
  await openComposer(page);
  await page.getByTestId("compose-text").fill("Sent once, answered never.");
  const lost = await loseAnswers(page, true);
  await postButton(page).click();

  const again = page.getByRole("button", { name: text("compose.sendAgain") });
  await expect(again).toBeVisible({ timeout: 20_000 });
  await expect(page.getByRole("alert").filter({ hasText: text("compose.unknown") })).toBeVisible();
  await expect(page.getByTestId("compose-text")).toBeDisabled();
  await expect(page.getByRole("button", { name: text("compose.edit") })).toBeVisible();
  // The hub stored the post; only its answer was lost.
  expect(await hubPostIds(stack.hubUrl, account)).toHaveLength(1);
  await shoot(page, "composer after a lost answer");
  await walkScreen(page, "composer after a lost answer");

  await lost.stop();
  await again.click();
  await expect(ownPost(page, "Sent once, answered never.")).toBeVisible({ timeout: 20_000 });
  expect(lost.sent()).toBe(1);
  expect(await hubPostIds(stack.hubUrl, account)).toHaveLength(1);
  await expect(
    page.getByTestId("own-timeline").getByText("Sent once, answered never."),
  ).toHaveCount(1);
});

test("after a lost answer, Edit the post finds the post published and keeps it once @desktop", async ({
  page,
  stack,
}) => {
  const profile = await signedInAccount(page);
  const account = await hubAccountOf(stack.hubUrl, profile.handle);
  await openComposer(page);
  await page.getByTestId("compose-text").fill("Stored, but the answer went missing.");
  const lost = await loseAnswers(page, true);
  await postButton(page).click();
  const edit = page.getByRole("button", { name: text("compose.edit") });
  await expect(edit).toBeVisible({ timeout: 20_000 });
  await lost.stop();

  await edit.click();
  // The hub has it: the draft empties and the app says the post is published.
  await expect(page.getByTestId("compose").getByText(text("compose.published"))).toBeVisible();
  await expect(page.getByTestId("compose-text")).toHaveValue("");
  await expect(page.getByTestId("compose-text")).toBeEnabled();
  await expectAnnounced(page, "announcements", text("compose.published"));
  expect(await hubPostIds(stack.hubUrl, account)).toHaveLength(1);
  // The profile tab reads its posts again, since the send's answer was lost.
  await openProfile(page);
  await expect(ownPost(page, "Stored, but the answer went missing.")).toBeVisible();
});

test("after a request that never arrived, Edit the post opens the text, and the edited post is the only one", async ({
  page,
  stack,
  shoot,
}) => {
  const profile = await signedInAccount(page);
  const account = await hubAccountOf(stack.hubUrl, profile.handle);
  await openComposer(page);
  const field = page.getByTestId("compose-text");
  await field.fill("A first draft that never left.");
  const lost = await loseAnswers(page, false);
  await postButton(page).click();
  const edit = page.getByRole("button", { name: text("compose.edit") });
  await expect(edit).toBeVisible({ timeout: 20_000 });
  await lost.stop();

  await edit.click();
  await expect(field).toBeEnabled();
  await expect(field).toHaveValue("A first draft that never left.");
  await expectAnnounced(page, "announcements", text("compose.absent"));
  await shoot(page, "composer open again after the check");
  expect(await hubPostIds(stack.hubUrl, account)).toEqual([]);

  await field.fill("The edited post, published once.");
  await postButton(page).click();
  await expect(ownPost(page, "The edited post, published once.")).toBeVisible({ timeout: 20_000 });
  expect(lost.sent()).toBe(1);
  expect(await hubPostIds(stack.hubUrl, account)).toHaveLength(1);
});

test("a post the hub does not answer says Posting for 35 seconds, then offers Send again", async ({
  page,
}) => {
  await page.clock.install();
  await signedInAccount(page);
  await openComposer(page);
  await page.getByTestId("compose-text").fill("Waiting for an answer that does not come.");
  const held = await holdPublications(page);
  // From here the page's clock moves only by `runFor`. It starts at the
  // page's own time, which the hub checks each signature against.
  // check-allow(test-clock): the hub checks signatures against the system clock.
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 1_000));
  await postButton(page).click();
  await held.sent;
  const posting = postButton(page, "compose.posting");
  await expect(posting).toBeDisabled();

  await page.clock.runFor(34_900);
  await expect(posting, "the app gave up before 35 seconds").toBeVisible();
  await expect(page.getByRole("button", { name: text("compose.sendAgain") })).toHaveCount(0);
  await page.clock.runFor(100);
  await expect(page.getByRole("button", { name: text("compose.sendAgain") })).toBeVisible();
  await expect(page.getByRole("button", { name: text("compose.edit") })).toBeVisible();
  await page.clock.resume();
  await held.release("drop");
});

test("a post the hub takes while the person is on another tab is announced, and they stay there", async ({
  page,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  await page.getByTestId("compose-text").fill("Published while I looked elsewhere.");
  const held = await holdPublications(page);
  await postButton(page).click();
  await held.sent;
  await openTab(page, "tabs.messages");
  await expect(page.getByTestId("not-built")).toBeVisible();
  await held.release("answer");
  await expectAnnounced(page, "announcements", text("compose.published"));
  await expect(
    page.getByRole("tab", { name: new RegExp(`^${text("tabs.messages")}`) }),
    "the app took the person away from the tab they chose",
  ).toHaveAttribute("aria-selected", "true");
});
