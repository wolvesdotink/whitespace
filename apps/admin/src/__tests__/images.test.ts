// What one press of "Show" ends in, for each answer of the download and
// each check after it, alike for the photo of a message, which images count as delisted, and what plays of a video.

import type {
  DownloadAttempt,
  DownloadResult,
  PostRead,
  ProviderAddresses,
  VerifiedImage,
  VerifiedPost,
} from "@whitespace/crypto";
import { png, pngClaiming } from "@whitespace/crypto/test-png";
import { type DecodedImage, SMALLEST_AVIF } from "@whitespace/crypto/web-decoder";
import {
  delistedOf,
  type Frame,
  openImage,
  openPhoto,
  openPicture,
  readReported,
} from "../moderation/images";
import type { Decision, MessagesShown, StoryShown } from "../moderation/words";

const HUB = "http://127.0.0.1:4000";
const image: VerifiedImage = {
  block: 1,
  original: `00${"ab".repeat(32)}`,
  size: 100,
  mediaType: "image/png",
  locations: ["p"],
  altText: null,
  aspectRatio: 1,
  hub: null,
};
const decoded: DecodedImage = { uri: "blob:x", width: 4, height: 4, bytes: 100, release: () => {} };

const attempt = (outcome: DownloadAttempt["outcome"], status: number | null = null) => ({
  address: HUB,
  outcome,
  status,
});
const notServed = (...attempts: DownloadAttempt[]): DownloadResult => ({
  ok: false,
  reason: "not_served",
  attempts,
});
const bytes = (data: Uint8Array): DownloadResult => ({
  ok: true,
  bytes: data,
  mediaType: "image/png",
});
const failed = (failure: string): Frame => ({ kind: "failed", failure }) as Frame;

test.each<
  [string, Partial<VerifiedImage>, string[], DownloadResult, boolean, Frame | null, boolean]
>([
  [
    "verified bytes that decode",
    {},
    [HUB],
    bytes(png(4, 4, 1)),
    true,
    { kind: "shown", image: decoded },
    true,
  ],
  [
    "a type the hub does not scan",
    { mediaType: "image/gif" },
    [HUB],
    bytes(png(4, 4, 1)),
    true,
    failed("unshowable"),
    false,
  ],
  [
    "bytes whose header is not the signed type",
    {},
    [HUB],
    bytes(new Uint8Array(40)),
    true,
    failed("unshowable"),
    true,
  ],
  [
    "a header above the hub's pixel limit",
    {},
    [HUB],
    bytes(pngClaiming(9000, 9000)),
    true,
    failed("too_large"),
    true,
  ],
  [
    "bytes the browser cannot decode",
    {},
    [HUB],
    bytes(png(4, 4, 1)),
    false,
    failed("unshowable"),
    true,
  ],
  [
    "a signed size above the hub's limit",
    {},
    [HUB],
    { ok: false, reason: "too_large", attempts: [] },
    true,
    failed("too_large"),
    true,
  ],
  [
    "a download stopped by covering",
    {},
    [HUB],
    { ok: false, reason: "aborted", attempts: [] },
    true,
    null,
    true,
  ],
  [
    "a platform without streams",
    {},
    [HUB],
    { ok: false, reason: "unsupported_platform", attempts: [] },
    true,
    failed("unshowable"),
    true,
  ],
  ["no answer", {}, [HUB], notServed(attempt("network")), true, failed("unreachable"), true],
  ["a 503", {}, [HUB], notServed(attempt("status", 503)), true, failed("unreachable"), true],
  [
    "a 404, for a lost or unconfirmed object",
    {},
    [HUB],
    notServed(attempt("status", 404)),
    true,
    failed("missing"),
    true,
  ],
  ["other bytes", {}, [HUB], notServed(attempt("hash_mismatch")), true, failed("altered"), true],
  [
    "a provider entry that does not verify",
    {},
    [HUB],
    notServed(attempt("unverified_entry")),
    true,
    failed("unlisted"),
    true,
  ],
  ["no provider's addresses read", {}, [HUB], notServed(), true, failed("unreachable"), true],
  [
    "an address on another origin only",
    {},
    ["https://storage.example"],
    notServed(),
    true,
    failed("elsewhere"),
    true,
  ],
])("%s shows as this frame", async (_, signed, found, result, decodes, expected, fetched) => {
  let asked: readonly string[] | "unverified" | null = null;
  const addresses: ProviderAddresses = async () => found;
  const frame = await openImage(
    {
      download: async (_image, filtered) => {
        asked = await filtered("p");
        return result;
      },
      addresses,
      origin: HUB,
      decode: async () => (decodes ? decoded : null),
      types: ["image/png", "image/jpeg", "image/webp"],
    },
    { ...image, ...signed },
    new AbortController().signal,
  );
  expect(frame).toEqual(expected);
  // Only the hub's origin is ever handed to the download.
  expect(asked).toEqual(fetched ? found.filter((address) => address === HUB) : null);
});

