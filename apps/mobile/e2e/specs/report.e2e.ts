// A person reports another account's post as illegal: opening the form
// sends nothing, "Send report" sends one signed request, the confirmation
// gives the day and the reference, staff read the report in the case, a
// second report of the post answers the first, and nothing the person
// entered stays in the browser. A person reports the story on screen and
// reads its removal.

import {
  loadCrypto,
  publishStory,
  StaffClient,
  type StaffKey,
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
  openAccountPage,
  openApp,
  secondAccount,
  signedInAccount,
  writePost,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { recordHubRequests } from "../support/hub";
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
  const intl = createIntl({ locale: "en", messages: MESSAGES.en, timeZone: "UTC" });
  return intl.formatMessage({ id }, { date: new Date(seconds * 1000), content: "story" });
}

/** The hub's first owner, who moderates. */
function ownerOf(stack: Stack, ownerKey: StaffKey): StaffClient {
  if (stack.firstOwner === undefined) throw new Error("the hub enrolled no first owner");
  const hubRootKey = Buffer.from(stack.hubRootKey, "base64url");
  const signer = ownerKey.staffSigner({ hubRootKey, staffId: stack.firstOwner });
  return new StaffClient({ baseUrl: stack.hubUrl, signer, allowCleartextSigning: true });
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
  await openAccountPage(page, author.profile.handle);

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
  const owner = ownerOf(stack, ownerKey);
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

test("a person reports the story on screen, comes back to it, and reads its removal @desktop", async ({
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
  await openApp(page, `/account-stories/${author.account}`);
  const report = page.getByRole("button", {
    name: text("report.openStoryName", { name: isolated(profile.name) }),
  });
  // Once it shows, the reads that verify the story are done.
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

  const owner = ownerOf(stack, ownerKey);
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
    text("reports.story", { storyId: story.storyIdText }),
  ]) {
    await expect(form.getByText(sentence, { exact: true })).toBeVisible();
  }
});
