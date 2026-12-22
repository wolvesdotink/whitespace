// From a picked file to the copy the composer publishes: each kind of
// refused file is refused before a decoder sees it, and a copy is accepted
// only when the encoder wrote exactly the crop asked for, as a JPEG.

import { png, pngClaiming } from "@whitespace/crypto/test-png";
import type { Crop } from "../photos/plan";
import { type PhotoEncoder, type PhotoTools, preparePhoto } from "../photos/prepare";

const contentId = (data: Uint8Array) => `id-${data.length}-${data[data.length - 1] ?? 0}`;

/** An encoder that records what it got and writes what `write` makes of the crop. */
function encoder(
  write: (crop: Crop) => { bytes: Uint8Array<ArrayBuffer>; width: number; height: number },
) {
  const got: { mediaType: string; size: number }[] = [];
  const released: number[] = [];
  const encode: PhotoEncoder = async (source, mediaType, crop) => {
    got.push({ mediaType, size: source.length });
    const asked = crop(400, 300);
    const out = write(asked);
    return {
      blob: new Blob([out.bytes]),
      width: out.width,
      height: out.height,
      uri: "memory:copy",
      release: () => released.push(1),
    };
  };
  return { tools: { encode, contentId } satisfies PhotoTools, got, released };
}

const JPEG_START = [0xff, 0xd8, 0xff, 0xe0];
const asJpeg = (crop: Crop) => ({
  bytes: Uint8Array.of(...JPEG_START, 1, 2, 3),
  width: crop.outWidth,
  height: crop.outHeight,
});

describe("a picked file", () => {
  it("becomes a JPEG copy in the nearest frame, named by the copy's own bytes", async () => {
    const { tools, got } = encoder(asJpeg);
    const prep = await preparePhoto(new Blob([png(400, 300, 1)]), null, tools);
    expect(prep).toMatchObject({
      ok: true,
      photo: { mediaType: "image/jpeg", width: 400, height: 300, aspect: 5, size: 7 },
    });
    expect(prep.ok && prep.photo.contentId).toBe(contentId(Uint8Array.of(...JPEG_START, 1, 2, 3)));
    expect(got).toEqual([{ mediaType: "image/png", size: png(400, 300, 1).length }]);
  });

  it("takes the frame the person chose", async () => {
    const { tools } = encoder(asJpeg);
    const prep = await preparePhoto(new Blob([png(400, 300, 1)]), 1, tools);
    expect(prep).toMatchObject({ ok: true, photo: { aspect: 1, width: 300, height: 300 } });
  });
});

const ascii = (text: string) => [...text].map((char) => char.charCodeAt(0));
// A JPEG of 400 by 300: an Exif block with a preview that has its own end, the frame, the scan.
const jpeg = Uint8Array.of(
  ...[0xff, 0xd8, 0xff, 0xe1, 0, 8, 0xff, 0xd8, 1, 2, 0xff, 0xd9],
  ...[0xff, 0xc0, 0, 8, 8, 300 >> 8, 300 & 255, 400 >> 8, 400 & 255, 1],
  // Markers without a length, which are legal before the scan.
  ...[0xff, 0x01, 0xff, 0xd0],
  ...[0xff, 0xda, 0, 2, 7, 0xd9, 0xff, 0, 7, 0xff, 0xd9],
);
const webp = Uint8Array.of(
  ...[...ascii("RIFF"), 24, 0, 0, 0, ...ascii("WEBPVP8X"), 10, 0, 0, 0],
  ...[0, 0, 0, 0, 399 & 255, 399 >> 8, 0, 299 & 255, 299 >> 8, 0, 0, 0],
);

describe("a file that is cut off", () => {
  it.each([
    ["JPEG", jpeg, 2],
    ["PNG", png(400, 300, 1), 12],
    ["WebP", webp, 1],
  ] as const)("is refused as unreadable, and whole it is taken: %s", async (_, whole, missing) => {
    const { tools } = encoder(asJpeg);
    expect(await preparePhoto(new Blob([whole]), null, tools)).toMatchObject({ ok: true });
    const cut = new Blob([whole.slice(0, -missing)]);
    expect(await preparePhoto(cut, null, tools)).toEqual({
      ok: false,
      refusal: { kind: "undecodable" },
    });
  });
});

