// What a post says of a video and a recording, and what a player may load
// for them: only what a playlist names that section 9.3 of the storage
// protocol lets through.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  type DerivedObject,
  type DownloadResult,
  fromHex,
  loadCrypto,
  peaksOf,
  readPlayback,
  toBase64Url,
} from "../src/index.ts";
import { loadFixture } from "./helpers.ts";

const f = loadFixture();
const recordings: {
  post: Record<"post" | "post_id" | "record" | "standing" | "manifest", string>;
  derivations: [string, string, string];
  converted: string;
  of_poster: string;
  story: Record<"story" | "story_id" | "record" | "manifest" | "standing" | "derivation", string>;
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
  const objectsOf = (index: 0 | 1 | 2, derivation = recordings.derivations[index]) =>
    viewer.verifyDerivation(
      input,
      blocks.filter((block) => block.recordingOriginal !== null)[index]?.recordingOriginal ?? "",
      fromHex(derivation),
    );
  // The same post, as the hub serves it to both sides while it is a draft.
  const { record: _, manifest: envelope, ...post } = input;
  const received = { receivedAt: f.now, manifest: { envelope, receivedAt: f.now } };
  const ofDraft = (index: 0 | 1, original: string) =>
    viewer.verifyDraftDerivation(
      { ...post, ...received, account: f.account },
      original,
      fromHex(recordings.derivations[index]),
    );
  // Its upload list alone, as the hub serves it with a draft that an organisation shares.
  const ofShared = (index: 0 | 1, original: string, isSound: boolean) =>
    viewer.verifySharedDerivation(
      { ...received, standings: input.standings, account: f.account },
      { original, isSound },
      fromHex(recordings.derivations[index]),
    );
  const load = async ({ contentId }: DerivedObject) => {
    const bytes = stored.get(contentId);
    if (bytes === undefined) throw new Error(`nothing stored for ${contentId}`);
    return { ok: true as const, bytes, mediaType: null };
  };
  const versions = (derivation: string) => viewer.verifyImageVersions(input, [fromHex(derivation)]);
  return { viewer, blocks, objectsOf, ofDraft, ofShared, load, versions };
}

test("a post says what a video and a recording show, and its derivations what they play", async () => {
  const { blocks, objectsOf, ofDraft, ofShared, load } = await opened();
  expect(blocks.filter((block) => block.kind !== "text")).toMatchObject([
    { kind: "video", width: 320, height: 240, altText: "A test pattern.", title: null },
    { kind: "audio", title: "A test tone", imageOriginal: null, width: null },
    { kind: "video", durationMs: 60_000, imageOriginal: null },
  ]);
  const [video, sound] = [objectsOf(0), objectsOf(1)];
  const originals = blocks.map((block) => block.recordingOriginal ?? "");
  expect(blocks[0]?.recordingSize).toBeGreaterThan(0);
  expect([ofDraft(0, originals[0] ?? ""), ofDraft(1, originals[1] ?? "")]).toEqual([video, sound]);
  const shared = [ofShared(0, originals[0] ?? "", false), ofShared(1, originals[1] ?? "", true)];
  expect(shared).toEqual([video, sound]);
  expect(() => ofShared(0, originals[0] ?? "", true)).toThrow("media_mismatch");
  expect(await readPlayback(video, load)).toEqual({
    kind: "ready",
    versions: [
      {
        codecs: "avc1.64001f,mp4a.40.2",
        bandwidth: 128_696,
        width: 320,
        height: 240,
        start: 0,
        playlist: video[2],
        init: video[0],
        segments: [{ object: video[1], start: 0, end: 1 }],
      },
    ],
  });
  expect(await readPlayback(sound, load)).toMatchObject({
    kind: "ready",
    versions: [{ codecs: "mp4a.40.2", start: 0.021333, segments: [{ end: 1.024 }] }],
  });
  const long = await readPlayback(objectsOf(2), load);
  const starts = long.kind === "ready" && long.versions[0].segments.map(({ start }) => start);
  expect(starts).toEqual([0, 6, 12, 18, 24, 30, 36, 42, 48, 54]);
});

