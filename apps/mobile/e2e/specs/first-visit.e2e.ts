import { gzipSync } from "node:zlib";
import { expect, test } from "../fixtures";
import { appReady, expectWelcome } from "../support/app";
import { text } from "../support/messages";

/**
 * What the scripts of a first visit may weigh with gzip, 4 percent more than in
 * January 2027. Brotli, which a browser gets, makes them a quarter smaller and
 * takes half a minute. Before you raise it, read docs/performance.md.
 */
const START_BUDGET = 1_900_000;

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
  const scripts = [...new Set(requests)].filter((url) => url.endsWith(".js"));
  const sizes = scripts.map(async (url) => {
    const script = await fetch(url);
    return gzipSync(Buffer.from(await script.arrayBuffer())).length;
  });
  const start = (await Promise.all(sizes)).reduce((sum, size) => sum + size, 0);
  expect(start).toBeLessThan(START_BUDGET);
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