test("an AVIF of a post or a message is not fetched where the browser is too old to draw it", async () => {
  const download = jest.fn();
  const deps = {
    ...{ download, addresses: async () => [HUB], origin: HUB, types: ["image/avif"] },
    decode: Object.assign(async () => decoded, { draws: async () => false }),
  };
  const avif = { ...image, mediaType: "image/avif" };
  const { signal } = new AbortController();
  expect(await openImage(deps, avif, signal)).toEqual(failed("old_browser"));
  expect(await openPhoto(deps.decode, download, "image/avif", signal)).toEqual(
    failed("old_browser"),
  );
  expect(download).not.toHaveBeenCalled();
});

// The header of a lossless WebP image of 4 by 4 pixels.
const webp = new Uint8Array(30);
webp.set(Buffer.from("RIFF\0\0\0\0WEBPVP8L\0\0\0\0"));
webp.set([0x2f, 3, 0xc0, 0, 0], 20);

test.each<[string, DownloadResult, () => Promise<Uint8Array | null>, Frame, boolean?]>([
  [
    "an image the hub does not hold shows as the hub's preview",
    notServed(attempt("status", 404)),
    async () => webp,
    { kind: "shown", image: decoded, preview: true },
  ],
  [
    "a picture that a list knows is marked, to show grey and blurred at first",
    bytes(png(4, 4, 1)),
    async () => null,
    { kind: "shown", image: decoded, known: true },
    true,
  ],
  [
    "so is the preview of one",
    notServed(attempt("status", 404)),
    async () => webp,
    { kind: "shown", image: decoded, known: true, preview: true },
    true,
  ],
  [
    "without a preview it says so",
    notServed(attempt("status", 404)),
    async () => null,
    failed("no_preview"),
  ],
  [
    "a preview the hub gives no answer for can be asked for again",
    notServed(attempt("status", 404)),
    async () => Promise.reject(new Error("no answer")),
    failed("unreachable"),
  ],
  [
    "no preview stands in for an image that differs from the signed one",
    notServed(attempt("hash_mismatch")),
    async () => webp,
    failed("altered"),
  ],
])("%s", async (_, result, preview, expected, known = false) => {
  const deps = {
    download: async () => result,
    addresses: async () => [HUB],
    origin: HUB,
    decode: async () => decoded,
    types: ["image/png"],
    preview,
    known: new Set(known ? [image.original] : []),
  };
  expect(await openImage(deps, image, new AbortController().signal)).toEqual(expected);
});

test("the picture of a page that a list knows is marked too", async () => {
  // The header of a JPEG image of 64 by 64 pixels.
  const jpeg = new Uint8Array([0xff, 0xd8, 0xff, 0xc0, 0, 11, 8, 0, 64, 0, 64, 1, 1, 0x11, 0]);
  const open = (known: boolean) =>
    openPicture(
      async () => new Response(jpeg),
      async () => decoded,
      known,
      new AbortController().signal,
    );
  expect(await open(true)).toEqual({ kind: "shown", image: decoded, known: true });
  expect(await open(false)).toEqual({ kind: "shown", image: decoded });
});

test.each<[string, string, () => Promise<Response>, Frame]>([
  [
    "a photo",
    "image/png",
    async () => new Response(png(4, 4, 1)),
    { kind: "shown", image: decoded },
  ],
  [
    "a type the hub does not scan",
    "image/gif",
    async () => new Response(png(4, 4, 1)),
    failed("unshowable"),
  ],
  [
    "an AVIF",
    "image/avif",
    async () => new Response(Buffer.from(SMALLEST_AVIF, "base64")),
    { kind: "shown", image: decoded },
  ],
  [
    "bytes that are no image of the type its sender gave",
    "image/png",
    async () => new Response(new Uint8Array(40)),
    failed("unshowable"),
  ],
  [
    "a header above the hub's pixel limit",
    "image/png",
    async () => new Response(pngClaiming(9000, 9000)),
    failed("too_large"),
  ],
  [
    "one the hub does not hold",
    "image/png",
    async () => new Response(null, { status: 404 }),
    failed("missing"),
  ],
  [
    "a refusal of the hub",
    "image/png",
    async () => new Response(null, { status: 503 }),
    failed("unreachable"),
  ],
  ["no answer", "image/png", () => Promise.reject(new Error()), failed("unreachable")],
])("the photo of a message, %s, shows as this frame", async (_, mediaType, load, expected) => {
  const decode = async () => decoded;
  const { signal } = new AbortController();
  expect(await openPhoto(decode, load, mediaType, signal)).toEqual(expected);
});

