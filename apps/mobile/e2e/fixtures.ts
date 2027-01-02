// The `test` every spec imports. It adds:
//
// - `stack`: the hub and the app's server. The shared one by default; a
//   file that sets `test.use({ hubEnv: {...} })` or
//   `test.use({ hubOrigin: "other" })` or `test.use({ hubHandlers: true })`
//   or `test.use({ recordings: true })` or `test.use({ messages: true })`
//   gets a stack of its own.
// - `shoot(page, name)`: screenshots of the screen in light and dark.
// - `newContext()`: another browser profile with the same viewport and
//   locale, such as for a second account.
// - `encodesAvif`: whether the browsers can run the encoder of AVIF. Only the
//   spec about it says `true`: whether a photo goes out as AVIF depends on how
//   soon somebody posts, and the other specs read JPEGs.
// - `guard`: the checks after every test. Every browser profile of the test
//   reaches the network only through `gate`, which refuses every origin but
//   the app's and the hub's, and the test fails on a refused request, on a
//   script error and on a `console.error`.

import { mkdirSync } from "node:fs";
import { join } from "node:path";
import {
  type BrowserContext,
  test as base,
  type ConsoleMessage,
  expect,
  type Page,
} from "@playwright/test";
import { type Gate, openGate } from "./harness/gate";
import { screensDir } from "./harness/paths";
import { type HubOrigin, type Stack, startStack } from "./harness/stack";
import { isHubRequest } from "./support/hub";
import { showScheme } from "./support/scheme";

/** What the guard found in the browser profiles it watches. */
export interface Findings {
  /** What the gate refused: requests and tunnels to an origin the app may not call. */
  readonly foreign: string[];
  /** Errors thrown in a page and not caught. */
  readonly scriptErrors: string[];
  /** `console.error` lines of a page, apart from the network log lines `expectedFailure` allows. */
  readonly consoleErrors: string[];
}

export interface Guard {
  /** Lets the file of the app at `path` fail, for a test that takes it away. */
  allowMissing(path: string): void;
  /** Watches a browser profile, which must use the gate: records its requests and errors. */
  watch(context: BrowserContext): void;
  /**
   * Closes every page of the watched profiles, so nothing can send a
   * request after this, and returns what was found since the last call.
   */
  settle(): Promise<Findings>;
}

/**
 * Chromium's own log line for a request that failed or got a 4xx or 5xx
 * answer, which it logs as `console.error`.
 */
const NETWORK_LOG = /^Failed to load resource: /;

/** The provider's 429 for an upload while another upload of the account runs. */
const PROVIDER_BUSY = /^Failed to load resource: the server responded with a status of 429\b/;

export interface Fixtures {
  /** Saves screenshots of `page` in light and in dark into `e2e/output/screens`. */
  shoot: (page: Page, name: string) => Promise<void>;
  /** A new browser profile like the test's own, watched by the guard. */
  newContext: () => Promise<BrowserContext>;
  /** Every request the test's browser profiles sent, by URL. */
  requests: string[];
  /** The proxy every browser profile of the test sends through. */
  gate: Gate;
  guard: Guard;
  encodesAvif: boolean;
  checks: undefined;
}

export interface WorkerFixtures {
  /** Environment for a hub of this file's own. Empty means the shared hub. */
  hubEnv: Record<string, string>;
  /**
   * Where the app calls the hub: `same`, the page's own origin through the
   * server, `other`, the hub's own address, or `named`, a host name its
   * storage does not have. Each but `same` gets a stack of its own.
   */
  hubOrigin: HubOrigin;
  /** Whether the hub runs the modules' event handlers. `true` gets a stack of its own. */
  hubHandlers: boolean;
  /** Whether the app shows the way to connect a computer of one's own. `true` gets a stack of its own. */
  ownComputer: boolean;
  /** Whether the composer offers videos and sound. `true` gets a stack of its own. */
  recordings: boolean;
  /** Whether the app offers messages. `true` gets a stack of its own. */
  messages: boolean;
  /** Whether projects can be made public and organisations followed and post. `true` gets a stack of its own. */
  pages: boolean;
  /** Whether the app offers requests to work together. `true` gets a stack of its own. */
  collaborations: boolean;
  /** Whether the hub takes payments (`support/provider.ts`). `true` gets a stack of its own, with the hub at its own address. */
  payments: boolean;
  stack: Stack;
}

