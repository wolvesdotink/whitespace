// The photo picker, the encoder and the image decoder of the iOS and Android
// builds. All three work through files in the app's cache folder, which no
// other app reads. Each file goes as soon as nothing needs it, and what a run
// that ended early left behind goes at the next start (`clearImages`).

import { scannedSize } from "@whitespace/crypto/image-header";
import type * as PhoneEncoder from "@whitespace/crypto/phone-photo";
import type { ImageDecoder } from "@whitespace/crypto/web-decoder";
import { requireNativeModule } from "expo";
import { Directory, File, Paths } from "expo-file-system";
import { ImageManipulator, type ImageRef, SaveFormat } from "expo-image-manipulator";
import {
  getCameraPermissionsAsync,
  type ImagePickerAsset,
  type ImagePickerOptions,
  launchCameraAsync,
  launchImageLibraryAsync,
  requestCameraPermissionsAsync,
  UIImagePickerPreferredAssetRepresentationMode,
} from "expo-image-picker";
import { Platform } from "react-native";
import type { KeyValue } from "../stories/opened";
import { type Camera, type CameraUse, SHOT_NAME } from "./camera";
import type { AvifEncoder } from "./photoFile";
import { PICK_MAX_BYTES, PUBLISH_QUALITY, sniff, withoutMetadata } from "./plan";
import {
  type EncodedPhoto,
  type FileBytes,
  inMemory,
  type PhotoEncoder,
  type PickedPhoto,
} from "./prepare";

const FOLDER = "whitespace-images";

/** Deletes every image this app, its picker and its encoder keep in the cache folder. */
export function clearImages(): void {
  for (const name of [FOLDER, "ImagePicker", "ImageManipulator"]) {
    const folder = new Directory(Paths.cache, name);
    if (folder.exists) folder.delete();
  }
}

let files = 0;

async function cacheFile(bytes: Uint8Array): Promise<File> {
  files += 1;
  const file = new File(Paths.cache, FOLDER, `${files}`);
  file.create({ intermediates: true, overwrite: true });
  // A decoder that starts before the bytes are in the file finds no image.
  await file.write(bytes);
  return file;
}

export function discard(file: File): void {
  try {
    file.delete();
  } catch {
    // It is gone: the system clears the cache folder too.
  }
}

export async function readPart(
  file: File,
  start: number,
  end: number,
): Promise<Uint8Array<ArrayBuffer>> {
  const handle = file.open();
  try {
    handle.offset = start;
    return new Uint8Array(await handle.readBytes(end - start));
  } finally {
    handle.close();
  }
}

type Size = { readonly width: number; readonly height: number };

/**
 * A picked file, read from the disk when its bytes are needed: ten large
 * ones do not fit in memory. A HEIC photo reads as the JPEG that takes its
 * place at the first read.
 */
function onDisk(picked: File, stated: Size): FileBytes {
  let ready: Promise<File> | undefined;
  const readable = () => {
    ready ??= heicAsJpeg(picked, stated);
    return ready;
  };
  return {
    size: picked.size,
    arrayBuffer: async () => (await readable()).arrayBuffer(),
    slice: (start, end) => ({
      arrayBuffer: async () => (await readPart(await readable(), start, end)).buffer,
    }),
    release: () => {
      discard(picked);
      void ready?.then(discard, () => undefined);
    },
  };
}

/**
 * The JPEG the platform makes of a HEIC photo. Any other file stays as it
 * is, and so does a HEIC photo that is too large or that the platform
 * cannot decode, as Android before version 9 and some later phones: the app
 * then refuses it by the name of its format.
 */
async function heicAsJpeg(file: File, stated: Size): Promise<File> {
  const kind = sniff(await readPart(file, 0, 16));
  if (kind.kind !== "other" || kind.format !== "HEIC" || !(stated.width * stated.height > 0)) {
    return file;
  }
  if (file.size > PICK_MAX_BYTES) return file;
  try {
    const decoded = await decode(file, stated, DECODE_PIXELS);
    try {
      const white = await overWhite(decoded);
      const saved = await white.saveAsync({ format: SaveFormat.JPEG, compress: 1 });
      if (white !== decoded) white.release();
      discard(file);
      return new File(saved.uri);
    } finally {
      decoded.release();
    }
  } catch {
    return file;
  }
}

/**
 * The system's photo picker, which runs outside the app and hands over only
 * the photos the person chose, so it needs no permission. iOS hands over a
 * HEIC photo as a JPEG, Android as it is.
 */
export async function nativePickPhotos(multiple = true): Promise<readonly PickedPhoto[]> {
  const picked = await launchImageLibraryAsync({
    mediaTypes: ["images"],
    allowsMultipleSelection: multiple,
    orderedSelection: multiple,
    preferredAssetRepresentationMode: UIImagePickerPreferredAssetRepresentationMode.Compatible,
  });
  return (picked.assets ?? []).map(({ uri, fileName, width, height }) => {
    const file = new File(uri);
    return { name: fileName ?? file.name, blob: onDisk(file, { width, height }) };
  });
}

