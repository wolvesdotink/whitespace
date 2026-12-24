// The create tab: writing a post, its limits, and what it offers when the
// hub's answer is lost (the app README, "The pending post and its owner").
// Each test that loses an answer pauses the page's clock first, so the
// draft store's own next run comes only when the test moves the clock.

import type { Page } from "@playwright/test";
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
import {
  type HubRequest,
  holdPublications,
  hubAccountOf,
  hubPostIds,
  loseAnswers,
  recordHubRequests,
} from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

/**
 * The page's hub requests that a post's sending may make: every write, and
 * every read of a post by its id, as `METHOD path signed|unsigned`. Reads of
 * whole pages, such as the profile tab's posts, are left out.
 */
function postRequests(sent: readonly HubRequest[]): string[] {
  return sent
    .filter(({ method, path }) => method !== "GET" || /^\/posts\/[0-9a-f]+$/.test(path))
    .map(({ method, path, signed }) => `${method} ${path} ${signed ? "signed" : "unsigned"}`);
}

/**
 * Pauses the page's clock, installed at the test's start, a second ahead of
 * its own time, which the hub checks each signature against; from then on
 * it moves only by `runFor`.
 */
async function pauseClock(page: Page): Promise<void> {
  // check-allow(test-clock): the hub checks signatures against the system clock.
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 1_000));
}

/** The post id of a `PUT /posts/{id} signed` line of `postRequests`. */
function postIdOf(line: string | undefined): string {
  const id = /^PUT \/posts\/([0-9a-f]+) signed$/.exec(line ?? "")?.[1];
  if (id === undefined) throw new Error(`Not a publication: ${line}`);
  return id;
}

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

  const sent = recordHubRequests(page);
  await writePost(page, "A first post from the browser suite.");
  await shoot(page, "profile with one post");
  await writePost(page, "A second post, which shows above the first.");
  const timeline = page.getByTestId("own-timeline");
  await expect(timeline.getByText(/post/)).toHaveText([
    "A second post, which shows above the first.",
    "A first post from the browser suite.",
  ]);
  await walkScreen(page, "profile with posts");
  // The hub holds exactly the two posts the page sent, newest first.
  const [first, second, ...more] = postRequests(sent);
  expect(more, "more than two writes").toEqual([]);
  expect(await hubPostIds(stack.hubUrl, account)).toEqual([postIdOf(second), postIdOf(first)]);

  // The composer is empty again and says the last post was published.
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

  // The app README: shown only below 500 characters left. The field grows
  // with its text, and past its limit the text scrolls inside it.
  const height = () => field.evaluate((element) => element.clientHeight);
  const empty = await height();
  await field.fill("line\n".repeat(6));
  expect(await height()).toBeGreaterThan(empty);
  await field.fill("x".repeat(4500));
  expect(await height()).toBeLessThan(300);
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

