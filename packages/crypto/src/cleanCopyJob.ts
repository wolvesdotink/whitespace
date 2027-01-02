// What the page, the worker of a clean copy and the one that converts a video
// share: the messages between them and the folder of their files.

import type { EncodedVideo } from "./generated/ws_ffi.js";

/**
 * Every code of a file that gets no clean copy, in the order of
 * `CopyRefusal` in `crates/ws-ffi/src/clean.rs`, which says what each means.
 * A test checks this list against it.
 */
export const copyRefusals = [
  "unreadable",
  "not_written",
  "changed",
  "truncated",
  "malformed",
  "over_file_size",
  "over_duration",
  "over_bitrate",
  "over_sync_gap",
  "over_dimensions",
  "over_moov_size",
  "over_unit_size",
  "over_segments",
  "fragmented",
  "no_video_track",
  "no_audio_track",
  "multiple_video_tracks",
  "multiple_audio_tracks",
  "unsupported_codec",
  "unsupported_profile",
  "unsupported_rotation",
  "unsupported_edit_list",
  "unsupported_audio",
  "unexpected",
] as const;

export type CopyRefusal = (typeof copyRefusals)[number];

/** What a clean copy plays, and what an upload states of it. */
export interface CopyFacts {
  /** The content id of the copy, 66 lowercase hex digits. */
  readonly contentId: string;
  readonly size: number;
  readonly durationMillis: number;
}

export interface VideoFacts extends CopyFacts {
  /** The size of the picture in pixels, after its rotation. */
  readonly width: number;
  readonly height: number;
  readonly hasSound: boolean;
  /** Whether it holds up to a second of pictures from before the start a trim gave it, which a download shows. */
  readonly hiddenStart: boolean;
}

/** What the worker is asked for. */
export interface CopyJob {
  readonly module: WebAssembly.Module;
  readonly source: Blob;
  /** The name of the copy in `copiesFolder`, and of the lock on it. */
  readonly name: string;
  /** The longest duration of a video, or `null` for a file of sound. */
  readonly maxDurationSecs: number | null;
  /** For a converted video, whose pictures lie behind the source in `source`. */
  readonly encoded?: EncodedFile;
}

/** What is known of the pictures that an encoder made. */
export type EncodedFile = EncodedVideo;

/** What the worker that converts a video is asked for. Its file is one of `copiesFolder` too. */
export interface ConvertJob {
  readonly module: WebAssembly.Module;
  readonly source: Blob;
  readonly name: string;
  readonly maxDurationSecs: number;
}

/** What that worker answers. The last three end its work, and it only holds its lock then. */
export type ConvertAnswer =
  | { readonly kind: "progress"; readonly share: number }
  /** The size the video shows at, before the work begins. */
  | { readonly kind: "shape"; readonly width: number; readonly height: number }
  | { readonly kind: "converted"; readonly pictures: File; readonly encoded: EncodedFile }
  | { readonly kind: "refused"; readonly code: CopyRefusal }
  /** This browser cannot do it, or not rightly. */
  | { readonly kind: "unable" };

/** What the worker answers. After `copied` or `refused` it only holds its lock. */
export type CopyAnswer<Facts extends CopyFacts> =
  | { readonly kind: "progress"; readonly share: number }
  | { readonly kind: "copied"; readonly file: File; readonly facts: Facts }
  | { readonly kind: "refused"; readonly code: CopyRefusal };

/** The folder of the origin private file system that holds the copies. */
export const copiesFolder = "clean-copies";

/** Makes the file `name` among the copies, and deletes what closed tabs left there. For a worker. */
export async function copyFile(name: string): Promise<FileSystemFileHandle> {
  const root = await navigator.storage.getDirectory();
  const folder = await root.getDirectoryHandle(copiesFolder, { create: true });
  await removeLeftovers();
  return folder.getFileHandle(name, { create: true });
}

/** The code of what a function of the client core, or a file of the browser, threw in a worker. */
export function refusalOf(error: unknown): CopyRefusal {
  // The browser gave no room.
  if (error instanceof DOMException) return "not_written";
  const message = error instanceof Error ? error.message : "";
  return copyRefusals.find((code) => code === message) ?? "unexpected";
}

/** Deletes a copy, unless it is gone already or still in use by a worker. */
export async function removeCopy(name: string): Promise<void> {
  try {
    const root = await navigator.storage.getDirectory();
    const folder = await root.getDirectoryHandle(copiesFolder);
    await folder.removeEntry(name);
  } catch {
    // The next copy deletes what is left (`removeLeftovers`).
  }
}

/** Deletes the copies that no tab holds: those of tabs that closed before they could. */
export async function removeLeftovers(): Promise<void> {
  const root = await navigator.storage.getDirectory();
  const folder = await root.getDirectoryHandle(copiesFolder, { create: true });
  for await (const name of folder.keys()) {
    await navigator.locks.request(name, { ifAvailable: true }, async (free) => {
      if (free !== null) await removeCopy(name);
    });
  }
}
