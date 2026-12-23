// A video story in the viewer: it plays by itself without sound, pauses and
// moves on when it ends, waits for a press where the system asks for
// stillness, and loses its next piece once its author deleted it. The author
// publishes in the test's process.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { deleteStory, loadCrypto, publishStory, systemClock } from "@whitespace/crypto";
import { filmStory, imageAuthor } from "@whitespace/crypto/test-author";
import { expect, test } from "../fixtures";
import { newProfile, openAccountPage, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { tabTo, walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

// The storage that gives out the pieces needs the hub at an origin of its own,
// and the worker's part of a deletion the handlers.
test.use({ hubOrigin: "other", hubHandlers: true });

const fixture = (name: string) =>
  new Uint8Array(readFileSync(join(__dirname, "../../../../crates/ws-video/tests/fixtures", name)));
const FILM = {
  file: fixture("portrait.mp4"),
  poster: fixture("portrait.jpg"),
  altText: "Coloured bars that move.",
};
const NEXT = "And that was the harbour.";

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

test("a video story plays without sound, stops for a person, goes on to the next story, and is gone once deleted @desktop", async ({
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
  expect(new Set(consoleErrors)).toEqual(
    new Set(["Failed to load resource: the server responded with a status of 404 (Not Found)"]),
  );
});