describe("a refused file", () => {
  it.each([
    ["text", new Blob(["Not a photo at all"]), { kind: "not_image" }],
    ["a GIF", new Blob(["GIF89a........"]), { kind: "format", format: "GIF" }],
    [
      "an SVG",
      new Blob(['<svg xmlns="http://www.w3.org/2000/svg"><script/></svg>']),
      { kind: "format", format: "SVG" },
    ],
    [
      "a HEIC",
      new Blob([Uint8Array.of(0, 0, 0, 24), "ftypheic...."]),
      { kind: "format", format: "HEIC" },
    ],
    [
      "a PNG that states more pixels than the hub scans",
      new Blob([pngClaiming(9000, 9000)]),
      { kind: "too_many_pixels" },
    ],
    ["a PNG without a header", new Blob([png(4, 4, 1).subarray(0, 12)]), { kind: "undecodable" }],
  ] as const)("is refused as %s and no decoder sees it", async (_, file, refusal) => {
    const { tools, got } = encoder(asJpeg);
    expect(await preparePhoto(file, null, tools)).toEqual({ ok: false, refusal });
    expect(got).toEqual([]);
  });

  it("is refused unread when it is larger than the hub scans", async () => {
    const { tools, got } = encoder(asJpeg);
    const head = png(4, 4, 1);
    const huge = new Blob([head, new ArrayBuffer(64 * 2 ** 20)]);
    expect(await preparePhoto(huge, null, tools)).toEqual({
      ok: false,
      refusal: { kind: "too_large" },
    });
    expect(got).toEqual([]);
  });

  it("is refused when the platform cannot decode it", async () => {
    const tools: PhotoTools = { encode: async () => null, contentId };
    expect(await preparePhoto(new Blob([png(4, 4, 1)]), null, tools)).toEqual({
      ok: false,
      refusal: { kind: "undecodable" },
    });
  });
});

describe("a copy too small in one direction", () => {
  /** An encoder that decodes a photo of `width` by `height` and writes the crop it is asked for. */
  const decodingAt = (width: number, height: number) => {
    const released: number[] = [];
    const tools: PhotoTools = {
      encode: async (_source, _type, crop) => {
        const asked = crop(width, height);
        return {
          blob: new Blob([Uint8Array.of(...JPEG_START)]),
          width: asked.outWidth,
          height: asked.outHeight,
          uri: "memory:copy",
          release: () => released.push(1),
        };
      },
      contentId,
    };
    return { tools, released };
  };

  it.each([
    ["a strip of 1 by 20,000", 1, 20_000, null],
    ["a strip 63 pixels across", 63, 20_000, null],
    ["a strip of 20,000 by 1", 20_000, 1, null],
    ["a strip 63 pixels tall", 20_000, 63, null],
    ["a wide photo in a tall frame", 400, 100, 4],
  ] as const)("is refused and freed: %s", async (_, width, height, aspect) => {
    const { tools, released } = decodingAt(width, height);
    expect(await preparePhoto(new Blob([png(4, 4, 1)]), aspect, tools)).toEqual({
      ok: false,
      refusal: { kind: "too_small" },
    });
    expect(released).toEqual([1]);
  });

  it("is taken from 64 pixels across", async () => {
    const { tools } = decodingAt(64, 20_000);
    expect(await preparePhoto(new Blob([png(4, 4, 1)]), null, tools)).toMatchObject({
      ok: true,
      photo: { aspect: 4, width: 64, height: 114 },
    });
  });

  it("is taken from 64 pixels tall", async () => {
    const { tools } = decodingAt(20_000, 64);
    expect(await preparePhoto(new Blob([png(4, 4, 1)]), null, tools)).toMatchObject({
      ok: true,
      photo: { height: 64 },
    });
  });
});

describe("a copy the encoder got wrong", () => {
  it.each([
    ["another size than the crop", (crop: Crop) => ({ ...asJpeg(crop), width: crop.outWidth + 1 })],
    ["a PNG", (crop: Crop) => ({ ...asJpeg(crop), bytes: png(crop.outWidth, crop.outHeight, 1) })],
  ])("is refused and freed: %s", async (_, write) => {
    const { tools, released } = encoder(write);
    expect(await preparePhoto(new Blob([png(400, 300, 1)]), null, tools)).toEqual({
      ok: false,
      refusal: { kind: "undecodable" },
    });
    expect(released).toEqual([1]);
  });

  it("is refused when it is one pixel narrower than the crop, though that still fits the frame", async () => {
    // A 3:4 crop 2158 high is 1618.5 wide, so the copy is 1619 by 2158;
    // 1618 by 2158 matches 3:4 as section 10.5 counts it, but it is not
    // what the crop asked for.
    const released: number[] = [];
    const tools: PhotoTools = {
      encode: async (_source, _type, crop) => {
        const asked = crop(2000, 2158);
        expect([asked.outWidth, asked.outHeight]).toEqual([1619, 2158]);
        return {
          blob: new Blob([Uint8Array.of(...JPEG_START)]),
          width: asked.outWidth - 1,
          height: asked.outHeight,
          uri: "memory:copy",
          release: () => released.push(1),
        };
      },
      contentId,
    };
    expect(await preparePhoto(new Blob([png(400, 300, 1)]), 3, tools)).toEqual({
      ok: false,
      refusal: { kind: "undecodable" },
    });
    expect(released).toEqual([1]);
  });

  it("is refused when the encoder never asked for the crop", async () => {
    const released: number[] = [];
    const tools: PhotoTools = {
      encode: async () => ({
        blob: new Blob([Uint8Array.of(...JPEG_START)]),
        width: 400,
        height: 300,
        uri: "memory:copy",
        release: () => released.push(1),
      }),
      contentId,
    };
    expect(await preparePhoto(new Blob([png(400, 300, 1)]), null, tools)).toMatchObject({
      ok: false,
    });
    expect(released).toEqual([1]);
  });
});
