// A photo from the camera, in the composer and the story writer, with
// Chromium's fake camera: a stream drawn by the browser, which
// allows it without a question. The page runs under the policies that deploy/ sends, so a policy
// that forbids our own page the camera fails here.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import { appDir } from "../harness/paths";
import {
  openComposer,
  openProfile,
  openStoryWriter,
  postButton,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectDrawn, expectNoHorizontalOverflow } from "../support/checks";
import { COPY_MARKERS, segments } from "../support/jpeg";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

const caddyfile = readFileSync(join(appDir, "../../deploy/files/Caddyfile"), "utf8");
const header = (pattern: RegExp) => {
  const [, value] = pattern.exec(caddyfile) ?? [];
  if (value === undefined) throw new Error(`the Caddyfile holds no ${pattern}`);
  return value;
};
const CONTENT = header(/Content-Security-Policy "(default-src[^"]+)"/);
const PERMISSIONS = header(/Permissions-Policy "([^"]+)"/);

test.use({
  // The hosted provider that takes the upload needs the hub at an origin of its own.
  hubOrigin: "other",
  // In place of the configuration's: the gate of fixtures.ts still holds.
  launchOptions: {
    args: [
      "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
      "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
    ],
  },
});

/** Serves the page as the web server does, but for the test hub, which has no HTTPS. */
async function deployed(page: Page, hubUrl: string, permissions = PERMISSIONS) {
  await page.route("**/*", async (route) => {
    if (route.request().resourceType() !== "document") return route.fallback();
    const response = await route.fetch();
    const policy = CONTENT.replace("connect-src 'self'", `connect-src 'self' ${hubUrl}`);
    return route.fulfill({
      response,
      headers: {
        ...response.headers(),
        "content-security-policy": policy,
        "permissions-policy": permissions,
      },
    });
  });
  // The page's own streams, to ask later whether the camera still runs.
  await page.addInitScript(() => {
    const held: MediaStream[] = [];
    Object.assign(window, { held });
    const { mediaDevices } = navigator;
    const open = mediaDevices.getUserMedia.bind(mediaDevices);
    mediaDevices.getUserMedia = async (wanted) => {
      const stream = await open(wanted);
      held.push(stream);
      return stream;
    };
  });
}

/** What each stream the page opened so far is made of, and whether it still runs. */
const streams = (page: Page) =>
  page.evaluate(() => {
    const held: MediaStream[] = Reflect.get(window, "held");
    return held.map((stream) =>
      stream.getTracks().map((track) => `${track.kind} ${track.readyState}`),
    );
  });

const press = (page: Page, id: Parameters<typeof text>[0]) =>
  page.getByRole("button", { name: text(id), exact: true }).press("Enter");

/** Presses the button, reads why the camera is asked for, and finds nothing opened yet. */
async function askForCamera(page: Page) {
  const before = await streams(page);
  await page.getByTestId("take-photo").press("Enter");
  await expect(page.getByText(text("camera.whyBrowser"))).toBeVisible();
  await expect(page.getByRole("button", { name: text("camera.open"), exact: true })).toBeFocused();
  expect(await streams(page)).toEqual(before);
}

async function openCamera(page: Page) {
  await askForCamera(page);
  await press(page, "camera.open");
  await expect(page.getByTestId("viewfinder").locator("video")).toBeVisible();
  await expect(page.getByRole("button", { name: text("camera.shoot"), exact: true })).toBeFocused();
}

test("a photo from the camera becomes a post, with the camera off after it and nothing in it but the picture @desktop", async ({
  page,
  stack,
  shoot,
}) => {
  await deployed(page, stack.hubUrl);
  await signedInAccount(page);
  await openComposer(page);
  const sent: Buffer[] = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && request.url().endsWith("/v1/uploads")) {
      sent.push(request.postDataBuffer() ?? Buffer.alloc(0));
    }
  });
  await openCamera(page);
  expect(await streams(page)).toEqual([["video live"]]);
  await walkScreen(page, "composer with the camera open");
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `composer with the camera open (${scheme})`);
  }
  await showScheme(page, null);
  await shoot(page, "composer with the camera open");
  const size = page.viewportSize() ?? { width: 360, height: 780 };
  await page.setViewportSize({ width: 195, height: 422 });
  await expectNoHorizontalOverflow(page, "composer with the camera open at 200 percent");
  await page.setViewportSize(size);

  await press(page, "camera.close");
  await expect(page.getByTestId("take-photo")).toBeFocused();
  expect(await streams(page)).toEqual([["video ended"]]);
  await expect(page.getByTestId("compose-photo-1")).toHaveCount(0);

  await openCamera(page);
  await press(page, "camera.shoot");
  await expectDrawn(page, "compose", "Photo 1 of 1, no description yet");
  await expect(page.getByTestId("take-photo")).toBeFocused();
  expect(await streams(page)).toEqual([["video ended"], ["video ended"]]);
  expect(sent).toEqual([]);
  await page.getByLabel("Description of Photo 1 of 1", { exact: true }).fill("A green screen.");
  await postButton(page).click();
  await expectDrawn(page, "own-timeline", "A green screen.");
  expect(sent).toHaveLength(1);
  const kinds = segments(sent[0] ?? Buffer.alloc(0)).map(({ marker }) => marker);
  expect(kinds.filter((marker) => !COPY_MARKERS.has(marker))).toEqual([]);
});

test("a photo from the camera becomes a story, and a page that may not use the camera says so beside the choice of files", async ({
  page,
  stack,
  newContext,
  guard,
  shoot,
}) => {
  await deployed(page, stack.hubUrl);
  await signedInAccount(page);
  await openProfile(page);
  await openStoryWriter(page);
  await openCamera(page);
  await press(page, "camera.shoot");
  await expect(page.getByTestId("story-photo")).toBeFocused();
  expect(await streams(page)).toEqual([["video ended"]]);
  await page.getByTestId("story-photo").fill("A green screen.");
  await press(page, "storyWriter.publish");
  await expectDrawn(page, "story", "A green screen.");

  const context = await newContext();
  const refused = await context.newPage();
  await deployed(refused, stack.hubUrl, "camera=()");
  await signedInAccount(refused);
  await openComposer(refused);
  await askForCamera(refused);
  await shoot(refused, "composer before the camera opens");
  await press(refused, "camera.open");
  await expect(refused.getByTestId("camera-refused")).toHaveText(text("camera.refusedBrowser"));
  await expect(refused.getByTestId("compose-add-photos")).toBeEnabled();
  await expectAccessible(refused, "composer without the camera");
  expect(await streams(refused)).toEqual([]);
  expect((await guard.settle()).consoleErrors).toEqual([
    "Permissions policy violation: camera is not allowed in this document.",
  ]);
});
