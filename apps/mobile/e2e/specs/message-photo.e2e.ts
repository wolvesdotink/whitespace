// A photo in a private message, over a real hub and its storage: who sends it,
// what the other person's device loads and when, and what the photo carries
// once it is opened there. The storage sees sealed bytes only.

import type { Page } from "@playwright/test";
import { scene } from "@whitespace/crypto/test-png";
import { decodePng } from "../../src/testing/nodePhotos";
import { expect as expectSoon, test } from "../fixtures";
import {
  isolated,
  newProfile,
  openAccountPage,
  openApp,
  openProfile,
  type Profile,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectDrawn, expectNoHorizontalOverflow } from "../support/checks";
import { CAMERA_STRINGS, COPY_MARKERS, cameraFile, segments, thumbnailOf } from "../support/jpeg";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";
import { stored } from "../support/storage";

test.use({ messages: true, hubOrigin: "other" });
// Two accounts, each made through onboarding.
test.setTimeout(120_000);

// The app looks for messages every 5 seconds, but every 30 after a look that
// failed or two quiet minutes (`SLOW_MS` in src/messages/store.ts). What one
// person sends may take that long to show at the other's.
const expect = expectSoon.configure({ timeout: 40_000 });

const pixels = decodePng(scene(640, 480, 0));
if (pixels === null) throw new Error("the scene did not decode");
/** As a camera writes it, with the place it was taken. */
const picked = cameraFile(pixels, thumbnailOf(scene(64, 48, 5)));
const LAKE = "A lake under a pale sun.";

const button = (page: Page, id: Parameters<typeof text>[0]) =>
  page.getByRole("button", { name: text(id), exact: true });

async function openConversation(page: Page, other: Profile): Promise<void> {
  await openAccountPage(page, other.handle);
  await page.getByRole("link", { name: text("messages.write"), exact: true }).click();
  await expect(page.getByTestId("conversation")).toBeVisible();
}

async function pick(page: Page): Promise<void> {
  const chooser = page.waitForEvent("filechooser");
  await button(page, "storyWriter.addPhoto").click();
  const file = { name: "IMG_0042.jpg", mimeType: "image/jpeg", buffer: picked };
  await (await chooser).setFiles([file]);
  await expectDrawn(page, "conversation", text("messages.photo.chosen"));
}

async function checkScreen(page: Page, name: string): Promise<void> {
  await walkScreen(page, name);
  await expectNoHorizontalOverflow(page, name);
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `${name}, ${scheme}`);
  }
  await showScheme(page, null);
}

test("a photo goes sealed and without its place, waits for a press before the first answer, and loads by itself after it @desktop", async ({
  page,
  newContext,
  shoot,
}) => {
  const vera = await signedInAccount(page, newProfile("Vera Viewer"));
  const { page: adas, profile: ada } = await secondAccount(newContext, newProfile("Ada Author"));
  await openApp(adas);
  await openProfile(adas);
  await adas.getByRole("link", { name: text("messages.title"), exact: true }).click();
  await expect(adas.getByText(text("messages.emptyTitle"))).toBeVisible();

  const sent: Buffer[] = [];
  page.on("request", (request) => {
    if (request.method() !== "POST" || !request.url().endsWith("/v1/uploads")) return;
    sent.push(request.postDataBuffer() ?? Buffer.alloc(0));
  });
  await openConversation(page, ada);
  await button(page, "messages.start").click();
  await pick(page);
  await checkScreen(page, "conversation with a chosen photo");
  await shoot(page, "conversation with a chosen photo");
  await page.getByLabel(text("messages.photo.label"), { exact: true }).fill(LAKE);
  expect(sent).toEqual([]);
  await button(page, "messages.send").click();
  const message = page.getByTestId("message");
  await expect(message).toContainText("Sent.");
  await expectDrawn(page, "message", LAKE);
  expect(sent).toHaveLength(1);

  // What the app hands the browser to draw is what it opened.
  const drawn = await adas.evaluateHandle(() => {
    const make = URL.createObjectURL.bind(URL);
    const blobs: Blob[] = [];
    URL.createObjectURL = (blob: Blob) => {
      blobs.push(blob);
      return make(blob);
    };
    return blobs;
  });
  const loads: string[] = [];
  adas.on("request", (request) => {
    if (request.url().includes("/v1/objects/")) loads.push(request.url());
  });
  await adas.getByTestId("chat").getByRole("link").click();
  await expect(adas.getByText(text("messages.photo.asks"))).toBeVisible();
  await checkScreen(adas, "conversation with a photo that waits");
  await shoot(adas, "conversation with a photo that waits");
  const show = await button(adas, "node.show").boundingBox();
  const caption = await adas.getByTestId("message").getByText(LAKE).boundingBox();
  expect((show?.y ?? 0) + (show?.height ?? 0), "the button ends above the words").toBeLessThan(
    caption?.y ?? 0,
  );
  expect(loads).toEqual([]);
  const before = await stored(adas);
  await button(adas, "node.show").click();
  await expectDrawn(adas, "message", LAKE);
  expect(loads).toHaveLength(1);
  expect(loads[0]).toContain("attribution=none");
  expect(await stored(adas)).toEqual(before);
  await checkScreen(adas, "conversation with a photo");
  await shoot(adas, "conversation with a photo");

  const [opened] = await drawn.evaluate((blobs) =>
    Promise.all(blobs.map(async (blob) => [...new Uint8Array(await blob.arrayBuffer())])),
  );
  const photo = Buffer.from(opened ?? []);
  expect(segments(photo).filter(({ marker }) => !COPY_MARKERS.has(marker))).toEqual([]);
  for (const words of Object.values(CAMERA_STRINGS)) expect(photo.includes(words)).toBe(false);
  // The storage got neither the picked file nor the copy.
  expect(sent[0]?.length).toBe(photo.length + 40);
  expect(sent[0]?.includes(photo.subarray(0, 32))).toBe(false);

  await adas
    .getByTestId("message")
    .getByRole("button", { name: text("image.enlarge") })
    .click();
  await expectDrawn(adas, "photo-viewer", LAKE);
  await shoot(adas, "a photo of a message at full size");
  await button(adas, "image.close").click();

  await adas.getByTestId("message-text").fill("Where is that?");
  await button(adas, "messages.send").click();
  await expect(page.getByText("Where is that?", { exact: true })).toBeVisible();
  await pick(page);
  await button(page, "messages.send").click();
  await expectDrawn(adas, "conversation", text("timeline.imageWithoutAlt"));
  await expect(button(adas, "node.show")).toHaveCount(0);
  await expectAnnounced(
    adas,
    "announcements",
    text("messages.heard", {
      name: isolated(vera.name),
      text: isolated(text("timeline.imageWithoutAlt")),
    }),
  );
});
