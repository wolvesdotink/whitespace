// What one press of "Show" ends in, for each answer of the download and
// each check after it, and which images count as delisted.

import type {
  DownloadAttempt,
  DownloadResult,
  PostRead,
  ProviderAddresses,
  VerifiedImage,
  VerifiedPost,
} from "@whitespace/crypto";
import { png, pngClaiming } from "@whitespace/crypto/test-png";
import type { DecodedImage } from "@whitespace/crypto/web-decoder";
import { delistedOf, type Frame, openImage } from "../moderation/images";
import type { Decision, StoryShown } from "../moderation/words";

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

test.each<[string, PostRead | StoryShown | null, Decision | null, string[]]>([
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
  ["a post not read yet", null, null, []],
])("the delisted images of %s", (_, read, decided, expected) => {
  expect([...delistedOf(read, decided)]).toEqual(expected);
});