test("a video story says what it shows, and its derivation what it plays", async () => {
  const { viewer, blocks } = await opened();
  const { derivation, ...story } = recordings.story;
  const input = {
    record: fromHex(story.record),
    story: fromHex(story.story),
    manifest: fromHex(story.manifest),
    standings: [fromHex(story.standing)],
    requestedStory: fromHex(story.story_id),
    requestedAccount: f.account,
  };
  const { content } = viewer.verifyStory(input);
  const film = { kind: "video", width: 180, height: 320, altText: "The tide." };
  expect(content).toMatchObject({ ...film, recordingOriginal: blocks[0]?.recordingOriginal });
  const signed = fromHex(derivation);
  const playlist = { contentId: expect.any(String), size: 10 };
  expect(viewer.verifyStoryDerivation(input, signed, false)).toMatchObject([playlist]);
  const ofPost = fromHex(recordings.derivations[0]);
  expect(() => viewer.verifyStoryDerivation(input, ofPost, false)).toThrow();
});

test("the poster has the smaller versions of its derivation", async () => {
  const { blocks, versions } = await opened();
  const version = { original: blocks[0]?.imageOriginal, mediaType: 1, locations: [] };
  expect(versions(recordings.of_poster)).toEqual([
    { ...version, contentId: expect.any(String), size: 6, width: 240, height: 180 },
    { ...version, contentId: expect.any(String), size: 5, width: 120, height: 90 },
  ]);
  expect(versions(recordings.derivations[0])).toEqual([]);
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

describe("a video with an original and three smaller versions", () => {
  /** The widths of what plays once `change` had each playlist, with its place. The list of the versions is the last. */
  async function converted(change: (place: number, text: string) => string | null = (_, t) => t) {
    const { objectsOf, load } = await opened();
    const objects = objectsOf(2, recordings.converted);
    const playlists = objects.filter((object) => object.playlist);
    const asked: number[] = [];
    const changed = async (object: DerivedObject): Promise<DownloadResult> => {
      const place = asked[asked.push(playlists.indexOf(object)) - 1] ?? -1;
      const result = await load(object);
      const text = change(place, new TextDecoder().decode(result.bytes));
      if (text === null) return { ok: false, reason: "not_served", attempts: [] };
      return { ...result, bytes: new TextEncoder().encode(text) };
    };
    const widths = async (which?: "original") => {
      const answer = await readPlayback(objects, changed, which);
      return answer.kind === "ready" ? answer.versions.map(({ width }) => width) : answer.kind;
    };
    return { widths, asked };
  }

  test("plays from the smallest up, and a moderator gets the original's alone", async () => {
    const { widths, asked } = await converted();
    expect(await widths()).toEqual([64, 96, 128, 160]);
    asked.length = 0;
    expect(await widths("original")).toEqual([160]);
    expect(asked).toEqual([4, 3]);
  });

  test("goes by the picture where a smaller version takes more than the original", async () => {
    const more = (text: string) =>
      text.replace(/BANDWIDTH=\d+(?=.*RESOLUTION=128x)/, "BANDWIDTH=9000000");
    const { widths } = await converted((place, text) => (place === 4 ? more(text) : text));
    expect(await widths()).toEqual([64, 96, 128, 160]);
  });

  test.each<[string, (text: string) => string | null]>([
    ["does not arrive", () => null],
    ["names an address", (text) => text.replace(/^01/m, "https://a.test/01")],
    ["has other times", (text) => text.replace("#EXTINF:6", "#EXTINF:5")],
  ])("leaves out a version whose playlist %s", async (_, broken) => {
    const { widths } = await converted((place, text) => (place === 0 ? broken(text) : text));
    expect(await widths()).toEqual([96, 128, 160]);
  });

  test("does not play from a bad list, asks an absent provider once, and shows a moderator no other", async () => {
    const list = await converted((place, text) => (place === 4 ? `${text}#EXT-X-KEY:A\n` : text));
    expect(await list.widths()).toBe("rejected");
    const away = await converted(() => null);
    expect(await away.widths()).toBe("failed");
    expect(away.asked).toEqual([4]);
    const lost = await converted((place, text) => (place === 3 ? null : text));
    expect(await lost.widths("original")).toBe("failed");
  });
});

test("takes 200 values for the peaks of a sound, and anything else for none", () => {
  const peaks = new Uint8Array(200).fill(7);
  expect(peaksOf(toBase64Url(peaks))).toEqual(peaks);
  for (const other of [null, "", toBase64Url(peaks.subarray(1)), "no base64!"]) {
    expect(peaksOf(other)).toBeNull();
  }
});
