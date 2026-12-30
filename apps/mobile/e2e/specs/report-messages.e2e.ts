// A person reports messages from the conversation, a moderator warns who sent
// them, and both read what became of it. The report holds the chosen messages
// and nothing else of the conversation, and neither its answer nor the
// statement says who reported.

import type { Page } from "@playwright/test";
import { loadCrypto, type StaffKey } from "@whitespace/crypto";
import { test as base, expect } from "../fixtures";
import {
  appReady,
  isolated,
  newProfile,
  openAccount,
  openApp,
  openProfile,
  type Profile,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { ownAuthor, ownerOf } from "../support/hub";
import { tabTo, walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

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
  // The notifications module writes the notifications in its handlers.
  hubHandlers: [true, { scope: "worker" }],
});

test.use({ messages: true });
// Two accounts, each made through onboarding.
test.setTimeout(180_000);

const WHY = "They follow me home.";

async function openConversation(page: Page, other: Profile): Promise<void> {
  await openApp(page, `/u/${other.handle}`);
  await page.getByRole("link", { name: text("messages.write"), exact: true }).click();
  await expect(page.getByTestId("conversation")).toBeVisible();
}

async function write(page: Page, words: string): Promise<void> {
  await page.getByTestId("message-text").fill(words);
  await page.getByRole("button", { name: text("messages.send"), exact: true }).click();
  await expect(page.getByTestId("message").filter({ hasText: words })).toContainText("Sent.");
}

/** Reads the page in `language` from its next load on. */
async function speak(page: Page, language: string): Promise<void> {
  const userAgent = await page.evaluate(() => navigator.userAgent);
  const session = await page.context().newCDPSession(page);
  await session.send("Emulation.setUserAgentOverride", { userAgent, acceptLanguage: language });
  await page.reload();
  await appReady(page);
}

/** At 200 percent zoom of 390 and at its full width, light and dark. */
async function checkScreen(
  page: Page,
  name: string,
  shoot: (page: Page, name: string) => Promise<void>,
): Promise<void> {
  const size = page.viewportSize();
  await walkScreen(page, name);
  for (const width of [195, size?.width ?? 390]) {
    await page.setViewportSize({ width, height: size?.height ?? 844 });
    await expectNoHorizontalOverflow(page, `${name} at ${width}`);
    for (const scheme of ["light", "dark"] as const) {
      await showScheme(page, scheme);
      await expectAccessible(page, `${name} at ${width}, ${scheme}`);
    }
    await shoot(page, `${name} at ${width}`);
  }
  await showScheme(page, null);
}