type Shown = Pick<ImagePickerAsset, "uri" | "width" | "height">;

function shotOf({ uri, width, height }: Shown): PickedPhoto {
  return { name: SHOT_NAME, blob: onDisk(new File(uri), { width, height }) };
}

/** The files in the folder that the picker and the camera share. */
function pickerFiles(): File[] {
  const folder = new Directory(Paths.cache, "ImagePicker");
  return folder.exists ? folder.list().filter((entry) => entry instanceof File) : [];
}

/** Says for what and for whom the camera is open, and after it which files the folder held before. */
const CAMERA_FOR = "whitespace.cameraFor";

/**
 * The phone's own camera app, for photos and for videos. Android may end the
 * app while it is open, and React Native drops its answer then, but what it
 * took stays in the picker's folder. So the next run looks for the new file
 * at once: later, the person may have picked something into the folder. That
 * run must not empty it at its start (`mayHold`).
 */
export function systemCamera(values: KeyValue) {
  const [isFor, ...before] = values.getItem(CAMERA_FOR)?.split("\n") ?? [];
  values.removeItem(CAMERA_FOR);
  let found =
    isFor === undefined ? undefined : pickerFiles().find(({ name }) => !before.includes(name));
  /** What another account than `account` left is deleted. */
  const cameraOf = <Taken>(
    account: string,
    mediaTypes: "images" | "videos",
    takenOf: (asset: Shown) => Taken,
    options?: (use: CameraUse | null) => ImagePickerOptions,
  ): Camera<Taken> => {
    if (found !== undefined && isFor?.endsWith(` ${account}`) !== true) {
      discard(found);
      found = undefined;
    }
    return {
      isSystem: true,
      asks: async () => !(await getCameraPermissionsAsync()).granted,
      open: async (use) => {
        if (!(await requestCameraPermissionsAsync()).granted) return { kind: "refused" };
        if (use !== null) {
          const names = pickerFiles().map(({ name }) => name);
          values.setItem(CAMERA_FOR, [`${mediaTypes} ${use} ${account}`, ...names].join("\n"));
        }
        try {
          const shot = await launchCameraAsync({ mediaTypes: [mediaTypes], ...options?.(use) });
          const [asset] = shot.assets ?? [];
          return asset === undefined
            ? { kind: "closed" }
            : { kind: "taken", taken: takenOf(asset) };
        } catch {
          // A simulator has no camera, and some tablets have none.
          return { kind: "none" };
        } finally {
          values.removeItem(CAMERA_FOR);
        }
      },
      left: async (use) => {
        if (isFor !== `${mediaTypes} ${use} ${account}`) return null;
        const file = found;
        found = undefined;
        // Of a camera that took nothing, an empty file is left.
        if (file === undefined || file.size === 0) return null;
        return takenOf({ uri: file.uri, width: 0, height: 0 });
      },
    };
  };
  return { cameraOf, mayHold: isFor !== undefined };
}

/** The camera for photos, which come as files in the cache folder, like picked ones. */
export const photoCamera = (
  { cameraOf }: ReturnType<typeof systemCamera>,
  account: string,
): Camera => cameraOf(account, "images", shotOf);

/**
 * The most pixels a photo is decoded to: 56 MB in memory. A photo of 48 or
 * 64 megapixels takes up to 256 MB in full, and once more for the crop, which
 * ends the app on many phones. 14 megapixels still hold a crop of
 * `PUBLISH_LONG_SIDE` in every frame of a photo of a camera's shape.
 */
const DECODE_PIXELS = 14_000_000;

/** Decodes the image in `file`, turned by its orientation, to at most `pixels`. */
function decode(file: File, stated: Size, pixels: number) {
  const scale = Math.sqrt(pixels / (stated.width * stated.height));
  const side = Math.ceil(Math.max(stated.width, stated.height) * scale);
  const limits = scale < 1 ? { maxWidth: side, maxHeight: side } : undefined;
  return ImageManipulator.manipulate(file.uri, limits).renderAsync();
}

type White = {
  behind(image: ImageRef): Promise<SharedImage & { release(): void }>;
};
type SharedImage = Exclude<Parameters<typeof ImageManipulator.manipulate>[0], string>;

/** `image` over white on Android, whose JPEG encoder writes a transparent part black. iOS writes it white. */
async function overWhite(image: ImageRef): Promise<ImageRef> {
  if (Platform.OS !== "android") return image;
  const white = await requireNativeModule<White>("WhitespaceWhite").behind(image);
  try {
    return await ImageManipulator.manipulate(white).renderAsync();
  } finally {
    white.release();
  }
}

