// The videos and the recording of a post play in Chromium, only when a
// person says so and only from bytes the hub signed. What the fixtures stand
// in for is in support/recordings.ts.

import type { Locator, Page } from "@playwright/test";
import { expect, type Guard, test } from "../fixtures";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { tabTo, walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { openRecordings } from "../support/recordings";
import { showScheme } from "../support/scheme";

/** The video of a second, the recording and the video of a minute. */
const playersOf = (page: Page) => {
  const all = page.locator("[data-testid^=recording-]:has(video)");
  return [all.nth(0), all.nth(1), all.nth(2)] as const;
};
const button = (player: Locator, id: Parameters<typeof text>[0]) =>
  player.getByRole("button", { name: text(id), exact: true });
const media = (player: Locator) =>
  player.locator("video").evaluate(({ paused, ended, src, videoWidth }: HTMLVideoElement) => {
    return { paused, ended, src, videoWidth };
  });
/** The position in seconds, as the slider says it. */
const at = async (player: Locator) => Number(await player.getByRole("slider").inputValue());

/** Plays the first one of a page: the provider is a second host name, so play asks. */
const playFirst = async (player: Locator) => {
  await button(player, "recording.play").click();
  await button(player, "node.yes").click();
};

/** The browser reports each answer the test spoiled, and nothing else went wrong. */
const expectOnly = async (guard: Guard, failure: string) => {
  const { consoleErrors, foreign, scriptErrors } = await guard.settle();
  expect([foreign, scriptErrors]).toEqual([[], []]);
  expect(new Set(consoleErrors)).toEqual(new Set([`Failed to load resource: ${failure}`]));
};
const RESET = "net::ERR_CONNECTION_RESET";

// A player that still fetches as its page closes sends the next request past
// the routes of the test, and the guard reports it as foreign. Leaving the
// page ends the player first.
test.afterEach(async ({ page }) => {
  if (!page.isClosed()) await page.goto("about:blank");
});

/** The places in the fixture of what the long video plays: 9 is before the segments of 6 seconds. */
const segmentAt = (seconds: number) => 10 + Math.floor(seconds / 6);

/** Where the ten segments of each version of the converted video begin in the fixture, by its width. */
const VERSIONS = { 160: 10, 64: 23, 96: 35, 128: 47 };
/** The segments among `places`, as the version's width and the number of the piece. */
const piecesOf = (places: readonly number[]) =>
  places.flatMap((place) =>
    Object.entries(VERSIONS).flatMap(([width, first]) =>
      place >= first && place < first + 10 ? { width: Number(width), piece: place - first } : [],
    ),
  );
/** The width of the version on screen. */
const widthOf = async (player: Locator) => (await media(player)).videoWidth;

// A page that closes lets a request it still holds go to the network. One that
// leaves for another address ends it.
test.afterEach(async ({ page }) => {
  if (!page.isClosed()) await page.goto("about:blank");
});

test("nothing loads from somebody's own computer before a yes, which counts for all there, nor while it fails", async ({
  page,
  stack,
  guard,
  shoot,
}) => {
  const { answers, fetched } = await openRecordings(page, stack);
  const [video, , long] = playersOf(page);
  await button(video, "recording.play").click();
  const question = video.getByText(text("node.ask"));
  await expect(question).toBeVisible();
  await expect(button(video, "recording.play")).toBeHidden();
  await shoot(page, "recording-asks");
  await expectNoHorizontalOverflow(page, "the question of a video");
  await expectAccessible(page, "the question of a video");
  await button(video, "node.notNow").click();
  await expect(question).toBeHidden();
  await expect(button(video, "recording.play")).toBeFocused();
  expect(fetched, "the picture of the video neither").toEqual([]);

  await playFirst(long);
  await expect.poll(() => at(long)).toBeGreaterThan(0);
  await expect.poll(() => fetched).toContain(0);
  expect(
    fetched.filter((place) => place > 0 && place < segmentAt(0) - 1),
    "of the others, the picture alone",
  ).toEqual([]);

  answers.provider = "breaks";
  await long.getByRole("slider").fill("45");
  const away = long.getByText(text("recording.failed.away", { medium: "video" }));
  await expect(async () => {
    await button(long, "common.tryAgain").click();
    await expect(away).toBeVisible({ timeout: 1000 });
  }).toPass();
  answers.provider = "answers";
  const before = fetched.length;
  await button(long, "common.tryAgain").click();
  await expect(away).toBeVisible();
  expect(fetched).toHaveLength(before);
  await shoot(page, "recording-away");
  await expectOnly(guard, RESET);
});

test("through the hub's relay they play without a question, and the computer is asked only after a yes", async ({
  page,
  stack,
  shoot,
}) => {
  const { answers, fetched, relayed } = await openRecordings(page, stack, false, "brings");
  const [video, , long] = playersOf(page);
  await button(video, "recording.play").click();
  await expect.poll(async () => (await media(video)).ended).toBe(true);
  await button(long, "recording.play").click();
  await expect.poll(() => at(long)).toBeGreaterThan(0);
  expect(relayed).toEqual(expect.arrayContaining([0, 1, 2, 3, 4, segmentAt(0)]));

  answers.relay = "fails";
  await long.getByRole("slider").fill("45");
  const why = long.getByText(text("recording.failed.notRelayed", { medium: "video" }));
  await expect(why).toBeVisible();
  await expect(long.getByText(text("node.askRelay"))).toBeVisible();
  await shoot(page, "recording-not-relayed");
  await expectNoHorizontalOverflow(page, "the question after a failed relay");
  await expectAccessible(page, "the question after a failed relay");
  await button(long, "node.notNow").click();
  await expect(button(long, "recording.play")).toBeFocused();
  answers.relay = "brings";
  await button(long, "recording.play").click();
  await expect.poll(() => at(long)).toBeGreaterThan(45);
  expect(fetched).toEqual([]);

  answers.relay = "fails";
  await long.getByRole("slider").fill("20");
  await button(long, "node.yes").click();
  await expect.poll(() => at(long)).toBeGreaterThan(20);
  expect(fetched).toContain(segmentAt(20));
});

test("they play to the end by keyboard, one at a time @desktop", async ({ page, stack, shoot }) => {
  const { fetched } = await openRecordings(page, stack);
  const [video, sound, long] = playersOf(page);
  await expect(video.getByRole("img", { name: "A test pattern." })).toBeVisible();
  await expect(video.getByText("0:01", { exact: true })).toBeVisible();
  await expect(sound.getByText("A test tone")).toBeVisible();
  await expect(sound.locator("[data-testid$=-picture]"), "it has no cover").not.toBeVisible();
  await tabTo(page, /button "Play"/);
  await page.keyboard.press("Enter");
  await expect(video.getByText(text("node.ask"))).toBeVisible();
  await tabTo(page, /button "Load"/);
  await page.keyboard.press("Enter");
  await expect.poll(async () => (await media(video)).ended).toBe(true);
  expect([...fetched].sort()).toEqual([0, 1, 2, 3, 4]);
  await expect(button(video, "recording.play")).toBeFocused();

  await button(long, "recording.play").click();
  await expect.poll(() => at(long)).toBeGreaterThan(0);
  await button(long, "recording.soundOff").click();
  await expect(button(long, "recording.soundOn")).toBeVisible();
  await shoot(page, "recordings");
  await expectNoHorizontalOverflow(page, "a post with recordings");
  await expectAccessible(page, "a post with recordings");
  await walkScreen(page, "a post with recordings");

  await button(sound, "recording.play").click();
  await expect.poll(async () => (await media(sound)).ended).toBe(true);
  expect((await media(long)).paused).toBe(true);
});

test("a sound shows its peaks behind its slider, and a video a plain bar", async ({
  page,
  stack,
  shoot,
}) => {
  await openRecordings(page, stack);
  const [video, sound] = playersOf(page);
  await playFirst(video);
  await expect.poll(async () => (await media(video)).ended).toBe(true);
  const peaksOf = (player: Locator) =>
    // Decoration, which no screen reader hears of.
    player.locator("div:has(> input[type=range]) > [aria-hidden=true] svg");
  await expect(peaksOf(video)).toHaveCount(0);

  await button(sound, "recording.play").click();
  await expect.poll(async () => (await media(sound)).ended).toBe(true);
  await expect(peaksOf(sound)).toBeVisible();
  const slider = sound.getByRole("slider", { name: text("recording.position"), exact: true });
  const now = await at(sound);
  await page.keyboard.press("Tab");
  await expect(slider).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect.poll(() => at(sound)).toBeCloseTo(now - 0.1, 1);
  const said = text("recording.at", { at: "0:00", length: "0:01" });
  await expect(slider).toHaveAttribute("aria-valuetext", said);
  await shoot(page, "recording-peaks");
  await walkScreen(page, "a sound with peaks");
  await expectAccessible(page, "a sound with peaks");
  await showScheme(page, "dark");
  await expectAccessible(page, "a sound with peaks, dark");
});

test("a jump loads what plays there, a broken network stops with a way on, and leaving stops all", async ({
  page,
  stack,
  guard,
}) => {
  const { answers, fetched } = await openRecordings(page, stack);
  const [, , long] = playersOf(page);
  // 200 percent zoom of the narrowest phone leaves room for every control.
  await page.setViewportSize({ width: 180, height: 390 });
  await playFirst(long);
  await expect.poll(() => at(long)).toBeGreaterThan(0);
  await expect.poll(() => fetched).toContain(segmentAt(24));

  await long.getByRole("slider").fill("55");
  await expect.poll(() => at(long)).toBeGreaterThan(55);
  expect(fetched).toContain(segmentAt(55));
  await long.getByRole("slider").fill("2");
  await expect.poll(() => at(long)).toBeGreaterThan(2);
  expect(await at(long)).toBeLessThan(10);
  expect(fetched, "what neither place needs").not.toContain(segmentAt(45));

  const fullScreen = () => page.evaluate(() => document.fullscreenElement !== null);
  await expect(button(long, "recording.fullScreen")).toBeInViewport({ ratio: 1 });
  await button(long, "recording.fullScreen").click();
  await expect.poll(fullScreen).toBe(true);
  answers.provider = "breaks";
  await long.getByRole("slider").fill("45");
  await expect(long.getByRole("alert")).toHaveText(
    text("recording.failed.unreachable", { medium: "video" }),
  );
  expect(await media(long)).toMatchObject({ paused: true, src: "" });
  await expect.poll(fullScreen, "nothing in full screen leads out of a failure").toBe(false);
  // A try that fails before anything arrives keeps the place too.
  await page.route("**/posts/*", (route) => route.abort("connectionreset"), { times: 1 });
  const unread = page.waitForEvent("requestfailed");
  await button(long, "common.tryAgain").click();
  await unread;
  await expect(button(long, "common.tryAgain")).toBeVisible();
  answers.provider = "answers";
  await button(long, "common.tryAgain").click();
  await expect(button(long, "recording.pause")).toBeFocused();
  await expect.poll(() => at(long)).toBeGreaterThan(45);

  answers.provider = "silent";
  const stopped = page.waitForEvent("requestfailed");
  const asked = page.waitForRequest(/media\.example/);
  await long.getByRole("slider").fill("20");
  await asked;
  await page.getByRole("link", { name: "sign in", exact: true }).click();
  await stopped;
  const before = fetched.length;
  await expect(page.getByRole("link", { name: text("passkey.signIn.words") })).toBeVisible();
  const left = await page
    .locator("video")
    .evaluateAll((all) => all.map((one) => one instanceof HTMLVideoElement && one.src));
  expect(left.every((src) => src === "")).toBe(true);
  expect(fetched.length).toBe(before);

  await expectOnly(guard, RESET);
});

test("a changed segment never reaches the player, and a post taken down does not start", async ({
  page,
  stack,
  shoot,
}) => {
  await page.addInitScript(() => {
    const { appendBuffer } = SourceBuffer.prototype;
    SourceBuffer.prototype.appendBuffer = function (bytes) {
      const root = document.documentElement;
      const given = root.getAttribute("data-given") ?? "";
      root.setAttribute("data-given", `${given}|${bytes.byteLength}`);
      appendBuffer.call(this, bytes);
    };
  });
  const { answers, stored } = await openRecordings(page, stack);
  const [video, , long] = playersOf(page);
  answers.altered = segmentAt(12);
  await playFirst(long);
  await expect(long.getByRole("alert")).toHaveText(
    text("recording.failed.altered", { medium: "video" }),
  );
  expect(await media(long)).toMatchObject({ paused: true, src: "" });
  const given = [9, segmentAt(0), segmentAt(6)].map((place) => `|${stored[place]?.length}`);
  await expect(page.locator("html")).toHaveAttribute("data-given", given.join(""));

  answers.gone = true;
  await button(video, "recording.play").click();
  await expect(video.getByRole("alert")).toHaveText(
    text("recording.failed.removed", { medium: "video" }),
  );
  await expect(video.getByRole("img")).toBeHidden();
  await shoot(page, "not-played");
});

test("a converted video starts with its smallest version, goes up at a piece's start and loads no piece twice", async ({
  page,
  stack,
}) => {
  const { fetched } = await openRecordings(page, stack, true);
  const [, , long] = playersOf(page);
  await button(long, "recording.play").click();
  await expect(long.getByText(text("node.ask"))).toBeVisible();
  expect(fetched).toEqual([]);
  await button(long, "node.yes").click();
  await expect.poll(() => at(long)).toBeGreaterThan(0);
  expect(await widthOf(long)).toBe(64);
  await long.getByRole("slider").fill("5");
  await expect.poll(() => widthOf(long)).toBe(160);
  expect(await at(long)).toBeGreaterThanOrEqual(6);

  await long.getByRole("slider").fill("55");
  await expect.poll(async () => (await media(long)).ended).toBe(true);
  const pieces = piecesOf(fetched).map(({ piece }) => piece);
  expect(new Set(pieces).size).toBe(pieces.length);
});

test("a version with a changed piece is left out, and a late piece gives way to the smallest", async ({
  page,
  stack,
}) => {
  const { answers, fetched } = await openRecordings(page, stack, true);
  const [, , long] = playersOf(page);
  answers.altered = VERSIONS[160] + 1;
  answers.held = VERSIONS[128] + 2;
  await playFirst(long);
  await expect.poll(() => piecesOf(fetched)).toContainEqual({ width: 128, piece: 2 });
  await long.getByRole("slider").fill("9");
  await expect.poll(() => at(long)).toBeGreaterThan(12);
  // The changed one from each of the two addresses of the provider.
  const pieces = piecesOf(fetched).map(({ width, piece }) => `${piece}:${width}`);
  expect(pieces.slice(0, 7).join(" ")).toBe("0:64 1:160 1:160 1:128 2:128 2:64 3:96");
});

test("a busy provider is asked for no other version, and the next try plays on", async ({
  page,
  stack,
  guard,
}) => {
  const { answers, fetched } = await openRecordings(page, stack, true);
  const [, , long] = playersOf(page);
  await playFirst(long);
  // The last piece of the 30 seconds held ahead: none is due before the jump.
  await expect.poll(() => piecesOf(fetched)).toContainEqual({ width: 160, piece: 5 });
  const before = fetched.length;
  answers.provider = "busy";
  await long.getByRole("slider").fill("55");
  await expect(long.getByRole("alert")).toHaveText(
    text("recording.failed.unreachable", { medium: "video" }),
  );
  const asked = piecesOf(fetched.slice(before));
  expect(new Set(asked.map(({ width }) => width)).size).toBe(1);
  answers.provider = "answers";
  await button(long, "common.tryAgain").click();
  await expect.poll(() => at(long)).toBeGreaterThan(55);
  await expectOnly(guard, "the server responded with a status of 503 (Service Unavailable)");
});

test("a jump while the browser has no room for a change of version plays on there", async ({
  page,
  stack,
}) => {
  await page.addInitScript(() => {
    const { appendBuffer, changeType } = SourceBuffer.prototype;
    let full = false;
    SourceBuffer.prototype.changeType = function (type) {
      full = !document.documentElement.hasAttribute("data-full");
      document.documentElement.setAttribute("data-full", "");
      changeType.call(this, type);
    };
    SourceBuffer.prototype.appendBuffer = function (bytes) {
      if (full) throw new DOMException("", "QuotaExceededError");
      appendBuffer.call(this, bytes);
    };
    addEventListener("seeking", () => (full = false), { capture: true });
  });
  await openRecordings(page, stack, true);
  const [, , long] = playersOf(page);
  await playFirst(long);
  await expect(page.locator("html")).toHaveAttribute("data-full", "");
  await long.getByRole("slider").fill("40");
  await expect.poll(() => at(long)).toBeGreaterThan(41);
  expect(await widthOf(long)).toBe(160);
});

test("a browser that spares data loads the next piece and no more ahead", async ({
  page,
  stack,
}) => {
  await page.addInitScript(() =>
    Object.defineProperty(navigator, "connection", { value: { saveData: true } }),
  );
  const { fetched } = await openRecordings(page, stack, true);
  const [, , long] = playersOf(page);
  await playFirst(long);
  // The third piece is due at 6 seconds, when a feed that looks further ahead has the sixth.
  await expect.poll(() => at(long)).toBeGreaterThan(6.5);
  await expect.poll(() => piecesOf(fetched).map(({ piece }) => piece)).toContain(2);
  const pieces = piecesOf(fetched).map(({ piece }) => piece);
  expect(Math.max(...pieces)).toBe(2);
});

test("somebody chooses a version while it plays, which takes the place of what is loaded, and goes back @desktop", async ({
  page,
  stack,
  shoot,
}) => {
  const { fetched } = await openRecordings(page, stack, true);
  const [video, , long] = playersOf(page);
  await playFirst(long);
  await expect.poll(() => piecesOf(fetched)).toContainEqual({ width: 160, piece: 3 });
  const menu = button(long, "recording.quality");
  const group = long.getByRole("group", { name: text("recording.quality") });
  await expect(menu).toHaveAttribute("aria-expanded", "false");
  // The controls may have left the picture, and focus brings them back.
  await menu.focus();
  await menu.click();
  const choices = group.getByRole("button");
  await expect(choices).toHaveCount(5);
  await expect(choices.first()).toHaveText(text("quality.automatic"));
  await expect(choices.first()).toHaveAttribute("aria-pressed", "true");
  await shoot(page, "recording-quality");
  await expectNoHorizontalOverflow(page, "the qualities of a video");
  await expectAccessible(page, "the qualities of a video");
  await walkScreen(page, "the qualities of a video");

  // The fewest lines stand last.
  await choices.last().click();
  await expect(group).toBeHidden();
  await expect(menu).toBeFocused();
  await expect.poll(() => widthOf(long)).toBe(64);
  await expect.poll(() => piecesOf(fetched)).toContainEqual({ width: 64, piece: 3 });
  expect((await media(long)).paused).toBe(false);

  await page.keyboard.press("Enter");
  await expect(choices.last()).toHaveAttribute("aria-pressed", "true");
  await page.keyboard.press("Escape");
  await expect(group).toBeHidden();
  await expect(menu).toBeFocused();
  await page.keyboard.press("Enter");
  await choices.first().click();
  await long.getByRole("slider").fill("45");
  await expect.poll(() => widthOf(long)).toBe(160);

  // Chosen after the end, it plays from the start.
  await long.getByRole("slider").fill("55");
  await expect.poll(async () => (await media(long)).ended).toBe(true);
  await menu.click();
  await choices.last().click();
  await button(long, "recording.play").click();
  await expect.poll(() => widthOf(long)).toBe(64);

  // The other one has one version, so there is nothing to choose.
  await button(video, "recording.play").click();
  await expect(button(video, "recording.soundOff")).toBeVisible();
  await expect(button(video, "recording.quality")).toHaveCount(0);
});

test("a browser that fails at a change of version plays on with the smallest, at the speed and from the place chosen", async ({
  page,
  stack,
}) => {
  await page.addInitScript(() => {
    SourceBuffer.prototype.changeType = function () {
      this.appendBuffer(new Uint8Array(64).fill(255));
    };
  });
  const { answers, fetched } = await openRecordings(page, stack, true);
  /** Holds the object at `place` until the returned function runs. */
  const hold = (place: number) => {
    let send = () => {};
    answers.held = place;
    answers.sent = new Promise((resolve) => {
      send = resolve;
    });
    return send;
  };
  const change = hold(VERSIONS[160] + 1);
  const [, , long] = playersOf(page);
  await playFirst(long);
  await expect.poll(() => piecesOf(fetched)).toContainEqual({ width: 160, piece: 1 });
  await long.locator("video").evaluate((video: HTMLVideoElement) => {
    video.playbackRate = 0.5;
  });
  const again = hold(VERSIONS[64]);
  change();
  await expect
    .poll(() => piecesOf(fetched).filter(({ width, piece }) => width === 64 && piece === 0))
    .toHaveLength(2);
  await long.getByRole("slider").fill("30");
  again();
  await expect.poll(() => at(long)).toBeGreaterThan(30.5);
  expect(await at(long)).toBeLessThan(40);
  expect(await widthOf(long)).toBe(64);
  await expect(long.locator("video")).toHaveJSProperty("playbackRate", 0.5);
  await expect(long.getByRole("alert")).toBeHidden();
});
