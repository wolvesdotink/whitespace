// The web build's image decoder: verified bytes in a Blob of the signed type,
// an object address for it, and the browser's decoder, asked to finish
// before the address goes to the screen, so the image paints at once.

/**
 * An image ready to draw. `release` frees what holds it, such as an object
 * address on the web; the owner calls it once, when no screen shows it.
 */
export type DecodedImage = {
  readonly uri: string;
  /** The size as the platform shows it, after any orientation. */
  readonly width: number;
  readonly height: number;
  /**
   * The encoded bytes held for it, for the owner's budget. What the platform
   * holds decoded while it draws the image is its own and not counted.
   */
  readonly bytes: number;
  /** Those bytes, until `release`. */
  readonly read?: () => Promise<ArrayBuffer>;
  readonly release: () => void;
};

/**
 * Hands verified bytes of the stated type to the platform's decoder, or
 * resolves `null` when it cannot decode them. The web build's is
 * `webDecoder` below. The native builds will need one that writes the bytes to
 * a file in the cache folder and deletes it on `release`.
 */
export type ImageDecoder = (bytes: Uint8Array, mediaType: string) => Promise<DecodedImage | null>;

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
    read: () => blob.arrayBuffer(),
    release,
  };
  return decoded;
};
