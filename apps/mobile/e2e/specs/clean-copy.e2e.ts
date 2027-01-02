// The clean copy of a video in Chromium, where `FileReaderSync` reads the
// source and the origin private file system holds the copy. No screen picks a
// video yet, so the export does not hold this code: the page loads the
// sources of @whitespace/crypto as they are, with the types stripped.

import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import { appDir } from "../harness/paths";

const PACKAGE = join(appDir, "../../packages/crypto/src");
const FIXTURES = join(appDir, "../../crates/ws-video/tests/fixtures");

/** Opens a page with a file input and nothing of the app. */
async function openSources(page: Page, origin: string): Promise<void> {
  await page.context().route(`${origin}/clean-copy/**`, (route) => {
    const path = new URL(route.request().url()).pathname.replace("/clean-copy/", "");
    if (path === "") {
      return route.fulfill({ contentType: "text/html", body: '<input type="file">' });
    }
    // As the bundler does: the browser's file in the place of Node's, and the
    // address of a module where a script imports it.
    if (path.endsWith(".wasm")) {
      const answer =
        route.request().resourceType() === "fetch"
          ? { contentType: "application/wasm", body: readFileSync(join(PACKAGE, path)) }
          : { contentType: "text/javascript", body: `export default "/clean-copy/${path}";` };
      return route.fulfill(answer);
    }
    const source = path === "modules.ts" ? "modules.web.ts" : path;
    const text = readFileSync(join(PACKAGE, source), "utf8");
    const body = path.endsWith(".ts") ? stripTypeScriptTypes(text) : text;
    return route.fulfill({ contentType: "text/javascript", body });
  });
  await page.goto(`${origin}/clean-copy/`);
}

type Way = "video" | "sound" | "abort";

/** Copies the picked file, and says what came of it and what is left on the disk. */
function copy(page: Page, way: Way) {
  return page.evaluate(async (way) => {
    const base = `${location.origin}/clean-copy`;
    const { loadCrypto }: typeof import("@whitespace/crypto") = await import(`${base}/load.ts`);
    const { copySound, copyVideo }: typeof import("@whitespace/crypto/clean-copy") = await import(
      `${base}/cleanCopy.ts`
    );
    const source = document.querySelector("input")?.files?.[0];
    if (source === undefined) throw new Error("no file");
    const copies = async () => {
      const root = await navigator.storage.getDirectory();
      const folder = await root.getDirectoryHandle("clean-copies", { create: true });
      return Array.fromAsync(folder.keys());
    };
    // What a tab that closed in the middle of a copy leaves.
    const root = await navigator.storage.getDirectory();
    const folder = await root.getDirectoryHandle("clean-copies", { create: true });
    await folder.getFileHandle("left over", { create: true });

    const crypto = await loadCrypto();
    const stop = new AbortController();
    const shares: number[] = [];
    const onProgress = (share: number) => {
      shares.push(share);
      if (way === "abort") stop.abort();
    };
    const options = { signal: stop.signal, onProgress };
    const result =
      way === "sound"
        ? await copySound(crypto, source, options)
        : await copyVideo(crypto, source, 600, options);
    if (result.kind !== "copied") return { result, left: await copies() };
    const { file, release, ...facts } = result.copy;
    // A copy of another tab leaves this one alone.
    const other = await copySound(crypto, source);
    const bytes = new Uint8Array(await file.arrayBuffer());
    const during = (await copies()).length;
    await release();
    if (other.kind === "copied") await other.copy.release();
    return {
      facts,
      right: crypto.contentIdText(bytes) === facts.contentId && bytes.length === facts.size,
      named: new TextDecoder("latin1").decode(bytes).includes("udta"),
      progress: shares.every((share, i) => share >= (shares[i - 1] ?? 0)) && (shares.at(-1) ?? 0),
      during,
      left: await copies(),
    };
  }, way);
}

test("a picked video becomes a clean copy on the disk, or says why not", async ({
  page,
  stack,
}) => {
  await openSources(page, stack.url);
  const pick = (path: string) => page.setInputFiles("input", path);

  await pick(join(FIXTURES, "with_udta.mp4"));
  const done = { right: true, named: false, progress: 1, during: 2, left: [] };
  const picture = { width: 320, height: 240, hasSound: true };
  expect(await copy(page, "video")).toMatchObject({ ...done, facts: picture });
  const sound = await copy(page, "sound");
  expect(sound).toMatchObject(done);
  expect(sound.facts).not.toHaveProperty("width");
  expect(await copy(page, "abort")).toEqual({ result: { kind: "aborted" }, left: [] });

  const refused = (code: string) => ({ result: { kind: "refused", code }, left: [] });
  await pick(join(FIXTURES, "hevc.mp4"));
  expect(await copy(page, "video")).toEqual(refused("unsupported_codec"));

  const folder = mkdtempSync(join(tmpdir(), "clean-copy-"));
  try {
    const recording = join(folder, "recording.mp4");
    copyFileSync(join(FIXTURES, "good.mp4"), recording);
    await pick(recording);
    // Chromium looks at a picked file when the page first asks for its size.
    await page.locator("input").evaluate((input: HTMLInputElement) => input.files?.[0]?.size);
    writeFileSync(recording, "another recording");
    expect(await copy(page, "video")).toEqual(refused("unreadable"));
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});