const post = (delisted: string[]): PostRead => ({
  kind: "verified",
  post: {
    blocks: [
      { kind: "text", imageOriginal: null },
      { kind: "image", imageOriginal: "a" },
      { kind: "image", imageOriginal: "b" },
      { kind: "video", imageOriginal: "poster", recordingOriginal: "video" },
    ],
  } as unknown as VerifiedPost,
  delisted,
});
const decision = (delist: boolean, withheld: boolean) =>
  ({ delist_media: delist, withheld }) as unknown as Decision;

const story = {
  kind: "story",
  story: { content: { kind: "image", imageOriginal: "a" } },
  delisted: [],
} as unknown as StoryShown;

const messages = {
  kind: "messages",
  messages: [{ message_id: "one" }, { message_id: "two" }],
} as unknown as MessagesShown;
const warning = (delist: boolean) =>
  ({ ...decision(delist, false), messages: [1] }) as unknown as Decision;

test.each<[string, Parameters<typeof delistedOf>[0], Decision | null, string[]]>([
  ["a post the hub delisted nothing of", post([]), null, []],
  ["a post one of whose images the hub delisted", post(["b"]), null, ["b"]],
  [
    "a post this case's decision delisted",
    post([]),
    decision(true, true),
    ["a", "b", "poster", "video"],
  ],
  ["a post a decision withheld without delisting", post([]), decision(false, true), []],
  ["a post that was gone when the decision delisted", post([]), decision(true, false), []],
  ["a story this case's decision delisted", story, decision(true, true), ["a"]],
  ["messages a warning delisted the photos of one of", messages, warning(true), ["two"]],
  ["messages a warning delisted nothing of", messages, warning(false), []],
  ["a post not read yet", null, null, []],
])("the delisted images of %s", (_, read, decided, expected) => {
  expect([...delistedOf(read, decided)]).toEqual(expected);
});

test("of a video with a smaller version, the author's own plays alone if the hub has it", async () => {
  const id = (n: number) => `${n}`.repeat(66);
  const list = (...lines: string[]) => ["#EXTM3U", ...lines].join("\n");
  const version = (width: number) =>
    `#EXT-X-STREAM-INF:BANDWIDTH=${width},CODECS="avc1",RESOLUTION=${width}x9`;
  const media = list(`#EXT-X-MAP:URI="${id(1)}"`, "#EXTINF:6,", id(2), "#EXT-X-ENDLIST");
  const texts = [media, media, list(version(16), id(3), version(32), id(4))];
  const objects = [1, 2, 3, 4, 5].map((n) => {
    return { contentId: id(n), size: 1, locations: [], playlist: n > 2 };
  });
  const asked: string[] = [];
  const reported = (own: DownloadResult | null) =>
    readReported(
      objects,
      async ({ contentId }) => {
        asked.push(contentId);
        if (own !== null && contentId === id(4)) return own;
        return bytes(new TextEncoder().encode(texts[Number(contentId[0]) - 3]));
      },
      new AbortController().signal,
    );
  const { read, smaller } = await reported(null);
  expect(read).toMatchObject({ kind: "ready", versions: [{ width: 32 }] });
  expect(read.kind === "ready" && read.versions).toHaveLength(1);
  expect(smaller).toBe(false);
  expect(asked).toEqual([id(5), id(4)]);

  const kept = await reported(notServed(attempt("status", 404)));
  expect(kept).toMatchObject({ read: { kind: "ready", versions: [{ width: 16 }] }, smaller: true });
  expect(asked.slice(2)).toEqual([id(5), id(4), id(3)]);
  const away = await reported(notServed(attempt("network")));
  expect(away).toEqual({ read: { kind: "failed", failure: "unreachable" }, smaller: false });
});