/** `image` as a JPEG without anything the encoder adds to the picture, or `null` if none can be read. */
export async function asJpeg(image: ImageRef): Promise<EncodedPhoto | null> {
  const saved = await image.saveAsync({ format: SaveFormat.JPEG, compress: PUBLISH_QUALITY });
  const shown = new File(saved.uri);
  // The bytes stay in memory: what is hashed is what is sent, whatever
  // happens to the file, which only the preview draws.
  const release = () => discard(shown);
  const bytes = await shown.bytes().then(withoutMetadata, () => null);
  const { width, height } = saved;
  if (bytes === null) {
    release();
    return null;
  }
  return { blob: inMemory(bytes), width, height, uri: shown.uri, release };
}

let decoding: Promise<unknown> = Promise.resolve();

/**
 * Gives `use` the copy that `crop` asks for of `source`, and frees every bitmap
 * after it. One photo at a time, since a decoded one takes up to 56 MB: the
 * next JPEG can come while an AVIF is made. `null` where it cannot be decoded,
 * and where `signal` came before its turn.
 */
function withCopy<T>(
  ...[source, mediaType, crop, use, signal]: [
    ...Parameters<PhotoEncoder>,
    use: (copy: ImageRef) => Promise<T | null>,
    signal?: AbortSignal,
  ]
): Promise<T | null> {
  const made = decoding.then(async () => {
    if (signal?.aborted) return null;
    const stated = scannedSize(source, mediaType);
    if (stated === null) return null;
    const bitmaps: ImageRef[] = [];
    let input: File | undefined;
    try {
      input = await cacheFile(source);
      const decoded = await decode(input, stated, DECODE_PIXELS);
      bitmaps.push(decoded);
      const plan = crop(decoded.width, decoded.height);
      const copy = await ImageManipulator.manipulate(decoded)
        .crop({
          originX: Math.floor(plan.x),
          originY: Math.floor(plan.y),
          width: Math.max(1, Math.floor(plan.width)),
          height: Math.max(1, Math.floor(plan.height)),
        })
        .resize({ width: plan.outWidth, height: plan.outHeight })
        .renderAsync();
      bitmaps.push(copy);
      return await use(copy);
    } catch {
      return null;
    } finally {
      for (const bitmap of bitmaps) bitmap.release();
      if (input !== undefined) discard(input);
    }
  });
  // A photo that failed holds up no other, and the queue keeps nothing of one.
  const done = () => {};
  decoding = made.then(done, done);
  return made;
}

/**
 * Writes the copy with the platform's JPEG encoder from the pixels of a
 * bitmap, which has no place for the source's metadata, and drops what the
 * encoder adds.
 */
export const nativePhotoEncoder: PhotoEncoder = (source, mediaType, crop) =>
  withCopy(source, mediaType, crop, async (copy) => {
    const white = await overWhite(copy);
    try {
      return await asJpeg(white);
    } finally {
      if (white !== copy) white.release();
    }
  });

type Pixels = { of(image: SharedImage): Promise<PhoneEncoder.PhotoPixels> };

/**
 * Writes the copy as AVIF with the encoder that we ship, which `load` brings,
 * from the pixels alone. It decodes the picked file once more, so that no
 * photo's pixels wait in memory while the JPEGs are made.
 */
export const nativeAvifEncoder =
  (load: () => Promise<Pick<typeof PhoneEncoder, "encodePhoto">>): AvifEncoder =>
  async (source, mediaType, crop, signal) => {
    const { encodePhoto } = await load();
    const read = async (copy: ImageRef) =>
      signal.aborted ? null : requireNativeModule<Pixels>("WhitespacePixels").of(copy);
    // Nothing here keeps the pixels while the encoder works, which has its own copy.
    const encode = (pixels: PhoneEncoder.PhotoPixels | null) => {
      if (pixels === null) return null;
      const { width, height } = pixels;
      return encodePhoto(pixels, signal).then((made) =>
        // The screen draws the JPEG.
        made.kind === "encoded"
          ? { blob: inMemory(made.file), width, height, uri: "", release: () => {} }
          : null,
      );
    };
    return withCopy(source, mediaType, crop, read, signal).then(encode);
  };

/**
 * Keeps verified bytes in a file for the screen, once the platform's decoder
 * read them to a small bitmap. That shows whether the orientation turns the
 * image; the size itself is the header's.
 */
export const nativeDecoder: ImageDecoder = async (bytes, mediaType) => {
  const stated = scannedSize(bytes, mediaType);
  if (stated === null) return null;
  const file = await cacheFile(bytes);
  try {
    const small = await decode(file, stated, 64 * 64);
    const turned = small.width > small.height !== stated.width > stated.height;
    small.release();
    return {
      uri: file.uri,
      width: turned ? stated.height : stated.width,
      height: turned ? stated.width : stated.height,
      bytes: bytes.length,
      read: () => file.arrayBuffer(),
      release: () => discard(file),
    };
  } catch {
    discard(file);
    return null;
  }
};
