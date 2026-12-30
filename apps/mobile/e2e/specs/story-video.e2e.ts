// A video story in the viewer: it plays by itself without sound, pauses and
// moves on when it ends, waits for a press where the system asks for
// stillness, and loses its next piece once its author deleted it. That author
// publishes in the test's process. And the way from a picked file through the
// writer, with "Stop", to the viewer of the author and of somebody else, who
// also plays it on the author's profile once the story itself is gone. The
// author's device keeps a copy meanwhile, and plays it from there.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { deleteStory, loadCrypto, publishStory, systemClock } from "@whitespace/crypto";
import { filmStory, imageAuthor } from "@whitespace/crypto/test-author";
import { expect, test } from "../fixtures";
import { appDir } from "../harness/paths";
import {
  newProfile,
  openAccountPage,
  openApp,
  openStoryWriter,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { tabTo, walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

// The storage that gives out the pieces needs the hub at an origin of its own,
// and the worker's part of a deletion the handlers.
test.use({ hubOrigin: "other", hubHandlers: true, recordings: true });

const path = (name: string) => join(appDir, "../../crates/ws-video/tests/fixtures", name);
const fixture = (name: string) => new Uint8Array(readFileSync(path(name)));
const FILM = {
  file: fixture("portrait.mp4"),
  poster: fixture("portrait.jpg"),
  altText: "Coloured bars that move.",
};
const NOT_FOUND = "Failed to load resource: the server responded with a status of 404 (Not Found)";
const NEXT = "And that was the harbour.";
const OVER = "The bars never stop.";

/** Holds what the storage answers after the poster until `release`, and notes what was asked. */
async function hold(page: Page): Promise<{ asked: string[]; release: () => void }> {
  let release = () => {};
  const released = new Promise<void>((resolve) => {
    release = resolve;
  });
  const asked: string[] = [];
  await page.route("**/hosted-storage/v1/objects/**", async (route) => {
    asked.push(route.request().url());
    // The poster comes first and shows meanwhile.
    if (asked.length > 1) await released;
    await route.continue();
  });
  return { asked, release };
}

test("a video story plays without sound, stops for a person, goes on to the next story, and is gone once deleted", async ({
  page,
  stack,
  shoot,
  guard,
}) => {
  const crypto = await loadCrypto();
  const hub = { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") };
  const profile = newProfile("Ada Author");
  const author = await imageAuthor(crypto, hub, profile);
  const storyId = await filmStory(crypto, author, FILM);
  // The viewer orders the stories of one second by their ids.
  const published = systemClock();
  await expect.poll(systemClock).toBeGreaterThan(published);
  const next = author.session.signStory(NEXT, { language: "en", createdAt: systemClock() });
  expect(await publishStory({ client: author.client, story: next })).toEqual({ ok: true });

  const button = (id: Parameters<typeof text>[0]) =>
    page.getByRole("button", { name: text(id), exact: true });
  const story = page.getByTestId("story");
  const media = story.locator("video");
  const open = async () => {
    await openAccountPage(page, profile.handle);
    await page.getByRole("link", { name: text("stories.open") }).click();
  };

  // Where the system asks for stillness: the picture, and nothing of the video.
  await signedInAccount(page, newProfile("Rita Reader"));
  await page.emulateMedia({ reducedMotion: "reduce" });
  const first = await hold(page);
  await open();
  await expect(story.getByRole("img", { name: FILM.altText })).toBeVisible();
  await expect.poll(() => first.asked).toHaveLength(1);
  const sign = page.getByTestId("story-video-picture-press").locator("svg");
  await expect(sign).toHaveCount(1);
  await shoot(page, "a video story before it plays");
  await walkScreen(page, "a video story before it plays");
  await expectAccessible(page, "a video story before it plays");

  // A press while the pieces are on their way, and one that stops it before they came.
  await page.getByTestId("story-video-picture").click();
  await expect.poll(() => first.asked.length).toBeGreaterThan(1);
  // A tap goes past a video that still loads.
  await expect(story.getByRole("slider")).toBeVisible();
  const { width } = (await page.getByTestId("story-video-picture").boundingBox()) ?? { width: 0 };
  await page.getByTestId("story-video-picture").click({ position: { x: width - 20, y: 100 } });
  await expect(story.getByText(NEXT, { exact: true })).toBeVisible();
  await button("stories.previous").click();
  await expect(story.getByRole("slider")).toBeVisible();
  await tabTo(page, new RegExp(`^button "${text("stories.pause")}"$`));
  await page.keyboard.press("Enter");
  await expect(button("stories.play")).toBeFocused();
  first.release();
  await expect(media).toBeVisible();
  await expect(media).toHaveJSProperty("paused", true);
  await expect(media).toHaveJSProperty("muted", true);
  await button("recording.soundOn").click();
  await expect(media).toHaveJSProperty("muted", false);
  await expectNoHorizontalOverflow(page, "a video story");
  await shoot(page, "a video story");
  await walkScreen(page, "a video story");
  await expectAccessible(page, "a video story");

  // It ends once and goes on to the next story. A press by script leaves
  // focus on the video's own button, which goes with the video.
  await button("recording.soundOff").focus();
  await button("stories.play").evaluate((play: HTMLElement) => play.click());
  await expect(story.getByText(NEXT, { exact: true })).toBeVisible();
  await expect(button("stories.next")).toBeFocused();

  // Where motion is fine it starts by itself, and without sound again.
  await button("stories.pause").click();
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.unrouteAll();
  const second = await hold(page);
  await page.reload();
  await expect.poll(() => second.asked.length).toBeGreaterThan(1);
  await expect(button("stories.pause")).toBeVisible();
  expect(await media.evaluate((video: HTMLVideoElement) => video.muted)).toBe(true);

  // Its author deletes it while it is open. What the page did not load yet, nobody gets.
  expect(await deleteStory({ client: author.client, storyId })).toEqual({ ok: true });
  const piece = second.asked[1] ?? "";
  await expect.poll(async () => (await fetch(piece)).status).toBe(404);
  second.release();
  await expect(story.getByRole("alert")).toHaveText(
    text("recording.failed.missing", { medium: "video" }),
  );
  await expect(story.getByText(NEXT)).toHaveCount(0);
  await page.unrouteAll();
  await page.reload();
  await expect(story.getByText(NEXT, { exact: true })).toBeVisible();

  const { consoleErrors, foreign, scriptErrors } = await guard.settle();
  expect([foreign, scriptErrors]).toEqual([[], []]);
  expect(new Set(consoleErrors)).toEqual(new Set([NOT_FOUND]));
});

test("a person publishes a video as a story, and somebody else sees it", async ({
  page,
  newContext,
  shoot,
  guard,
}) => {
  const reader = await secondAccount(newContext, newProfile("Rita Reader"));
  const profile = await signedInAccount(page, newProfile("Ada Author"));
  for (const one of [page, reader.page]) await one.emulateMedia({ reducedMotion: "reduce" });
  await openApp(page, "/kept-stories");
  await page.getByRole("button", { name: text("keptStories.on") }).click();
  await expect(page.getByTestId("keeping-now")).toHaveText(text("keptStories.nowOn"));
  await openApp(page, "/profile");
  await openStoryWriter(page);
  const pick = async (name: string) => {
    const chooser = page.waitForEvent("filechooser");
    await page.getByTestId("story-add-video").press("Enter");
    await (await chooser).setFiles(path(name));
  };
  const uploads: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && request.url().endsWith("/v1/uploads")) {
      uploads.push(request.url());
    }
  });

  // What a story cannot have goes back to the text at once.
  for (const [name, id] of [
    ["good.mp4", "storyWriter.video.shape"],
    ["sound.m4a", "storyWriter.video.format"],
  ] as const) {
    await pick(name);
    await expect(page.getByTestId("story-refused")).toHaveText(text(id, { name }));
    await expect(page.getByTestId("story-add-video")).toBeFocused();
  }
  await pick("portrait.mp4");
  await expect(page.getByTestId("compose-recording")).toBeFocused();
  await page.getByTestId("compose-recording-words").fill(FILM.altText);
  await page.getByRole("checkbox", { name: text("compose.recording.rights") }).click();
  await page.getByTestId("story-words").fill(OVER);
  await expect(page.getByTestId("story-preview-words")).toHaveText(OVER);
  await expectNoHorizontalOverflow(page, "story writer with a video");
  await shoot(page, "story writer with a video");
  await walkScreen(page, "story writer with a video");
  await expectAccessible(page, "story writer with a video");
  expect(uploads).toEqual([]);

  // "Stop" leaves the story as it was: once while its video uploads, once while the hub checks it.
  const publish = page.getByRole("button", { name: text("storyWriter.publish"), exact: true });
  for (const { requests, line, name } of [
    { requests: "**/v1/uploads", line: "story-progress", name: "a video story that uploads" },
    {
      requests: "**/media/manifests/*",
      line: "story-checking",
      name: "a video story in its check",
    },
  ]) {
    // The hub's first answer to the manifest is that the check runs. What comes after hangs.
    let through = line === "story-checking" ? 1 : 0;
    await page.route(requests, async (route) => {
      if (route.request().method() === "OPTIONS" || through-- > 0) await route.continue();
    });
    await publish.click();
    await expect(page.getByTestId(line)).toBeVisible({ timeout: 20_000 });
    await expectNoHorizontalOverflow(page, name);
    await shoot(page, name);
    await expectAccessible(page, name);
    await tabTo(page, new RegExp(`^button "${text("compose.stop")}"$`));
    await page.keyboard.press("Enter");
    // A second Enter publishes nothing.
    await expect(page.getByTestId("story-actions")).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(publish).toBeEnabled();
    await expect(page.getByTestId(line)).toHaveCount(0);
    await expect(page.getByTestId("compose-recording-words")).toHaveValue(FILM.altText);
    await page.unroute(requests);
  }

  await publish.click();
  const shown = (on: Page) => on.getByTestId("story").getByRole("img", { name: FILM.altText });
  // The hub checks the video first, and the app asks again by itself.
  await expect(shown(page)).toBeVisible({ timeout: 60_000 });
  // The video whose upload stopped went again; after the check nothing did.
  expect(uploads).toHaveLength(3);

  await openAccountPage(reader.page, profile.handle);
  await reader.page.getByRole("link", { name: text("stories.open") }).click();
  await expect(shown(reader.page)).toBeVisible();
  // The words stay readable: no sign lies under them.
  await expect(reader.page.getByTestId("story-video-picture-press")).toBeVisible();
  await expect(reader.page.getByTestId("story-video-picture-press").locator("svg")).toHaveCount(0);
  await reader.page.getByRole("button", { name: text("stories.play") }).click();
  const film = reader.page.getByTestId("story").locator("video");
  await expect(film).toBeVisible();
  // The words lie on the video, at its foot here, and right above the controls on it.
  const story = reader.page.getByTestId("story");
  const line = await reader.page.getByText(OVER, { exact: true }).boundingBox();
  const under = await film.boundingBox();
  const controls = await story.getByRole("slider").boundingBox();
  if (line === null || under === null || controls === null) throw new Error("nothing is laid out");
  expect(controls.y + controls.height).toBeLessThanOrEqual(under.y + under.height);
  expect(line.y).toBeGreaterThan(under.y + under.height / 2);
  expect(line.y + line.height).toBeLessThanOrEqual(controls.y);
  await expect(reader.page.getByTestId("story-words")).toHaveText(OVER);

  // The author keeps it. The hub makes the new post from the video it has, and the story goes.
  const sure = (on: Page, id: Parameters<typeof text>[0]) =>
    on
      .getByTestId("confirm")
      .getByRole("button", { name: text(id) })
      .click();
  await page.getByRole("button", { name: text("highlights.keep") }).click();
  await expect(page.getByTestId("confirm-question")).toContainText(text("highlights.keepRights"));
  await expectNoHorizontalOverflow(page, "keeping a video story");
  await shoot(page, "keeping a video story");
  await expectAccessible(page, "keeping a video story");
  await sure(page, "highlights.keep");
  await expect(page.getByTestId("is-highlight")).toBeVisible();
  expect(uploads).toHaveLength(3);

  const play = async (on: Page) => {
    await on.getByRole("button", { name: text("recording.play"), exact: true }).click();
    const at = () => on.locator("video").evaluate((video: HTMLVideoElement) => video.currentTime);
    await expect.poll(at).toBeGreaterThan(0);
  };
  await openApp(page, "/kept-stories");
  await play(page);
  await expectNoHorizontalOverflow(page, "a kept video");
  await shoot(page, "a kept video");
  await expectAccessible(page, "a kept video");

  await openApp(page, "/profile");
  await page.getByRole("link", { name: text("stories.open") }).click();
  await page.getByRole("button", { name: text("stories.delete") }).click();
  await sure(page, "stories.delete");
  await expect(page.getByTestId("story-deleted")).toBeVisible();
  await openAccountPage(reader.page, profile.handle);
  await expect(reader.page.getByRole("link", { name: text("stories.open") })).toHaveCount(0);
  const tile = reader.page.getByTestId("highlights").getByRole("link");
  await expect(tile).toHaveAccessibleName(new RegExp(FILM.altText));
  await shoot(reader.page, "a page with a video as a highlight");
  await expectAccessible(reader.page, "a page with a video as a highlight");
  await tile.click();
  await expect(reader.page.getByTestId("highlight-notice")).toHaveText(text("highlights.page"));
  await play(reader.page);
  // After the stopped upload the app asks the storage whether it arrived.
  const { consoleErrors, foreign, scriptErrors } = await guard.settle();
  expect({ consoleErrors, foreign, scriptErrors }).toEqual({
    consoleErrors: [NOT_FOUND],
    foreign: [],
    scriptErrors: [],
  });
});
