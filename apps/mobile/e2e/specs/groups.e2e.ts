// Three people, each in a browser of their own, in one group over a real hub.

import type { Page } from "@playwright/test";
import { scene } from "@whitespace/crypto/test-png";
import { expect as expectSoon, test } from "../fixtures";
import {
  isolated,
  newProfile,
  openAccountPage,
  openApp,
  openMore,
  type Profile,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectDrawn, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

test.use({ messages: true, hubOrigin: "other" });
// Three accounts, each made through onboarding.
test.setTimeout(180_000);

// The app looks for messages every 5 seconds, but every 30 after a look that
// failed or two quiet minutes (`SLOW_MS` in src/messages/store.ts). What one
// person sends may take that long to show at the other's.
const expect = expectSoon.configure({ timeout: 40_000 });

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });

async function checkScreen(page: Page, name: string): Promise<void> {
  await walkScreen(page, name);
  await expectNoHorizontalOverflow(page, name);
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `${name}, ${scheme}`);
  }
  await showScheme(page, null);
}

/** At 200 percent zoom. */
async function zoomed(
  page: Page,
  name: string,
  shoot: (page: Page, name: string) => Promise<void>,
): Promise<void> {
  const size = page.viewportSize();
  await page.setViewportSize({ width: 195, height: 390 });
  await expectNoHorizontalOverflow(page, `${name} at 200 percent`);
  await shoot(page, `${name} at 200 percent`);
  if (size !== null) await page.setViewportSize(size);
}

async function write(page: Page, words: string): Promise<void> {
  await page.getByTestId("message-text").fill(words);
  await button(page, text("messages.send")).click();
  await expect(message(page, words)).toContainText("Sent.");
}

const message = (page: Page, words: string) =>
  page.getByTestId("message").filter({ has: page.getByText(words, { exact: true }) });

/** A device takes messages once it opened them. */
async function openMessages(page: Page): Promise<void> {
  await openApp(page, "/your-messages");
  await expect(page.getByText(text("messages.emptyTitle"))).toBeVisible();
}

async function openNewGroup(page: Page): Promise<void> {
  await openApp(page, "/your-messages");
  await page.getByRole("link", { name: text("messages.group.new"), exact: true }).click();
}

/** Finds `profile` and presses the button that adds them. */
async function add(page: Page, profile: Profile): Promise<void> {
  await page.getByTestId("search-field").fill(profile.handle);
  await button(page, text("search.go")).click();
  const name = isolated(profile.name);
  await button(page, text("messages.group.addName", { name })).click();
}

/** Opens who is in the group, which stands behind "More about this conversation". */
async function openMembers(page: Page): Promise<void> {
  const manage = page.getByRole("link", { name: text("messages.group.manage"), exact: true });
  await expect(button(page, text("messages.more"))).toBeVisible();
  if (!(await manage.isVisible())) await button(page, text("messages.more")).click();
  await manage.click();
}

