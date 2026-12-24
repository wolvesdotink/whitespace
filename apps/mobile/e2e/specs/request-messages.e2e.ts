// The messages about an accepted request, over a real hub: an owner of an
// organisation who hides being one takes part by their own word, writes with
// the person on the other side, stops, and comes back to what was written
// meanwhile.

import { randomBytes } from "node:crypto";
import type { Page } from "@playwright/test";
import { loadCrypto } from "@whitespace/crypto";
import { expect, test } from "../fixtures";
import { isolated, newProfile, openApp, secondAccount, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { createOrganisation, ownAuthor } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

test.use({
  collaborations: true,
  messages: true,
  pages: true,
  // Whoever stops is taken out of the group by a handler.
  hubHandlers: true,
  hubEnv: { WS_TEST_HUB_VOICES: "yes", WS_TEST_HUB_PROVES_WEBSITES: "yes" },
});
// Two accounts, each made through onboarding, and an organisation.
test.setTimeout(240_000);

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const link = (page: Page, name: string) => page.getByRole("link", { name, exact: true });
const message = (page: Page, words: string) =>
  page.getByTestId("message").filter({ has: page.getByText(words, { exact: true }) });

async function write(page: Page, words: string, state: "Sent." | "Not sent yet."): Promise<void> {
  await page.getByTestId("message-text").fill(words);
  await button(page, text("messages.send")).click();
  await expect(message(page, words)).toContainText(state);
}

test("an owner who hides takes part in the messages about a request, stops and comes back", async ({
  page: vera,
  newContext,
  stack,
  shoot,
}) => {
  const inspect = async (page: Page, name: string) => {
    for (const width of [195, 360]) {
      await page.setViewportSize({ width, height: 780 });
      await expectNoHorizontalOverflow(page, `${name} at ${width}`);
      await shoot(page, `${name} at ${width}`);
    }
    await walkScreen(page, name);
    await expectAccessible(page, name);
  };
  const crypto = await loadCrypto();
  await signedInAccount(vera, newProfile("Vera Viewer"));
  const { page: ada } = await secondAccount(newContext, newProfile("Ada Author"));
  // A device takes messages once it opened them.
  for (const page of [vera, ada]) {
    await openApp(page, "/your-messages");
    await expect(page.getByText(text("messages.emptyTitle"))).toBeVisible();
  }

  // The organisation has a public page and an account, and Ada hides that they own it.
  const { client } = await ownAuthor(ada, crypto, stack);
  const org = await createOrganisation(client, {
    name: "Harbour Museum",
    description: "Ships and the people who built them.",
    website: "https://harbour.example",
    legal_notice: {
      entity: "Harbour Museum",
      address: "1 Quay Road",
      contact: "mail@harbour.example",
    },
  });
  const of = isolated("Harbour Museum");
  await openApp(ada, `/organisation/${org}`);
  await button(ada, text("voice.setUp")).click();
  await expect(ada.getByTestId("voice")).toContainText(text("voice.can", { name: of }));
  await button(ada, text("organisation.hide")).click();
  await ada
    .getByTestId("confirm")
    .getByRole("button", { name: text("organisation.hide"), exact: true })
    .click();
  await expect(ada.getByText(text("organisation.hidden"))).toBeVisible();

  const { account } = await ownAuthor(vera, crypto, stack);
  const asked = await client.post("/collaborations/requests", {
    query: { organisation: org },
    body: {
      account,
      title: "Night Shift",
      brief: "Ten photos of the harbour.",
      creation_key: randomBytes(16).toString("hex"),
    },
  });
  if (!asked.ok) throw new Error(asked.error.message);
  const title = isolated("Night Shift");
  const openThread = async (page: Page, requests: string) => {
    await openApp(page, requests);
    const accept = button(page, text("collaborations.acceptName", { title }));
    if (page === vera) await accept.click();
    await link(page, text("collaborations.terms.openName", { title })).click();
    await link(page, text("collaborations.thread.title")).click();
  };

  // Vera reads nobody's name before Ada takes part.
  await openThread(vera, "/working-together");
  const state = vera.getByTestId("messages-state");
  await expect(state).toHaveText(text("collaborations.thread.closed"));
  await expect(vera.getByTestId("thread-person")).toHaveCount(1);
  await expect(vera.getByText(text("collaborations.thread.empty"))).toBeVisible();
  await expect(vera.getByText("Ada Author")).toHaveCount(0);
  await inspect(vera, "nobody takes part yet");

  await openThread(ada, `/working-together?organisation=${org}`);
  const tells = ada.getByTestId("take-part");
  await expect(tells).toHaveText(text("collaborations.thread.takePartTells", { name: of }));
  await inspect(ada, "asked to take part");
  const takePart = button(ada, text("collaborations.thread.takePart"));
  await takePart.click();
  await expectAnnounced(ada, "announcements", text("collaborations.thread.joined"));
  await expect(tells).toHaveCount(0);

  await vera.reload();
  await expect(vera.getByTestId("thread-person")).toHaveCount(2);
  await expect(vera.getByText("Ada Author", { exact: true })).toBeVisible();
  await button(vera, text("collaborations.thread.start")).click();
  await expect(vera).toHaveURL(/\/group\/[0-9a-f]{64}$/, { timeout: 30_000 });
  await write(vera, "Shall we start on Monday?", "Sent.");
  const open = link(ada, text("collaborations.thread.open"));
  await open.click({ timeout: 30_000 });
  await expect(message(ada, "Shall we start on Monday?")).toBeVisible({ timeout: 30_000 });
  await write(ada, "On Tuesday.", "Sent.");
  await expect(message(vera, "On Tuesday.")).toBeVisible({ timeout: 30_000 });
  await inspect(ada, "the messages about a request");

  await ada.goBack();
  await inspect(ada, "takes part");
  await button(ada, text("collaborations.thread.stop")).click();
  await expect(ada.getByTestId("confirm-question")).toHaveText(
    text("collaborations.thread.stopConfirm"),
  );
  await ada
    .getByTestId("confirm")
    .getByRole("button", { name: text("collaborations.thread.stop"), exact: true })
    .click();
  await expectAnnounced(ada, "announcements", text("collaborations.thread.stopped"));
  await expect(takePart).toBeVisible();

  // What Vera writes alone waits on the device, and goes out once Ada is back.
  await expect(vera.getByText(text("messages.group.alone"))).toBeVisible({ timeout: 30_000 });
  await write(vera, "Then on Tuesday.", "Not sent yet.");
  await inspect(vera, "alone in the messages about a request");
  await takePart.click();
  await expect(tells).toHaveCount(0);
  await openApp(vera, new URL(vera.url()).pathname);
  await expect(message(vera, "Then on Tuesday.")).toContainText("Sent.", { timeout: 30_000 });
  await open.click();
  await expect(message(ada, "Then on Tuesday.")).toBeVisible({ timeout: 30_000 });
});
