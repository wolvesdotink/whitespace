// Every way a download of an image can end, and what the place of the
// image says for each: the decoder sees only bytes that matched the
// manifest, carry the header of the signed type and fit the hub's scan.

import { waitFor } from "@testing-library/react-native";
import { type DownloadAttempt, type DownloadResult, hintsFit } from "@whitespace/crypto";
import { png } from "@whitespace/crypto/test-png";
import { SMALLEST_AVIF } from "@whitespace/crypto/web-decoder";
import {
  canRetry,
  type DecodedImage,
  type ImageDecoder,
  type ImageFailure,
  type PostImage,
  readImage,
} from "../images/read";
import { filesFor } from "../images/versions";
import { keptImages } from "../stories/localPicture";
import { photo } from "../testing/memoryApi";

const TYPES = ["image/jpeg", "image/png", "image/webp", "image/avif"];
const PNG = png(16, 20, 3);
/** The start of a JPEG of 16 by 20 pixels, which is all the app reads before the decoder. */
const JPEG = Uint8Array.from(Buffer.from("ffd8ffc00011080014001003012200021101031101ffda", "hex"));

function decoded(uri = "blob:one"): DecodedImage & { released: () => number } {
  let released = 0;
  return {
    uri,
    width: 16,
    height: 20,
    bytes: PNG.length,
    release: () => {
      released += 1;
    },
    released: () => released,
  };
}

/** `decode` null stands for a platform without a decoder. */
function setup(result: DownloadResult, decode: ImageDecoder | null = async () => decoded()) {
  const download = jest.fn(async (_: PostImage) => result);
  const decoder = decode === null ? undefined : Object.assign(jest.fn(decode), decode);
  return {
    download,
    decoder,
    run: (
      image: PostImage = { ...photo("c1"), mediaType: "image/png" },
      signal = new AbortController().signal,
    ) => readImage({ download, decode: decoder, types: TYPES, hintsFit }, image, signal),
  };
}

/** As in a browser from before AVIF. */
const drawsNoAvif: ImageDecoder = Object.assign(async () => decoded(), {
  draws: async (mediaType: string) => mediaType !== "image/avif",
});

const notServed = (...attempts: DownloadAttempt["outcome"][]): DownloadResult => ({
  ok: false,
  reason: "not_served",
  attempts: attempts.map((outcome) => ({ address: "https://p.test", outcome, status: null })),
});

it("hands the matched bytes to the decoder under the signed type and shows what it decoded", async () => {
  const { run, decoder } = setup({ ok: true, bytes: PNG, mediaType: "image/png" });
  expect(await run()).toEqual({
    kind: "shown",
    image: expect.objectContaining({ uri: "blob:one" }),
    // The hub's hints state 800 by 1000; the decoder found 16 by 20.
    hintsFit: false,
  });
  expect(decoder).toHaveBeenCalledWith(PNG, "image/png");
});

it("says that the hub's hints fit only where they state the decoded size", async () => {
  const sized = async () => ({ ...decoded(), width: 800, height: 1000 });
  const fitting = setup({ ok: true, bytes: PNG, mediaType: "image/png" }, sized);
  expect(await fitting.run()).toMatchObject({ kind: "shown", hintsFit: true });
  const without = setup({ ok: true, bytes: PNG, mediaType: "image/png" }, sized);
  expect(await without.run({ ...photo("c1"), mediaType: "image/png", hints: null })).toMatchObject({
    kind: "shown",
    hintsFit: false,
  });
});

it("shows a smaller version behind the same blur, and the original where the version cannot be had", async () => {
  const whole: PostImage = { ...photo("c1"), mediaType: "image/png" };
  const version = { ...whole, original: "v1", mediaType: "image/avif", whole };
  const AVIF = Uint8Array.from(Buffer.from(SMALLEST_AVIF, "base64"));
  // The hints state 800 by 1000.
  const sized = async () => ({ ...decoded(), width: 577, height: 720 });
  const small = setup({ ok: true, bytes: AVIF, mediaType: null }, sized);
  expect(await small.run(version)).toMatchObject({ kind: "shown", hintsFit: true });
  const { run, download } = setup(notServed("hash_mismatch"));
  download.mockResolvedValueOnce(notServed("hash_mismatch"));
  download.mockResolvedValueOnce({ ok: true, bytes: PNG, mediaType: "image/png" });
  expect(await run(version)).toMatchObject({ kind: "shown" });
  expect(download.mock.calls.map(([image]) => image.original)).toEqual(["v1", "c1"]);
});

