// The videos and sound of the phone builds: the system's pickers, the clean
// copy of the native client core, and a picture of the system's player. The
// person's own file is only read. What a picker copied goes as soon as the
// clean copy is there or refused.

import type { WhitespaceCrypto } from "@whitespace/crypto";
import type * as PhoneCopy from "@whitespace/crypto/phone-copy";
import { requireNativeModule } from "expo";
import { Directory, File, Paths } from "expo-file-system";
import { ImageManipulator } from "expo-image-manipulator";
import {
  launchImageLibraryAsync,
  UIImagePickerPreferredAssetRepresentationMode,
} from "expo-image-picker";
import { activateKeepAwakeAsync, deactivateKeepAwake } from "expo-keep-awake";
import type * as ExpoVideo from "expo-video";
import { Platform } from "react-native";
import type { Camera } from "../photos/camera";
import { asJpeg, discard, type systemCamera } from "../photos/nativePhotos";
import type { Placed } from "../player/kept";
import { convertVideo, isCured } from "./convert";
import { VIDEO_STORIES_OFFERED } from "./offered";
import {
  MAX_BYTES,
  MAX_SECONDS,
  type PhoneFile,
  type PickedRecording,
  type RecordingCopy,
  type RecordingKit,
  type RecordingRefusal,
  type RecordingUse,
  refusalOfCopy,
  roomFor,
  shapeFits,
} from "./prepare";

/** Loads the phone's own code that only a video or a sound asks for. */
export type Load = {
  readonly copies: () => Promise<typeof PhoneCopy>;
  readonly player: () => Promise<Pick<typeof ExpoVideo, "createVideoPlayer">>;
};

const VIDEO = ["video/mp4", "video/quicktime"];
const TYPES = { post: [...VIDEO, "audio/mp4", "audio/x-m4a"], story: VIDEO };

