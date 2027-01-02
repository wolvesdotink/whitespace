// Which file of a photo a screen loads: the original, or one of the smaller
// versions the hub made and signed (storage protocol section 9.4).

import type { ImageVersion } from "@whitespace/crypto";
import type { Wish } from "@whitespace/crypto/feed";
import type { PostImage } from "./read";

/**
 * The MIME types of smaller versions by their media type code (section 7.1).
 * The hub makes an AVIF, or a JPEG where it has no encoder for that.
 */
export const VERSION_TYPES: Readonly<Record<number, string>> = {
  1: "image/jpeg",
  4: "image/avif",
};

/** How much smaller than its frame a version may be. Nobody sees a twentieth. */
const SHORT = 1.05;

/**
 * The files of `image` with enough pixels for a frame `width` pixels wide,
 * the smallest first and the original last. Who spares data gets half the
 * pixels, and who wants the best the original alone. A version is an image of its own
 * to the store, with the original as its `whole`.
 */
export function filesFor(
  image: PostImage,
  width: number,
  wish: Wish = "automatic",
): readonly PostImage[] {
  if (wish === "best") return [image];
  const least = wish === "sparing" ? width / 2 : width;
  const { versions = [] } = image;
  const enough = versions.filter(
    (one) => one.width * SHORT >= least && one.height * SHORT >= least / image.ratio,
  );
  const files = enough.sort((a, b) => a.width - b.width).map((one) => fileOf(image, one));
  return [...files, image];
}

/** The largest smaller version of `image`, for a device that cannot draw the original. */
export function largestVersion(image: PostImage): PostImage | undefined {
  const [largest] = [...(image.versions ?? [])].sort((a, b) => b.width - a.width);
  return largest && fileOf(image, largest);
}

function fileOf(image: PostImage, { contentId, size, mediaType }: ImageVersion): PostImage {
  const { versions: _, ...whole } = image;
  return {
    ...whole,
    original: contentId,
    size,
    mediaType: VERSION_TYPES[mediaType] ?? null,
    whole: image,
  };
}
