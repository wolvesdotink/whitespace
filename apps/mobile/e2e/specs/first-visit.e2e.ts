import { expect, test } from "../fixtures";
import { appReady, expectWelcome } from "../support/app";
import { text } from "../support/messages";

test("a first visit paints the shell, lifts the cover and shows the welcome screen @desktop", async ({
  page,
  stack,
  requests,
  shoot,
}) => {
  await page.goto("/");
  await appReady(page);
  await expectWelcome(page);
  await expect(page.getByRole("button", { name: text("welcome.create") })).toBeEnabled();
  await shoot(page, "welcome");
  // The client core arrived as its own chunk.
  expect(requests).toContain(`${stack.url}${stack.coreChunk}`);
  // The messenger is as large, and waits for a person who opens their messages.
  expect(requests).not.toContain(`${stack.url}${stack.messengerChunk}`);
});
