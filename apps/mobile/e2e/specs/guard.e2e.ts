// Probes of the guard every test runs under: each sends something the guard
// must catch and asserts what the guard reports. `settle` returns the
// findings and clears them, so the test's own check afterwards passes only
// if the probe's finding was exactly the expected one.

import { createSocket, type Socket as UdpSocket } from "node:dgram";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import { appReady } from "../support/app";

/** A server on another origin that counts the connections that reach it. */
let other: Server;
let otherOrigin = "";
let otherHost = "";
let hits = 0;
/** A UDP port that counts the packets that reach it, as a STUN server would. */
let stun: UdpSocket;
let stunPort = 0;
let packets = 0;

test.beforeAll(async () => {
  other = createServer((_request, response) => {
    response.writeHead(204, { "Access-Control-Allow-Origin": "*" });
    response.end();
  });
  other.on("connection", () => {
    hits += 1;
  });
  await new Promise<void>((resolve) => other.listen(0, "127.0.0.1", resolve));
  const address: AddressInfo | string | null = other.address();
  if (address === null || typeof address === "string") throw new Error("No port");
  otherHost = `127.0.0.1:${address.port}`;
  otherOrigin = `http://${otherHost}`;
  stun = createSocket("udp4");
  stun.on("message", () => {
    packets += 1;
  });
  await new Promise<void>((resolve) => stun.bind(0, "127.0.0.1", resolve));
  stunPort = stun.address().port;
});

test.afterAll(async () => {
  await new Promise((resolve) => other.close(resolve));
  await new Promise<void>((resolve) => stun.close(resolve));
});

test.beforeEach(() => {
  hits = 0;
  packets = 0;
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

/** Chromium's console line for a WebSocket the gate refused. */
const socketFailed = (url: string) =>
  expect.stringMatching(new RegExp(`^WebSocket connection to '${url}' failed`));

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
  expect(await guard.settle()).toEqual({
    ...clean,
    foreign: [`CONNECT ${otherHost}`],
    consoleErrors: [socketFailed(url)],
  });
  expect(hits).toBe(0);
});

test("refuses and reports a worker's WebSocket", async ({ page, guard }) => {
  await openPage(page);
  const url = `${otherOrigin.replace(/^http:/, "ws:")}/worker-ws`;
  const opened = await page.evaluate(
    (target) =>
      new Promise<string>((resolve) => {
        const source = `const socket = new WebSocket(${JSON.stringify(target)}); socket.onopen = () => postMessage("open"); socket.onclose = () => postMessage("closed");`;
        const worker = new Worker(URL.createObjectURL(new Blob([source])));
        worker.onmessage = (event) => resolve(String(event.data));
      }),
    url,
  );
  expect(opened).toBe("closed");
  expect(await guard.settle()).toEqual({ ...clean, foreign: [`CONNECT ${otherHost}`] });
  expect(hits).toBe(0);
});

test("lets WebRTC send nothing to a STUN server", async ({ page, guard }) => {
  await openPage(page);
  const gathered = await page.evaluate(async (port) => {
    const connection = new RTCPeerConnection({ iceServers: [{ urls: `stun:127.0.0.1:${port}` }] });
    connection.createDataChannel("probe");
    // Gathering ends at once when no UDP socket may open. With one, it sends
    // binding requests to the STUN server and waits for answers that never
    // come, so the wait is bounded to fail with the findings, not time out.
    const complete = new Promise<void>((resolve) => {
      // check-allow(test-clock): bounds the gathering, and the findings fail the test.
      const bound = setTimeout(resolve, 5_000);
      connection.onicegatheringstatechange = () => {
        if (connection.iceGatheringState !== "complete") return;
        clearTimeout(bound);
        resolve();
      };
    });
    await connection.setLocalDescription(await connection.createOffer());
    await complete;
    const candidates = (connection.localDescription?.sdp ?? "")
      .split("\n")
      .filter((line) => line.startsWith("a=candidate"));
    const state = connection.iceGatheringState;
    connection.close();
    return { state, candidates: candidates.length };
  }, stunPort);
  expect(gathered, "ICE gathering").toEqual({ state: "complete", candidates: 0 });
  expect(packets, "packets that reached the STUN server").toBe(0);
  expect(await guard.settle()).toEqual(clean);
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
  const LATE = 1_000;
  await page.evaluate(
    ([target, delay]) => {
      // check-allow(test-clock): the page's own late request, which the guard must stop.
      setTimeout(() => void fetch(target), delay);
    },
    [`${otherOrigin}/late`, LATE] as const,
  );
  // The timer started before `evaluate` returned, so it is due by now + LATE.
  // check-allow(test-clock): the page's timer runs on the system clock.
  const due = Date.now() + LATE;
  expect(await guard.settle()).toEqual(clean);
  expect(page.isClosed()).toBe(true);
  // Half a second past the timer: a page left open would have sent by then,
  // and the gate would have refused and recorded it. The wait is bounded
  // and on a closed page, so it cannot flake; only a guard that closes
  // more than a second late fails the first check.
  // check-allow(test-clock): proves that nothing is sent, which no state shows.
  await new Promise((resolve) => setTimeout(resolve, Math.max(0, due + 500 - Date.now())));
  expect(await guard.settle(), "what the page sent after the guard settled").toEqual(clean);
  expect(hits).toBe(0);
});

test("fails on a missing file of the app", async ({ page, guard, stack }) => {
  await openPage(page);
  const url = `${stack.url}/missing.png`;
  const logged = page.waitForEvent("console", (message) => message.type() === "error");
  await page.evaluate((target) => {
    const img = new Image();
    img.src = target;
  }, url);
  await logged;
  expect(await guard.settle()).toEqual({
    ...clean,
    consoleErrors: [expect.stringMatching(/^Failed to load resource: .*404/)],
  });
});

test("reports a script error and a console error", async ({ page, guard }) => {
  await openPage(page);
  const thrown = page.waitForEvent("pageerror");
  const logged = page.waitForEvent("console", (message) => message.type() === "error");
  await page.evaluate(() => {
    console.error("logged on purpose");
    // check-allow(test-clock): the page throws outside the call the test awaits.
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
