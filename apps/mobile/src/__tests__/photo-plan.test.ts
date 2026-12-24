// What the composer decides about a picked file before a decoder sees it,
// and the shape of the copy it publishes: the format from the first bytes,
// the limits the hub's scan sets, the nearest frame, and a crop whose copy
// matches its frame as the posts protocol counts it.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { ratioOf } from "@whitespace/crypto/image-ratio";
import {
  ASPECT_CODES,
  ASPECTS,
  cropFor,
  decodable,
  matches,
  nearestAspect,
  PICK_MAX_BYTES,
  PICTURE_MAX_BYTES,
  PICTURE_SIDES,
  PUBLISH_LONG_SIDE,
  sniff,
  withoutMetadata,
} from "../photos/plan";

const bytes = (...parts: (number[] | string)[]) =>
  Uint8Array.from(
    parts.flatMap((part) =>
      typeof part === "string" ? [...part].map((c) => c.charCodeAt(0)) : part,
    ),
  );

describe("the format of a picked file", () => {
  it.each([
    ["JPEG", bytes([0xff, 0xd8, 0xff, 0xe0])],
    ["PNG", bytes([0x89], "PNG", [0x0d, 0x0a, 0x1a, 0x0a])],
    ["WebP", bytes("RIFF", [0, 0, 0, 0], "WEBPVP8 ")],
  ])("decodes %s, read from its first bytes", (_, head) => {
    expect(sniff(head).kind).toBe("decodable");
  });

  it("names the type it decodes from the bytes, whatever the file says it is", () => {
    expect(sniff(bytes([0x89], "PNG", [0x0d, 0x0a, 0x1a, 0x0a]))).toEqual({
      kind: "decodable",
      mediaType: "image/png",
    });
  });

  it.each([
    ["GIF", bytes("GIF89a")],
    ["GIF", bytes("GIF87a")],
    ["HEIC", bytes([0, 0, 0, 24], "ftypheic")],
    ["HEIC", bytes([0, 0, 0, 24], "ftypmif1")],
    ["AVIF", bytes([0, 0, 0, 24], "ftypavif")],
    ["BMP", bytes("BM", [0, 0, 0, 0])],
    ["TIFF", bytes([0x49, 0x49, 0x2a, 0x00])],
    ["TIFF", bytes([0x4d, 0x4d, 0x00, 0x2a])],
    ["SVG", bytes('<svg xmlns="http://www.w3.org/2000/svg"/>')],
    ["SVG", bytes([0xef, 0xbb, 0xbf], '  <?xml version="1.0"?><svg/>')],
    ["SVG", bytes("<!-- a drawing -->\n<svg/>")],
  ])("refuses %s by name, before any decoder", (format, head) => {
    expect(sniff(head)).toEqual({ kind: "other", format });
  });

  it.each([
    ["text", bytes("A shopping list")],
    ["an empty file", bytes()],
    ["a cut JPEG start", bytes([0xff, 0xd8])],
    ["a video", bytes([0, 0, 0, 24], "ftypisom")],
  ])("knows %s as no image", (_, head) => {
    expect(sniff(head)).toEqual({ kind: "unknown" });
  });
});

describe("the limits of the hub's scan", () => {
  it("reads no larger file than the hub scans", () => {
    const source = readFileSync(join(__dirname, "../../../../crates/ws-ffi/src/media.rs"), "utf8");
    const match = /pub const HUB_IMAGE_MAX_BYTES: u64 = (\d+) << (\d+);/.exec(source);
    expect(match).not.toBeNull();
    expect(PICK_MAX_BYTES).toBe(Number(match?.[1]) * 2 ** Number(match?.[2]));
  });

  it("writes the picture of a page as large as the hub takes it, and no larger", () => {
    const module = "../../../../crates/modules/media/src/store/pictures.rs";
    const source = readFileSync(join(__dirname, module), "utf8");
    const bytes = /const MAX_BYTES: usize = (\d+) \* 1024;/.exec(source);
    const sides = /const SIDES: .+ = (\d+)\.\.=(\d+);/.exec(source);
    expect(PICTURE_MAX_BYTES).toBe(Number(bytes?.[1]) * 1024);
    expect(PICTURE_SIDES[0]).toBe(Number(sides?.[2]));
    expect(PICTURE_SIDES[1]).toBeGreaterThanOrEqual(Number(sides?.[1]));
  });

  it("decodes up to the hub's pixel count and no further", () => {
    expect(decodable(8192, 8192)).toBe(true);
    expect(decodable(8192, 8193)).toBe(false);
    expect(decodable(0, 10)).toBe(false);
  });
});