it("shows a photo that came as AVIF", async () => {
  const AVIF = Uint8Array.from(Buffer.from(SMALLEST_AVIF, "base64"));
  const { run } = setup({ ok: true, bytes: AVIF, mediaType: null });
  expect(await run({ ...photo("c1"), mediaType: "image/avif" })).toMatchObject({ kind: "shown" });
});

it("fetches no original that this browser is too old to draw, and says so without another try", async () => {
  const { run, download } = setup({ ok: true, bytes: PNG, mediaType: null }, drawsNoAvif);
  const image = { ...photo("c1"), mediaType: "image/avif" };
  expect(await run(image)).toEqual({ kind: "failed", failure: "old_browser" });
  expect(download).not.toHaveBeenCalled();
  expect(canRetry("old_browser")).toBe(false);
});

it("shows the largest version in place of an original that this browser is too old to draw", async () => {
  const { run, download } = setup({ ok: true, bytes: JPEG, mediaType: null }, drawsNoAvif);
  const made = { original: "c1", size: 9, mediaType: 1, locations: [] };
  const versions = [
    { ...made, contentId: "v720", width: 576, height: 720 },
    { ...made, contentId: "v1440", width: 1152, height: 1440 },
  ];
  const image = { ...photo("c1"), mediaType: "image/avif", versions };
  expect(await run(image)).toMatchObject({ kind: "shown" });
  // One that did not arrive may on another try, so that is what the screen says.
  download.mockResolvedValue(notServed("network"));
  expect(await run(image)).toEqual({ kind: "failed", failure: "unreachable" });
  expect(await run(filesFor(image, 500)[0])).toEqual({ kind: "failed", failure: "unreachable" });
  expect(download.mock.calls.map(([file]) => file.original)).toEqual(["v1440", "v1440", "v720"]);
});

it("shows the original in place of a version that this browser is too old to draw", async () => {
  const { run, download } = setup({ ok: true, bytes: JPEG, mediaType: null }, drawsNoAvif);
  const whole: PostImage = { ...photo("c1"), mediaType: "image/jpeg" };
  const version = { ...whole, original: "v720", mediaType: "image/avif", whole };
  expect(await run(version)).toMatchObject({ kind: "shown" });
  expect(download.mock.calls.map(([file]) => file.original)).toEqual(["c1"]);
});

it("says the same of a kept story, whose photo is on this device", async () => {
  const store = keptImages({ photo: async () => PNG }, drawsNoAvif);
  const image = { ...photo("c1"), mediaType: "image/avif" };
  store.want(image);
  await waitFor(() =>
    expect(store.stateOf(image)).toEqual({ kind: "failed", failure: "old_browser", retry: false }),
  );
});

it("fetches no AVIF of a private message, which no hub has scanned", async () => {
  const { run, download } = setup({ ok: true, bytes: PNG, mediaType: null });
  const image = { ...photo("c1"), mediaType: "image/avif", open: jest.fn() };
  expect(await run(image)).toEqual({ kind: "failed", failure: "format" });
  expect(download).not.toHaveBeenCalled();
});

it.each<[string, string | null]>([
  ["a type this version does not know", null],
  ["a type the hub does not scan", "image/heic"],
])("fetches nothing for %s and says so", async (_, mediaType) => {
  const { run, download } = setup({ ok: true, bytes: PNG, mediaType: "image/png" });
  expect(await run({ ...photo("c1"), mediaType })).toEqual({ kind: "failed", failure: "format" });
  expect(download).not.toHaveBeenCalled();
});

it("fetches nothing of an image that was taken down, and says so without another try", async () => {
  const { run, download } = setup({ ok: true, bytes: PNG, mediaType: "image/png" });
  const image = { ...photo("c1"), mediaType: "image/png", removed: true };
  expect(await run(image)).toEqual({ kind: "failed", failure: "removed" });
  expect(download).not.toHaveBeenCalled();
  expect(canRetry("removed")).toBe(false);
});

