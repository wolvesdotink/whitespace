// What a post says of a video and a recording, and what a player may load
// for them: only what a playlist names that section 9.3 of the storage
// protocol lets through.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { type DerivedObject, fromHex, loadCrypto, readPlayback } from "../src/index.ts";
import { loadFixture } from "./helpers.ts";

const f = loadFixture();
const recordings: {
  post: Record<"post" | "post_id" | "record" | "standing" | "manifest", string>;
  derivations: [string, string, string];
  objects: string[];
} = JSON.parse(readFileSync(join(__dirname, "fixtures", "recordings.json"), "utf8"));

async function opened() {
  const crypto = await loadCrypto();
  const viewer = crypto.createViewerState(f.hubRootKey, () => f.now);
  for (const certificate of f.hubKeyCertificates) viewer.addHubKeyCertificate(certificate);
  viewer.pinRootKey(f.account, f.rootKeyStatement, []);
  const input = {
    record: fromHex(recordings.post.record),
    post: fromHex(recordings.post.post),
    manifest: fromHex(recordings.post.manifest),
    standings: [fromHex(recordings.post.standing)],
    requestedPost: fromHex(recordings.post.post_id),
  };
  const { blocks } = viewer.verifyPost(input);
  const stored = new Map(
    recordings.objects.map((hex) => [crypto.contentIdText(fromHex(hex)), fromHex(hex)]),
  );
  const objectsOf = (index: 0 | 1 | 2) =>
    viewer.verifyDerivation(
      input,
      blocks.filter((block) => block.recordingOriginal !== null)[index]?.recordingOriginal ?? "",
      fromHex(recordings.derivations[index]),
    );
  const load = async ({ contentId }: DerivedObject) => {
    const bytes = stored.get(contentId);
    if (bytes === undefined) throw new Error(`nothing stored for ${contentId}`);
    return { ok: true as const, bytes, mediaType: null };
  };
  return { blocks, objectsOf, load };
}

test("a post says what a video and a recording show, and its derivations what they play", async () => {
  const { blocks, objectsOf, load } = await opened();
  expect(blocks.filter((block) => block.kind !== "text")).toMatchObject([
    { kind: "video", width: 320, height: 240, altText: "A test pattern.", title: null },
    { kind: "audio", title: "A test tone", imageOriginal: null, width: null },
    { kind: "video", durationMs: 60_000, imageOriginal: null },
  ]);
  const [video, sound] = [objectsOf(0), objectsOf(1)];
  expect(await readPlayback(video, load)).toEqual({
    kind: "ready",
    playback: {
      codecs: "avc1.64001f,mp4a.40.2",
      start: 0,
      init: video[0],
      segments: [{ object: video[1], start: 0, end: 1 }],
    },
  });
  expect(await readPlayback(sound, load)).toMatchObject({
    kind: "ready",
    playback: { codecs: "mp4a.40.2", start: 0.021333, segments: [{ end: 1.024 }] },
  });
  const long = await readPlayback(objectsOf(2), load);
  const starts = long.kind === "ready" && long.playback.segments.map(({ start }) => start);
  expect(starts).toEqual([0, 6, 12, 18, 24, 30, 36, 42, 48, 54]);
});

test.each<[string, "media" | "variants", (text: string, other: string) => string]>([
  [
    "a key with an address",
    "media",
    (text) => text.replace("#EXTINF", '#EXT-X-KEY:METHOD=AES-128,URI="https://a.test/k"\n#EXTINF'),
  ],
  ["part of a segment", "media", (text) => text.replace("#EXTINF", "#EXT-X-BYTERANGE:9\n#EXTINF")],
  ["an address", "media", (text) => text.replace(/^01/m, "https://a.test/01")],
  ["an object of no entry", "media", (text) => text.replace(/^01../m, "01ff")],
  ["a playlist as a segment", "media", (text, other) => text.replace(/^01.*$/m, other)],
  ["a segment as a playlist", "variants", (text, other) => text.replace(/^01.*$/m, other)],
  [
    "another rendition",
    "variants",
    (text) => `${text}#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",NAME="a",URI="https://a.test/a"\n`,
  ],
])("a playlist with %s is not played", async (_, which, change) => {
  const { objectsOf, load } = await opened();
  const objects = objectsOf(0);
  const [, segment, media, variants] = objects;
  const changed = which === "media" ? media : variants;
  const other = (which === "media" ? variants : segment)?.contentId ?? "";
  const answer = await readPlayback(objects, async (object) => {
    const result = await load(object);
    if (object !== changed) return result;
    const before = new TextDecoder().decode(result.bytes);
    const after = change(before, other);
    expect(after).not.toBe(before);
    return { ...result, bytes: new TextEncoder().encode(after) };
  });
  expect(answer).toEqual({ kind: "rejected" });
});
