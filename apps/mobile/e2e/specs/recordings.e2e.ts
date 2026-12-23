// The videos and the recording of a post play in Chromium, only when a
// person says so and only from bytes the hub signed. What the fixtures stand
// in for is in support/recordings.ts.

import type { Locator, Page } from "@playwright/test";
import { expect, type Guard, test } from "../fixtures";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { tabTo, walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { openRecordings } from "../support/recordings";

/** The video of a second, the recording and the video of a minute. */
const playersOf = (page: Page) => {
  const all = page.locator("[data-testid^=recording-]:has(video)");
  return [all.nth(0), all.nth(1), all.nth(2)] as const;
};
const button = (player: Locator, id: Parameters<typeof text>[0]) =>
  player.getByRole("button", { name: text(id), exact: true });
const media = (player: Locator) =>
  player
    .locator("video")
    .evaluate(({ paused, ended, src }: HTMLVideoElement) => ({ paused, ended, src }));
/** The position in seconds, as the slider says it. */
const at = async (player: Locator) => Number(await player.getByRole("slider").inputValue());

/** Plays the first one of a page: the provider is a second host name, so play asks. */
const playFirst = async (player: Locator) => {
  await button(player, "recording.play").click();
  await button(player, "node.yes").click();
};

/** The browser reports each connection the test broke, and nothing else went wrong. */
const expectOnlyResets = async (guard: Guard) => {
  const { consoleErrors, foreign, scriptErrors } = await guard.settle();
  expect([foreign, scriptErrors]).toEqual([[], []]);
  expect(new Set(consoleErrors)).toEqual(
    new Set(["Failed to load resource: net::ERR_CONNECTION_RESET"]),
  );
};

/** The places in the fixture of what the long video plays: 9 is before the segments of 6 seconds. */
const segmentAt = (seconds: number) => 10 + Math.floor(seconds / 6);

test("nothing loads from somebody's own computer before a yes, which counts for all there, nor while it fails @desktop", async ({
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
  await expectOnlyResets(guard);
});

test("they play to the end by keyboard, one at a time @desktop", async ({ page, stack, shoot }) => {
  const { fetched } = await openRecordings(page, stack);
  const [video, sound, long] = playersOf(page);
  await expect(video.getByRole("img", { name: "A test pattern." })).toBeVisible();
  await expect(video.getByText(text("recording.video", { length: "0:01" }))).toBeVisible();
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

test("a jump loads what plays there, a broken network stops with a way on, and leaving stops all", async ({
  page,
  stack,
  guard,
}) => {
  const { answers, fetched } = await openRecordings(page, stack);
  const [, , long] = playersOf(page);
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
  await expect(page.getByTestId("phrase")).toBeVisible();
  const left = await page
    .locator("video")
    .evaluateAll((all) => all.map((one) => one instanceof HTMLVideoElement && one.src));
  expect(left.every((src) => src === "")).toBe(true);
  expect(fetched.length).toBe(before);

  await expectOnlyResets(guard);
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
