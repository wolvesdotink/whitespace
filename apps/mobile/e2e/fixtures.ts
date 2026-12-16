// The `test` every spec imports. It adds:
//
// - `stack`: the hub and the app's server. The shared one by default; a
//   file that sets `test.use({ hubEnv: {...} })` or
//   `test.use({ hubOrigin: "other" })` gets a stack of its own.
// - `shoot(page, name)`: screenshots of the screen in light and dark.
// - `newContext()`: another browser profile with the same viewport and
//   locale, such as for a second account.
// - `guard`: the checks after every test. Every browser profile of the test
//   refuses a request or a WebSocket to an origin the app may not call, and
//   the test fails on such a request, on a script error and on a
//   `console.error`. With the hub on another origin, requests are recorded
//   but not refused: see `guardFor`.

import { mkdirSync } from "node:fs";
import { join } from "node:path";
import {
  type BrowserContext,
  test as base,
  type ConsoleMessage,
  expect,
  type Page,
} from "@playwright/test";
import { screensDir } from "./harness/paths";
import { type HubOrigin, type Stack, startStack } from "./harness/stack";
import { showScheme } from "./support/scheme";

/** What the guard found in the browser profiles it watches. */
export interface Findings {
  /** Requests and WebSockets to an origin the app may not call, refused. */
  readonly foreign: string[];
  /** Errors thrown in a page and not caught. */
  readonly scriptErrors: string[];
  /** `console.error` lines of a page, apart from `CONSOLE_ALLOWED`. */
  readonly consoleErrors: string[];
}

export interface Guard {
  /** Watches a browser profile: refuses and records what leaves for another origin, records errors. */
  watch(context: BrowserContext): Promise<void>;
  /**
   * Closes every page of the watched profiles, so nothing can send a
   * request after this, and returns what was found since the last call.
   */
  settle(): Promise<Findings>;
}

/**
 * `console.error` lines that do not fail a test, each with its reason.
 * Everything else does, since React logs an error an error boundary caught
 * this way.
 */
export const CONSOLE_ALLOWED: readonly { pattern: RegExp; reason: string }[] = [
  {
    pattern: /^Failed to load resource: /,
    reason:
      "Chromium logs every request that failed or got a 4xx or 5xx answer: the hub's 404 for " +
      "`GET /profiles/me` before the account has a profile, its 409 for a taken handle, its 429, " +
      "a refused connection in hub-down. It is the browser's network log, not the app's; the " +
      "specs assert what the person sees, and the guard catches requests to other origins.",
  },
];

export interface Fixtures {
  /** Saves screenshots of `page` in light and in dark into `e2e/output/screens`. */
  shoot: (page: Page, name: string) => Promise<void>;
  /** A new browser profile like the test's own, watched by the guard. */
  newContext: () => Promise<BrowserContext>;
  /** Every request the test's browser profiles sent, by URL. */
  requests: string[];
  guard: Guard;
  checks: undefined;
}

export interface WorkerFixtures {
  /** Environment for a hub of this file's own. Empty means the shared hub. */
  hubEnv: Record<string, string>;
  /**
   * Where the app calls the hub: `same`, the page's own origin through the
   * server, or `other`, the hub's own address. `other` gets a stack of its own.
   */
  hubOrigin: HubOrigin;
  stack: Stack;
}

function sharedStack(): Stack {
  const { WS_E2E_APP_URL: url, WS_E2E_HUB_URL: hubUrl, WS_E2E_CORE_CHUNK: coreChunk } = process.env;
  if (url === undefined || hubUrl === undefined || coreChunk === undefined) {
    throw new Error(
      "The shared stack is missing: run the suite with `pnpm test:e2e` in apps/mobile, " +
        "which runs e2e/global-setup.ts.",
    );
  }
  return { url, hubUrl, coreChunk, stop: async () => {} };
}

/**
 * A guard that lets the app call `origins` and nothing else. With
 * `refuseRequests` false it records requests to other origins without
 * routing them: while any route is active, Playwright answers every CORS
 * preflight itself, with headers that allow everything, so a spec of a hub
 * on another origin would never see the hub's own answers. WebSockets are
 * refused either way.
 */
