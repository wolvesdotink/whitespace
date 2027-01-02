// The photo kit of the memory API: the app's own `preparePhoto` over an
// encoder that writes no pixels. It reads the size the picked file's header
// states, asks for the crop as the platform's encoder does, and writes a
// small JPEG-shaped file that names its source and crop, so two photos or
// two frames give two content ids. It records every copy it wrote and every
// address the composer freed. Test images come from `png` of
// `@whitespace/crypto/test-png`.

import { createHash } from "node:crypto";
import { scannedSize } from "@whitespace/crypto/image-header";
import { avifClaiming } from "@whitespace/crypto/test-png";
import { type AvifEncoder, AvifPhotos } from "../photos/photoFile";
import {
  type EncodedPhoto,
  type PhotoEncoder,
  type PickedPhoto,
  preparePhoto,
} from "../photos/prepare";
import type { PhotoKit } from "../session/controller";

/** With `avif` the kit writes AVIFs too, as on a phone, which are smaller than its JPEGs. */
export function memoryPhotos({ avif = false } = {}) {
  /** The copies the encoder wrote, in order. */
  const written: Blob[] = [];
  /** The addresses of copies, in the order they were made. */
  const made: string[] = [];
  /** The addresses the composer freed, in order. */
  const revoked: string[] = [];
  /** What the next pick answers, in order; each pick takes one entry. */
  const picks: (readonly PickedPhoto[] | Promise<readonly PickedPhoto[]>)[] = [];
  /** Sources the encoder fails on, as a platform that cannot decode them. */
  const failing = new Set<Blob>();
  let copies = 0;

  const encode: PhotoEncoder = async (bytes, mediaType, crop) => {
    if ([...failing].some((blob) => blob.size === bytes.length)) return null;
    const size = scannedSize(bytes, mediaType);
    if (size === null) return null;
    const plan = crop(size.width, size.height);
    const digest = createHash("sha256").update(bytes).digest("hex");
    const body = new TextEncoder().encode(
      `${avif ? " ".repeat(500) : ""}copy of ${digest} at ${plan.x},${plan.y} ${plan.width}x${plan.height} to ${plan.outWidth}x${plan.outHeight}`,
    );
    const blob = new Blob([Uint8Array.of(0xff, 0xd8, 0xff, 0xe0), body], { type: "image/jpeg" });
    written.push(blob);
    copies += 1;
    const uri = `memory-copy:${copies}`;
    made.push(uri);
    let freed = false;
    const photo: EncodedPhoto = {
      blob,
      width: plan.outWidth,
      height: plan.outHeight,
      uri,
      release: () => {
        if (freed) return;
        freed = true;
        revoked.push(uri);
      },
    };
    return photo;
  };

  /** The signal of each AVIF that was begun, in order. */
  const begun: AbortSignal[] = [];
  /** What the next AVIFs come to, each with the file as it would be. */
  const avifSteps: ((file: Blob) => Promise<Blob | null> | Blob | null)[] = [];
  const encodeAvif: AvifEncoder = async (bytes, mediaType, crop, signal) => {
    begun.push(signal);
    const copy = await encode(bytes, mediaType, crop);
    if (copy === null) return null;
    made.pop();
    written.pop();
    const { width, height } = copy;
    const file = new Blob([avifClaiming(width, height, begun.length), new Uint8Array(40)]);
    const blob = await (avifSteps.shift() ?? ((same) => same))(file);
    return blob && { blob, width, height, uri: "", release: () => {} };
  };
  const contentId = (bytes: Uint8Array) => createHash("sha256").update(bytes).digest("hex");

  const kit: PhotoKit = {
    ...(avif && { avif: new AvifPhotos(encodeAvif, contentId, { refusesAvif: false }) }),
    pick: async () => (await picks.shift()) ?? [],
    prepare: (source, aspect, longSide) =>
      preparePhoto(source, aspect, { encode, contentId }, longSide),
  };

  return {
    kit,
    written,
    made,
    revoked,
    begun,
    avifSteps,
    /** Answers the next pick with these files. */
    pick(...files: PickedPhoto[]) {
      picks.push(files);
    },
    /**
     * Keeps the next pick open, as a chooser the person has not closed yet,
     * until the returned function answers it with `files`.
     */
    holdPick(): (...files: PickedPhoto[]) => void {
      let answer: (files: readonly PickedPhoto[]) => void = () => {};
      picks.push(
        new Promise<readonly PickedPhoto[]>((resolve) => {
          answer = resolve;
        }),
      );
      return (...files) => answer(files);
    },
    /** Makes the encoder fail on a source of this size, as a decoder that gives up. */
    fail(source: Blob) {
      failing.add(source);
    },
  };
}
