// Photos from the composer, in Chromium with its own decoder and encoder:
// the files picked through the browser's file chooser, drawn in code, one
// of them a JPEG with GPS coordinates in its EXIF block. The composer shows
// each as the post will, takes a description for each, uploads nothing
// before Post, and uploads only its own copies; the post shows on the
// profile and in a follower's feed. Each copy is read back segment by
// segment: only what Chromium's JPEG encoder writes (JFIF, its sRGB
// profile, the tables of quality 90, one baseline frame and scan), upright
// for every EXIF orientation, white where the picked file was transparent,
// and nothing of a camera file's EXIF, GPS, thumbnail, XMP, IPTC, comment
// or ICC profile. A file the
// composer does not take is named with the reason, and a sign-out while a
// photo is still uploading gives the post up first.
//
// The hosted provider answers on the hub's own origin, so the app calls the
// hub there too and the guard lets exactly those two origins through.

import type { Page, Request, Route } from "@playwright/test";
import { scene } from "@whitespace/crypto/test-png";
import type { Locale } from "@whitespace/i18n";
import { decodePng, encodeJpeg, jpegWithLocation } from "../../src/testing/nodePhotos";
import { expect, test } from "../fixtures";
import {
  chooseProfile,
  confirmRecovery,
  createAccount,
  findByHandle,
  follow,
  newProfile,
  openAccount,
  openApp,
  openComposer,
  openFeed,
  openProfile,
  openTab,
  postButton,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { holdPublications, loseAnswers, recordHubRequests } from "../support/hub";
import {
  CAMERA_STRINGS,
  CHROMIUM_JFIF,
  CHROMIUM_SRGB,
  COPY_MARKERS,
  type Colour,
  cameraFile,
  halfTransparent,
  huffmanTables,
  iccProfile,
  ijgTables,
  quadrants,
  RGB,
  segments,
  thumbnailOf,
  UPRIGHT,
} from "../support/jpeg";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

test.use({ hubOrigin: "other" });

/** A photo as a phone's camera writes it: a JPEG with the place it was taken. */
function withLocation(): Buffer {
  const pixels = decodePng(scene(640, 480, 0));
  if (pixels === null) throw new Error("the scene did not decode");
  return Buffer.from(jpegWithLocation(encodeJpeg(pixels)));
}

const CAMERA = { name: "IMG_0042.jpg", mimeType: "image/jpeg", buffer: withLocation() };
const RIDGE = { name: "ridge.png", mimeType: "image/png", buffer: Buffer.from(scene(480, 600, 2)) };
/** The EXIF header of the camera file's APP1 segment, which no copy may carry. */
const EXIF = Buffer.from("Exif\0\0");

const ALT_CAMERA = "Hills under a pale sun, seen from the valley.";
const ALT_RIDGE = "A ridge at dusk with a light in the sky.";

/** Every upload's body the page sent to a provider, in order. */
function uploads(page: Page): Buffer[] {
  const bodies: Buffer[] = [];
  page.on("request", (request: Request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname.endsWith("/v1/uploads")) {
      bodies.push(request.postDataBuffer() ?? Buffer.alloc(0));
    }
  });
  return bodies;
}

/** Picks `files` through the browser's chooser, which "Add photos" opens. */
async function pick(
  page: Page,
  files: readonly { name: string; mimeType: string; buffer: Buffer }[],
): Promise<void> {
  const chooser = page.waitForEvent("filechooser");
  await page.getByTestId("compose-add-photos").click();
  await (await chooser).setFiles([...files]);
}

/** Waits until the photo named `name` in `scope` draws a decoded `blob:` image. */
async function expectDrawn(page: Page, scope: string, name: string): Promise<void> {
  const photo = page.getByTestId(scope).getByRole("img", { name, exact: true });
  await expect(photo).toBeVisible({ timeout: 20_000 });
  // The browser loads an image only near the viewport.
  await photo.scrollIntoViewIfNeeded();
  await expect
    .poll(() =>
      photo.evaluate((element) =>
        [...element.querySelectorAll("img")].some(
          (img) => img.complete && img.naturalWidth > 0 && img.src.startsWith("blob:"),
        ),
      ),
    )
    .toBe(true);
}

test("picked photos show as the post will, and reach the profile and a follower's feed without their location @desktop", async ({
  page,
  newContext,
  shoot,
}) => {
  const author = newProfile("Pat Painter");
  const follower = await secondAccount(newContext);
  await signedInAccount(page, author);
  await findByHandle(follower.page, author.handle);
  await follow(follower.page, author);

  await openComposer(page);
  const sent = uploads(page);
  await pick(page, [CAMERA, RIDGE]);
  await expectDrawn(page, "compose", "Photo 1 of 2, no description yet");
  await expectDrawn(page, "compose", "Photo 2 of 2, no description yet");
  await expect(page.getByText(text("compose.altMissing", { photos: 2 }))).toBeVisible();
  await shoot(page, "composer with two photos");
  await walkScreen(page, "composer with two photos");
  await expectAccessible(page, "composer with two photos");
  await expectNoHorizontalOverflow(page, "composer with two photos");

  await page.getByLabel("Description of Photo 1 of 2", { exact: true }).fill(ALT_CAMERA);
  await page.getByLabel("Description of Photo 2 of 2", { exact: true }).fill(ALT_RIDGE);
  await page.getByTestId("compose-text").fill("Two views, and no place in them.");
  await expect(page.getByRole("img", { name: `Photo 1 of 2: ${ALT_CAMERA}` })).toBeVisible();
  // Nothing left the device yet.
  expect(sent).toEqual([]);

  await postButton(page).click();
  const timeline = page.getByTestId("own-timeline");
  await expect(timeline.getByText("Two views, and no place in them.")).toBeVisible({
    timeout: 30_000,
  });
  await expectDrawn(page, "own-timeline", ALT_CAMERA);
  await shoot(page, "profile with the photo post");

  // The provider got two copies the composer wrote, neither of them a
  // picked file.
  expect(sent).toHaveLength(2);
  for (const body of sent) {
    expectBrowserCopy(body);
    expect(body.includes(EXIF)).toBe(false);
    expect(body.equals(CAMERA.buffer)).toBe(false);
    expect(body.equals(RIDGE.buffer)).toBe(false);
  }

  await openApp(follower.page);
  await openFeed(follower.page);
  await expect(
    follower.page.getByTestId("home-feed").getByText("Two views, and no place in them."),
  ).toBeVisible({ timeout: 20_000 });
  await expectDrawn(follower.page, "home-feed", ALT_CAMERA);
  await shoot(follower.page, "follower's feed with the photo post");
});