/**
 * The address of the app under a name, for a page that uses passkeys: they
 * refuse one in numbers.
 */
export function namedUrl(stack: Pick<Stack, "url">): string {
  const named = new URL(stack.url);
  named.hostname = "localhost";
  return named.href;
}

/** The origins the app may call: its own, by number and by name, the hub's and that of the hub's storage. */
function allowedOrigins({ url, hubUrl, storageUrl = hubUrl }: Stack): string[] {
  return [url, namedUrl({ url }), hubUrl, storageUrl].map((one) => new URL(one).origin);
}

function sharedStack(): Stack {
  const {
    WS_E2E_APP_URL: url,
    WS_E2E_HUB_URL: hubUrl,
    WS_E2E_CORE_CHUNK: coreChunk,
    WS_E2E_MESSENGER_CHUNK: messengerChunk,
    WS_E2E_HUB_ROOT_KEY: hubRootKey,
  } = process.env;
  if (
    url === undefined ||
    hubUrl === undefined ||
    coreChunk === undefined ||
    messengerChunk === undefined ||
    hubRootKey === undefined
  ) {
    throw new Error(
      "The shared stack is missing: run the suite with `pnpm test:e2e` in apps/mobile, " +
        "which runs e2e/global-setup.ts.",
    );
  }
  return { url, hubUrl, coreChunk, messengerChunk, hubRootKey, stop: async () => {} };
}

/**
 * A guard over the profiles that send through `gate`, which lets through
 * only `origins`. A network log line does not fail the test when it is about
 * a hub request on those origins (the hub's 404 for `GET /profiles/me`
 * before the account has a profile, its 409 for a taken handle, its 429, a
 * refused connection in hub-down) or the 429 of the provider the hub runs
 * under `/hosted-storage/` for an upload while another runs, since the
 * specs assert what the person sees and what the client returns, or about
 * a request the gate refused, which the guard reports itself. Any other,
 * such as for a file of the app that is missing or another failure of the
 * provider, does.
 */
export function guardFor(gate: Gate, origins: readonly string[], requests: string[]): Guard {
  const allowed = new Set(origins);
  const missing = new Set<string>();
  const contexts: BrowserContext[] = [];
  let scriptErrors: string[] = [];
  let consoleErrors: string[] = [];
  const expectedFailure = (location: string, line: string) => {
    if (gate.refused(location)) return true;
    try {
      const url = new URL(location);
      return (
        allowed.has(url.origin) &&
        (isHubRequest(url) ||
          missing.has(url.pathname) ||
          (url.pathname === "/hosted-storage/v1/uploads" && PROVIDER_BUSY.test(line)))
      );
    } catch {
      return false;
    }
  };
  const onConsole = (message: ConsoleMessage) => {
    if (message.type() !== "error") return;
    const line = message.text();
    if (NETWORK_LOG.test(line) && expectedFailure(message.location().url, line)) return;
    consoleErrors.push(line);
  };
  return {
    allowMissing: (path) => void missing.add(path),
    watch(context) {
      contexts.push(context);
      context.on("request", (request) => requests.push(request.url()));
      context.on("weberror", (error) => scriptErrors.push(error.error().message));
      context.on("console", onConsole);
    },
    async settle() {
      await Promise.all(contexts.flatMap((context) => context.pages()).map((page) => page.close()));
      const found = { foreign: gate.takeRefused(), scriptErrors, consoleErrors };
      scriptErrors = [];
      consoleErrors = [];
      return found;
    },
  };
}

/** Makes the browser one without SIMD, the one thing that the app asks `validate` about. */
const withoutEncoder = () => {
  WebAssembly.validate = () => false;
};