it("fetches nothing on a platform without a decoder", async () => {
  const { run, download } = setup({ ok: true, bytes: PNG, mediaType: "image/png" }, null);
  expect(await run()).toEqual({ kind: "failed", failure: "platform" });
  expect(download).not.toHaveBeenCalled();
});

it("fetches nothing for an image that names no provider, and says where it is kept cannot be confirmed", async () => {
  const { run, download } = setup(notServed());
  expect(await run({ ...photo("c1"), mediaType: "image/png", locations: [] })).toEqual({
    kind: "failed",
    failure: "unlisted",
  });
  expect(download).not.toHaveBeenCalled();
  // So the image offers no "Try again", which could never help.
  expect(canRetry("unlisted")).toBe(false);
});

it.each<[string, DownloadResult, ImageFailure | "aborted"]>([
  ["no provider's addresses could be read", notServed(), "unreachable"],
  ["no answer", notServed("network"), "unreachable"],
  ["other bytes", notServed("hash_mismatch"), "altered"],
  ["another size", notServed("size_mismatch"), "altered"],
  [
    "other bytes at one address and no answer at another",
    notServed("hash_mismatch", "network"),
    "unreachable",
  ],
  ["a directory entry that does not verify", notServed("unverified_entry"), "unlisted"],
  ["an address in clear text", notServed("unsafe_address"), "unlisted"],
  [
    "other bytes behind a verified entry",
    notServed("unverified_entry", "hash_mismatch"),
    "altered",
  ],
  ["a signed size above the hub's", { ok: false, reason: "too_large", attempts: [] }, "too_large"],
  [
    "a fetch without streams",
    { ok: false, reason: "unsupported_platform", attempts: [] },
    "platform",
  ],
  ["the caller's abort", { ok: false, reason: "aborted", attempts: [] }, "aborted"],
])("ends a download that ended in %s as %s", async (_, result, expected) => {
  const { run, decoder } = setup(result);
  expect(await run()).toEqual(
    expected === "aborted" ? { kind: "aborted" } : { kind: "failed", failure: expected },
  );
  expect(decoder).not.toHaveBeenCalled();
});

it("does not decode matched bytes whose header is of another type than the signed one", async () => {
  const { run, decoder } = setup({ ok: true, bytes: PNG, mediaType: "image/jpeg" });
  expect(await run({ ...photo("c1"), mediaType: "image/jpeg" })).toEqual({
    kind: "failed",
    failure: "undecodable",
  });
  expect(decoder).not.toHaveBeenCalled();
});

it("does not decode matched bytes that state more pixels than the hub's scan accepts, and says they are too large", async () => {
  // The header of a PNG of 8193 by 8192 pixels, one more row of 8192 than the scan takes.
  const huge = png(1, 1, 1);
  new DataView(huge.buffer).setUint32(16, 8193);
  new DataView(huge.buffer).setUint32(20, 8192);
  const { run, decoder } = setup({ ok: true, bytes: huge, mediaType: "image/png" });
  expect(await run()).toEqual({ kind: "failed", failure: "too_large" });
  expect(decoder).not.toHaveBeenCalled();
});

it("says that bytes whose header states a side of 0 could not be opened, not that they are too large", async () => {
  const flat = png(1, 1, 1);
  new DataView(flat.buffer).setUint32(16, 0);
  const { run, decoder } = setup({ ok: true, bytes: flat, mediaType: "image/png" });
  expect(await run()).toEqual({ kind: "failed", failure: "undecodable" });
  expect(decoder).not.toHaveBeenCalled();
});

it("says that bytes the platform cannot decode could not be opened", async () => {
  const { run } = setup({ ok: true, bytes: PNG, mediaType: "image/png" }, async () => null);
  expect(await run()).toEqual({ kind: "failed", failure: "undecodable" });
});

it("releases an image decoded after the caller stopped waiting", async () => {
  const stop = new AbortController();
  const image = decoded();
  const { run } = setup({ ok: true, bytes: PNG, mediaType: "image/png" }, async () => {
    stop.abort();
    return image;
  });
  expect(await run(undefined, stop.signal)).toEqual({ kind: "aborted" });
  expect(image.released()).toBe(1);
});