test("after a lost answer the text locks, and the next run publishes the same post once", async ({
  page,
  stack,
  shoot,
}) => {
  await page.clock.install();
  const profile = await signedInAccount(page);
  const account = await hubAccountOf(stack.hubUrl, profile.handle);
  await openComposer(page);
  await page.getByTestId("compose-text").fill("Sent once, answered never.");
  await pauseClock(page);
  const sent = recordHubRequests(page);
  const lost = await loseAnswers(page, true);
  await postButton(page).click();

  const now = page.getByRole("button", { name: text("compose.tryNow") });
  await expect(now).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText(text("compose.wait.network"))).toBeVisible();
  await expectAnnounced(page, "announcements", text("compose.paused"));
  await expect(page.getByTestId("compose-text")).toBeDisabled();
  // A signed post may be at the hub: no Stop, only Edit or sending it now.
  await expect(page.getByRole("button", { name: text("compose.edit") })).toBeVisible();
  await expect(page.getByRole("button", { name: text("compose.stop") })).toHaveCount(0);
  // The hub stored the post; only its answer was lost.
  expect(await hubPostIds(stack.hubUrl, account)).toHaveLength(1);
  await shoot(page, "composer after a lost answer");
  await walkScreen(page, "composer after a lost answer");

  // The store's own next run, five seconds on, sends the same post again.
  await lost.stop();
  await page.clock.runFor(5_000);
  await page.clock.resume();
  // A run the person did not start leaves them where they are, and says so.
  await expect(page.getByTestId("compose").getByText(text("compose.published"))).toBeVisible({
    timeout: 20_000,
  });
  await openProfile(page);
  await expect(ownPost(page, "Sent once, answered never.")).toBeVisible();
  expect(lost.sent()).toBe(1);
  // The lost send and the next run, the same signed post twice, and no
  // other write or check: a second publication would carry another id.
  const [lostSend, ...rest] = postRequests(sent);
  const id = postIdOf(lostSend);
  expect(rest).toEqual([`PUT /posts/${id} signed`]);
  expect(await hubPostIds(stack.hubUrl, account)).toEqual([id]);
  await expect(
    page.getByTestId("own-timeline").getByText("Sent once, answered never."),
  ).toHaveCount(1);
});

test("after a lost answer, Edit the post finds the post published and keeps it once @desktop", async ({
  page,
  stack,
}) => {
  await page.clock.install();
  const profile = await signedInAccount(page);
  const account = await hubAccountOf(stack.hubUrl, profile.handle);
  await openComposer(page);
  await page.getByTestId("compose-text").fill("Stored, but the answer went missing.");
  await pauseClock(page);
  const sent = recordHubRequests(page);
  const lost = await loseAnswers(page, true);
  await postButton(page).click();
  const edit = page.getByRole("button", { name: text("compose.edit") });
  await expect(edit).toBeVisible({ timeout: 20_000 });
  await lost.stop();

  await edit.focus();
  await page.keyboard.press("Enter");
  // The hub has it: the draft empties and the app says the post is published.
  await expect(page.getByTestId("compose").getByText(text("compose.published"))).toBeVisible();
  await expect(page.getByTestId("compose-text")).toHaveValue("");
  await expect(page.getByTestId("compose-text")).toBeEnabled();
  // Focus from the keyboard stays on the status sentence, which says so;
  // "Post" is back, off with the draft empty.
  await expect(postButton(page)).toBeDisabled();
  await expect(page.getByTestId("compose-status")).toBeFocused();
  await expectAnnounced(page, "announcements", text("compose.published"));
  expect(await hubPostIds(stack.hubUrl, account)).toHaveLength(1);
  await page.clock.resume();
  // The profile tab reads its posts again, since the send's answer was lost.
  await openProfile(page);
  await expect(ownPost(page, "Stored, but the answer went missing.")).toBeVisible();
  // Giving the post up asks the hub for it once, unsigned, and sends nothing.
  const [lostSend, ...rest] = postRequests(sent);
  const id = postIdOf(lostSend);
  expect(rest).toEqual([`GET /posts/${id} unsigned`]);
  expect(await hubPostIds(stack.hubUrl, account)).toEqual([id]);
});

