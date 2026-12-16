// The `test` every spec imports. It adds:
//
// - `stack`: the hub and the app's server. The shared one by default; a
//   file that sets `test.use({ hubEnv: {...} })` gets a hub of its own with
//   that environment, such as a rate limit.
// - `shoot(page, name)`: a screenshot of the screen in light and dark.
// - `newContext()`: another browser profile with the same viewport and
//   locale, such as for a second account.
// - checks after every test: no request left for another origin, and no
//   script error reached the page.

import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { type BrowserContext, test as base, expect, type Page } from "@playwright/test";
import { screensDir } from "./harness/paths";
import { type Stack, startStack } from "./harness/stack";

export interface Fixtures {
  /** Saves a screenshot of `page` in light and in dark into `e2e/output/screens`. */
  shoot: (page: Page, name: string) => Promise<void>;
  /** A new browser profile like the test's own, watched by the same checks. */
  newContext: () => Promise<BrowserContext>;
  /** Every request the test's browser profiles sent, by URL. */
  requests: string[];
  /** Adds a browser profile to the checks that run after the test. */
  watch: (context: BrowserContext) => void;
  checks: undefined;
}

export interface WorkerFixtures {
  /** Environment for a hub of this file's own. Empty means the shared hub. */
  hubEnv: Record<string, string>;
  stack: Stack;
}

function sharedStack(): Stack {
  const { WS_E2E_APP_URL: url, WS_E2E_CORE_CHUNK: coreChunk } = process.env;
  if (url === undefined || coreChunk === undefined) {
    throw new Error(
      "The shared stack is missing: run the suite with `pnpm test:e2e` in apps/mobile, " +
        "which runs e2e/global-setup.ts.",
    );
  }
  return { url, coreChunk, stop: async () => {} };
}

export const test = base.extend<Fixtures & { errors: string[] }, WorkerFixtures>({
  hubEnv: [{}, { scope: "worker", option: true }],
  stack: [
    async ({ hubEnv }, use) => {
      if (Object.keys(hubEnv).length === 0) {
        await use(sharedStack());
        return;
      }
      const stack = await startStack({ hubEnv });
      try {
        await use(stack);
      } finally {
        await stack.stop();
      }
    },
    // A hub of its own waits for its build of the export.
    { scope: "worker", timeout: 180_000 },
  ],
  baseURL: async ({ stack }, use) => use(stack.url),
  // biome-ignore lint/correctness/noEmptyPattern: Playwright reads what a fixture needs from this pattern.
  requests: async ({}, use) => use([]),
  // biome-ignore lint/correctness/noEmptyPattern: Playwright reads what a fixture needs from this pattern.
  errors: async ({}, use) => use([]),
  watch: async ({ requests, errors }, use) => {
    await use((context) => {
      context.on("request", (request) => requests.push(request.url()));
      context.on("weberror", (error) => errors.push(error.error().message));
    });
  },
  newContext: async (
    {
      browser,
      watch,
      baseURL,
      viewport,
      locale,
      colorScheme,
      isMobile,
      hasTouch,
      deviceScaleFactor,
      timezoneId,
    },
    use,
  ) => {
    const made: BrowserContext[] = [];
    await use(async () => {
      const context = await browser.newContext({
        ...(baseURL !== undefined && { baseURL }),
        viewport,
        ...(locale !== undefined && { locale }),
        colorScheme,
        isMobile,
        hasTouch,
        ...(deviceScaleFactor !== undefined && { deviceScaleFactor }),
        ...(timezoneId !== undefined && { timezoneId }),
        serviceWorkers: "block",
      });
      made.push(context);
      watch(context);
      return context;
    });
    await Promise.all(made.map((context) => context.close()));
  },
  // biome-ignore lint/correctness/noEmptyPattern: Playwright reads what a fixture needs from this pattern.
  shoot: async ({}, use, testInfo) => {
    const file = testInfo.titlePath[0]?.replace(/\.e2e\.ts$/, "") ?? "spec";
    const title = slug(testInfo.titlePath.slice(1).join(" "));
    const dir = join(screensDir, testInfo.project.name, file, title);
    let count = 0;
    await use(async (page, name) => {
      count += 1;
      mkdirSync(dir, { recursive: true });
      for (const scheme of ["light", "dark"] as const) {
        await page.emulateMedia({ colorScheme: scheme });
        await settled(page);
        const path = join(dir, `${String(count).padStart(2, "0")}-${slug(name)}-${scheme}.png`);
        await page.screenshot({ path, animations: "disabled", caret: "hide" });
      }
      await page.emulateMedia({ colorScheme: null });
      await settled(page);
    });
  },
  checks: [
    async ({ context, stack, watch, requests, errors }, use) => {
      watch(context);
      await use(undefined);
      const origin = new URL(stack.url).origin;
      const foreign = requests.filter((url) => {
        const parsed = new URL(url);
        return !["data:", "blob:"].includes(parsed.protocol) && parsed.origin !== origin;
      });
      expect(foreign, "requests to an origin other than the app's own").toEqual([]);
      expect(errors, "script errors on the page").toEqual([]);
    },
    { auto: true },
  ],
});

/** Waits until the page has painted twice and its fonts are ready. */
export async function settled(page: Page): Promise<void> {
  await page.evaluate(
    () =>
      new Promise<void>((resolve) => {
        void document.fonts.ready.then(() =>
          requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
        );
      }),
  );
}

function slug(value: string): string {
  return value
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "")
    .slice(0, 60)
    .replace(/-$/, "");
}

export { expect };