describe("the frame", () => {
  it("states the protocol's ratio for each code", () => {
    for (const code of ASPECT_CODES) {
      const [a, b] = ASPECTS[code];
      expect(a / b).toBe(ratioOf(code));
    }
  });

  it.each([
    [1000, 1000, 1],
    [4000, 3000, 5],
    [3000, 4000, 3],
    [1080, 1350, 2],
    [1920, 1080, 6],
    [1080, 1920, 4],
    // Wider than 16:9 and taller than 9:16 take the widest and the tallest.
    [3000, 1000, 6],
    [1000, 3000, 4],
  ] as const)("of a photo of %i by %i is the nearest, code %i", (width, height, code) => {
    expect(nearestAspect(width, height)).toBe(code);
  });

  it("matches as section 10.5 counts it: one side rounded, nothing more", () => {
    expect(matches(1080, 1350, 2)).toBe(true);
    expect(matches(7, 6, 1)).toBe(false);
    expect(matches(1215, 2160, 4)).toBe(true);
    expect(matches(1216, 2160, 4)).toBe(false);
  });
});

describe("the crop", () => {
  it("keeps the centre of the photo and the most of it the frame allows", () => {
    expect(cropFor(4000, 3000, 1)).toEqual({
      x: 500,
      y: 0,
      width: 3000,
      height: 3000,
      outWidth: 2160,
      outHeight: 2160,
    });
    expect(cropFor(1000, 2000, 2)).toMatchObject({ x: 0, y: 375, width: 1000, height: 1250 });
  });

  it("never scales a small photo up", () => {
    expect(cropFor(640, 480, 5)).toMatchObject({ outWidth: 640, outHeight: 480 });
    expect(cropFor(1, 1, 1)).toMatchObject({ outWidth: 1, outHeight: 1 });
  });

  it("writes copies whose long side is at most the published one", () => {
    expect(cropFor(12_000, 4000, 6)).toMatchObject({
      outWidth: PUBLISH_LONG_SIDE,
      outHeight: 1215,
    });
  });

  it("gives a copy that matches its frame for every frame and many sizes", () => {
    const misses: string[] = [];
    for (let width = 1; width <= 4000; width += 37) {
      for (let height = 1; height <= 4000; height += 53) {
        for (const code of ASPECT_CODES) {
          const crop = cropFor(width, height, code);
          const inside =
            crop.x >= 0 &&
            crop.y >= 0 &&
            crop.x + crop.width <= width + 1e-9 &&
            crop.y + crop.height <= height + 1e-9;
          const sized =
            crop.outWidth >= 1 &&
            crop.outHeight >= 1 &&
            Math.max(crop.outWidth, crop.outHeight) <= PUBLISH_LONG_SIDE &&
            Number.isInteger(crop.outWidth) &&
            Number.isInteger(crop.outHeight);
          if (!inside || !sized || !matches(crop.outWidth, crop.outHeight, code)) {
            misses.push(`${width}x${height} as ${code}`);
          }
        }
      }
    }
    expect(misses).toEqual([]);
  });
});

describe("the copy without metadata", () => {
  const segment = (marker: number, body: string) => [
    0xff,
    marker,
    0,
    body.length + 2,
    ...bytes(body),
  ];
  const picture = [0xff, 0xda, 0, 2, 0xff, 0xe1, 0, 9, 0xff, 0xd9];
  const jfif = "JFIF\0\x01\x01\0\0\x01\0\x01";
  const start = [0xff, 0xd8, ...segment(0xe0, `${jfif}\0\0`)];

  it("keeps the picture, its header and its colours, and drops every other block", () => {
    const colours = [...segment(0xe2, "ICC_PROFILE\0p"), ...segment(0xee, "Adobe\0d1122t")];
    const personal = [
      ...segment(0xe1, "Exif GPS 52.5 13.4"),
      ...segment(0xe1, "http://ns.adobe.com/xap/ owner"),
      ...segment(0xed, "Photoshop byline"),
      ...segment(0xef, "maker"),
      // Thumbnails, which can show what the crop left out.
      ...segment(0xe0, "JFXX\0thumbnail"),
      ...segment(0xe0, `${jfif}\x01\x01rgb`),
      ...segment(0xe2, "MPF\0second picture"),
      // A fill byte before a marker.
      0xff,
      ...segment(0xe1, "Exif after a fill byte"),
      ...segment(0xfe, "a comment"),
    ];
    const tables = segment(0xdb, "table");
    const file = bytes([...start, ...personal, ...colours, ...personal, ...tables, ...picture]);
    // Past the start of the scan the bytes are the picture, whatever they look like.
    expect(withoutMetadata(file)).toEqual(bytes([...start, ...colours, ...tables, ...picture]));
  });

  it.each([
    ["no JPEG", bytes([0x89], "PNG")],
    ["a file cut inside a block", bytes([...start, 0xff, 0xe1, 1, 0, 1])],
    ["a block shorter than its length", bytes([...start, 0xff, 0xe1, 0, 1])],
    ["a file cut inside the last block", bytes([...start, 0xff, 0xda, 0, 9, 1])],
    ["a file without a picture", bytes(start)],
  ])("gives nothing of %s", (_, file) => {
    expect(withoutMetadata(file)).toBeNull();
  });
});
