// The clean copy of a phone, over the real library of crates/ws-native,
// whose own tests say what lies on the disk. jest.native.config.cjs runs it.

import { mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
// Opens the native library, so it comes first of what is not Node's.
import "@ubjs/react-native";
import { CleanCopy, type CopyState } from "../src/generated/native/index";
import { loadCrypto } from "../src/index.ts";
import { copySound, copyVideo, removeLeftovers } from "../src/phoneCopy.ts";

const fixture = (name: string) => join(__dirname, "../../../crates/ws-video/tests/fixtures", name);

let folder = "";
beforeEach(() => {
  folder = mkdtempSync(join(tmpdir(), "phone-copy-"));
});
afterEach(() => {
  jest.restoreAllMocks();
  rmSync(folder, { recursive: true });
});

test("a video is copied from file to file, tells how far it is, and reads part by part until its release", async () => {
  const crypto = await loadCrypto();
  const shares: number[] = [];
  const onProgress = (share: number) => shares.push(share);
  const made = await copyVideo({ source: fixture("good.mp4"), folder }, 600, { onProgress });
  if (made.kind !== "copied") throw new Error(made.kind);
  const { copy } = made;
  expect(copy).toMatchObject({ width: 320, height: 240, hasSound: true, hiddenStart: false });
  expect(copy.durationMillis).toBe(1000);
  expect(shares.at(-1)).toBe(1);
  const parts = [];
  for (let at = 0; at < copy.size; at += 5000) {
    parts.push(new Uint8Array(await copy.file.slice(at, at + 5000).arrayBuffer()));
  }
  expect(crypto.contentIdText(new Uint8Array(Buffer.concat(parts)))).toBe(copy.contentId);
  expect(copy.file.path.startsWith(`${folder}/`)).toBe(true);

  writeFileSync(copy.file.path, "something else");
  await expect(copy.file.slice(0, 10).arrayBuffer()).rejects.toThrow();
  await copy.release();
  expect(readdirSync(folder)).toEqual([]);
});

test("a file that has no copy says why, in the words of the web, and an unwanted one leaves nothing", async () => {
  const sound = { source: fixture("sound.m4a"), folder };
  expect(await copyVideo(sound, 600)).toEqual({ kind: "refused", code: "no_video_track" });
  const heard = await copySound(sound);
  if (heard.kind !== "copied") throw new Error(heard.kind);
  removeLeftovers(folder);
  expect(readdirSync(folder)).toHaveLength(1);
  await heard.copy.release();

  // It would be done before the first look.
  const looks = jest.spyOn(CleanCopy.prototype, "state").mockReturnValue({ share: 0.2 });
  const stop = new AbortController();
  const options = { signal: stop.signal, onProgress: () => stop.abort() };
  expect(await copySound(sound, options)).toEqual({ kind: "aborted" });
  const onProgress = () => {
    throw new Error("the screen is gone");
  };
  await expect(copySound(sound, { onProgress })).rejects.toThrow("the screen is gone");

  // An empty folder does not say that both are over: the thread of a stopped
  // copy may still be about to make its file. It deletes that before it ends.
  const stopped = new Set(looks.mock.contexts);
  expect(stopped.size).toBe(2);
  looks.mockRestore();
  const works = ({ sound, refused }: CopyState) => sound === undefined && refused === undefined;
  for (const copy of stopped) {
    while (works(copy.state())) {
      // check-allow(test-clock): it asks until the thread is done, and jest ends a test whose thread never is.
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
  }
  expect(readdirSync(folder)).toEqual([]);
});
