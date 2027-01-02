// A video and a sound from the composer, in Chromium with its own decoder
// and disk, against a build that offers them. The content policy of the
// server holds for the worker that writes the copy. The hosted provider
// answers on the hub's own origin, so the app calls the hub there too.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { png } from "@whitespace/crypto/test-png";
import { expect, type Guard, test } from "../fixtures";
import { appDir } from "../harness/paths";
import { openComposer, openTab, postButton, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

test.use({ recordings: true, hubOrigin: "other" });

const fixture = (name: string) => join(appDir, "../../crates/ws-video/tests/fixtures", name);
const UPLOADS = "**/v1/uploads";

/** The video whose edit list starts a third of a second later, as after a trim without a new encoding. */
function trimmed() {
  const buffer = readFileSync(fixture("good.mp4"));
  // Into `elst`: its type, version and flags, count and duration come first.
  const start = buffer.indexOf("elst") + 16;
  buffer.writeUInt32BE(buffer.readUInt32BE(start) + 5120, start);
  return { name: "trimmed.mp4", mimeType: "video/mp4", buffer };
}

async function pick(page: Page, name: string): Promise<void> {
  const chooser = page.waitForEvent("filechooser");
  await page.getByTestId("compose-add-recording").press("Enter");
  await (await chooser).setFiles(name === "trimmed.mp4" ? trimmed() : fixture(name));
}

/** The uploads the page sent to the provider. */
function uploads(page: Page): string[] {
  const sent: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && request.url().endsWith("/v1/uploads")) {
      sent.push(request.url());
    }
  });
  return sent;
}

const card = (page: Page) => page.getByTestId("compose-recording");
const words = (page: Page) => page.getByTestId("compose-recording-words");
const rights = (page: Page) =>
  page.getByRole("checkbox", { name: text("compose.recording.rights") });
const poster = (page: Page) => card(page).getByRole("img").locator("img").first();

