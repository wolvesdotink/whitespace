// The web build's photo picker and encoder. The picker is the browser's file
// input, which hands the page only the files the person chose and needs no
// permission to anything else. The encoder decodes with the browser's own
// decoder, turned by the file's orientation, and writes a new JPEG from the
// pixels, so the copy carries no byte of the picked file.

import type { Crop } from "./plan";
import { PUBLISH_QUALITY, PUBLISH_TYPE, withoutMetadata } from "./plan";
import type { EncodedPhoto, PhotoEncoder, PickedPhoto } from "./prepare";

/**
 * The types the browser's picker offers: the ones the composer decodes. A
 * person can still pick another file through "All files", and the composer
 * refuses it by its bytes (`sniff`).
 */
const ACCEPT = "image/jpeg,image/png,image/webp";

/** Opens the browser's file picker for photos, or with `multiple` false for one. */
export function webPickPhotos(multiple = true): Promise<readonly PickedPhoto[]> {
  return pickFiles(ACCEPT, multiple);
}

/** `SessionEnvironment.pickSmallFile` for a file of text. */
export async function webPickSmallFile(most: number): Promise<Uint8Array | null> {
  const [picked] = await pickFiles(".txt,text/plain", false);
  if (picked === undefined) return null;
  return picked.blob.size > most
    ? new Uint8Array()
    : new Uint8Array(await picked.blob.arrayBuffer());
}

/** A picked file, which the browser reads from the disk only as the page asks for its bytes. */
type PickedFile = { readonly name: string; readonly blob: File };

/** Whether a file input can open the camera of this device, as the browsers of phones do. */
export const takesFromCamera = () => "capture" in HTMLInputElement.prototype;

/**
 * Opens the browser's file picker for the types `accept` names, and resolves the files chosen, in their order, or none when the
 * person cancels. The input
 * is attached while it is open, since some browsers open no picker for a
 * detached one, and removed once it answered. With `capture` the browser of a
 * phone opens the camera instead (`takesFromCamera`).
 */
export function pickFiles(
  accept: string,
  multiple: boolean,
  capture = false,
): Promise<readonly PickedFile[]> {
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = accept;
    input.multiple = multiple;
    input.hidden = true;
    if (capture) input.setAttribute("capture", "environment");
    const done = (files: readonly PickedFile[]) => {
      input.remove();
      resolve(files);
    };
    input.addEventListener(
      "change",
      () => done(Array.from(input.files ?? [], (file) => ({ name: file.name, blob: file }))),
      { once: true },
    );
    input.addEventListener("cancel", () => done([]), { once: true });
    document.body.append(input);
    input.click();
  });
}

/**
 * Decodes with `createImageBitmap`, which applies a JPEG's EXIF
 * orientation as the hub's scan does. Every browser we support does so by
 * default, and Safari before 17.2 throws where `imageOrientation: "from-image"` asks for it.
 * It draws the crop on a canvas of the copy's size over white, so a
 * transparent part shows as on a light page, and encodes it with the
 * browser's JPEG encoder at `PUBLISH_QUALITY`. A canvas holds pixels only,
 * so the copy carries nothing of the picked file's metadata, and what the
 * encoder adds goes too, apart from the header, the colour profile and the
 * colour transform. The pixels are upright already, so the copy needs no
 * orientation. Animated PNG and WebP files give their first frame.
 */
export const webPhotoEncoder: PhotoEncoder = async (source, mediaType, crop) => {
  let bitmap: ImageBitmap;
  try {
    const blob = new Blob([source], { type: mediaType });
    bitmap = await createImageBitmap(blob);
  } catch {
    return null;
  }
  try {
    return await writeJpeg(bitmap, crop(bitmap.width, bitmap.height));
  } catch {
    return null;
  } finally {
    bitmap.close();
  }
};

/** Draws the part of `source` that `plan` names, and writes it as `webPhotoEncoder` says. */
export async function writeJpeg(
  source: CanvasImageSource,
  plan: Crop,
): Promise<EncodedPhoto | null> {
  const canvas = document.createElement("canvas");
  canvas.width = plan.outWidth;
  canvas.height = plan.outHeight;
  const context = canvas.getContext("2d", { alpha: false });
  if (context === null) return null;
  context.fillStyle = "#ffffff";
  context.fillRect(0, 0, plan.outWidth, plan.outHeight);
  context.imageSmoothingEnabled = true;
  context.imageSmoothingQuality = "high";
  context.drawImage(
    source,
    plan.x,
    plan.y,
    plan.width,
    plan.height,
    0,
    0,
    plan.outWidth,
    plan.outHeight,
  );
  const written = await new Promise<Blob | null>((resolve) =>
    canvas.toBlob(resolve, PUBLISH_TYPE, PUBLISH_QUALITY),
  );
  // A canvas of no size gives its pixels back at once rather than at
  // the next collection.
  canvas.width = 0;
  canvas.height = 0;
  const bytes = written && withoutMetadata(new Uint8Array(await written.arrayBuffer()));
  if (bytes === null) return null;
  const blob = new Blob([bytes], { type: PUBLISH_TYPE });
  const uri = URL.createObjectURL(blob);
  let released = false;
  const encoded: EncodedPhoto = {
    blob,
    width: plan.outWidth,
    height: plan.outHeight,
    uri,
    release: () => {
      if (released) return;
      released = true;
      URL.revokeObjectURL(uri);
    },
  };
  return encoded;
}