export function guardFor(
  origins: readonly string[],
  requests: string[],
  { refuseRequests }: { refuseRequests: boolean },
): Guard {
  const allowed = new Set(origins);
  const mayCall = (url: URL) =>
    allowed.has(url.origin) || url.protocol === "data:" || url.protocol === "blob:";
  // A WebSocket's origin is the HTTP origin of the same host and port.
  const mayOpen = (url: URL) =>
    allowed.has(`${url.protocol === "wss:" ? "https:" : "http:"}//${url.host}`);
  const contexts: BrowserContext[] = [];
  const foreign = new Set<string>();
  let scriptErrors: string[] = [];
  let consoleErrors: string[] = [];
  const onConsole = (message: ConsoleMessage) => {
    if (message.type() !== "error") return;
    const line = message.text();
    if (CONSOLE_ALLOWED.some(({ pattern }) => pattern.test(line))) return;
    consoleErrors.push(line);
  };
  return {
    async watch(context) {
      contexts.push(context);
      context.on("request", (request) => {
        requests.push(request.url());
        if (!mayCall(new URL(request.url()))) foreign.add(request.url());
      });
      context.on("weberror", (error) => scriptErrors.push(error.error().message));
      context.on("console", onConsole);
      if (refuseRequests) {
        await context.route(
          (url) => !mayCall(url),
          (route) => {
            foreign.add(route.request().url());
            return route.abort("blockedbyclient");
          },
        );
      }
      await context.routeWebSocket(
        (url) => !mayOpen(url),
        (socket) => {
          foreign.add(socket.url());
          return socket.close({ code: 1008, reason: "another origin" });
        },
      );
    },
    async settle() {
      await Promise.all(contexts.flatMap((context) => context.pages()).map((page) => page.close()));
      const found = { foreign: [...foreign], scriptErrors, consoleErrors };
      foreign.clear();
      scriptErrors = [];
      consoleErrors = [];
      return found;
    },
  };
}

export const test = base.extend<Fixtures, WorkerFixtures>({
  hubEnv: [{}, { scope: "worker", option: true }],
  hubOrigin: ["same", { scope: "worker", option: true }],
  stack: [
    async ({ hubEnv, hubOrigin }, use) => {
      if (Object.keys(hubEnv).length === 0 && hubOrigin === "same") {
        await use(sharedStack());
        return;
      }
      const stack = await startStack({ hubEnv, hubOrigin });
      try {
        await use(stack);
      } finally {
        await stack.stop();
      }
    },
    // A stack of its own waits for its build of the export.
    { scope: "worker", timeout: 180_000 },
  ],
  baseURL: async ({ stack }, use) => use(stack.url),
  // biome-ignore lint/correctness/noEmptyPattern: Playwright reads what a fixture needs from this pattern.
  requests: async ({}, use) => use([]),
  guard: async ({ stack, hubOrigin, requests }, use) => {
    const origins = [new URL(stack.url).origin, new URL(stack.hubUrl).origin];
    await use(guardFor(origins, requests, { refuseRequests: hubOrigin === "same" }));
  },
  newContext: async (
    {
      browser,
      guard,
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
      await guard.watch(context);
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
      const base = join(dir, `${String(count).padStart(2, "0")}-${slug(name)}`);
      for (const scheme of ["light", "dark"] as const) {
        await showScheme(page, scheme);
        await page.evaluate(() => document.fonts.ready.then(() => undefined));
        await page.screenshot({
          path: `${base}-${scheme}.png`,
          animations: "disabled",
          caret: "hide",
        });
        await shootFullHeight(page, `${base}-${scheme}-full.png`);
      }
      await showScheme(page, null);
    });
  },
  checks: [
    async ({ context, guard }, use) => {
      await guard.watch(context);
      await use(undefined);
      expect(await guard.settle(), "what left the app's origins or went wrong in the page").toEqual(
        {
          foreign: [],
          scriptErrors: [],
          consoleErrors: [],
        },
      );
    },
    { auto: true },
  ],
});

/**
 * How much taller the page's content is than its box: the most that the
 * document or any vertical scroller on it can scroll.
 */
async function hiddenHeight(page: Page): Promise<number> {
  return page.evaluate(() => {
    const scrollers = Array.from(document.querySelectorAll<HTMLElement>("#root *")).filter(
      (element) => {
        const style = getComputedStyle(element);
        return ["auto", "scroll"].includes(style.overflowY) && element.clientHeight > 0;
      },
    );
    return Math.max(
      0,
      ...[document.documentElement, ...scrollers].map(
        (element) => element.scrollHeight - element.clientHeight,
      ),
    );
  });
}

/**
 * Where the screen holds more than the viewport shows, saves it once more
 * with the viewport made tall enough that nothing scrolls, then restores
 * the viewport. The viewport shot stays what a person sees first.
 */
async function shootFullHeight(page: Page, path: string): Promise<void> {
  const viewport = page.viewportSize();
  const hidden = await hiddenHeight(page);
  if (viewport === null || hidden === 0) return;
  await page.setViewportSize({ width: viewport.width, height: viewport.height + hidden });
  try {
    await expect
      .poll(() => hiddenHeight(page), {
        message: "the content still scrolls in the taller viewport",
      })
      .toBe(0);
    await page.screenshot({ path, animations: "disabled", caret: "hide" });
  } finally {
    await page.setViewportSize(viewport);
  }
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