const pathOf = (uri: string) => decodeURIComponent(uri.replace(/^file:\/\//, ""));

/** Where the clean copies lie, and nothing else. */
function ownFolder(): Directory {
  const folder = new Directory(Paths.cache, "whitespace-recordings");
  if (!folder.exists) folder.create({ intermediates: true });
  return folder;
}

let files = 0;

/** A file under a name of a clean copy, so it goes with them if the app ended before it did. */
function ownFile(): File {
  files += 1;
  return new File(ownFolder(), `${`${files}`.padStart(32, "0")}.mp4`);
}

/** Puts a kept video into a file for the player, until `remove`. */
export async function placed(bytes: Uint8Array): Promise<Placed> {
  const file = ownFile();
  file.create({ overwrite: true });
  try {
    await file.write(bytes);
  } catch (error) {
    discard(file);
    throw error;
  }
  return { address: file.uri, remove: () => discard(file) };
}

/** Where the pickers put their copies: in the cache of the app, and on an iPhone also in its folder for passing files. */
const pickerFolders = () =>
  ["ImagePicker", ...(Platform.OS === "ios" ? ["../../tmp"] : [])].map((name) =>
    pathOf(new Directory(Paths.cache, name).uri),
  );

type PickedDocument = { readonly name: string; readonly blob: PhoneFile };

/**
 * Deletes what the system's choice of files copied for the app on an iPhone,
 * if a run ended before the app read it. It can be somebody's key file.
 */
export function clearPicked(): void {
  if (Platform.OS !== "ios") return;
  try {
    const folder = new Directory(Paths.cache, "../../tmp");
    for (const left of folder.exists ? folder.list() : []) {
      if (left instanceof Directory && left.name.endsWith("-Inbox")) left.delete();
    }
  } catch {
    // The app starts all the same, and the next start tries again.
  }
}

/** The copy that a picker or the camera made for the app at `uri`. */
function pickerCopy(
  { copies }: Load,
  uri: string,
  name: string | null | undefined,
): PickedDocument {
  const file = new File(uri);
  const source = pathOf(file.uri);
  const release = async () => (await copies()).removePickerCopy(source, pickerFolders());
  return { name: name ?? file.name, blob: { source, uri, size: file.size, release } };
}

type Opened = {
  readonly name: string | null;
  readonly size?: number;
  readonly source?: string;
};
type Opener = { open(document: string): Promise<Opened> };

async function pickFile(load: Load, mimeTypes: string[]): Promise<PickedRecording | null> {
  const { result } = await File.pickFileAsync({ mimeTypes });
  return result === null ? null : pickedDocument(load, result);
}

/** `SessionEnvironment.pickSmallFile`. A stick or a cloud app does not always know that a file is text. */
export async function nativePickSmallFile(load: Load, most: number): Promise<Uint8Array | null> {
  const { result } = await File.pickFileAsync({
    mimeTypes: ["text/plain", "application/octet-stream"],
  });
  if (result === null) return null;
  const { blob } = await pickedDocument(load, result);
  try {
    return result.size > most ? new Uint8Array() : await result.bytes();
  } finally {
    await blob.release();
  }
}

/** What the system's choice of files gave: a copy for the app on an iPhone, the document itself on Android. */
async function pickedDocument(load: Load, result: File): Promise<PickedDocument> {
  if (Platform.OS === "ios") return pickerCopy(load, result.uri, null);
  const opener = requireNativeModule<Opener>("WhitespacePickedFile");
  const { name, size = 0, source = null } = await opener.open(result.uri);
  const release = async () => {
    if (source !== null) (await load.copies()).closePicked(source);
  };
  return { name: name ?? "video.mp4", blob: { source, uri: result.uri, size, release } };
}

/** The system's own choice of videos. It converts HEVC to H.264 where it can, and hands over a copy. */
async function pickVideo(load: Load): Promise<PickedRecording | null> {
  const { assets } = await launchImageLibraryAsync({
    mediaTypes: ["videos"],
    preferredAssetRepresentationMode: UIImagePickerPreferredAssetRepresentationMode.Compatible,
  });
  const [asset] = assets ?? [];
  return asset === undefined ? null : pickerCopy(load, asset.uri, asset.fileName);
}

/**
 * The phone's own camera app. On an iPhone it records the sound for the app,
 * so the system asks for the microphone too, once the camera is open. On
 * Android it is an app of its own, and this one asks for no microphone. What
 * `account` was filming as Android ended the app is for that account alone.
 */
function filmCamera(
  load: Load,
  { cameraOf }: ReturnType<typeof systemCamera>,
  account: string,
): Camera<PickedRecording> {
  const camera = cameraOf(
    account,
    "videos",
    ({ uri }) => pickerCopy(load, uri, "camera.mp4"),
    (use) => ({ videoMaxDuration: MAX_SECONDS[use ?? "post"] }),
  );
  const vault = requireNativeModule<{ asksForMicrophone?(): boolean }>("WhitespaceVault");
  return {
    ...camera,
    asks: async () => (await camera.asks()) || vault.asksForMicrophone?.() === true,
  };
}

function stayAwake(): () => void {
  const tag = "whitespace-recording";
  void activateKeepAwakeAsync(tag).catch(() => undefined);
  return () => void deactivateKeepAwake(tag).catch(() => undefined);
}

/** The clean copy of the file that the native client core finds as `source`. */
async function cleanCopy(
  load: Load,
  source: string,
  use: RecordingUse,
  signal: AbortSignal,
  onProgress: (share: number) => void,
): Promise<RecordingCopy | RecordingRefusal | null> {
  const { copySound, copyVideo } = await load.copies();
  const place = { source, folder: pathOf(ownFolder().uri) };
  const video = await copyVideo(place, MAX_SECONDS[use], { signal, onProgress });
  const made =
    use === "post" && video.kind === "refused" && video.code === "no_video_track"
      ? await copySound(place, { signal, onProgress })
      : video;
  if (made.kind === "aborted") return null;
  if (made.kind === "refused") return refusalOfCopy(made.code);
  const { file, release, contentId, size, durationMillis } = made.copy;
  const picture = video.kind === "copied" ? video.copy : null;
  if (picture !== null && !shapeFits(picture.width, picture.height, use)) {
    await release();
    return "shape";
  }
  return {
    ...{ contentId, size, durationMillis, picture, blob: file },
    hiddenStart: picture?.hiddenStart ?? false,
    uri: `file://${encodeURI(file.path)}`,
    release: () => void release(),
  };
}

/** The share of the work that a conversion is. The clean copy of its result is the rest. */
const CONVERTING = 0.9;

export const nativeRecordings = (
  load: Load,
  crypto: WhitespaceCrypto,
  camera: ReturnType<typeof systemCamera>,
  account: string,
): RecordingKit => ({
  converts: Platform.OS === "android",
  stories: VIDEO_STORIES_OFFERED,
  film: filmCamera(load, camera, account),
  stayAwake,
  pick: (use) => (Platform.OS === "ios" ? pickVideo(load) : pickFile(load, TYPES[use])),
  ...(Platform.OS === "ios" && { pickFile: (use) => pickFile(load, TYPES[use]) }),
  copy: async (picked, use, signal, onProgress) => {
    if (!isPhoneFile(picked)) return "format";
    try {
      if (picked.source === null) return "not_on_phone";
      if (picked.size > MAX_BYTES) return "too_large";
      if (Paths.availableDiskSpace < roomFor(picked.size)) return "no_room";
      const first = await cleanCopy(load, picked.source, use, signal, onProgress);
      if (Platform.OS !== "android" || !isCured(first)) return first;
      const target = ownFile();
      const path = pathOf(target.uri);
      const free = Paths.availableDiskSpace;
      try {
        const answer = await convertVideo(picked, first, use, path, free, signal, (share) =>
          onProgress(share * CONVERTING, true),
        );
        if (answer !== "converted") return answer;
        const made = await cleanCopy(load, path, use, signal, (share) =>
          onProgress(CONVERTING + share * (1 - CONVERTING), true),
        );
        // What is wrong with the converted file is nothing that the person can mend.
        return typeof made === "string" && made !== "no_room" ? first : made;
      } finally {
        discard(target);
      }
    } finally {
      void picked.release();
    }
  },
  poster: async ({ uri, picture }, seconds) => {
    if (picture === null) return null;
    const { createVideoPlayer } = await load.player();
    const player = createVideoPlayer(uri);
    const bitmaps: { release(): void }[] = [];
    try {
      const [frame] = await player.generateThumbnailsAsync([seconds]);
      if (frame === undefined) return null;
      bitmaps.push(frame);
      const { width, height } = picture;
      const drawn = await ImageManipulator.manipulate(frame)
        .resize({ width, height })
        .renderAsync();
      bitmaps.push(drawn);
      const photo = await asJpeg(drawn);
      if (photo === null) return null;
      const bytes = new Uint8Array(await photo.blob.arrayBuffer());
      return { ...photo, contentId: crypto.contentIdText(bytes) };
    } catch {
      return null;
    } finally {
      for (const bitmap of bitmaps) bitmap.release();
      player.release();
    }
  },
});

const isPhoneFile = (file: Blob | PhoneFile): file is PhoneFile => "source" in file;

/** Deletes the copies that an earlier run of the app left, or the last account. */
export const removeCopies = async ({ copies }: Load): Promise<void> =>
  (await copies()).removeLeftovers(pathOf(ownFolder().uri));
