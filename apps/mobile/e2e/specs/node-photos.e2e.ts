// Photos on somebody's own computer. The hub's storage stands in for that
// computer: the app calls the hub by another host name (`hubOrigin: "named"`),
// so it takes the storage's address for one that is not the hub's. No request
// goes there before the person says yes, also not from a list that scrolls by;
// a yes for good outlives a load of the page until they take it back; and a
// computer that keeps failing is left alone, which the photos say. A video
// story asks too, and a no stops it. So does a draft for the other side of a
// collaboration, which nobody approves before its picture shows.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { loadCrypto } from "@whitespace/crypto";
import { filmStory, imageAuthor } from "@whitespace/crypto/test-author";
import { scene } from "@whitespace/crypto/test-png";
import { decodePng, encodeJpeg } from "../../src/testing/nodePhotos";
import { expect, test } from "../fixtures";
import { appDir } from "../harness/paths";
import {
  isolated,
  newProfile,
  openAccountPage,
  openApp,
  openProfile,
  openStoryWriter,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectDrawn, expectNoHorizontalOverflow } from "../support/checks";
import { agreedParts } from "../support/collaboration";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

test.use({ hubOrigin: "named", collaborations: true, recordings: true });

/** Answers no on a phone at 200 % zoom. A click alone would also scroll what a person cannot. */
/** Answers no in a window as low as a small phone at 200 percent, where the bar with the button `below`, if any, may not cover the answer. */
async function answersInLowWindow(page: Page, below?: string) {
  const size = page.viewportSize();
  await page.setViewportSize({ width: 195, height: 390 });
  const no = page.getByRole("button", { name: text("node.notNow") });
  const bar = below === undefined ? null : page.getByRole("button", { name: below });
  if (bar !== null) await expect(bar).toBeInViewport({ ratio: 1 });
  await page.getByTestId("confirm-question").hover();
  await page.mouse.wheel(0, 2000);
  const bottom = async () => {
    const box = await no.boundingBox();
    return box === null ? Number.NaN : box.y + box.height;
  };
  const end = bar === null ? 390 : ((await bar.boundingBox())?.y ?? 0);
  await expect.poll(bottom).toBeLessThanOrEqual(end);
  await no.click();
  await expect(no).toHaveCount(0);
  if (size !== null) await page.setViewportSize(size);
}