test("three people write in a group, each reads who wrote, and a block hides what one of them writes", async ({
  page,
  newContext,
  stack,
  shoot,
}) => {
  const vera = await signedInAccount(page, newProfile("Vera Viewer"));
  const ada = await secondAccount(newContext, newProfile("Ada Author"));
  const ben = await secondAccount(newContext, newProfile("Ben Beispiel"));
  for (const { page: one } of [ada, ben]) await openMessages(one);

  await openNewGroup(page);
  await expect(button(page, text("messages.group.start"))).toBeDisabled();
  for (const { profile } of [ada, ben]) {
    await add(page, profile);
    await expect(page.getByTestId("chosen")).toContainText(profile.name);
  }
  const name = "Choir “Kehlkopf” 🎶";
  await page.getByTestId("group-name").fill(name);
  await checkScreen(page, "new group");
  await shoot(page, "new group");
  await button(page, text("messages.group.start")).click();
  await expect(page.getByTestId("group")).toContainText(name);
  await expect(page.getByTestId("messages-about")).toContainText(text("messages.group.about.who"));
  await shoot(page, "group before the first message");
  await write(page, "Tomorrow at eight?");

  // The name comes in the group, and not from the hub.
  await ada.page.getByRole("link", { name: new RegExp(name) }).click();
  const by = { name: isolated(vera.name), group: isolated(name) };
  await expect(ada.page.getByTestId("name")).toContainText(text("messages.group.named", by));
  await write(ada.page, "Yes.");
  await expect(message(page, "Yes.")).toContainText(`From ${isolated(ada.profile.name)}`);
  const heard = { name: isolated(ada.profile.name), text: isolated("Yes.") };
  await expectAnnounced(page, "announcements", text("messages.heard", heard));

  const chat = ben.page.getByTestId("chat");
  await expect(chat).toContainText(text("messages.new"));
  await checkScreen(ben.page, "conversations with a group");
  await shoot(ben.page, "conversations with a group");
  await openAccountPage(ben.page, ada.profile.handle);
  await openMore(ben.page);
  await button(ben.page, text("block.block")).click();
  await ben.page.getByTestId("confirm").getByText(text("block.block"), { exact: true }).click();
  await expect(button(ben.page, text("block.unblock"))).toBeEnabled();
  await write(ada.page, "I bring cake.");
  await expect(message(page, "I bring cake.")).toBeVisible();
  await openApp(ben.page, "/your-messages");
  await chat.getByRole("link").click();
  const hidden = text("messages.group.hidden", { name: isolated(ada.profile.name) });
  await expect(ben.page.getByTestId("hidden")).toHaveText(hidden);
  await expect(message(ben.page, "I bring cake.")).toHaveCount(0);
  await write(ben.page, "I am late.");
  await expect(message(ada.page, "I am late.")).toBeVisible();

  // One upload, which each of the others loads.
  const sent: string[] = [];
  page.on("request", (one) => {
    if (one.method() === "POST" && one.url().endsWith("/v1/uploads")) sent.push(one.url());
  });
  const chooser = page.waitForEvent("filechooser");
  await button(page, text("storyWriter.addPhoto")).click();
  const file = { name: "hall.png", mimeType: "image/png", buffer: Buffer.from(scene(640, 480, 0)) };
  await (await chooser).setFiles([file]);
  await expectDrawn(page, "group", text("messages.photo.chosen"));
  await expect(page.getByText(text("messages.group.photo.about"))).toBeVisible();
  await checkScreen(page, "group with a chosen photo");
  await shoot(page, "group with a chosen photo");
  await zoomed(page, "group with a chosen photo", shoot);
  await page.getByLabel(text("messages.photo.label"), { exact: true }).fill("The old hall.");
  await button(page, text("messages.send")).click();
  for (const one of [page, ada.page, ben.page]) await expectDrawn(one, "message", "The old hall.");
  expect(sent).toHaveLength(1);
  await shoot(ada.page, "group with a photo");

  // Vera reports what Ada wrote. Ben's message cannot go with it. The form lists what is there as it opens.
  await expect(message(page, "I am late.")).toBeVisible();
  await button(page, text("messages.more")).click();
  await page.getByRole("link", { name: text("report.messagesTitle"), exact: true }).click();
  const form = page.getByTestId("report");
  await expect(form.getByText(text("report.groupGuess"))).toBeVisible();
  const box = (words: string) => form.getByRole("checkbox", { name: new RegExp(words) });
  await expect(form.getByTestId("report-message")).toHaveCount(3);
  await box("I bring cake").click();
  await expect(box("Yes")).toBeEnabled();
  await expect(box("I am late")).toBeDisabled();
  await expect(form.getByTestId("report-messages-why")).toHaveText(text("report.groupOther"));
  await checkScreen(page, "report from a group");
  await shoot(page, "report from a group");
  await zoomed(page, "report from a group", shoot);
  await button(page, text("report.category.harassment")).click();
  await button(page, text("report.ground.guideline")).click();
  await form.getByTestId("report-explanation").fill("It mocks somebody.");
  const request = page.waitForRequest(`${stack.hubUrl}/moderation/reports`);
  await button(page, text("report.send")).click();
  const { messages } = (await request).postDataJSON();
  expect(messages).toHaveLength(1);
  expect(Buffer.from(messages[0].plaintext, "base64url").toString()).toContain("I bring cake.");
  await expect(form.getByTestId("report-result")).toBeFocused();
  const block = text("report.groupBlock", { name: isolated(ada.profile.name) });
  await expect(form.getByText(block)).toBeVisible();
  await shoot(page, "reported from a group");
  await button(page, text("common.back")).click();
  await expect(page.getByTestId("group")).toBeVisible();
  await checkScreen(ben.page, "group");
  await shoot(ben.page, "group");
  await zoomed(ben.page, "group", shoot);
});