test("a person reports messages, and who sent them reads the warning and not who reported", async ({
  page,
  newContext,
  stack,
  ownerKey,
  shoot,
}) => {
  const vera = await signedInAccount(page, newProfile("Vera Viewer"));
  const other = await secondAccount(newContext, newProfile("Ada Author"));
  const ada = other.profile;
  const name = isolated(ada.name);
  // Nobody can be written to before they opened their messages.
  await openApp(page, "/your-messages");
  await expect(page.getByText(text("messages.emptyTitle"))).toBeVisible();
  await openConversation(other.page, vera);
  await other.page.getByRole("button", { name: text("messages.start"), exact: true }).click();
  await write(other.page, "I know where you live.");
  await write(other.page, "Nice weather.");
  await openConversation(page, ada);
  await write(page, "Leave me alone.");

  // By keyboard, from the conversation to the sent report.
  const form = page.getByTestId("report");
  const enter = async (label: string) => {
    await tabTo(page, new RegExp(`"${label}`), 60);
    await page.keyboard.press("Enter");
  };
  await enter(text("messages.more"));
  await enter(text("report.messagesTitle"));
  await expect(page.locator(":focus")).toHaveText(text("report.messagesTitle"));
  const boxes = form.getByTestId("report-message");
  await expect(boxes).toHaveCount(2);
  await expect(form.getByText("Leave me alone.")).toHaveCount(0);
  await expect(form.getByText(text("report.messagesWhat"))).toBeVisible();
  await expect(form.getByText(text("report.messagesGuess", { name }))).toBeVisible();
  await speak(page, "de-DE");
  await expect(form.getByText(text("report.messagesWhat", undefined, "de"))).toBeVisible();
  // The longer German words at 200 percent zoom.
  const size = page.viewportSize() ?? { width: 390, height: 844 };
  await page.setViewportSize({ width: 195, height: size.height });
  await expectNoHorizontalOverflow(page, "report messages in German at 195");
  await shoot(page, "report messages in German at 195");
  await page.setViewportSize(size);
  await speak(page, "en-GB");
  await expect(boxes).toHaveCount(2);
  await tabTo(page, /I know where you live\./);
  await page.keyboard.press("Space");
  await expect(boxes.first()).toBeChecked();
  await checkScreen(page, "report messages", shoot);
  await enter(text("report.category.harassment"));
  await enter(text("report.ground.guideline"));
  await tabTo(page, new RegExp(text("report.explanation")));
  await page.keyboard.type(WHY);
  const request = page.waitForRequest(`${stack.hubUrl}/moderation/reports`);
  await enter(text("report.send"));
  const { messages, group_id: _, account: _of, ...sent } = (await request).postDataJSON();
  expect(messages).toHaveLength(1);
  const plaintext = Buffer.from(messages[0].plaintext, "base64url").toString();
  expect(plaintext).toContain("I know where you live.");
  expect(sent).toEqual({ category: "harassment", ground: "guideline", explanation: WHY });
  await expect(form.getByTestId("report-result")).toBeFocused();
  // It comes once the hub has said whether the account is blocked.
  await expect(form.getByRole("button", { name: text("block.block") })).toBeVisible();
  await checkScreen(page, "messages reported", shoot);
  await enter(text("block.block"));
  await enter(text("block.block"));
  await expect(form.getByRole("button", { name: text("block.unblock") })).toBeEnabled();
  await enter(text("common.back"));
  await expect(page.getByTestId("conversation")).toBeVisible();
  await expect(page.getByText(text("messages.blocked", { name }))).toBeVisible();

  const { owner } = ownerOf(stack, ownerKey);
  const queue = await owner.cases();
  if (!queue.ok) throw new Error(queue.error.message);
  const caseId = queue.data.cases[0]?.case_id ?? "";
  const decided = await owner.decide(caseId, {
    ...{ outcome: "warned", messages: [0], ground: "guideline", rule: "harassment" },
    explanation: "It frightens a person.",
  });
  if (!decided.ok) throw new Error(decided.error.message);

  const author = await ownAuthor(other.page, await loadCrypto(), stack);
  const notified = async () => {
    const answer = await author.client.get("/notifications/mine");
    return answer.ok ? answer.data.notifications.map(({ about }) => about.kind) : [];
  };
  await expect.poll(notified).toEqual(["messages_warned"]);
  await openApp(other.page, "/inbox");
  const notice = other.page.getByTestId("notification");
  await expect(notice.getByText(text("notifications.messagesWarned"))).toBeVisible();
  await notice.getByRole("link", { name: text("statements.link") }).click();
  const statement = other.page.getByTestId("statement");
  await expect(statement.getByTestId("statement-message")).toHaveCount(1);
  for (const words of [
    "I know where you live.",
    "It frightens a person.",
    text("statements.rule.harassment", { content: "messages" }),
    text("statements.startedByReport"),
    text("statements.warningCounts"),
  ]) {
    await expect(statement.getByText(words, { exact: true })).toBeVisible();
  }
  for (const secret of [vera.name, vera.handle, WHY, "Nice weather."]) {
    await expect(other.page.getByText(secret)).toHaveCount(0);
  }
  await expect(
    statement.getByRole("button", { name: new RegExp(`^${text("complaint.open")} `) }),
  ).toBeVisible();
  await checkScreen(other.page, "warned for messages", shoot);

  await openApp(page, "/profile");
  await openProfile(page);
  await openAccount(page);
  await page.getByRole("button", { name: text("reports.link") }).click();
  const entry = page.getByTestId("report");
  await expect(entry.getByText(/Whitespace warned the person who sent the messages/)).toBeVisible();
  await expect(entry.getByText(text("reports.guideline", { content: "messages" }))).toBeVisible();
  await expectAccessible(page, "answer to a report of messages");
});
