// The web build's image decoder, in a DOM whose image element and object
// addresses stand in for the browser's: the Blob carries the signed type,
// an address that fails to decode is revoked at once, and a decoded one
// lives until its owner releases it, once.

import { webDecoder, webDrawsAvif } from "@whitespace/crypto/web-decoder";
import { loadPhotoEncoder } from "@whitespace/crypto/web-photo";
import { webAvifEncoder } from "../photos/webPhotos";

jest.mock("@whitespace/crypto/web-photo", () => ({ loadPhotoEncoder: jest.fn() }));

const made: Blob[] = [];
const revoked: string[] = [];
let decodes = true;

beforeEach(() => {
  made.length = 0;
  revoked.length = 0;
  decodes = true;
  Object.assign(URL, {
    createObjectURL: (blob: Blob) => {
      made.push(blob);
      return `blob:test/${made.length}`;
    },
    revokeObjectURL: (uri: string) => {
      revoked.push(uri);
    },
  });
  Object.defineProperty(HTMLImageElement.prototype, "decode", {
    configurable: true,
    value: async () => {
      if (!decodes) throw new DOMException("cannot decode", "EncodingError");
    },
  });
  Object.defineProperty(HTMLImageElement.prototype, "naturalWidth", {
    configurable: true,
    get: () => 640,
  });
  Object.defineProperty(HTMLImageElement.prototype, "naturalHeight", {
    configurable: true,
    get: () => 800,
  });
});

const BYTES = Uint8Array.of(1, 2, 3, 4, 5);

it("puts the bytes in a Blob of the signed type and reports the decoded size and the encoded bytes", async () => {
  const image = await webDecoder(BYTES, "image/webp");
  expect(made[0]?.type).toBe("image/webp");
  expect(made[0]?.size).toBe(5);
  expect(image).toMatchObject({ uri: "blob:test/1", width: 640, height: 800, bytes: 5 });
  expect(revoked).toEqual([]);
});

it("revokes the address of bytes the browser cannot decode and gives nothing", async () => {
  decodes = false;
  expect(await webDecoder(BYTES, "image/png")).toBeNull();
  expect(revoked).toEqual(["blob:test/1"]);
});

it("revokes the address once on release, however often it is released", async () => {
  const image = await webDecoder(BYTES, "image/png");
  image?.release();
  image?.release();
  expect(revoked).toEqual(["blob:test/1"]);
});

it("says of every other type that the browser draws it, without asking it", async () => {
  decodes = false;
  expect(await webDecoder.draws?.("image/jpeg")).toBe(true);
  expect(made).toEqual([]);
});

it("writes no AVIF and fetches no encoder where the browser would not show the person their own photo", async () => {
  decodes = false;
  const crop = () => ({ x: 0, y: 0, width: 1, height: 1, outWidth: 1, outHeight: 1 });
  const { signal } = new AbortController();
  expect(await webAvifEncoder(BYTES, "image/png", crop, signal)).toBeNull();
  expect(loadPhotoEncoder).not.toHaveBeenCalled();
});

it("asks the browser about AVIF again after a no, which may pass, and never after a yes", async () => {
  decodes = false;
  // Who asks at the same time shares one check.
  expect(await Promise.all([webDrawsAvif(), webDecoder.draws?.("image/avif")])).toEqual([
    false,
    false,
  ]);
  expect(made.map(({ type }) => type)).toEqual(["image/avif"]);
  decodes = true;
  expect(await webDecoder.draws?.("image/avif")).toBe(true);
  decodes = false;
  expect(await webDrawsAvif()).toBe(true);
  expect(made).toHaveLength(2);
  expect(revoked).toEqual(["blob:test/1", "blob:test/2"]);
});
