// The phones' decoder and their encoder of AVIF, around a platform that is
// played here: what an emulator cannot be asked. That a phone draws the file
// and makes one is in the flow `camera` (`e2e/phone/README.md`).

import { avifClaiming, png } from "@whitespace/crypto/test-png";
import { nativeAvifEncoder, nativeDecoder } from "../photos/nativePhotos";

const mockFreed = jest.fn();
const mockPixels = jest.fn();
jest.mock("expo", () => ({
  ...jest.requireActual("expo"),
  requireNativeModule: () => ({ of: mockPixels }),
}));
jest.mock("expo-image-manipulator", () => {
  const image = { width: 400, height: 300, release: () => mockFreed() };
  const context = { crop: () => context, resize: () => context, renderAsync: async () => image };
  return { ImageManipulator: { manipulate: () => context }, SaveFormat: {} };
});

beforeEach(() => jest.clearAllMocks());

it("gives an AVIF to the platform's decoder, in the size that the file states", async () => {
  expect(await nativeDecoder(avifClaiming(400, 300, 1), "image/avif")).toMatchObject({
    width: 400,
    height: 300,
  });
});

const crop = { x: 0, y: 0, width: 400, height: 300, outWidth: 400, outHeight: 300 };
const encodePhoto = jest.fn();
const encode = (signal: AbortSignal) =>
  nativeAvifEncoder(async () => ({ encodePhoto }))(
    png(400, 300, 1),
    "image/png",
    () => crop,
    signal,
  );

it("frees every bitmap before the encoder starts, which gets the pixels alone", async () => {
  const pixels = { pixels: new Uint8Array(3), width: 400, height: 300, profile: new Uint8Array() };
  mockPixels.mockResolvedValue(pixels);
  encodePhoto.mockImplementation(async () => {
    expect(mockFreed).toHaveBeenCalledTimes(2);
    return { kind: "encoded", file: new Uint8Array(7) };
  });
  const { signal } = new AbortController();
  expect(await encode(signal)).toMatchObject({ blob: { size: 7 }, width: 400, height: 300 });
  expect(encodePhoto).toHaveBeenCalledWith(pixels, signal);
});

it("reads no pixels of a photo that has left", async () => {
  expect(await encode(AbortSignal.abort())).toBeNull();
  expect(mockPixels).not.toHaveBeenCalled();
  expect(mockFreed).toHaveBeenCalledTimes(2);
});
