// A browser that is signed in lets a new one in, against a real hub, with the
// code of one before the camera of the other: Chromium plays a film of one
// picture in place of a camera. Once each way round: with the words, and with
// the key that the first browser still holds, which then also blocks the new one.

import { rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import {
  chooseProfile,
  confirmWith,
  createAccount,
  expectProfileHeader,
  expectTabs,
  expectWelcome,
  isolated,
  newProfile,
  openApp,
  openProfile,
  putPhraseOff,
  signUp,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

/** What the camera sees. Chromium reads it as a camera starts. */
const film = join(tmpdir(), `whitespace-camera-${process.pid}.y4m`);

test.use({
  // In place of the configuration's: the gate of fixtures.ts still holds.
  launchOptions: {
    args: [
      "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
      "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-video-capture=${film}`,
    ],
  },
});

test.afterEach(() => rmSync(film, { force: true }));

const press = (page: Page, id: Parameters<typeof text>[0]) =>
  page.getByRole("button", { name: text(id), exact: true }).click();

/** Holds the code that `page` shows before the camera, on a grey wall. */
async function holdUp(page: Page) {
  const png = await page.getByTestId("approval-code").screenshot();
  const [width, height] = [1280, 720];
  const luma = await page.evaluate(
    async ({ png, width, height }) => {
      const bytes = Uint8Array.from(atob(png), (letter) => letter.charCodeAt(0));
      const code = await createImageBitmap(new Blob([bytes]));
      const context = new OffscreenCanvas(width, height).getContext("2d");
      if (context === null) throw new Error("no canvas");
      context.fillStyle = "#808080";
      context.fillRect(0, 0, width, height);
      context.drawImage(code, 400, 100, 480, 480);
      const { data } = context.getImageData(0, 0, width, height);
      let seen = "";
      for (let i = 0; i < data.length; i += 4) seen += String.fromCharCode(data[i] ?? 0);
      return btoa(seen);
    },
    { png: png.toString("base64"), width, height },
  );
  writeFileSync(
    film,
    Buffer.concat([
      Buffer.from(`YUV4MPEG2 W${width} H${height} F10:1 Ip A1:1 C420jpeg\nFRAME\n`),
      Buffer.from(luma, "base64"),
      // No colour.
      Buffer.alloc((width * height) / 2, 128),
    ]),
  );
}

/** Looks through the camera, once the page said what for. */
async function lookThrough(page: Page) {
  await expect(page.getByText(text("scan.whyBrowser"))).toBeVisible();
  await press(page, "camera.open");
}

/** The page on which `page`, which is not signed in, shows its code. */
async function openNewDevice(page: Page) {
  await openApp(page);
  await expectWelcome(page);
  await page.getByRole("link", { name: text("welcome.signIn") }).click();
  await page.getByRole("link", { name: text("approval.use") }).click();
  await expect(page.getByTestId("approval-code")).toBeVisible();
}

for (const byNew of [true, false]) {
  test(`the code of ${byNew ? "the new browser" : "the signed-in browser"} signs the new one in`, async ({
    page,
    newContext,
    shoot,
  }) => {
    const check = async (on: Page, name: string) => {
      await expectNoHorizontalOverflow(on, name);
      await shoot(on, name);
      await walkScreen(on, name);
      await expectAccessible(on, name);
    };
    const profile = newProfile();
    const way = byNew ? await signUp(page, profile) : null;
    if (way === null) {
      await openApp(page);
      await createAccount(page);
      await chooseProfile(page, profile);
    }
    await openApp(page, "/signed-in-devices");
    // Every start asks again for as long as this browser holds the key.
    if (way === null) await putPhraseOff(page);
    await page.getByRole("link", { name: text("approval.addTitle") }).click();
    const other = await (await newContext()).newPage();
    await openNewDevice(other);
    if (byNew) {
      await check(other, "approval code of a new device");
      await check(page, "approval before the camera");
      await holdUp(other);
      await lookThrough(page);
    } else {
      await press(page, "approval.noCamera");
      await expect(page.getByTestId("approval-code")).toBeVisible();
      await holdUp(page);
      await press(other, "approval.scanInstead");
      await lookThrough(other);
      const digits = await other.getByTestId("approval-digits").textContent();
      await check(other, "approval digits");
      await page.getByLabel(text("approval.digitsLabel")).fill(digits ?? "");
      await check(page, "approval digits typed");
      await press(page, "approval.goOn");
    }
    await expect(page.getByText(text("approval.question"))).toBeVisible();
    await check(page, "approval question");
    await expect(page.getByTestId("viewfinder")).toHaveCount(0);
    const yes = () => press(page, "approval.yes");
    // Once the words were typed back at the sign-up, this browser has no key any more.
    if (way === null) {
      await expect(page.getByTestId("phrase")).toHaveCount(0);
      await yes();
    } else await confirmWith(page, way, yes);
    await expect(page.getByText(text("approval.added"))).toBeVisible();

    const handle = isolated(`@${profile.handle}`);
    await expect(other.getByText(text("approval.whose", { handle }))).toBeVisible();
    await check(other, "approval whose account");
    await press(other, "approval.mine");
    await expectTabs(other);
    await openProfile(other);
    await expectProfileHeader(other, profile);
    await press(page, "approval.done");
    await expect(page.getByTestId("device")).toHaveCount(2);
    if (way !== null) return;
    await press(page, "devices.block");
    await expect(page.getByTestId("confirm-question")).toContainText(text("devices.blockHere"));
    await expect(page.getByTestId("phrase")).toHaveCount(0);
    await check(page, "blocking a device with the key of this browser");
    await press(page, "devices.block");
    await expect(page.getByText(/^No longer signed in since /)).toBeVisible();
  });
}
