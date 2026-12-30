// Two people, each in a browser of their own, write to each other over a real
// hub.

import type { Page } from "@playwright/test";
import { expect as expectSoon, test } from "../fixtures";
import {
  confirmWith,
  followLink,
  isolated,
  newProfile,
  openAccount,
  openAccountPage,
  openApp,
  openMore,
  openProfile,
  type Profile,
  secondAccount,
  signedInAccount,
  signInWith,
  signOut,
  signUp,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { hubDown } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";
import { type Scheme, showScheme } from "../support/scheme";
import { stored } from "../support/storage";

// A backup goes to the storage of the hub, which has the hub's own address.
test.use({ messages: true, hubOrigin: "other" });
// Two accounts, each made through onboarding.
test.setTimeout(120_000);

// The app looks for messages every 5 seconds, but every 30 after a look that
// failed or two quiet minutes (`SLOW_MS` in src/messages/store.ts). What one
// person sends may take that long to show at the other's.
const expect = expectSoon.configure({ timeout: 40_000 });

const SCHEMES: readonly Scheme[] = ["light", "dark"];

/** From the page of `other`: opens what the two wrote to each other. */
async function openConversation(page: Page, other: Profile): Promise<void> {
  await openAccountPage(page, other.handle);
  const link = page.getByRole("link", { name: text("messages.write"), exact: true });
  await followLink(
    page,
    link,
    () => link.click(),
    () => expect(page.getByTestId("conversation")).toBeVisible(),
  );
}

const start = (page: Page) =>
  page.getByRole("button", { name: text("messages.start"), exact: true }).click();

async function write(page: Page, words: string): Promise<void> {
  await page.getByTestId("message-text").fill(words);
  await page.getByRole("button", { name: text("messages.send"), exact: true }).click();
  await expect(page.getByTestId("message-text")).toHaveValue("");
  await expect(page.getByTestId("message-text")).toBeFocused();
}

async function end(page: Page): Promise<void> {
  await page.getByRole("button", { name: text("messages.more"), exact: true }).click();
  await page.getByRole("button", { name: text("messages.end") }).click();
  await page.getByTestId("confirm").getByText(text("messages.end"), { exact: true }).click();
  await expect(page.getByTestId("over")).toHaveText(text("messages.over.left"));
}

/** The message with these words, and what stands under it. */
const message = (page: Page, words: string) =>
  page.getByTestId("message").filter({ has: page.getByText(words, { exact: true }) });

async function checkScreen(page: Page, name: string): Promise<void> {
  await walkScreen(page, name);
  await expectNoHorizontalOverflow(page, name);
  for (const scheme of SCHEMES) {
    await showScheme(page, scheme);
    await expectAccessible(page, `${name}, ${scheme}`);
  }
  await showScheme(page, null);
}

test("two people write to each other, in two tabs too, until one ends it, and a sign-out leaves nothing", async ({
  page,
  context,
  newContext,
  requests,
  stack,
  shoot,
}) => {
  const vera = newProfile("Vera Viewer");
  const way = await signUp(page, vera);
  const other = await secondAccount(newContext, newProfile("عدا الكاتبة"));
  const ada = other.profile;
  const name = isolated(ada.name);

  // Before Ada opened her messages there is no device to write to.
  await openAccountPage(page, ada.handle);
  expect(requests).not.toContain(`${stack.url}${stack.messengerChunk}`);
  await openConversation(page, ada);
  await expect(page.getByTestId("messages-about")).toContainText(
    text("messages.about.who", { name }),
  );
  expect(requests).toContain(`${stack.url}${stack.messengerChunk}`);
  await start(page);
  await expect(page.getByTestId("not-reachable")).toContainText(
    text("messages.notReachable", { name }),
  );
  await expect(page.getByTestId("message-text")).toHaveCount(0);
  await openApp(other.page);
  await openProfile(other.page);
  // Without the hub it is not known that there are none.
  const connect = await hubDown(other.page);
  await other.page.getByRole("link", { name: text("messages.title"), exact: true }).click();
  // The profile below can say the same of its posts.
  const conversations = other.page.getByTestId("conversations");
  await expect(conversations.getByText(text("problem.unreachable"))).toBeVisible();
  await expect(other.page.getByText(text("messages.emptyTitle"))).toHaveCount(0);
  await connect();
  // The page can also look again by itself, and then the button is gone.
  const again = other.page.getByRole("button", { name: text("common.tryAgain") });
  await expect(async () => {
    if (await again.isVisible()) await again.click({ timeout: 1_000 });
    await expect(other.page.getByText(text("messages.emptyTitle"))).toBeVisible({ timeout: 2_000 });
  }).toPass({ timeout: 10_000 });

  await start(page);
  await expect(page.getByTestId("message-text")).toBeFocused();
  await checkScreen(page, "conversation before the first message");
  await page.getByRole("button", { name: text("messages.backup.decide") }).click();
  await checkScreen(page, "question about the backup");
  await page.getByRole("button", { name: text("messages.backup.yes") }).click();
  await confirmWith(page, way, async () => {
    await checkScreen(page, "words for the backup");
    await shoot(page, "words for the backup");
    await page.getByRole("button", { name: text("messages.backup.yes") }).click();
  });
  await expect(page.getByTestId("backup-said")).toBeFocused();
  const first = "Hello Ada,\nare you there? 👋🏽";
  await write(page, first);
  await expect(message(page, first)).toContainText("Sent.");
  await expect(page.getByTestId("messages-about")).toHaveCount(0);

  // Ada's list says that something is new, once, and no longer once she read it.
  const chat = other.page.getByTestId("chat");
  await expect(chat.getByText(text("messages.new"), { exact: true })).toBeVisible();
  const from = isolated(vera.name);
  await expectAnnounced(other.page, "announcements", text("messages.heardFrom", { name: from }));
  await checkScreen(other.page, "conversations");
  await shoot(other.page, "conversations");
  // All of the row opens the chat, and only its name is a link.
  await expect(chat.getByRole("link")).toHaveCount(1);
  await chat.getByText(/^(Now|\d+ min)$/).click();
  await expect(message(other.page, first)).toBeVisible();
  await other.page.getByTestId("message-text").fill("And then");
  await other.page.getByRole("button", { name: text("common.back"), exact: true }).click();
  await expect(chat).toBeVisible();
  await expect(chat.getByText(text("messages.new"), { exact: true })).toHaveCount(0);
  await chat.getByRole("link").click();
  await expect(other.page.getByTestId("message-text")).toHaveValue("And then");
  // The browser asks before a reload only until the words are on the disk.
  const asks = () => {
    const event = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(event);
    return event.defaultPrevented;
  };
  await other.page.getByTestId("message-text").fill("And then,");
  expect(await other.page.evaluate(asks)).toBe(true);
  await expect.poll(() => other.page.evaluate(asks)).toBe(false);
  await other.page.reload();
  await expect(other.page.getByTestId("message-text")).toHaveValue("And then,");
  await write(other.page, "Yes.");
  await expect(message(page, "Yes.")).toBeVisible();
  await expectAnnounced(
    page,
    "announcements",
    text("messages.heard", { name, text: isolated("Yes.") }),
  );

  await page.reload();
  await expect(message(page, "Yes.")).toBeVisible();
  await expect(message(page, first)).toContainText("Sent.");
  const tab = await context.newPage();
  await openConversation(tab, ada);
  await write(tab, "From another tab.");
  await expect(message(tab, "From another tab.")).toContainText("Sent.");
  await expect(message(page, "From another tab.")).toContainText("Sent.");
  await checkScreen(page, "conversation");
  await shoot(page, "conversation");
  expect((await stored(page)).keys.some((key) => key.includes("messages/rows"))).toBe(true);

  await end(other.page);
  await expect(page.getByTestId("over")).toHaveText(text("messages.over.gone", { name }));
  await expect(page.getByTestId("message-text")).toHaveCount(0);
  await page.getByRole("button", { name: text("messages.startAgain") }).click();
  await write(page, "Once more.");
  await expect(message(other.page, "Once more.")).toBeVisible();

  await openApp(tab);
  await openProfile(tab);
  await openAccount(tab);
  await tab.getByRole("link", { name: text("messages.backup.title") }).click();
  await expect(tab.getByTestId("backup-state")).toContainText("The last one is from");
  await checkScreen(tab, "backup");
  await shoot(tab, "backup");
  await tab.getByRole("button", { name: text("common.back"), exact: true }).click();
  await tab.getByRole("button", { name: text("account.signOut") }).click();
  await expect(tab.getByTestId("confirm-question")).toContainText(text("account.confirmMessages"));
  await tab.getByRole("button", { name: text("common.cancel") }).click();
  // What came within the hour goes with the sign-out.
  const backup = tab.waitForResponse(
    (answer) => answer.request().method() === "PUT" && answer.url().endsWith("/media/backups"),
  );
  await signOut(tab);
  expect((await backup).status()).toBe(200);
  await expect
    .poll(async () => (await stored(tab)).keys.filter((key) => key.includes("messages/rows")))
    .toEqual([]);

  await tab.getByRole("link", { name: text("welcome.signIn") }).click();
  await signInWith(tab, way);
  await openProfile(tab);
  await tab.getByRole("link", { name: text("messages.title"), exact: true }).click();
  await expect(tab.getByTestId("restore")).toContainText("are back from the backup.");
  // The conversation shows once the name of the other is read.
  await expect(tab.getByTestId("chat")).toBeVisible();
  await checkScreen(tab, "conversations after a restore");
  await shoot(tab, "conversations after a restore");
  await tab.getByTestId("chat").getByRole("link").press("Enter");
  await expect(message(tab, first)).toBeVisible();
  await expect(message(tab, "Once more.")).toBeVisible();
});

test("words of any length fit, a block stops messages, and messages that do not load say what to do", async ({
  page,
  newContext,
  stack,
  guard,
  shoot,
}) => {
  const vera = await signedInAccount(page, newProfile("Vera Viewer"));
  const other = await secondAccount(newContext, newProfile("Adelheid Autorin-Lindqvist"));
  const ada = isolated(other.profile.name);

  // As after a release that replaced the script.
  const gone = (url: URL) => url.pathname === stack.messengerChunk;
  guard.allowMissing(stack.messengerChunk);
  await page.route(gone, (route) => route.abort("connectionrefused"));
  await openConversation(page, other.profile);
  await expect(page.getByTestId("messages-failed")).toContainText(text("messages.failed"));
  await shoot(page, "messages did not load");
  await page.unroute(gone);
  await page.getByRole("button", { name: text("common.tryAgain") }).click();
  await openConversation(other.page, vera);
  await expect(other.page.getByRole("button", { name: text("messages.start") })).toBeVisible();
  await start(page);

  // A look for messages that takes long holds a message up, and not the field.
  const field = page.getByTestId("message-text");
  let release = () => {};
  const slow = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route("**/messaging/queue", async (route) => {
    await slow;
    await route.continue();
  });
  await page.waitForRequest("**/messaging/queue");
  await write(page, "Are you there?");
  await field.fill("And\tthen");
  await expect(message(page, "Are you there?")).toHaveCount(0);
  release();
  await expect(message(page, "Are you there?")).toContainText("Sent.");
  // What cannot go comes back.
  await page.getByRole("button", { name: text("messages.send"), exact: true }).click();
  await expect(page.getByText(text("messages.error.text"))).toBeVisible();
  await expect(field).toHaveValue("And\tthen");

  // 200 percent zoom of the narrowest phone.
  await page.setViewportSize({ width: 180, height: 390 });
  const long = `${"Donaudampfschifffahrt".repeat(6)} مرحبا`;
  await write(page, long);
  await expect(message(page, long)).toContainText("Sent.");
  // The newest message is taller than what shows, so its end does.
  await expect(message(page, long).getByText(/, sent$/)).toBeInViewport({ ratio: 1 });
  // Also for somebody who read further up as they sent it.
  await page.getByRole("heading", { level: 1 }).scrollIntoViewIfNeeded();
  await expect(message(page, long).getByText(/, sent$/)).not.toBeInViewport();
  await write(page, "Did you read it?");
  await expect(message(page, "Did you read it?").getByText(/, sent$/)).toBeInViewport({ ratio: 1 });
  await expectNoHorizontalOverflow(page, "conversation at 200 percent");
  await shoot(page, "conversation at 200 percent");

  // Neither side reads why the other gets no message.
  await expect(message(other.page, long)).toBeVisible();
  await openAccountPage(other.page, vera.handle);
  await openMore(other.page);
  await other.page.getByRole("button", { name: text("block.block"), exact: true }).click();
  await other.page.getByTestId("confirm").getByText(text("block.block"), { exact: true }).click();
  await expect(other.page.getByRole("button", { name: text("block.unblock") })).toBeEnabled();
  await expect(
    other.page.getByRole("link", { name: text("messages.write"), exact: true }),
  ).toHaveCount(0);
  await write(page, "Still there?");
  await expect(message(page, "Still there?")).toContainText(
    `Whitespace did not confirm this message. No messages reach ${ada} at the moment.`,
  );
  await other.page.goBack();
  await expect(
    other.page.getByText(text("messages.blocked", { name: isolated(vera.name) })),
  ).toBeVisible();
  await end(other.page);
});
