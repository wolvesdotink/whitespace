// The web build's image decoder: verified bytes in a Blob of the signed type,
// an object address for it, and the browser's decoder, asked to finish
// before the address goes to the screen, so the image paints at once.

import type { DecodedImage, ImageDecoder } from "./read";

/**
 * Decodes in an `HTMLImageElement` that is never attached to the page. The
 * address lives until `release`, which the owner of downloaded images calls
 * once no screen shows the image: revoked earlier, a list that draws the
 * image again would show it broken; never revoked, the page keeps the bytes
 * until it closes.
 */
export const webDecoder: ImageDecoder = async (bytes, mediaType) => {
  // A Blob takes only arrays over an `ArrayBuffer`.
  const blob = new Blob([new Uint8Array(bytes)], { type: mediaType });
  const uri = URL.createObjectURL(blob);
  let released = false;
  const release = () => {
    if (released) return;
    released = true;
    URL.revokeObjectURL(uri);
  };
  const element = new Image();
  element.decoding = "async";
  element.src = uri;
  try {
    await element.decode();
  } catch {
    release();
    return null;
  }
  const decoded: DecodedImage = {
    uri,
    width: element.naturalWidth,
    height: element.naturalHeight,
    bytes: blob.size,
    release,
  };
  return decoded;
};
