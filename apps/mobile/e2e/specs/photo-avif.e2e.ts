// A photo as AVIF from the web app, with the encoder that we ship, against a hub
// that decodes it. The hub takes an AVIF only if it is to the byte what
// crates/ws-avif writes around one picture, so nothing else of a picked file can
// be in one that it took. The page runs under the policies that deploy/ sends.

import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import { openComposer, postButton, signedInAccount } from "../support/app";
import { expectDrawn } from "../support/checks";
import { deployed } from "../support/deployed";
import { halfTransparent, quadrants, quadrantsOf, UPRIGHT } from "../support/jpeg";

test.use({ hubOrigin: "other", hubEnv: { WS_TEST_HUB_AVIF: "yes" }, encodesAvif: true });

const TURNED = { name: "turned.jpg", mimeType: "image/jpeg", buffer: quadrants(6) };
const CLEAR = { name: "half-clear.png", mimeType: "image/png", buffer: halfTransparent() };

const ENCODER = /\/photo\.[0-9a-f]+\.wasm$/;

/** The files that the page sent, in order. */
function uploads(page: Page): Buffer[] {
  const bodies: Buffer[] = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && request.url().endsWith("/v1/uploads")) {
      bodies.push(request.postDataBuffer() ?? Buffer.alloc(0));
    }
  });
  return bodies;
}

async function pick(page: Page, files: (typeof TURNED)[]): Promise<void> {
  const chooser = page.waitForEvent("filechooser");
  await page.getByTestId("compose-add-photos").click();
  await (await chooser).setFiles(files);
}

async function post(page: Page, words: string): Promise<void> {
  await page.getByTestId("compose-text").fill(words);
  await postButton(page).click();
  const timeline = page.getByTestId("own-timeline");
  await expect(timeline.getByText(words)).toBeVisible({ timeout: 30_000 });
}

/** The next worker of the page, once it ended. */
const workerEnds = async (page: Page) => {
  const worker = await page.waitForEvent("worker");
  await worker.waitForEvent("close");
};

test("photos go up as AVIF, upright and over white, from an encoder that arrives once, with the first of them", async ({
  page,
  stack,
  requests,
}) => {
  await deployed(page, stack.hubUrl);
  await signedInAccount(page);
  await openComposer(page);
  const sent = uploads(page);
  expect(requests.filter((url) => ENCODER.test(url))).toEqual([]);
  for (const file of [TURNED, CLEAR]) {
    const ends = workerEnds(page);
    await pick(page, [file]);
    await ends;
  }
  expect(requests.filter((url) => ENCODER.test(url))).toHaveLength(1);
  await page.getByLabel("Description of Photo 1 of 2", { exact: true }).fill("Four colours.");
  await post(page, "Two photos, a quarter smaller.");
  await expectDrawn(page, "own-timeline", "Four colours.");

  expect(sent.map((file) => file.toString("latin1", 4, 12))).toEqual(["ftypavif", "ftypavif"]);
  const [turned, clear] = await Promise.all(
    sent.map((file) => quadrantsOf(page, file, "image/avif")),
  );
  expect(turned).toEqual({ width: 256, height: 256, colours: UPRIGHT[6] });
  expect(clear?.colours).toEqual(["blue", "white", "blue", "white"]);
});

/** A module with the names of the encoder, each a function that never ends. */
function endless(): Buffer {
  const names = ["_initialize", "ws_photo_room", "ws_photo_encode_rgba", "ws_photo_file"];
  const named = (name: string, kind: number) => [name.length, ...Buffer.from(name), kind, 0];
  const exported = [5, ...named("memory", 2), ...names.flatMap((name) => named(name, 0))];
  return Buffer.from([
    ...[0x00, 0x61, 0x73, 0x6d, 1, 0, 0, 0],
    // One kind of function, one function, one page of memory.
    ...[1, 4, 1, 0x60, 0, 0],
    ...[3, 2, 1, 0],
    ...[5, 3, 1, 0, 1],
    ...[7, exported.length, ...exported],
    // loop, br 0, end, end
    ...[10, 9, 1, 7, 0, 0x03, 0x40, 0x0c, 0, 0x0b, 0x0b],
  ]);
}

test("the JPEG goes out where the encoder cannot run, does not arrive or does not end, and ten seconds stop it for good", async ({
  page,
  guard,
  requests,
}) => {
  await signedInAccount(page);
  const sent = uploads(page);
  const asked = () => requests.filter((url) => ENCODER.test(url)).length;
  const workers: unknown[] = [];
  page.on("worker", (started) => workers.push(started));
  const postOne = async (words: string, meanwhile: () => Promise<unknown>, files = [TURNED]) => {
    await openComposer(page);
    await pick(page, files);
    await expectDrawn(page, "compose", `Photo 1 of ${files.length}, no description yet`);
    await meanwhile();
    await post(page, words);
  };

  await page.evaluate(() => {
    const { validate } = WebAssembly;
    WebAssembly.validate = () => {
      WebAssembly.validate = validate;
      Object.assign(window, { asked: true });
      return false;
    };
  });
  await postOne("No SIMD.", () => page.waitForFunction(() => "asked" in window));
  expect(asked(), "a browser that cannot run it fetches nothing").toBe(0);

  await page.route(ENCODER, (route) => {
    guard.allowMissing(new URL(route.request().url()).pathname);
    return route.fulfill({ status: 404 });
  });
  await postOne("No encoder.", () => expect.poll(asked).toBe(1));
  await page.unroute(ENCODER);

  await page.route(ENCODER, (route) =>
    route.fulfill({ contentType: "application/wasm", body: endless() }),
  );
  let worker = page.waitForEvent("worker");
  await postOne("Posted while it hangs.", () => worker);
  const first = await worker;
  await expect.poll(() => page.workers()).not.toContain(first);

  await page.clock.install();
  worker = page.waitForEvent("worker");
  const stopped = async () => {
    const closes = (await worker).waitForEvent("close");
    await page.clock.fastForward(10_000);
    await closes;
  };
  await postOne("Stopped after ten seconds.", stopped, [TURNED, CLEAR]);
  expect(workers, "after that no photo gets a worker").toHaveLength(2);
  expect(sent.map((file) => file.toString("hex", 0, 3))).toEqual(Array(5).fill("ffd8ff"));
});