test("whoever started a group takes somebody out and brings them back, and nobody does who left", async ({
  page,
  newContext,
  shoot,
}) => {
  await signedInAccount(page, newProfile("Vera Viewer"));
  const ada = await secondAccount(newContext, newProfile("Ada Author"));
  const ben = await secondAccount(newContext, newProfile("Ben Beispiel"));
  const name = isolated(ben.profile.name);
  for (const { page: one } of [ada, ben]) await openMessages(one);
  await openNewGroup(page);
  for (const { profile } of [ada, ben]) await add(page, profile);
  await button(page, text("messages.group.start")).click();
  await write(page, "Before.");
  await ben.page.getByTestId("chat").getByRole("link").click();
  await expect(message(ben.page, "Before.")).toBeVisible();

  const members = page.getByTestId("member");
  await openMembers(page);
  await expect(members).toHaveCount(2);
  await checkScreen(page, "people in a group");
  await shoot(page, "people in a group");
  await ben.page.getByTestId("message-text").focus();
  await button(page, text("messages.group.removeName", { name })).click();
  const confirm = page.getByTestId("confirm");
  await expect(confirm).toContainText(text("messages.group.removeConfirm", { name }));
  await button(page, text("messages.group.remove")).click();
  await expect(members).toHaveCount(1);
  await expectAnnounced(page, "announcements", text("messages.group.went", { name }));
  await expect(ben.page.getByTestId("over")).toHaveText(text("messages.group.over.ended"));
  // The field that had the focus is gone.
  await expectAnnounced(ben.page, "announcements", text("messages.group.over.ended"));
  await expect(ben.page.locator(":focus")).toHaveText(text("messages.group.unnamed"));
  await page.getByTestId("group-name").fill("Without Ben");
  await button(page, text("messages.group.rename")).click();
  await expect(page.getByRole("heading", { name: "Without Ben" })).toBeVisible();
  await button(page, text("common.back")).click();
  await write(page, "Meanwhile.");

  // Back again, Ben reads from then on, and learns the name.
  await openMembers(page);
  await add(page, ben.profile);
  await expect(members).toHaveCount(2);
  await expect(ben.page.getByRole("heading", { name: "Without Ben" })).toBeVisible();
  await write(ben.page, "Here again.");
  await expect(message(ben.page, "Before.")).toBeVisible();
  await expect(message(ben.page, "Meanwhile.")).toHaveCount(0);

  // The hub hands out a person's devices twice a day, and Ben's are used up: Ada leaves.
  await ada.page.getByTestId("chat").getByRole("link").click();
  await openMembers(ada.page);
  await expect(button(ada.page, text("messages.group.leave"))).toBeVisible();
  await expect(ada.page.getByTestId("group-name")).toHaveCount(0);
  await button(ada.page, text("messages.group.leave")).click();
  await expect(ada.page.getByTestId("confirm")).toContainText(text("messages.group.leaveConfirm"));
  await shoot(ada.page, "leaving a group");
  await ada.page
    .getByTestId("confirm")
    .getByRole("button", { name: text("messages.group.leave") })
    .click();
  await expect(ada.page.getByTestId("over")).toHaveText(text("messages.group.over.left"));
  await expect(members).toHaveCount(1);
  await add(page, ada.profile);
  await expect(page.getByTestId("group-failed")).toHaveText(
    text("messages.group.error.left", { name: isolated(ada.profile.name) }),
  );
  const again = text("messages.group.addName", { name: isolated(ada.profile.name) });
  await expect(button(page, again)).toBeFocused();
  await zoomed(page, "people in a group", shoot);
});