/**
 * Asserts that `body` holds only what Chromium's encoder writes at
 * `PUBLISH_QUALITY`: the segments of `COPY_MARKERS`, a JFIF header, the
 * browser's sRGB profile and no other, the IJG tables of quality 90, and
 * four whole Huffman tables.
 */
function expectBrowserCopy(body: Buffer): void {
  const found = segments(body);
  expect(found.map(({ marker }) => marker).filter((marker) => !COPY_MARKERS.has(marker))).toEqual(
    [],
  );
  const of = (marker: number) => found.filter((segment) => segment.marker === marker);
  expect(of(0xe0).map(({ payload }) => payload)).toEqual([CHROMIUM_JFIF]);
  expect(of(0xe2).map(({ payload }) => iccProfile(payload))).toEqual([CHROMIUM_SRGB]);
  // Baseline, 8 bits per sample, three components (Y, Cb, Cr).
  expect(of(0xc0).map(({ payload }) => [payload.readUInt8(0), payload.readUInt8(5)])).toEqual([
    [8, 3],
  ]);
  expect(of(0xda)).toHaveLength(1);
  // Quality 0.9 is IJG quality 90: the luminance table starts 3, 2, 2, 3.
  expect(Buffer.concat(of(0xdb).map(({ payload }) => payload))).toEqual(
    Buffer.concat(ijgTables(90)),
  );
  // The four Huffman tables of a baseline YCbCr scan, each written once
  // and with no byte after it.
  expect(
    of(0xc4)
      .flatMap(({ payload }) => huffmanTables(payload))
      .sort((a, b) => a - b),
  ).toEqual([0x00, 0x01, 0x10, 0x11]);
}

/** The colour nearest to `rgb` among the quadrants' colours, white and black. */
function nearest(rgb: readonly number[]): Colour | "black" {
  const named: [Colour | "black", readonly number[]][] = [
    ["red", RGB.red],
    ["green", RGB.green],
    ["blue", RGB.blue],
    ["yellow", RGB.yellow],
    ["white", RGB.white],
    ["black", [0, 0, 0]],
  ];
  let best: Colour | "black" = "black";
  let distance = Number.POSITIVE_INFINITY;
  for (const [name, value] of named) {
    const d = value.reduce((sum, channel, index) => sum + (channel - (rgb[index] ?? 0)) ** 2, 0);
    if (d < distance) {
      best = name;
      distance = d;
    }
  }
  return best;
}

/**
 * The size of the JPEG `body` as Chromium decodes it, and the colours at
 * the middle of its quadrants: top left, top right, bottom left, bottom
 * right.
 */
async function quadrantsOf(
  page: Page,
  body: Buffer,
): Promise<{ width: number; height: number; colours: (Colour | "black")[] }> {
  const read = await page.evaluate(async (base64) => {
    const bytes = Uint8Array.from(atob(base64), (char) => char.charCodeAt(0));
    const bitmap = await createImageBitmap(new Blob([bytes], { type: "image/jpeg" }));
    const canvas = document.createElement("canvas");
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    const context = canvas.getContext("2d");
    if (context === null) throw new Error("no canvas");
    context.drawImage(bitmap, 0, 0);
    const at = (x: number, y: number) => [
      ...context
        .getImageData(Math.floor(bitmap.width * x), Math.floor(bitmap.height * y), 1, 1)
        .data.subarray(0, 3),
    ];
    return {
      width: bitmap.width,
      height: bitmap.height,
      rgb: [at(0.25, 0.25), at(0.75, 0.25), at(0.25, 0.75), at(0.75, 0.75)],
    };
  }, body.toString("base64"));
  return { width: read.width, height: read.height, colours: read.rgb.map(nearest) };
}