test("the app asks before the first request to a person's own computer", async ({
  page,
  stack,
  shoot,
  requests,
}) => {
  // Four screens, each walked by Tab and checked by axe.
  test.slow();
  const check = async (screen: string) => {
    await shoot(page, screen);
    await walkScreen(page, screen);
    await expectAccessible(page, screen);
    await expectNoHorizontalOverflow(page, screen);
  };
  const profile = newProfile("Nora Hills");
  const hub = { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") };
  const author = await imageAuthor(await loadCrypto(), hub, profile);
  const view = (altText: string, at: number) => {
    return { bytes: scene(1280, 720, at), width: 1280, height: 720, altText };
  };
  await author.publish("The oldest.", [view("A valley.", 1)]);
  await author.publish("Three.", [view("A ridge.", 3), view("Sand.", 4), view("A lake.", 5)]);
  await author.publish("The newest.", [view("Hills.", 2)]);
  const storage = new URL(stack.storageUrl ?? "").origin;
  const sent = () => requests.filter((url) => url.startsWith(storage)).length;

  await signedInAccount(page);
  const timeline = page.getByTestId("account-timeline");
  const show = timeline.getByRole("button", { name: text("node.show"), exact: true });
  const question = page.getByTestId("confirm");
  const yes = question.getByRole("button", { name: text("node.yes") });
  const scrollTo = (post: string) =>
    timeline.getByText(post, { exact: true }).scrollIntoViewIfNeeded();

  // A photo pressed before the app knows where it lies asks in the viewer.
  const { promise: held, resolve: release } = Promise.withResolvers<void>();
  await page.route("**/directory/providers/**", (route) => held.then(() => route.continue()));
  await openApp(page, `/u/${profile.handle}`);
  await page
    .getByRole("button", { name: text("image.enlarge") })
    .first()
    .click();
  release();
  await page
    .getByTestId("photo-viewer")
    .getByRole("button", { name: text("node.show") })
    .click();
  await shoot(page, "the question of a photo alone");
  await answersInLowWindow(page, text("image.close"));
  await page.getByRole("button", { name: text("image.close") }).click();
  await expect(show.first()).toBeVisible();
  await scrollTo("The oldest.");
  await expect(show).toHaveCount(3);
  await expect(question).toHaveCount(0);
  await scrollTo("The newest.");
  await check("photos on another computer");
  await show.first().click();
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await check("the question");
  await question.getByRole("button", { name: text("node.notNow") }).click();
  await expect(show).toHaveCount(3);
  expect(sent(), "requests before a yes").toBe(0);

  await show.first().click();
  await question.getByRole("checkbox", { name: text("node.always") }).click();
  await yes.click();
  for (const name of ["Hills.", "A ridge.", "A valley."]) {
    await expectDrawn(page, "account-timeline", name);
  }

  // The yes outlives a load, and the account screen leads to where it goes.
  await openApp(page, `/u/${profile.handle}`);
  await expectDrawn(page, "account-timeline", "Hills.");
  await openApp(page, "/account");
  await page.getByRole("link", { name: text("node.title") }).click();
  const name = isolated(profile.name);
  const again = page.getByRole("button", { name: text("node.askAgainName", { name }) });
  await expect(again).toBeVisible();
  await check("whose photos");
  await again.click();
  await expect(page.getByText(text("node.empty"))).toBeVisible();

  // The computer now answers with other bytes: at most four requests reach
  // it, so the fifth photo is not asked for.
  await page.route(`${storage}/**`, (route) =>
    route.fulfill({ body: "x", headers: { "access-control-allow-origin": "*" } }),
  );
  const before = sent();
  await openApp(page, `/u/${profile.handle}`);
  await expect(show.first()).toBeVisible();
  expect(sent(), "requests after the yes was taken back").toBe(before);
  await show.first().click();
  await yes.click();
  await scrollTo("The oldest.");
  await expect(timeline.getByText(text("image.failed.away"))).toBeVisible();
  expect(sent() - before).toBeLessThanOrEqual(4);
  await check("a computer that does not answer");
});

test("the question of a story can be answered in a low window", async ({ page, newContext }) => {
  const author = await (await newContext()).newPage();
  const profile = await signedInAccount(author);
  await openProfile(author);
  await openStoryWriter(author);
  const pixels = decodePng(scene(640, 480, 0));
  if (pixels === null) throw new Error("no pixels");
  const chooser = author.waitForEvent("filechooser");
  await author.getByRole("button", { name: text("storyWriter.addPhoto") }).click();
  const buffer = Buffer.from(encodeJpeg(pixels));
  await (await chooser).setFiles([{ name: "a.jpg", mimeType: "image/jpeg", buffer }]);
  await author.getByRole("button", { name: text("storyWriter.publish") }).click();
  await expect(author.getByTestId("story")).toBeVisible();

  await signedInAccount(page);
  await openAccountPage(page, profile.handle);
  await page.getByRole("link", { name: text("stories.open") }).click();
  await page.getByRole("button", { name: text("node.show") }).click();
  await answersInLowWindow(page);
});

test("a no to the question of a video story stops the story until play is pressed again", async ({
  page,
  stack,
  requests,
}) => {
  const profile = newProfile("Vera Hills");
  const hub = { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") };
  const crypto = await loadCrypto();
  const film = (name: string) => {
    const path = join(appDir, "../../crates/ws-video/tests/fixtures", name);
    return new Uint8Array(readFileSync(path));
  };
  await filmStory(crypto, await imageAuthor(crypto, hub, profile), {
    file: film("portrait.mp4"),
    poster: film("portrait.jpg"),
    altText: "Coloured bars that move.",
  });

  await signedInAccount(page);
  await openAccountPage(page, profile.handle);
  await page.getByRole("link", { name: text("stories.open") }).click();
  const story = page.getByTestId("story");
  const no = story.getByRole("button", { name: text("node.notNow") });
  const play = page.getByRole("button", { name: text("stories.play"), exact: true });
  await no.click();
  await expect(play).toBeVisible();
  await expect(no).toHaveCount(0);
  await play.click();
  await expect(no).toBeVisible();
  const storage = new URL(stack.storageUrl ?? "").origin;
  expect(requests.filter((url) => url.startsWith(storage))).toEqual([]);

  await story.getByRole("button", { name: text("node.yes") }).click();
  await expect(story.locator("video")).toBeVisible();
});

test("a draft of a part asks before its video comes from another computer, and is approved after that", async ({
  page: vera,
  newContext,
  stack,
  requests,
}) => {
  await signedInAccount(vera);
  const { page: ada } = await secondAccount(newContext, newProfile("Ada Hills"));
  const request = await agreedParts(stack, { owner: vera, person: ada }, "The harbour", [
    { kind: "post", shows: "The harbour in the evening." },
  ]);
  const press = (on: Page, name: string) => on.getByRole("button", { name, exact: true }).click();
  await openApp(ada, `/new-draft/${request}?part=0`);
  const chooser = ada.waitForEvent("filechooser");
  await ada.getByTestId("compose-add-recording").press("Enter");
  await (await chooser).setFiles(
    join(appDir, "../../crates/ws-video/tests/fixtures/with_udta.mp4"),
  );
  await ada.getByTestId("compose-recording-words").fill("A test pattern moves.");
  await ada.getByRole("checkbox", { name: text("compose.recording.rights") }).click();
  await press(ada, text("collaborations.draft.submit"));
  await expect(ada.getByTestId("part-state")).toContainText("No answer by then", {
    timeout: 60_000,
  });

  await openApp(vera, `/request-parts/${request}`);
  await vera.getByRole("link", { name: text("collaborations.parts.read") }).click();
  const approve = vera.getByRole("button", { name: text("collaborations.draft.approve") });
  await expect(vera.getByText(text("collaborations.draft.notLoaded"))).toBeVisible();
  await expect(approve).toHaveCount(0);
  const objects = new URL("/hosted-storage/v1/objects", stack.storageUrl).href;
  expect(requests.filter((url) => url.startsWith(objects))).toEqual([]);
  await press(vera, text("recording.play"));
  await press(vera, text("node.yes"));
  await expect(approve).toBeVisible();
  await expect
    .poll(() => vera.locator("video").evaluate((video: HTMLVideoElement) => video.currentTime))
    .toBeGreaterThan(0);
});
