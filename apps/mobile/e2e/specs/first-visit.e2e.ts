import { expect, test } from "../fixtures";
import { appReady, expectWelcome } from "../support/app";
import { text } from "../support/messages";

test("a first visit paints the shell, lifts the cover and shows the welcome screen", async ({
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

test("a browser that refuses all storage says so, and still shows the public pages", async ({
  page,
}) => {
  // As a browser that blocks all cookies does. jsdom does not throw at `typeof`.
  await page.addInitScript(() => {
    Object.defineProperty(window, "localStorage", {
      get: () => {
        throw new DOMException("The operation is insecure.", "SecurityError");
      },
    });
  });
  await page.goto("/");
  await expect(page.getByText(text("unavailable.storageTitle"))).toBeVisible();
  await page.goto("/platform-costs");
  await expect(page.getByRole("heading", { name: text("costs.title") })).toBeVisible();
});