test("a post the hub does not answer says Posting for 35 seconds, then waits for the next run", async ({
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
  await expect(page.getByRole("button", { name: text("compose.tryNow") })).toHaveCount(0);
  await page.clock.runFor(100);
  await expect(page.getByRole("button", { name: text("compose.tryNow") })).toBeVisible();
  await expect(page.getByText(text("compose.wait.network"))).toBeVisible();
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
  await openTab(page, "tabs.explore");
  await expect(page.getByRole("heading", { name: text("search.title") })).toBeVisible();
  await held.release("answer");
  await expectAnnounced(page, "announcements", text("compose.published"));
  await expect(
    page.getByRole("tab", { name: new RegExp(`^${text("tabs.explore")}`) }),
    "the app took the person away from the tab they chose",
  ).toHaveAttribute("aria-selected", "true");
});

test("the language choices give focus back to Change language, after a choice and on Escape", async ({
  page,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  const change = page.getByRole("button", { name: text("compose.changeLanguage"), exact: true });
  const choices = page.getByTestId("compose-languages");
  await change.focus();
  await page.keyboard.press("Enter");
  await expect(choices).toBeVisible();
  await page.keyboard.press("Tab");
  await expect(choices.getByRole("button").first()).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(choices).toHaveCount(0);
  await expect(change).toBeFocused();

  // Escape closes them, from a choice and from "Change language".
  await page.keyboard.press("Enter");
  await page.keyboard.press("Tab");
  await expect(choices.getByRole("button").first()).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(choices).toHaveCount(0);
  await expect(change).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(choices).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(choices).toHaveCount(0);
  await expect(change).toBeFocused();
});

test("a text post by keyboard keeps focus on the status while it is sent or checked, gives it back to the control pressed, and a second Enter acts on nothing", async ({
  page,
  stack,
  shoot,
}) => {
  await page.clock.install();
  const profile = await signedInAccount(page);
  const account = await hubAccountOf(stack.hubUrl, profile.handle);
  await openComposer(page);
  const field = page.getByTestId("compose-text");
  const status = page.getByTestId("compose-status");
  const tryNow = page.getByRole("button", { name: text("compose.tryNow"), exact: true });
  const edit = page.getByRole("button", { name: text("compose.edit"), exact: true });
  const words = "Sent by keyboard, held on its way.";
  await field.focus();
  await page.keyboard.type(words);
  await pauseClock(page);

  // "Post" leaves: focus is on the sentence that says what happens, and
  // stays there when the run pauses. The publication is held, then never
  // reaches the hub, also when sent again.
  const lost = await loseAnswers(page, false);
  let held = await holdPublications(page);
  await postButton(page).focus();
  await page.keyboard.press("Enter");
  await held.sent;
  await expect(status).toBeFocused();
  await expect(status).toHaveText(text("compose.progress.publishing"));
  await held.release("drop");
  await expect(tryNow).toBeVisible({ timeout: 20_000 });
  await expect(status).toBeFocused();

  // "Edit the post", reached by Tab, goes to the status while the store's
  // own run, five seconds on, goes, and comes back when it pauses.
  await page.keyboard.press("Tab");
  await expect(edit).toBeFocused();
  held = await holdPublications(page);
  await page.clock.runFor(5_000);
  await held.sent;
  await expect(status).toBeFocused();
  await held.release("drop");
  await expect(edit).toBeFocused({ timeout: 20_000 });

  // "Try now": the status while the run goes, then "Try now" again.
  await page.keyboard.press("Tab");
  await expect(tryNow).toBeFocused();
  held = await holdPublications(page);
  await page.keyboard.press("Enter");
  await held.sent;
  await expect(status).toBeFocused();
  await held.release("drop");
  await expect(tryNow).toBeFocused({ timeout: 20_000 });

  // "Edit the post": the status while the app makes sure, with one unsigned
  // read of the post and no write. The hub has no such post, but a copy
  // sent without an answer may still arrive for 371 seconds by the hub's
  // clock: the text stays locked, with no "Send again", the screen says
  // when to ask again, and "Edit the post" comes back.
  await page.keyboard.press("Shift+Tab");
  const checked = recordHubRequests(page);
  // The read is held until the status has focus: a hub that answers at
  // once would give focus back before anyone could see it there.
  const isPostRead = (url: URL) => /^\/posts\/[0-9a-f]+$/.test(url.pathname);
  let reading = () => {};
  const read = new Promise<void>((resolve) => {
    reading = resolve;
  });
  let answer = () => {};
  const answered = new Promise<void>((resolve) => {
    answer = resolve;
  });
  await page.route(
    isPostRead,
    async (route) => {
      reading();
      await answered;
      await route.fallback();
    },
    { times: 1 },
  );
  await page.keyboard.press("Enter");
  await read;
  await expect(status).toBeFocused();
  answer();
  await expect(page.getByText(/Try again in [67] minutes\./)).toBeVisible({ timeout: 20_000 });
  await expect(edit).toBeFocused();
  await expect(field).toBeDisabled();
  await expect(field).toHaveValue(words);
  await expect(page.getByRole("button", { name: text("compose.sendAgain") })).toHaveCount(0);
  expect(postRequests(checked)).toEqual([
    expect.stringMatching(/^GET \/posts\/[0-9a-f]+ unsigned$/),
  ]);
  await shoot(page, "composer while a copy may still arrive");

  // Enter twice, with the hub's 404 dated ten minutes on: no copy can
  // arrive any more, the post is given up and the draft opens with focus
  // in the text field, where a second Enter that came in time is a line
  // break. A publication would reach the hub from here.
  await lost.stop();
  await page.route(isPostRead, async (route) => {
    const answer = await route.fetch();
    const date = Date.parse(answer.headers()["date"] ?? "") + 600_000;
    await route.fulfill({
      response: answer,
      headers: { ...answer.headers(), date: new Date(date).toUTCString() },
    });
  });
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await expect(field).toBeEnabled({ timeout: 20_000 });
  await expect(field).toBeFocused();
  await expect(field).toHaveValue(new RegExp(`^${words}\n?$`));
  await expect(postButton(page)).toBeEnabled();
  expect(await hubPostIds(stack.hubUrl, account)).toEqual([]);
  await page.unroute(isPostRead);
  await field.fill(words);

  // An answer the app cannot read keeps the post. "Send again", Enter
  // twice: focus is on the status while the post is held, and the post
  // reaches the hub once.
  const sent = recordHubRequests(page);
  const isPublication = (url: URL) => /^\/posts\/[0-9a-f]+$/.test(url.pathname);
  await page.route(
    isPublication,
    (route) => route.fulfill({ status: 400, contentType: "text/plain", body: "No." }),
    { times: 1 },
  );
  await postButton(page).focus();
  await page.keyboard.press("Enter");
  const again = page.getByRole("button", { name: text("compose.sendAgain") });
  await expect(again).toBeVisible({ timeout: 20_000 });
  await expect(status).toBeFocused();
  held = await holdPublications(page);
  await again.focus();
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await held.sent;
  await expect(status).toBeFocused();
  await page.clock.resume();
  await held.release("answer");
  await expect(ownPost(page, words)).toBeVisible({ timeout: 20_000 });
  const [first, second, ...more] = postRequests(sent);
  expect(second).toBe(first);
  expect(more).toEqual([]);
  expect(await hubPostIds(stack.hubUrl, account)).toEqual([postIdOf(first)]);
});

test("a post written about a topic stands on the page of the topic until its author changes it", async ({
  page,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  const change = page.getByRole("button", { name: text("topic.change"), exact: true });
  const choose = async (topic: "topic.music" | "topic.film") => {
    await change.click();
    await page
      .getByTestId("topics")
      .getByRole("button", { name: text(topic), exact: true })
      .click();
  };
  const linkTo = (topic: "topic.music" | "topic.film") =>
    page.getByRole("link", { name: text("topic.is", { topic: text(topic) }), exact: true });
  await choose("topic.music");
  const words = "Three chords and a melody.";
  await writePost(page, words);
  await page
    .getByTestId("own-timeline")
    .getByRole("link", { name: text("comments.open"), exact: true })
    .click();
  await linkTo("topic.music").click();
  const listed = page.getByTestId("topic-timeline").getByText(words);
  await expect(listed).toBeVisible();
  await page.goBack();
  await choose("topic.film");
  await expect(linkTo("topic.film")).toBeVisible();
  await page.goto("/topic/music");
  await expect(page.getByText(text("topic.empty"))).toBeVisible();
});