test("each copy holds only what the browser's encoder writes: upright, white where the file was transparent, nothing of a camera's metadata", async ({
  page,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  const sent = uploads(page);
  const thumbnail = thumbnailOf(scene(64, 48, 5));
  const pixels = decodePng(scene(640, 480, 4));
  if (pixels === null) throw new Error("the scene did not decode");
  const camera = cameraFile(pixels, thumbnail);
  const orientations = [2, 3, 4, 5, 6, 7, 8];
  await pick(page, [
    ...orientations.map((orientation) => ({
      name: `turned-${orientation}.jpg`,
      mimeType: "image/jpeg",
      buffer: quadrants(orientation),
    })),
    { name: "half-clear.png", mimeType: "image/png", buffer: halfTransparent() },
    { name: "DSC_0001.jpg", mimeType: "image/jpeg", buffer: camera },
  ]);
  await expect(page.getByRole("img", { name: /^Photo \d of 9, no description yet$/ })).toHaveCount(
    9,
    {
      timeout: 20_000,
    },
  );
  await expect(page.getByTestId("compose-refused")).toHaveCount(0);
  await page.getByTestId("compose-text").fill("Nine copies, read back.");
  await expect(postButton(page)).toBeEnabled({ timeout: 20_000 });
  await postButton(page).click();
  await expect(page.getByTestId("own-timeline").getByText("Nine copies, read back.")).toBeVisible({
    timeout: 30_000,
  });

  // The core uploads the copies in the post's order.
  expect(sent).toHaveLength(9);
  for (const body of sent) expectBrowserCopy(body);
  for (const [index, orientation] of orientations.entries()) {
    const body = sent[index] ?? Buffer.alloc(0);
    expect({ orientation, ...(await quadrantsOf(page, body)) }).toEqual({
      orientation,
      width: 256,
      height: 256,
      colours: UPRIGHT[orientation],
    });
  }
  expect((await quadrantsOf(page, sent[7] ?? Buffer.alloc(0))).colours).toEqual([
    "blue",
    "white",
    "blue",
    "white",
  ]);
  const copy = sent[8] ?? Buffer.alloc(0);
  for (const value of Object.values(CAMERA_STRINGS)) {
    expect({ value, picked: camera.includes(Buffer.from(value)) }).toEqual({ value, picked: true });
    expect({ value, found: copy.includes(Buffer.from(value)) }).toEqual({ value, found: false });
  }
  expect(camera.includes(thumbnail)).toBe(true);
  expect(copy.includes(thumbnail)).toBe(false);
  expect(copy.includes(EXIF)).toBe(false);
});

test("a file the composer does not take is named with the reason, and nothing is sent", async ({
  page,
  shoot,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  const hub = recordHubRequests(page);
  const sent = uploads(page);
  await pick(page, [
    { name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("A shopping list") },
    { name: "loop.gif", mimeType: "image/gif", buffer: Buffer.from("GIF89a\x01\x00\x01\x00") },
    {
      name: "drawing.svg",
      mimeType: "image/svg+xml",
      buffer: Buffer.from('<svg xmlns="http://www.w3.org/2000/svg"><script>1</script></svg>'),
    },
  ]);
  const refused = page.getByTestId("compose-refused");
  await expect(
    refused.getByText(text("compose.refused.notImage", { name: "notes.txt" })),
  ).toBeVisible();
  await expect(
    refused.getByText(text("compose.refused.format", { name: "loop.gif", format: "GIF" })),
  ).toBeVisible();
  await expect(
    refused.getByText(text("compose.refused.format", { name: "drawing.svg", format: "SVG" })),
  ).toBeVisible();
  await expect(page.getByRole("img", { name: /^Photo 1 of/ })).toHaveCount(0);
  await expect(postButton(page)).toBeDisabled();
  await shoot(page, "composer with refused files");
  await walkScreen(page, "composer with refused files");
  await expectAccessible(page, "composer with refused files");
  expect(sent).toEqual([]);
  expect(hub).toEqual([]);
});

test("a sign-out while a photo is still uploading gives the post up first, and registers nothing", async ({
  page,
  shoot,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  await pick(page, [RIDGE]);
  await expectDrawn(page, "compose", "Photo 1 of 1, no description yet");

  // The provider takes the upload and never answers.
  const held: Route[] = [];
  let arrived = () => {};
  const uploading = new Promise<void>((resolve) => {
    arrived = resolve;
  });
  const isUpload = (url: URL) => url.pathname.endsWith("/v1/uploads");
  await page.route(isUpload, async (route) => {
    if (route.request().method() !== "POST") {
      await route.fallback();
      return;
    }
    held.push(route);
    arrived();
  });
  const hub = recordHubRequests(page);
  try {
    await postButton(page).click();
    await uploading;
    await expect(postButton(page, "compose.posting")).toBeDisabled();

    await openProfile(page);
    await openAccount(page);
    await page.getByRole("button", { name: text("account.signOut") }).click();
    await expect(page.getByText(text("account.confirmUnsent"))).toBeVisible();
    await shoot(page, "sign-out question with a post on its way");
    await page
      .getByTestId("confirm")
      .getByRole("button", { name: text("account.signOut") })
      .click();
    await expect(page.getByTestId("signed-out")).toBeVisible({ timeout: 20_000 });
    await shoot(page, "signed out after giving the post up");

    // The post never got as far as a manifest or a publication, and the
    // sign-out reached the hub.
    const writes = hub
      .filter(({ method }) => method !== "GET")
      .map(({ method, path }) => `${method} ${path}`);
    expect(writes.filter((line) => /manifests|\/posts\//.test(line))).toEqual([]);
    expect(writes.at(-1)).toMatch(/^POST \/identity\/accounts\/[0-9a-f]{32}\/sign-outs$/);
  } finally {
    await page.unroute(isUpload);
    await Promise.all(held.map((route) => route.abort("connectionreset").catch(() => {})));
  }
});

/** Records the type of each dialog `page` opens, and dismisses it, so the page stays. */
function dialogs(page: Page): string[] {
  const seen: string[] = [];
  page.on("dialog", (dialog) => {
    seen.push(dialog.type());
    void dialog.dismiss();
  });
  return seen;
}

test("closing the tab after Stop, with the photos' manifest registered and the photo removed, asks first", async ({
  page,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  await pick(page, [RIDGE]);
  await expectDrawn(page, "compose", "Photo 1 of 1, no description yet");

  // The hub registers the manifest, and its answer never reaches the page.
  let registered = 0;
  const isManifest = (url: URL) => /\/media\/manifests\/[0-9a-f]+$/.test(url.pathname);
  await page.route(isManifest, async (route) => {
    if (route.request().method() !== "PUT") {
      await route.fallback();
      return;
    }
    const answer = await route.fetch();
    if (answer.ok()) registered += 1;
    await route.abort("connectionreset");
  });
  try {
    await postButton(page).click();
    await expect(page.getByText(text("compose.wait.network"))).toBeVisible({ timeout: 20_000 });
    expect(registered).toBe(1);
    await page.getByRole("button", { name: text("compose.stop"), exact: true }).click();
    await expect(postButton(page)).toBeEnabled();
    // With the photo gone, only the pending post can raise the question.
    await page.getByRole("button", { name: /^Remove/ }).click();
    await expect(page.getByRole("button", { name: /^Remove/ })).toHaveCount(0);

    const asked = dialogs(page);
    await page.close({ runBeforeUnload: true });
    await expect.poll(() => asked).toEqual(["beforeunload"]);
    expect(page.isClosed()).toBe(false);
  } finally {
    // Without the question the page is gone, and the assertion above says so.
    if (!page.isClosed()) await page.unroute(isManifest);
  }
});

test("closing the tab asks first while the draft holds a photo, and not for text alone", async ({
  page,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  await pick(page, [RIDGE]);
  await expectDrawn(page, "compose", "Photo 1 of 1, no description yet");
  const asked = dialogs(page);
  await page.close({ runBeforeUnload: true });
  await expect.poll(() => asked).toEqual(["beforeunload"]);
  expect(page.isClosed()).toBe(false);

  await page.getByRole("button", { name: /^Remove/ }).click();
  await page.getByTestId("compose-text").fill("Quick to write again.");
  const closed = page.waitForEvent("close");
  await page.close({ runBeforeUnload: true });
  await closed;
  expect(asked).toEqual(["beforeunload"]);
});

test("the frame choices work by keyboard, and each photo's buttons name their photo", async ({
  page,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  await pick(page, [RIDGE, CAMERA]);
  await expectDrawn(page, "compose", "Photo 2 of 2, no description yet");
  const focusedName = () =>
    page.evaluate(() => document.activeElement?.getAttribute("aria-label") ?? null);

  // Each button keeps its visible words, and its name says which photo.
  const second = page.getByTestId("compose-photo-2");
  for (const [label, name] of [
    ["Frame", "Frame of photo 2"],
    ["Move earlier", "Move earlier, photo 2"],
    ["Remove", "Remove photo 2"],
  ] as const) {
    await expect(second.getByRole("button", { name, exact: true })).toHaveText(label);
  }

  const frame = page.getByRole("button", { name: "Frame of photo 1", exact: true });
  await frame.focus();
  await page.keyboard.press("Enter");
  const frames = page.getByTestId("compose-frames-1");
  // RIDGE is 4:5: the chosen frame is a state, not a word of the name.
  await expect(frames.getByRole("button", { name: "4:5", exact: true })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await expect(frames.getByRole("button", { name: "1:1", exact: true })).toHaveAttribute(
    "aria-pressed",
    "false",
  );
  await frames.getByRole("button", { name: "1:1", exact: true }).focus();
  await page.keyboard.press("Enter");
  await expect(frames).toHaveCount(0);
  await expect.poll(focusedName).toBe("Frame of photo 1");

  await expectDrawn(page, "compose", "Photo 1 of 2, no description yet");
  await page.keyboard.press("Enter");
  await expect(frames.getByRole("button", { name: "1:1", exact: true })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await frames.getByRole("button", { name: "16:9", exact: true }).focus();
  await page.keyboard.press("Escape");
  await expect(frames).toHaveCount(0);
  await expect.poll(focusedName).toBe("Frame of photo 1");

  // Escape closes them also with focus still on "Frame".
  await page.keyboard.press("Enter");
  await expect(frame).toHaveAttribute("aria-expanded", "true");
  await page.keyboard.press("Escape");
  await expect(frames).toHaveCount(0);
  await expect(frame).toHaveAttribute("aria-expanded", "false");
  await expect.poll(focusedName).toBe("Frame of photo 1");

  // "Post" closes open choices, so "Stop" brings the controls back with
  // them closed, and "Frame" opens them again.
  await page.keyboard.press("Enter");
  await expect(frames).toBeVisible();
  const isGrant = (url: URL) => url.pathname.endsWith("/media/grants");
  await page.route(isGrant, (route) => route.abort("connectionreset"));
  try {
    await postButton(page).click();
    await expect(page.getByText(text("compose.wait.network"))).toBeVisible({ timeout: 20_000 });
    await page.getByRole("button", { name: text("compose.stop"), exact: true }).click();
  } finally {
    await page.unroute(isGrant);
  }
  await expect(frame).toHaveAttribute("aria-expanded", "false");
  await expect(frames).toHaveCount(0);
  await frame.focus();
  await page.keyboard.press("Enter");
  await expect(frame).toHaveAttribute("aria-expanded", "true");
  await expect(frames).toBeVisible();
});

test("picking by keyboard keeps focus on Add photos, and a pick that fills the post moves it to the first new description", async ({
  page,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  const add = page.getByTestId("compose-add-photos");
  const pickByKey = async (
    files: readonly { name: string; mimeType: string; buffer: Buffer }[],
  ) => {
    const chooser = page.waitForEvent("filechooser");
    await add.focus();
    await page.keyboard.press("Enter");
    await (await chooser).setFiles([...files]);
  };

  await pickByKey([RIDGE]);
  await expectDrawn(page, "compose", "Photo 1 of 1, no description yet");
  await expect(add).toHaveText(text("compose.addMorePhotos"));
  await expect(add).toBeFocused();

  // A pick of refused files only.
  await pickByKey([
    { name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("A shopping list") },
  ]);
  await expect(
    page
      .getByTestId("compose-refused")
      .getByText(text("compose.refused.notImage", { name: "notes.txt" })),
  ).toBeVisible();
  await expect(add).toBeFocused();

  // Thirty more fill the post: "Add more photos" turns off, and focus goes
  // to the description of the first photo this pick added.
  await pickByKey(views(30));
  await expect(add).toBeDisabled();
  await expect(page.getByLabel("Description of Photo 2 of 31", { exact: true })).toBeFocused();
});

test("a refused file whose description held focus hands it on to the next photo of its pick", async ({
  page,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  const add = page.getByTestId("compose-add-photos");
  const chooser = page.waitForEvent("filechooser");
  await add.focus();
  await page.keyboard.press("Enter");
  // Thirty-one files fill the post, so focus goes to the first one's
  // description; then its copy is refused, and the card goes.
  await (await chooser).setFiles([
    { name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("A shopping list") },
    ...views(30),
  ]);
  await expect(
    page
      .getByTestId("compose-refused")
      .getByText(text("compose.refused.notImage", { name: "notes.txt" })),
  ).toBeVisible();
  const first = page.getByLabel("Description of Photo 1 of 30", { exact: true });
  await expect(first).toBeFocused();
  await expectDrawn(page, "compose", "Photo 30 of 30, no description yet");
  await expect(first).toBeFocused();
  await expect(add).toBeEnabled();

  // The last file of a pick has no next photo: a broken JPEG that fills the
  // post takes focus to its description, and its refusal on to "Add more
  // photos", on again.
  const more = page.waitForEvent("filechooser");
  await add.focus();
  await page.keyboard.press("Enter");
  await (await more).setFiles([BROKEN]);
  await expect(
    page
      .getByTestId("compose-refused")
      .getByText(text("compose.refused.undecodable", { name: BROKEN.name })),
  ).toBeVisible({ timeout: 20_000 });
  await expect(add).toBeFocused();
  await expect(add).toBeEnabled();
  await expect(add).toHaveText(text("compose.addMorePhotos"));
});

test("a click into the description of a photo that is then refused counts as focus from the keyboard, and hands focus to Add more photos", async ({
  page,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  // Large files first, so the broken one's copy comes last, after the click.
  const large = [0, 1, 2, 3].map((i) => ({
    name: `large-${i + 1}.png`,
    mimeType: "image/png",
    buffer: Buffer.from(scene(3000, 2000, i)),
  }));
  await pick(page, [...large, BROKEN]);
  const description = page.getByLabel("Description of Photo 5 of 5", { exact: true });
  await description.click();
  await expect(description).toBeFocused();
  await expect(
    page
      .getByTestId("compose-refused")
      .getByText(text("compose.refused.undecodable", { name: BROKEN.name })),
  ).toBeVisible({ timeout: 30_000 });
  await expect(page.getByTestId("compose-add-photos")).toBeFocused();
});

test("a photo of an earlier pick refused after a new frame hands focus to Add more photos", async ({
  page,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  // One plain colour: cropped to 4:3, the wide file's copy is the other's.
  await pick(page, [plain("wide.jpg", 800, 480)]);
  await expectDrawn(page, "compose", "Photo 1 of 1, no description yet");
  await pick(page, [plain("standard.jpg", 640, 480)]);
  await expectDrawn(page, "compose", "Photo 2 of 2, no description yet");

  await page.getByRole("button", { name: "Frame of photo 1", exact: true }).focus();
  await page.keyboard.press("Enter");
  await page
    .getByTestId("compose-frames-1")
    .getByRole("button", { name: "4:3", exact: true })
    .focus();
  await page.keyboard.press("Enter");
  await expect(
    page
      .getByTestId("compose-refused")
      .getByText(text("compose.refused.duplicate", { name: "wide.jpg" })),
  ).toBeVisible({ timeout: 20_000 });
  await expect(page.getByTestId("compose-add-photos")).toBeFocused();
});

test("a run that starts by itself leaves focus on Stop, takes it from Try now to the status and back, and a published post keeps it on the status", async ({
  page,
}) => {
  await page.clock.install();
  await signedInAccount(page);
  await openComposer(page);
  await pick(page, [RIDGE]);
  await expectDrawn(page, "compose", "Photo 1 of 1, no description yet");
  const status = page.getByTestId("compose-status");
  const stop = page.getByRole("button", { name: text("compose.stop"), exact: true });
  const tryNow = page.getByRole("button", { name: text("compose.tryNow"), exact: true });
  // From here the page's clock moves only by `runFor`, a second ahead of
  // the page's own time, which the hub checks each signature against.
  // check-allow(test-clock): the hub checks signatures against the system clock.
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 1_000));

  // No grant comes back: each run pauses before anything is uploaded. While
  // `holding`, a run's grant request waits until the test lets it fail.
  let holding = false;
  let held: Route | null = null;
  let arrived = () => {};
  const isGrant = (url: URL) => url.pathname.endsWith("/media/grants");
  await page.route(isGrant, async (route) => {
    if (!holding) {
      await route.abort("connectionreset");
      return;
    }
    held = route;
    arrived();
  });
  /** Runs the clock by `millis`, and waits until the run it starts asks for a grant. */
  const runUntilHeld = async (millis: number) => {
    holding = true;
    const asked = new Promise<void>((resolve) => {
      arrived = resolve;
    });
    await page.clock.runFor(millis);
    await asked;
  };
  const failHeld = async () => {
    holding = false;
    await held?.abort("connectionreset");
    held = null;
  };

  await postButton(page).focus();
  await page.keyboard.press("Enter");
  await expect(tryNow).toBeVisible({ timeout: 20_000 });
  await expect(status).toBeFocused();

  // "Stop", reached by Tab, is there while the store's own run goes and
  // when it pauses: focus stays on it.
  await page.keyboard.press("Tab");
  await expect(stop).toBeFocused();
  await runUntilHeld(5_000);
  await expect(tryNow).toHaveCount(0);
  await expect(stop).toBeFocused();
  await failHeld();
  await expect(tryNow).toBeVisible({ timeout: 20_000 });
  await expect(stop).toBeFocused();

  // "Try now", reached by Tab, gives way to "Posting…" when the next run
  // starts, ten seconds on, and comes back when the run pauses.
  await page.keyboard.press("Tab");
  await expect(tryNow).toBeFocused();
  await runUntilHeld(10_000);
  await expect(status).toBeFocused();
  await failHeld();
  await expect(tryNow).toBeFocused({ timeout: 20_000 });

  // The next run, twenty seconds on, publishes: focus stays on the status,
  // which says so, and the person stays here.
  await page.unroute(isGrant);
  await page.clock.runFor(20_000);
  await page.clock.resume();
  await expect(page.getByTestId("compose").getByText(text("compose.published"))).toBeVisible({
    timeout: 20_000,
  });
  await expect(postButton(page)).toBeDisabled();
  await expect(status).toBeFocused();
});

test("a run that starts by itself while focus is outside the page moves no focus", async ({
  page,
}) => {
  await page.clock.install();
  await signedInAccount(page);
  await openComposer(page);
  await pick(page, [RIDGE]);
  await expectDrawn(page, "compose", "Photo 1 of 1, no description yet");
  const tryNow = page.getByRole("button", { name: text("compose.tryNow"), exact: true });
  // check-allow(test-clock): the hub checks signatures against the system clock.
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 1_000));
  // No grant comes back; the second run's request waits until the test
  // lets it fail.
  const held: Route[] = [];
  let arrived = () => {};
  const second = new Promise<void>((resolve) => {
    arrived = resolve;
  });
  let holding = false;
  const isGrant = (url: URL) => url.pathname.endsWith("/media/grants");
  await page.route(isGrant, async (route) => {
    if (holding && held.length === 0) {
      held.push(route);
      arrived();
      return;
    }
    await route.abort("connectionreset");
  });
  await postButton(page).focus();
  await page.keyboard.press("Enter");
  await expect(tryNow).toBeVisible({ timeout: 20_000 });
  await tryNow.focus();
  // Tab past the last control takes focus out of the page.
  for (let stop = 0; stop < 40; stop += 1) {
    await page.keyboard.press("Tab");
    if (!(await page.evaluate(() => document.hasFocus()))) break;
  }
  expect(await page.evaluate(() => document.hasFocus())).toBe(false);
  // Counts every focus() call from here on, in an attribute of the page.
  await page.evaluate(() => {
    const root = document.documentElement;
    root.dataset["focusCalls"] = "0";
    const focus = HTMLElement.prototype.focus;
    HTMLElement.prototype.focus = function (this: HTMLElement, options?: FocusOptions) {
      root.dataset["focusCalls"] = String(Number(root.dataset["focusCalls"]) + 1);
      focus.call(this, options);
    };
  });

  // The store's own run starts, five seconds on, and pauses again.
  holding = true;
  await page.clock.runFor(5_000);
  await second;
  await expect(tryNow).toHaveCount(0);
  await Promise.all(held.map((route) => route.abort("connectionreset")));
  await expect(tryNow).toBeVisible({ timeout: 20_000 });
  expect(await page.evaluate(() => document.documentElement.dataset["focusCalls"])).toBe("0");
  await page.unroute(isGrant);
  await page.clock.resume();
});

test("by keyboard alone, focus never falls to the page on the roads of a text post and a photo post", async ({
  page,
}) => {
  await page.clock.install();
  await signedInAccount(page);
  await openComposer(page);
  const notOnPage = () =>
    page.evaluate(
      () => document.activeElement !== null && document.activeElement !== document.body,
    );
  const step = (what: string) =>
    expect.poll(notOnPage, `focus fell to the page: ${what}`).toBe(true);
  const add = page.getByTestId("compose-add-photos");
  const frame = page.getByRole("button", { name: "Frame of photo 1", exact: true });
  const change = page.getByRole("button", { name: text("compose.changeLanguage"), exact: true });
  const stop = page.getByRole("button", { name: text("compose.stop"), exact: true });
  const tryNow = page.getByRole("button", { name: text("compose.tryNow"), exact: true });
  const paused = page.getByText(text("compose.wait.network"));
  const field = page.getByTestId("compose-text");
  const status = page.getByTestId("compose-status");

  // A text post, delivered with its answer lost, and found published by
  // "Edit the post".
  await field.focus();
  await page.keyboard.type("A walk by keyboard.");
  await step("text");
  await change.focus();
  await page.keyboard.press("Enter");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await step("text's language");
  // check-allow(test-clock): the hub checks signatures against the system clock.
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 1_000));
  const lost = await loseAnswers(page, true);
  await postButton(page).focus();
  await page.keyboard.press("Enter");
  await step("text post sent");
  await expect(tryNow).toBeVisible({ timeout: 20_000 });
  await step("text post paused");
  await expect(status).toBeFocused();
  await lost.stop();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: text("compose.edit"), exact: true })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("compose").getByText(text("compose.published"))).toBeVisible({
    timeout: 20_000,
  });
  await step("text post found published");
  await expect(status).toBeFocused();
  await page.clock.resume();

  // A photo post.
  const chooser = page.waitForEvent("filechooser");
  await add.focus();
  await page.keyboard.press("Enter");
  await (await chooser).setFiles([RIDGE, CAMERA]);
  await expectDrawn(page, "compose", "Photo 2 of 2, no description yet");
  await step("pick");
  await expect(add).toBeFocused();

  await page.getByLabel("Description of Photo 1 of 2", { exact: true }).focus();
  await page.keyboard.type(ALT_RIDGE);
  await step("description");
  await frame.focus();
  await page.keyboard.press("Enter");
  await page
    .getByTestId("compose-frames-1")
    .getByRole("button", { name: "1:1", exact: true })
    .focus();
  await page.keyboard.press("Enter");
  await step("frame");
  await expect(frame).toBeFocused();

  await change.focus();
  await page.keyboard.press("Enter");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await step("language");
  await expect(change).toBeFocused();
  await expectDrawn(page, "compose", `Photo 1 of 2: ${ALT_RIDGE}`);

  // check-allow(test-clock): the hub checks signatures against the system clock.
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 1_000));
  const isGrant = (url: URL) => url.pathname.endsWith("/media/grants");
  await page.route(isGrant, (route) => route.abort("connectionreset"));
  await postButton(page).focus();
  await page.keyboard.press("Enter");
  await step("post");
  await expect(paused).toBeVisible({ timeout: 20_000 });
  await step("pause");
  await expect(status).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(stop).toBeFocused();
  await page.keyboard.press("Enter");
  await step("stop");
  await expect(field).toBeFocused();
  await postButton(page).focus();
  await page.keyboard.press("Enter");
  await expect(paused).toBeVisible({ timeout: 20_000 });
  await page.keyboard.press("Tab");
  await page.keyboard.press("Tab");
  await expect(tryNow).toBeFocused();
  await page.keyboard.press("Enter");
  await step("try now");
  await expect(paused).toBeVisible({ timeout: 20_000 });
  await step("second pause");
  await expect(tryNow).toBeFocused();

  // The grants come back and the post is signed during the run: "Stop"
  // leaves, and no control of the bar is on until the publication answers.
  await page.unroute(isGrant);
  // The publication is held, then never reaches the hub, also when sent again.
  await loseAnswers(page, false);
  const held = await holdPublications(page);
  await page.keyboard.press("Enter");
  await held.sent;
  await step("signed run");
  await expect(status).toBeFocused();
  await held.release("drop");
  await expect(tryNow).toBeFocused({ timeout: 20_000 });
  await step("signed post paused");
  await page.clock.resume();
});

test("a control of the action bar pressed by keyboard hands focus to no other control, so a second Enter does nothing, and a click moves none", async ({
  page,
  shoot,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  await pick(page, [RIDGE]);
  await expectDrawn(page, "compose", "Photo 1 of 1, no description yet");
  const status = page.getByTestId("compose-status");
  const stop = page.getByRole("button", { name: text("compose.stop"), exact: true });
  const tryNow = page.getByRole("button", { name: text("compose.tryNow"), exact: true });
  const paused = page.getByText(text("compose.wait.network"));

  // No grant comes back: each run pauses before anything is uploaded.
  const isGrant = (url: URL) => url.pathname.endsWith("/media/grants");
  await page.route(isGrant, (route) => route.abort("connectionreset"));
  try {
    // "Post", Enter twice: focus is on the status, "Stop" is the next Tab
    // stop, and the second Enter stops nothing.
    await postButton(page).focus();
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
    await expect(status).toBeFocused();
    await expect(paused).toBeVisible({ timeout: 20_000 });
    await expect(postButton(page)).toHaveCount(0);
    await expect(status).toBeFocused();
    await shoot(page, "composer paused with focus on the status");
    await expect(status).toBeFocused();
    await page.keyboard.press("Tab");
    await expect(stop).toBeFocused();

    // "Stop": the draft opens again, and nothing blocks it: the text field.
    await page.keyboard.press("Enter");
    await expect(postButton(page)).toBeEnabled();
    await expect(page.getByTestId("compose-text")).toBeFocused();

    // "Try now", Enter twice: the status while the run goes, then "Try now"
    // again; the second Enter stopped nothing.
    await postButton(page).focus();
    await page.keyboard.press("Enter");
    await expect(tryNow).toBeVisible({ timeout: 20_000 });
    await tryNow.focus();
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
    await expect(tryNow).toBeFocused({ timeout: 20_000 });
    await expect(paused).toBeVisible();
    await expect(postButton(page)).toHaveCount(0);

    // By pointer, the bar moves no focus.
    await stop.click();
    await expect(postButton(page)).toBeVisible();
    await postButton(page).click();
    await expect(tryNow).toBeVisible({ timeout: 20_000 });
    expect(await page.evaluate(() => document.activeElement === document.body)).toBe(true);
    await stop.click();
    await expect(postButton(page)).toBeVisible();
  } finally {
    await page.unroute(isGrant);
  }
});

/** A file with a JPEG's first bytes and nothing a decoder can read after them. */
const BROKEN = {
  name: "broken.jpg",
  mimeType: "image/jpeg",
  buffer: Buffer.concat([Buffer.from([0xff, 0xd8, 0xff, 0xe0]), Buffer.alloc(400, 0x5a)]),
};

/** A JPEG of `width` by `height` in one plain colour. */
function plain(
  name: string,
  width: number,
  height: number,
): { name: string; mimeType: string; buffer: Buffer } {
  const rgb = new Uint8Array(width * height * 3);
  for (let at = 0; at < rgb.length; at += 3) rgb.set([120, 140, 160], at);
  return { name, mimeType: "image/jpeg", buffer: Buffer.from(encodeJpeg({ width, height, rgb })) };
}

/** `count` different photos of several shapes, drawn in code. */
function views(count: number): { name: string; mimeType: string; buffer: Buffer }[] {
  const shapes = [
    [640, 480],
    [480, 600],
    [600, 600],
    [360, 640],
    [640, 360],
  ] as const;
  return Array.from({ length: count }, (_, i) => {
    const [width, height] = shapes[i % shapes.length] ?? [640, 480];
    return {
      name: `view-${i + 1}.png`,
      mimeType: "image/png",
      buffer: Buffer.from(scene(width, height, i)),
    };
  });
}

test("the text comes first, and the reason for a pause stays in view above the buttons @desktop", async ({
  page,
  shoot,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  await pick(page, views(3));
  await expectDrawn(page, "compose", "Photo 3 of 3, no description yet");
  await page.getByTestId("compose-text").fill("Three views from the ridge.");

  // No grant comes back: the run pauses before anything is uploaded.
  const isGrant = (url: URL) => url.pathname.endsWith("/media/grants");
  await page.route(isGrant, (route) => route.abort("connectionreset"));
  try {
    await postButton(page).click();
    const reason = page.getByText(text("compose.wait.network"));
    await expect(reason).toBeVisible({ timeout: 20_000 });
    // Where the person looks: in view, right above the buttons.
    await expect(reason).toBeInViewport();
    await expect(page.getByText(/^The app tries again at /)).toBeInViewport();
    const stop = page.getByRole("button", { name: text("compose.stop"), exact: true });
    await expect(stop).toBeInViewport();
    const [reasonBox, stopBox] = [await reason.boundingBox(), await stop.boundingBox()];
    expect((reasonBox?.y ?? 0) < (stopBox?.y ?? 0)).toBe(true);
    await shoot(page, "paused with three photos");
    await stop.click();
  } finally {
    await page.unroute(isGrant);
  }

  // Ten photos: the text field is still the first thing under the heading.
  await pick(page, views(10).slice(3));
  await expectDrawn(page, "compose", "Photo 10 of 10, no description yet");
  const field = page.getByTestId("compose-text");
  const firstPhoto = page.getByTestId("compose-photo-1");
  const [fieldBox, photoBox] = [await field.boundingBox(), await firstPhoto.boundingBox()];
  expect((fieldBox?.y ?? 1) < (photoBox?.y ?? 0)).toBe(true);
  await page.getByRole("heading", { name: text("compose.title") }).scrollIntoViewIfNeeded();
  await expect(field).toBeInViewport();
  await expect(postButton(page)).toBeInViewport();
  await shoot(page, "composer with ten photos");
  await expectAccessible(page, "composer with ten photos");
  await expectNoHorizontalOverflow(page, "composer with ten photos");
});

test.describe("in German", () => {
  test.use({ locale: "de-DE" });

  test("the composer with photos, a pause and the sign-out question read in German and fit 360 wide", async ({
    page,
    shoot,
  }) => {
    const de: Locale = "de";
    await openApp(page);
    await createAccount(page, de);
    await confirmRecovery(page, de);
    await chooseProfile(page, newProfile(), de);
    await openTab(page, "tabs.create", de);
    await pick(page, views(3));
    for (const place of [1, 2, 3]) {
      const position = text("compose.photo.position", { place, photos: 3 }, de);
      await expectDrawn(page, "compose", text("compose.photo.labelNoAlt", { position }, de));
    }
    await page.getByTestId("compose-text").fill("Drei Ansichten vom Grat.");
    await page
      .getByRole("heading", { name: text("compose.title", undefined, de) })
      .scrollIntoViewIfNeeded();
    await expectNoHorizontalOverflow(page, "composer with photos in German");
    await shoot(page, "composer with photos in German");

    const isGrant = (url: URL) => url.pathname.endsWith("/media/grants");
    await page.route(isGrant, (route) => route.abort("connectionreset"));
    try {
      await page
        .getByTestId("compose")
        .getByRole("button", { name: text("compose.post", undefined, de), exact: true })
        .click();
      await expect(page.getByText(text("compose.wait.network", undefined, de))).toBeInViewport({
        timeout: 20_000,
      });
      await expectNoHorizontalOverflow(page, "paused in German");
      await shoot(page, "paused in German");

      await openProfile(page, de);
      await page.getByRole("button", { name: text("ownProfile.account", undefined, de) }).click();
      await page.getByRole("button", { name: text("account.signOut", undefined, de) }).click();
      await expect(page.getByText(text("account.confirmUnsent", undefined, de))).toBeVisible();
      await expectNoHorizontalOverflow(page, "sign-out question in German");
      await shoot(page, "sign-out question in German");
    } finally {
      await page.unroute(isGrant);
    }
  });
});
