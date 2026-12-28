// The image store is the one owner of image bytes (README, "Data and who
// owns it"). A screen that fetched or decoded an image itself would hold a
// second copy outside the store's budget, outlive a sign-out, and fetch
// again what the store already holds. So only the named files may reach
// the calls that bring bytes in: the download, the decoder, the session's
// read and an object URL. A new caller needs an entry here, which a
// reviewer sees.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";

const ROOT = join(__dirname, "..");

/** Each call that brings image bytes in, and the files that may name it. */
const ALLOWED: Record<string, readonly string[]> = {
  // The session wraps the client core's download for the account.
  downloadImage: ["session/controller.ts", "session/environment-types.ts", "images/read.ts"],
  // The environment provides the decoder; the session hands it to readImage. The
  // photos of the kept stories are on the device: their own image store draws
  // them with it (`keptImages`), from the archive of `storesFor`.
  decodeImage: [
    "session/environment.ts",
    "session/environment.native.ts",
    "session/environment-types.ts",
    "session/controller.ts",
    "state/accountStores.ts",
    "stories/localPicture.ts",
    "testing/memoryApi.ts",
  ],
  webDecoder: ["session/environment.ts", "images/read.ts"],
  nativeDecoder: ["session/environment.native.ts", "photos/nativePhotos.ts"],
  // A store is built with the session's read, one for the account and one for
  // each page a visitor opens; the test world stands in for that read.
  readImage: [
    "images/read.ts",
    "session/controller.ts",
    "state/accountStores.ts",
    "testing/memoryApi.ts",
    "visitor/useVisitorImages.ts",
  ],
  // Saving an export, the decoder and the composer's encoder make object
  // URLs; nothing else does. The composer's copies are its own photos, not
  // images of posts: its draft store frees each address (state/draft.ts). The
  // address of a draft's video or sound names its copy on the disk. The player
  // makes one for the kept video of a story and frees it when it ends.
  createObjectURL: [
    "session/environment.ts",
    "photos/webPhotos.ts",
    "recordings/webRecordings.ts",
    "player/RecordingPlayer.tsx",
  ],
};

function sources(directory: string): string[] {
  return readdirSync(directory).flatMap((name) => {
    const path = join(directory, name);
    if (statSync(path).isDirectory()) return name === "__tests__" ? [] : sources(path);
    return /\.tsx?$/.test(name) ? [path] : [];
  });
}

it("lets only the image store's path bring image bytes in", () => {
  const found: string[] = [];
  for (const path of sources(ROOT)) {
    const file = relative(ROOT, path);
    const text = readFileSync(path, "utf8");
    for (const [name, files] of Object.entries(ALLOWED)) {
      if (new RegExp(`\\b${name}\\b`).test(text) && !files.includes(file)) {
        found.push(`${file}: ${name}`);
      }
    }
  }
  expect(found).toEqual([]);
});
