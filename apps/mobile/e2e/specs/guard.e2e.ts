// Probes of the guard every test runs under: each sends something the guard
// must catch and asserts what the guard reports. `settle` returns the
// findings and clears them, so the test's own check afterwards passes only
// if the probe's finding was exactly the expected one.

import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import { appReady } from "../support/app";

/** A server on another origin that counts what reaches it. */
let other: Server;
let otherOrigin = "";
let hits = 0;

test.beforeAll(async () => {
  other = createServer((_request, response) => {
    hits += 1;
    response.writeHead(204, { "Access-Control-Allow-Origin": "*" });
    response.end();
  });
  await new Promise<void>((resolve) => other.listen(0, "127.0.0.1", resolve));
  const address: AddressInfo | string | null = other.address();
  if (address === null || typeof address === "string") throw new Error("No port");
  otherOrigin = `http://127.0.0.1:${address.port}`;
});

test.afterAll(async () => {
  await new Promise((resolve) => other.close(resolve));
});

test.beforeEach(() => {
  hits = 0;
});

async function openPage(page: Page): Promise<void> {
  await page.goto("/");
  await appReady(page);
}

const clean = { foreign: [], scriptErrors: [], consoleErrors: [] };

test("refuses and reports a fetch to another origin", async ({ page, guard }) => {
  await openPage(page);
  const url = `${otherOrigin}/fetch`;
  const outcome = await page.evaluate(
    (target) =>
      fetch(target).then(
        () => "sent",
        () => "refused",
      ),
    url,
  );
  expect(outcome).toBe("refused");
  expect(await guard.settle()).toEqual({ ...clean, foreign: [url] });
  expect(hits).toBe(0);
});

test("refuses and reports a beacon, a prefetch and an image", async ({ page, guard }) => {
  await openPage(page);
  const urls = [`${otherOrigin}/beacon`, `${otherOrigin}/prefetch`, `${otherOrigin}/image.png`];
  const failed = urls.map((url) => page.waitForEvent("requestfailed", (r) => r.url() === url));
  await page.evaluate(([beacon, prefetch, image]) => {
    navigator.sendBeacon(beacon ?? "", "x");
    const link = document.createElement("link");
    link.rel = "prefetch";
    link.href = prefetch ?? "";
    document.head.append(link);
    const img = new Image();
    img.src = image ?? "";
  }, urls);
  await Promise.all(failed);
  const found = await guard.settle();
  expect({ ...found, foreign: [...found.foreign].sort() }).toEqual({
    ...clean,
    foreign: urls.sort(),
  });
  expect(hits).toBe(0);
});

test("refuses and reports a worker's fetch", async ({ page, guard }) => {
  await openPage(page);
  const url = `${otherOrigin}/worker`;
  const outcome = await page.evaluate(
    (target) =>
      new Promise<string>((resolve) => {
        const source = `fetch(${JSON.stringify(target)}).then(() => postMessage("sent"), () => postMessage("refused"));`;
        const worker = new Worker(URL.createObjectURL(new Blob([source])));
        worker.onmessage = (event) => resolve(String(event.data));
      }),
    url,
  );
  expect(outcome).toBe("refused");
  expect(await guard.settle()).toEqual({ ...clean, foreign: [url] });
  expect(hits).toBe(0);
});

test("refuses and reports a WebSocket to another origin", async ({ page, guard }) => {
  await openPage(page);
  const url = `${otherOrigin.replace(/^http:/, "ws:")}/ws`;
  const opened = await page.evaluate(
    (target) =>
      new Promise<boolean>((resolve) => {
        const socket = new WebSocket(target);
        socket.onopen = () => resolve(true);
        socket.onclose = () => resolve(false);
      }),
    url,
  );
  expect(opened).toBe(false);
  expect(await guard.settle()).toEqual({ ...clean, foreign: [url] });
  expect(hits).toBe(0);
});

test("watches every page of the test's profile and of a second profile", async ({
  context,
  newContext,
  guard,
}) => {
  const second = await context.newPage();
  const elsewhere = await (await newContext()).newPage();
  const urls = [`${otherOrigin}/second-page`, `${otherOrigin}/second-profile`];
  for (const [page, url] of [
    [second, urls[0]],
    [elsewhere, urls[1]],
  ] as const) {
    await openPage(page);
    expect(
      await page.evaluate(
        (target) =>
          fetch(target ?? "").then(
            () => "sent",
            () => "refused",
          ),
        url,
      ),
    ).toBe("refused");
  }
  const found = await guard.settle();
  expect({ ...found, foreign: [...found.foreign].sort() }).toEqual({
    ...clean,
    foreign: urls.sort(),
  });
  expect(hits).toBe(0);
});

test("closes every page before it reports, so a request after the test cannot leave", async ({
  page,
  guard,
}) => {
  await openPage(page);
  await page.evaluate((target) => {
    setTimeout(() => void fetch(target), 2_000);
  }, `${otherOrigin}/late`);
  expect(await guard.settle()).toEqual(clean);
  expect(page.isClosed()).toBe(true);
});

test("reports a script error and a console error", async ({ page, guard }) => {
  await openPage(page);
  const thrown = page.waitForEvent("pageerror");
  const logged = page.waitForEvent("console", (message) => message.type() === "error");
  await page.evaluate(() => {
    console.error("logged on purpose");
    setTimeout(() => {
      throw new Error("thrown on purpose");
    });
  });
  await Promise.all([thrown, logged]);
  expect(await guard.settle()).toEqual({
    foreign: [],
    scriptErrors: ["thrown on purpose"],
    consoleErrors: ["logged on purpose"],
  });
});