test("a picked video gets a picture and a description, and is published once the hub has checked it", async ({
  page,
  shoot,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  const sent = uploads(page);
  await pick(page, "with_udta.mp4");
  await expect(card(page)).toBeFocused();
  await expect(words(page)).toBeVisible();
  await expect(page.getByTestId("compose-recording-trimmed")).toHaveCount(0);
  await shoot(page, "composer with a video");
  await expectAccessible(page, "composer with a video");
  await expectNoHorizontalOverflow(page, "composer with a video");
  await walkScreen(page, "composer with a video");

  // Another moment of the video becomes its picture.
  const suggested = await poster(page).getAttribute("src");
  await card(page)
    .getByRole("button", { name: text("recording.play"), exact: true })
    .click();
  await card(page).getByRole("slider").fill("0.8");
  await card(page)
    .getByRole("button", { name: text("recording.choosePicture") })
    .click();
  await expect.poll(() => poster(page).getAttribute("src")).not.toBe(suggested);
  await expect(
    card(page).getByRole("button", { name: text("recording.play"), exact: true }),
  ).toBeFocused();

  await words(page).fill("A test pattern moves.");
  await rights(page).click();
  await page.getByTestId("compose-text").fill("A video of mine.");
  expect(sent).toEqual([]);
  await postButton(page).click();
  await expect(page.getByTestId("compose-progress")).toHaveText(text("compose.wait.scan"));
  const timeline = page.getByTestId("own-timeline");
  await expect(timeline.getByText("A video of mine.")).toBeVisible({ timeout: 60_000 });
  await expect(timeline.getByRole("img", { name: "A test pattern moves." })).toBeVisible();
  expect(sent).toHaveLength(2);
});

test("a video larger than 1080p is converted in the browser, and the hub takes it", async ({
  page,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  await pick(page, "over_dimension.mp4");
  await expect(words(page)).toBeVisible({ timeout: 60_000 });
  await expect(page.getByTestId("compose-recording-converted")).toBeVisible();
  await words(page).fill("A large test pattern.");
  await rights(page).click();
  await postButton(page).click();
  const timeline = page.getByTestId("own-timeline");
  await expect(timeline.getByRole("img", { name: "A large test pattern." })).toBeVisible({
    timeout: 60_000,
  });
});

/** Nothing went wrong but the broken line, and the provider's answers that it holds no such file. */
async function onlyMissing(guard: Guard): Promise<void> {
  const { consoleErrors, foreign, scriptErrors } = await guard.settle();
  expect([foreign, scriptErrors]).toEqual([[], []]);
  const expected = /ERR_CONNECTION_RESET|status of 404/;
  expect(consoleErrors.filter((line) => !expected.test(line))).toEqual([]);
}

/** After the event `line-cut` the line breaks in the middle of the next upload, and is dead until `line-mended`. */
function cutter(): void {
  const send = window.fetch;
  let line: "whole" | "cut" | "dead" = "whole";
  window.addEventListener("line-cut", () => {
    line = "cut";
  });
  window.addEventListener("line-mended", () => {
    line = "whole";
  });
  window.fetch = async (input, init) => {
    if (line === "whole" || !String(input).endsWith("/v1/uploads")) return send(input, init);
    if (line === "cut") {
      if (!(init?.body instanceof Blob)) return send(input, init);
      line = "dead";
      await send(input, { ...init, body: init.body.slice(0, Math.floor(init.body.size / 2)) });
    }
    throw new TypeError("offline");
  };
}

test("an upload whose line broke goes on from there, and one that the person takes out frees its bytes", async ({
  page,
  shoot,
  guard,
}) => {
  await page.addInitScript(cutter);
  await signedInAccount(page);
  await openComposer(page);
  const asked: [method: string, from: string | undefined, status: number][] = [];
  page.on("response", (response) => {
    const request = response.request();
    if (!request.url().endsWith("/v1/uploads") || request.method() === "OPTIONS") return;
    const from = request.headers()["whitespace-upload-offset"];
    asked.push([request.method(), from, response.status()]);
  });
  const line = (event: "line-cut" | "line-mended") =>
    page.evaluate((name) => void window.dispatchEvent(new Event(name)), event);
  const bar = page.getByRole("progressbar", { name: text("compose.upload.bar") });

  const breakOff = async () => {
    // A file of its own: of one that the storage has already, no bytes wait there.
    await pick(page, "rotated.mp4");
    await words(page).fill("A test pattern moves.");
    await rights(page).click();
    await line("line-cut");
    await postButton(page).click();
    await expect(page.getByTestId("compose-waiting")).toBeVisible();
    await line("line-mended");
  };
  await breakOff();
  await page.getByRole("button", { name: text("compose.stop"), exact: true }).click();
  await card(page)
    .getByRole("button", { name: /^Remove/ })
    .click();
  await expect.poll(() => asked).toContainEqual(["DELETE", undefined, 204]);

  asked.length = 0;
  await breakOff();
  await shoot(page, "composer with an upload that waits");
  await expectAccessible(page, "composer with an upload that waits");
  await expect(bar).toBeVisible();
  await page.getByRole("button", { name: text("compose.tryNow") }).click();
  const timeline = page.getByTestId("own-timeline");
  await expect(timeline.getByRole("img", { name: "A test pattern moves." })).toBeVisible({
    timeout: 60_000,
  });
  // The same file asks for its old upload first, and finds none.
  expect(asked.slice(0, 4)).toEqual([
    ["HEAD", undefined, 204],
    ["POST", "0", 202],
    ["HEAD", undefined, 204],
    ["POST", expect.stringMatching(/^[1-9]/), 204],
  ]);
  await onlyMissing(guard);
});

test("files the hub refuses are refused before the upload, and a sound needs a title", async ({
  page,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  const sent = uploads(page);
  const refused = page.getByTestId("compose-refused");
  const cases = [
    // Chromium has no decoder for it, and says so before the work begins.
    ["hevc.mp4", "compose.recording.refused.codec", "compose.recording.refused.elsewhere"],
    ["he_aac.mp4", "compose.recording.refused.sound"],
    ["make_fixtures.sh", "compose.recording.refused.format"],
  ] as const;
  for (const [name, ...ids] of cases) {
    await pick(page, name);
    const sentences = ids.map((id) => text(id, { name, minutes: 10, phone: "yes" }));
    await expect(refused).toHaveText(sentences.join(" "));
    await expect(page.getByTestId("compose-add-recording")).toBeFocused();
  }

  await pick(page, "sound.m4a");
  await expect(page.getByTestId("compose-blocked")).toHaveText(text("compose.blocked.title"));
  await expect(postButton(page)).toBeDisabled();
  await words(page).fill("A test tone");
  await expect(page.getByTestId("compose-blocked")).toHaveText(text("compose.blocked.rights"));
  await rights(page).click();
  const chooser = page.waitForEvent("filechooser");
  await page.getByTestId("compose-add-cover").click();
  await (await chooser).setFiles({
    name: "tower.png",
    mimeType: "image/png",
    buffer: Buffer.from(png(320, 240, 1)),
  });
  await page.getByTestId("compose-cover-alt").fill("A tower.");
  expect(sent).toEqual([]);
  await postButton(page).click();
  const timeline = page.getByTestId("own-timeline");
  await expect(timeline.getByText("A test tone")).toBeVisible({ timeout: 60_000 });
  await expect(timeline.getByRole("img", { name: "A tower." })).toBeVisible();
  expect(sent).toHaveLength(2);
});

test("a broken upload and a stopped one keep the video and its words, and a reload asks first", async ({
  page,
  guard,
}) => {
  await signedInAccount(page);
  await openComposer(page);
  await pick(page, "trimmed.mp4");
  await expect(page.getByTestId("compose-recording-trimmed")).toHaveText(
    text("compose.recording.trimmed"),
  );
  await words(page).fill("Kept.");
  await rights(page).click();

  await page.route(UPLOADS, (route) => route.abort("connectionreset"));
  await postButton(page).click();
  await expect(page.getByTestId("compose-waiting")).toBeVisible();

  let held = () => {};
  const asked = new Promise<void>((resolve) => {
    held = resolve;
  });
  await page.unroute(UPLOADS);
  // The provider never answers.
  await page.route(UPLOADS, () => held());
  await page.getByRole("button", { name: /^Try (again|now)$/ }).click();
  await asked;
  await expect(page.getByTestId("compose-progress")).toHaveText(text("compose.progress.recording"));
  await openTab(page, "tabs.home");
  await openTab(page, "tabs.create");
  const question = page.waitForEvent("dialog");
  void page.evaluate(() => location.reload()).catch(() => undefined);
  await (await question).dismiss();

  await page.getByRole("button", { name: text("compose.stop"), exact: true }).click();
  await expect(words(page)).toHaveValue("Kept.");
  await expect(words(page)).toBeEnabled();
  await expect(rights(page)).toBeChecked();
  await page.unroute(UPLOADS);
  await postButton(page).click();
  await expect(page.getByTestId("own-timeline").getByRole("img", { name: "Kept." })).toBeVisible({
    timeout: 60_000,
  });

  await onlyMissing(guard);
});
