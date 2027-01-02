import { gzipSync } from "node:zlib";
import type { Page } from "@playwright/test";
import type { Locale } from "@whitespace/i18n";
import { expect, test } from "../fixtures";
import { appReady, expectWelcome } from "../support/app";
import { text } from "../support/messages";

/**
 * What the scripts of a first visit and the client core may weigh with gzip,
 * 4 percent more than in January 2027. Brotli, which a browser gets, makes them a quarter smaller and
 * takes half a minute. Before you raise it, read docs/performance.md.
 */
const START_BUDGET = 1_670_000;

/** The languages whose words were asked for, in order. */
const languagesIn = (requests: readonly string[]) =>
  requests.flatMap((url) => url.match(/\/(de|en)-[0-9a-f]+\.js$/)?.[1] ?? []);

/** The script with the German words. */
const GERMAN = /\/de-[0-9a-f]+\.js$/;

/** As somebody does in the settings of the browser while the page is open. */
const prefer = (page: Page, language: string) =>
  page.evaluate((tag) => {
    Object.defineProperty(navigator, "languages", { value: [tag], configurable: true });
    window.dispatchEvent(new Event("languagechange"));
  }, language);

const heading = (page: Page, locale: Locale) =>
  page.getByRole("heading", { name: text("welcome.title", undefined, locale) });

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
  // The client core arrived as a file of its own, once, and was asked for before
  // anything was drawn, which the typeface shows.
  const core = `${stack.url}${stack.coreFile}`;
  expect(requests.filter((url) => url === core)).toHaveLength(1);
  expect(requests.indexOf(core)).toBeLessThan(requests.findIndex((url) => url.endsWith(".ttf")));
  // The messenger is as large, and waits for a person who opens their messages.
  expect(requests).not.toContain(`${stack.url}${stack.messengerFile}`);
  expect(languagesIn(requests)).toEqual(["en"]);
  const files = [...new Set(requests)].filter((url) => /\.(js|wasm)$/.test(url));
  const sizes = files.map(async (url) => {
    const file = await fetch(url);
    return gzipSync(Buffer.from(await file.arrayBuffer())).length;
  });
  const start = (await Promise.all(sizes)).reduce((sum, size) => sum + size, 0);
  expect(start).toBeLessThan(START_BUDGET);
});

test("an app whose client core does not arrive says so, and starts on a press once it can", async ({
  page,
  stack,
  guard,
}) => {
  const core = (url: URL) => url.pathname === stack.coreFile;
  guard.allowMissing(stack.coreFile);
  await page.route(core, (route) => route.abort("connectionreset"));
  await page.goto("/");
  await expect(page.getByRole("heading", { name: text("unavailable.coreTitle") })).toBeVisible();
  await page.unroute(core);
  await page.getByRole("button", { name: text("common.tryAgain") }).click();
  await expectWelcome(page);
});

test("another language arrives when it is chosen, and until it can the app keeps its words", async ({
  page,
  guard,
  requests,
}) => {
  await page.goto("/");
  await appReady(page);
  expect(languagesIn(requests)).toEqual(["en"]);
  await page.route(GERMAN, (route) => {
    guard.allowMissing(new URL(route.request().url()).pathname);
    return route.abort("internetdisconnected");
  });
  const failed = page.waitForEvent("requestfailed");
  await prefer(page, "de-AT");
  await failed;
  await expect(heading(page, "en")).toBeVisible();
  await expect(page.locator("html")).toHaveAttribute("lang", "en");
  await page.unroute(GERMAN);
  await page.evaluate(() => window.dispatchEvent(new Event("online")));
  await expect(heading(page, "de")).toBeVisible();
  await expect(page.locator("html")).toHaveAttribute("lang", "de");
  // Back to a language the page has, which needs no connection.
  await prefer(page, "en-GB");
  await expect(heading(page, "en")).toBeVisible();
  expect(languagesIn(requests)).toEqual(["en", "de", "de"]);
});

test("a language that arrives after somebody went back to another stays unseen", async ({
  page,
  requests,
}) => {
  await page.goto("/");
  await appReady(page);
  let release = () => {};
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route(GERMAN, async (route) => {
    await held;
    await route.continue();
  });
  const asked = page.waitForRequest(GERMAN);
  await prefer(page, "de-AT");
  await asked;
  await prefer(page, "en-GB");
  release();
  // The loader takes the script's element away once the script has run.
  await expect(page.locator('script[src*="/de-"]')).toHaveCount(0);
  await page.evaluate(
    () => new Promise((drawn) => requestAnimationFrame(() => requestAnimationFrame(drawn))),
  );
  await expect(heading(page, "en")).toBeVisible();
  await expect(page.locator("html")).toHaveAttribute("lang", "en");
  await prefer(page, "de-AT");
  await expect(heading(page, "de")).toBeVisible();
  expect(languagesIn(requests)).toEqual(["en", "de"]);
});

test.describe("in German", () => {
  test.use({ locale: "de-DE" });

  test("an app whose words do not arrive says so in the person's language, and opens a stop link once they do", async ({
    page,
    guard,
  }) => {
    await page.route(GERMAN, (route) => {
      guard.allowMissing(new URL(route.request().url()).pathname);
      return route.abort("connectionreset");
    });
    const read: (string | null)[] = [];
    await page.route("**/identity/recovery-links", (route) => {
      read.push(route.request().postData());
      const recovery = {
        started_at: 1_900_000_000,
        opens_at: 9_000_000_000,
        ends_at: 9_002_592_000,
      };
      return route.fulfill({ json: { account: "ab".repeat(16), recovery } });
    });
    await page.goto("/stop#Rmlyc3QtdG9rZW4");
    await expect(page.getByRole("alert")).toHaveText(text("unavailable.coreBody", undefined, "de"));
    // For a screen reader, which speaks the language that the page names.
    await expect(page.locator("html")).toHaveAttribute("lang", "de");
    await expect(page.locator("html")).toHaveAttribute("dir", "ltr");
    await expect(page.locator("#launch")).toHaveCount(0);
    await page.unroute(GERMAN);
    await page.getByRole("button", { name: text("drawingError.again", undefined, "de") }).click();
    await expect(
      page.getByRole("button", { name: text("stop.press", undefined, "de") }),
    ).toBeVisible();
    expect(read).toEqual([JSON.stringify({ token: "Rmlyc3QtdG9rZW4" })]);
    expect(await guard.settle()).toEqual({
      foreign: [],
      scriptErrors: [],
      consoleErrors: [expect.stringContaining("NoWords")],
    });
  });
});

test("a browser that refuses all storage says so, and still shows the public pages", async ({
  page,
  stack,
  requests,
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
  // No account can be here, so nothing needs the client core.
  expect(requests).not.toContain(`${stack.url}${stack.coreFile}`);
});