export const test = base.extend<Fixtures, WorkerFixtures>({
  hubEnv: [{}, { scope: "worker", option: true }],
  hubOrigin: ["same", { scope: "worker", option: true }],
  hubHandlers: [false, { scope: "worker", option: true }],
  ownComputer: [false, { scope: "worker", option: true }],
  recordings: [false, { scope: "worker", option: true }],
  messages: [false, { scope: "worker", option: true }],
  pages: [false, { scope: "worker", option: true }],
  collaborations: [false, { scope: "worker", option: true }],
  payments: [false, { scope: "worker", option: true }],
  stack: [
    async (
      {
        hubEnv,
        hubOrigin,
        hubHandlers: handlers,
        ownComputer,
        recordings,
        messages,
        pages,
        collaborations,
        payments,
      },
      use,
    ) => {
      const own =
        handlers || ownComputer || recordings || messages || pages || collaborations || payments;
      if (Object.keys(hubEnv).length === 0 && hubOrigin === "same" && !own) {
        await use(sharedStack());
        return;
      }
      const stack = await startStack({
        hubEnv,
        hubOrigin,
        handlers,
        ownComputer,
        recordings,
        messages,
        pages,
        collaborations,
        payments,
      });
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
  gate: async ({ stack }, use) => {
    const gate = await openGate(allowedOrigins(stack));
    try {
      await use(gate);
    } finally {
      await gate.close();
    }
  },
  proxy: async ({ gate }, use) => use({ server: gate.url }),
  guard: async ({ stack, gate, requests }, use) => {
    await use(guardFor(gate, allowedOrigins(stack), requests));
  },
  encodesAvif: [false, { option: true }],
  newContext: async (
    {
      browser,
      encodesAvif,
      guard,
      gate,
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
        // Playwright gives a new context the test's own options, the proxy
        // among them. Stated here so the gate does not rest on that.
        proxy: { server: gate.url },
      });
      made.push(context);
      guard.watch(context);
      if (!encodesAvif) await context.addInitScript(withoutEncoder);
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
    async ({ context, encodesAvif, guard }, use) => {
      guard.watch(context);
      if (!encodesAvif) await context.addInitScript(withoutEncoder);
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
 * document or any vertical scroller on it can scroll. A text area scrolls
 * its own text whatever the viewport's height, so it does not count.
 */
async function hiddenHeight(page: Page): Promise<number> {
  return page.evaluate(() => {
    const scrollers = Array.from(document.querySelectorAll<HTMLElement>("#root *")).filter(
      (element) => {
        const style = getComputedStyle(element);
        return (
          ["auto", "scroll"].includes(style.overflowY) &&
          element.clientHeight > 0 &&
          element.tagName !== "TEXTAREA"
        );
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
 * Waits until the page has drawn a frame. The first call of an intersection
 * observer comes with one, also while a test holds the page's clock, where
 * `requestAnimationFrame` never fires.
 */
async function nextFrame(page: Page): Promise<void> {
  await page.evaluate(
    () =>
      new Promise<void>((done) => {
        const observer = new IntersectionObserver(() => {
          observer.disconnect();
          done();
        });
        observer.observe(document.documentElement);
      }),
  );
}

/**
 * The tallest viewport a full-height shot asks for. Chromium draws no picture
 * higher than 16384 pixels, and the phone project draws two for each of these.
 */
const TALLEST = 8000;

/**
 * Where the screen holds more than the viewport shows, saves it once more
 * with the viewport made tall enough that nothing scrolls, then restores
 * the viewport. The viewport shot stays what a person sees first. Content
 * grows with the viewport: a photo in a post follows the screen's size, which
 * the browser's emulated screen follows too. So the viewport grows by what is
 * still hidden until nothing is, or until it is as tall as a shot can be.
 */
async function shootFullHeight(page: Page, path: string): Promise<void> {
  const viewport = page.viewportSize();
  if (viewport === null || (await hiddenHeight(page)) === 0) return;
  let height = viewport.height;
  try {
    await expect
      .poll(
        async () => {
          const hidden = await hiddenHeight(page);
          if (hidden === 0 || height === TALLEST) return 0;
          height = Math.min(height + hidden, TALLEST);
          await page.setViewportSize({ width: viewport.width, height });
          await nextFrame(page);
          await nextFrame(page);
          return hidden;
        },
        {
          message: "the content still scrolls in the taller viewport",
          // The composer's field takes half of each step, so it needs many.
          intervals: [50],
        },
      )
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
