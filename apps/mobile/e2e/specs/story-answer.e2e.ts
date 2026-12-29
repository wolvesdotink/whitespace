// Two people, each in a browser of their own: one publishes a story, and the
// other answers it with a private message over a real hub.

import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import {
  isolated,
  newProfile,
  openAccountPage,
  openApp,
  openProfile,
  openStoryWriter,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

test.use({ messages: true });
test.setTimeout(120_000);

const WORDS = "Fog over the harbour this morning.";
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

/** Opens the stories of `handle` from the account's page, and the field under the first. */
async function openAnswer(page: Page, handle: string, name: string): Promise<void> {
  await openAccountPage(page, handle);
  await page.getByTestId("stories-link").click();
  await button(page, text("stories.answerName", { name: isolated(name) })).click();
  await expect(page.getByTestId("message-text")).toBeFocused();
}

test("a reader answers a story, its author reads which one, and only the report of a view names it", async ({
  page,
  newContext,
  shoot,
}) => {
  const vera = await signedInAccount(page, newProfile("Vera Viewer"));
  const ada = await secondAccount(newContext, newProfile("Ada Author"));
  for (const one of [page, ada.page]) await one.emulateMedia({ reducedMotion: "reduce" });
  await openProfile(ada.page);
  await openStoryWriter(ada.page);
  await ada.page.getByTestId("story-text").fill(WORDS);
  const published = ada.page.waitForRequest((request) => request.method() === "PUT");
  await button(ada.page, text("storyWriter.publish")).click();
  const story = new URL((await published).url()).pathname.split("/").at(-1) ?? "";
  expect(story).toMatch(/^01[0-9a-f]{64}$/);
  await expect(ada.page.getByTestId("story")).toContainText(WORDS);
  await expect(ada.page.getByRole("button", { name: text("stories.answer") })).toHaveCount(0);

  // She has not opened messages yet, so none reaches her. The words stay.
  const named: string[] = [];
  const forms = [story, Buffer.from(story, "hex").toString("base64url")];
  page.on("request", (request) => {
    // The viewer reports a story it showed, up to half a minute later, answered or not.
    if (new URL(request.url()).pathname === "/stories/views") return;
    const all = `${request.url()} ${request.postData()}`;
    if (forms.some((form) => all.includes(form))) named.push(all);
  });
  await openAnswer(page, ada.profile.handle, ada.profile.name);
  const field = page.getByTestId("message-text");
  await expect(button(page, text("messages.send"))).toBeDisabled();
  await field.fill("Where was that?");
  await checkScreen(page, "answer to a story");
  await shoot(page, "answer to a story");
  // At 200 percent zoom the field and its buttons can still be reached.
  const size = page.viewportSize();
  await page.setViewportSize({ width: 195, height: 390 });
  await checkScreen(page, "answer to a story at 200 percent");
  await button(page, text("messages.send")).scrollIntoViewIfNeeded();
  await expect(button(page, text("messages.send"))).toBeInViewport({ ratio: 1 });
  await shoot(page, "answer to a story at 200 percent");
  if (size !== null) await page.setViewportSize(size);
  await button(page, text("messages.send")).click();
  await expect(page.getByTestId("not-reachable")).toBeVisible();
  await expect(field).toHaveValue("Where was that?");
  await openApp(ada.page, "/your-messages");
  await expect(ada.page.getByText(text("messages.emptyTitle"))).toBeVisible();

  // The hub's answers get lost until the page has said so: a look the app takes
  // by itself may send the message before the look of the button does.
  let tries = 0;
  let losing = true;
  await page.route("**/messaging/groups/*/messages", async (route) => {
    tries += 1;
    if (!losing) return route.continue();
    await route.fetch();
    await route.abort("connectionreset");
  });
  await button(page, text("messages.send")).click();
  const said = page.getByTestId("story-answered");
  await expect(said).toBeFocused();
  await expect(said).toHaveText(text("stories.answerWaiting", { name: isolated("Ada Author") }));
  await shoot(page, "answer written down");
  losing = false;
  await page.getByRole("link", { name: text("messages.title"), exact: true }).click();
  const message = page.getByTestId("message");
  await expect(message).toContainText("Sent.");
  await expect(message.getByTestId("answered-story")).toContainText(WORDS);
  expect(tries).toBeGreaterThan(1);

  // Ada reads it once, with her story, and no longer which one when it is gone.
  await openAccountPage(ada.page, vera.handle);
  await ada.page.getByRole("link", { name: text("messages.write"), exact: true }).click();
  const answer = ada.page.getByTestId("message");
  await expect(answer).toHaveCount(1);
  await expect(answer).toContainText("Where was that?");
  await expect(answer.getByTestId("answered-story")).toHaveText(
    `${text("messages.storyYours")}${WORDS}`,
  );
  await checkScreen(ada.page, "conversation with an answer");
  await shoot(ada.page, "conversation with an answer");
  await openApp(ada.page, "/profile");
  await ada.page.getByTestId("stories-link").click();
  await button(ada.page, text("stories.delete")).click();
  await ada.page.getByTestId("confirm").getByText(text("stories.delete"), { exact: true }).click();
  await expect(ada.page.getByTestId("profile-header")).toBeVisible();
  await ada.page.getByRole("link", { name: text("messages.title"), exact: true }).click();
  await ada.page.getByRole("link", { name: /Vera/ }).click();
  await expect(answer).toContainText(text("messages.story"));
  await expect(answer.getByTestId("answered-story")).toHaveCount(0);
  expect(named).toEqual([]);
});
