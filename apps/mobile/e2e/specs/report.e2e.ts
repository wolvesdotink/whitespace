// A person reports another account's post as illegal: opening the form
// sends nothing, "Send report" sends one signed request, the confirmation
// gives the day and the reference, staff read the report in the case, a
// second report of the post answers the first, and nothing the person
// entered stays in the browser. A person reports the story on screen and
// reads its removal. A post reported as advertising without a label shows the
// platform's mark once a moderator agreed.

import { loadCrypto, publishStory, type StaffKey, systemClock } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { MESSAGES, type MessageId } from "@whitespace/i18n";
import { createIntl } from "react-intl";
import { test as base, expect } from "../fixtures";
import {
  isolated,
  newProfile,
  openAccount,
  openAccountPage,
  openApp,
  secondAccount,
  signedInAccount,
  writePost,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { hubAccountOf, ownerOf, recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { stored } from "../support/storage";

/** A hub of this file's own, whose first owner, a key made here, reads the case. */
const test = base.extend<object, { ownerKey: StaffKey }>({
  ownerKey: [
    // biome-ignore lint/correctness/noEmptyPattern: Playwright reads what a fixture needs from this pattern.
    async ({}, use) => use((await loadCrypto()).generateStaffKey()),
    { scope: "worker" },
  ],
  hubEnv: [
    async ({ ownerKey }, use) => use({ WS_STAFF_FIRST_OWNER_KEY: ownerKey.verifyingKeyText }),
    { scope: "worker" },
  ],
});

const BODY = "You will regret this. I know where you live.";
const REASONS = "The post threatens the person it answers.";
const NAME = "Rae Reporter";
const EMAIL = "rae@example.org";

/** Message `id` with the day of `seconds`, in the browser's zone. */
function onDay(id: MessageId, seconds: number): string {
  const intl = createIntl({ locale: "en-GB", messages: MESSAGES.en, timeZone: "UTC" });
  return intl.formatMessage({ id }, { date: new Date(seconds * 1000), content: "story" });
}

test("a person reports a post as illegal and reads the confirmation, which a second report repeats", async ({
  page,
  newContext,
  stack,
  ownerKey,
  shoot,
}) => {
  const author = await secondAccount(newContext, newProfile("Ada Author"));
  await writePost(author.page, BODY);
  await signedInAccount(page);
  // The last request of the page itself: the likes of its posts.
  const likes = page.waitForResponse(
    (response) => new URL(response.url()).pathname === "/social/post-likes",
  );
  await openAccountPage(page, author.profile.handle);
  await likes;

  // The link names whose post it reports, and opening the form sends nothing.
  const sent = recordHubRequests(page);
  const menu = page.getByRole("button", { name: text("postMenu.label") });
  const [date, button] = [
    await page.getByTestId("post-date").boundingBox(),
    await menu.boundingBox(),
  ];
  expect(button?.y, "the menu is not on the date's line").toBeLessThan(date?.y ?? 0);
  const report = async () => {
    await menu.click();
    const name = text("report.openName", { name: isolated(author.profile.name) });
    await page.getByRole("link", { name }).click();
  };
  await report();
  const form = page.getByTestId("report");
  await expect(page.locator(":focus")).toHaveText(text("report.title"));
  await form
    .getByRole("group", { name: text("report.categoryQuestion") })
    .getByRole("button", { name: text("report.category.violence_or_threat") })
    .click();
  await form
    .getByRole("group", { name: text("report.groundQuestion") })
    .getByRole("button", { name: text("report.ground.illegal") })
    .click();
  await form.getByLabel(text("report.explanation")).fill(REASONS);
  const send = form.getByRole("button", { name: text("report.send") });
  // Good faith is the person's own tick, and the name and address are required.
  await form.getByLabel(text("report.name")).fill(NAME);
  await form.getByLabel(text("report.email")).fill(EMAIL);
  await expect(send).toBeDisabled();
  await expect(form.getByTestId("report-missing")).toHaveText(text("report.missing.good_faith"));
  await form.getByRole("checkbox", { name: text("report.goodFaith") }).click();
  await expect(send).toBeEnabled();
  expect(sent).toEqual([]);
  await expectNoHorizontalOverflow(page, "report form");
  await shoot(page, "report form");
  await walkScreen(page, "report form");
  await expectAccessible(page, "report form");

  // Sending, with the hub's answer held: the button says so and is off.
  let arrived = () => {};
  const held = new Promise<void>((resolve) => {
    arrived = resolve;
  });
  let release = () => {};
  const released = new Promise<void>((resolve) => {
    release = resolve;
  });
  const isReport = (url: URL) => url.pathname === "/moderation/reports";
  await page.route(
    isReport,
    async (route) => {
      arrived();
      await released;
      await route.fallback();
    },
    { times: 1 },
  );
  const answer = page.waitForResponse((response) => isReport(new URL(response.url())));
  await send.click();
  await held;
  await expect(form.getByRole("button", { name: text("report.sending") })).toBeDisabled();
  release();
  const first: { report_id: string; received_at: number } = await (await answer).json();
  const result = form.getByTestId("report-result");
  await expect(result).toHaveText(onDay("report.received", first.received_at));
  await expect(result).toBeFocused();
  await expect(form.getByTestId("report-reference")).toHaveText(
    text("report.reference", { reportId: first.report_id }),
  );
  await shoot(page, "report received");
  expect(sent).toEqual([{ method: "POST", path: "/moderation/reports", signed: true }]);
  const kept = JSON.stringify(await stored(page));
  for (const typed of [NAME, EMAIL, REASONS]) expect(kept).not.toContain(typed);

  // Staff read the report in the case, with its category, text and name.
  const { owner } = ownerOf(stack, ownerKey);
  const queue = await owner.cases();
  if (!queue.ok) throw new Error(queue.error.message);
  const read = await owner.readCase(queue.data.cases[0]?.case_id ?? "");
  if (!read.ok) throw new Error(read.error.message);
  expect(
    read.data.reports.map(({ category, ground, explanation, contact }) => ({
      category,
      ground,
      explanation,
      contact,
    })),
  ).toEqual([
    {
      category: "violence_or_threat",
      ground: "illegal",
      explanation: REASONS,
      contact: { name: NAME, email: EMAIL },
    },
  ]);

  // A second report of the post while its case is open answers the first.
  await openAccountPage(page, author.profile.handle);
  await report();
  await form.getByRole("button", { name: text("report.category.harassment") }).click();
  await form.getByRole("button", { name: text("report.ground.guideline") }).click();
  await form.getByLabel(text("report.explanation")).fill("Again.");
  await form.getByRole("button", { name: text("report.send") }).click();
  await expect(result).toHaveText(onDay("report.repeat", first.received_at));
  await expect(form.getByTestId("report-reference")).toHaveText(
    text("report.reference", { reportId: first.report_id }),
  );
});

test("a person reports the story on screen, comes back to it, and reads its removal", async ({
  page,
  stack,
  ownerKey,
  shoot,
}) => {
  const rootKey = Buffer.from(stack.hubRootKey, "base64url");
  const profile = newProfile("Ada Author");
  const author = await imageAuthor(await loadCrypto(), { url: stack.hubUrl, rootKey }, profile);
  const words = "Fog over the harbour.";
  const story = author.session.signStory(words, { language: "en", createdAt: systemClock() });
  expect(await publishStory({ client: author.client, story })).toEqual({ ok: true });
  await signedInAccount(page);
  // With reduced motion a story waits, so none ends while the test goes on.
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openApp(page, `/account-stories/${author.account}`);
  const report = page.getByRole("button", {
    name: text("report.openStoryName", { name: isolated(profile.name) }),
  });
  // Once it shows, the reads that verify the story are done.
  await page.getByRole("button", { name: text("stories.more"), exact: true }).click();
  await expect(report).toBeVisible();
  const sent = recordHubRequests(page);
  const question = page.getByTestId("confirm");
  const form = page.getByTestId("report");
  const fill = async () => {
    await question.getByRole("button", { name: text("report.open") }).click();
    await expect(page.locator(":focus")).toHaveText(text("report.storyTitle"));
    await form.getByRole("button", { name: text("report.category.harassment") }).click();
    await form.getByRole("button", { name: text("report.ground.guideline") }).click();
    await form.getByLabel(text("report.explanation")).fill(REASONS);
  };
  await report.click();
  await expectNoHorizontalOverflow(page, "question about a story");
  await shoot(page, "question about a story");
  await walkScreen(page, "question about a story");
  await expectAccessible(page, "question about a story");
  await fill();
  expect(new URL(page.url()).pathname).toBe(`/report/story/${story.storyIdText}`);
  expect(sent).toEqual([]);
  await form.getByRole("button", { name: text("report.send") }).click();
  const result = form.getByTestId("report-result");
  await expect(result).toBeFocused();
  expect(sent).toEqual([{ method: "POST", path: "/moderation/reports", signed: true }]);
  await form.getByRole("button", { name: text("common.back") }).click();
  await expect(page.getByTestId("story").getByText(words, { exact: true })).toBeVisible();

  const { owner } = ownerOf(stack, ownerKey);
  const queue = await owner.cases();
  if (!queue.ok) throw new Error(queue.error.message);
  const open = queue.data.cases.find(({ content }) => content.story_id === story.storyIdText);
  const decided = await owner.decide(open?.case_id ?? "", {
    outcome: "removed",
    ground: "guideline",
    rule: "harassment",
    explanation: "The story attacks a person.",
  });
  if (!decided.ok) throw new Error(decided.error.message);

  // The viewer still shows the story it read; the hub takes no report of it.
  await page.getByRole("button", { name: text("stories.more"), exact: true }).click();
  await report.click();
  await fill();
  await form.getByRole("button", { name: text("report.send") }).click();
  await expect(result).toHaveText(text("report.storyGone"));

  await openApp(page, "/profile");
  await openAccount(page);
  await page.getByRole("button", { name: text("reports.link") }).click();
  for (const sentence of [
    onDay("reports.removed", decided.data.decided_at),
    text("reports.guideline", { content: "story" }),
  ]) {
    await expect(form.getByText(sentence, { exact: true })).toBeVisible();
  }
});

test("a post reported as advertising without a label says so once a moderator agreed, and its author reads why", async ({
  page,
  newContext,
  stack,
  ownerKey,
  shoot,
}) => {
  // Three screens, each at two widths, walked by Tab and checked by axe.
  test.slow();
  const author = await secondAccount(newContext, newProfile("Ada Author"));
  await writePost(author.page, "These boots carried me up every hill this year.");
  await signedInAccount(page);
  await openAccountPage(page, author.profile.handle);
  const check = async (on: typeof page, screen: string) => {
    const size = on.viewportSize();
    for (const width of [195, 360]) {
      await on.setViewportSize({ width, height: 780 });
      await expectNoHorizontalOverflow(on, `${screen} at ${width}`);
      await shoot(on, `${screen} at ${width}`);
    }
    await walkScreen(on, screen);
    await expectAccessible(on, screen);
    if (size !== null) await on.setViewportSize(size);
  };

  await page.getByRole("button", { name: text("postMenu.label") }).click();
  const name = text("report.openName", { name: isolated(author.profile.name) });
  await page.getByRole("link", { name }).click();
  const form = page.getByTestId("report");
  await form.getByRole("button", { name: text("report.category.unlabelled_ad") }).click();
  await form.getByRole("button", { name: text("report.ground.guideline") }).click();
  await form.getByLabel(text("report.explanation")).fill("The shop paid for this post.");
  await check(page, "report of a missing label");
  await form.getByRole("button", { name: text("report.send") }).click();
  await expect(form.getByTestId("report-result")).toBeVisible();

  const { owner } = ownerOf(stack, ownerKey);
  const queue = await owner.cases();
  if (!queue.ok) throw new Error(queue.error.message);
  const account = await hubAccountOf(stack.hubUrl, author.profile.handle);
  const open = queue.data.cases.find(({ content }) => content.author === account);
  const explanation = "A shop paid for this post, and it has no label.";
  const decided = await owner.decide(open?.case_id ?? "", {
    ...{ outcome: "marked_as_ad", ground: "guideline", rule: "unlabelled_ad" },
    explanation,
  });
  if (!decided.ok) throw new Error(decided.error.message);

  await openAccountPage(page, author.profile.handle);
  await expect(page.getByTestId("advertising")).toHaveText(text("advertising.marked"));
  await check(page, "marked post");

  await openApp(author.page, "/decisions");
  const statement = author.page.getByTestId("statement");
  await expect(statement.getByText(explanation, { exact: true })).toBeVisible();
  await expect(
    statement.getByText(text("statements.markStays", { content: "post" }), { exact: true }),
  ).toBeVisible();
  await check(author.page, "statement of a mark");
  await statement.getByRole("link", { name: text("reports.openPost") }).click();
  await expect(author.page.getByTestId("advertising")).toHaveText(text("advertising.marked"));
});
