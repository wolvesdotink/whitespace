// The clean copy of a video or of a file of sound on a phone, which is what
// the device uploads. crates/ws-native writes it from file to file on a thread
// of its own; this side asks how far it is, as cleanCopy.ts does on the web.

// Installs the player that opens the native library, so it comes first.
import "@ubjs/react-native";
import type { CleanCopy, CopyOptions, CopyResult } from "./cleanCopy.ts";
import { type CopyFacts, copyRefusals, type VideoFacts } from "./cleanCopyJob.ts";
import * as native from "./generated/native/index";
import type { FileInParts } from "./publish.ts";

export type { CopyFacts, CopyOptions, CopyResult, VideoFacts };

/** How often the copy is asked how far it is, in milliseconds. */
const LOOK = 100;

/** A clean copy on the disk of a phone. */
export type CopyFile = FileInParts & {
  /** Where it lies, for a player on this phone. */
  readonly path: string;
};

export interface CopyPlace {
  /** The path of the file, or what Android's `WhitespacePickedFile` named it. */
  readonly source: string;
  /** The path of a folder that holds nothing but these copies, and exists. */
  readonly folder: string;
}

/** `copyVideo` of cleanCopy.ts, from file to file. */
export function copyVideo(
  place: CopyPlace,
  maxDurationSecs: number,
  options: CopyOptions = {},
): Promise<CopyResult<VideoFacts, CopyFile>> {
  return run(place, maxDurationSecs, options, ({ video }) => {
    if (video === undefined) return null;
    const { width, height, hasSound, hiddenStart } = video;
    return { ...factsOf(video.file), width, height, hasSound, hiddenStart };
  });
}

/** `copySound` of cleanCopy.ts, from file to file. */
export function copySound(
  place: CopyPlace,
  options: CopyOptions = {},
): Promise<CopyResult<CopyFacts, CopyFile>> {
  return run(place, undefined, options, ({ sound }) => (sound ? factsOf(sound) : null));
}

/** Deletes the copies in `folder` that an earlier run of the app left, and nothing that this run holds. */
export const removeLeftovers = (folder: string): void => native.removeLeftCopies(folder);

/** Closes a file that Android's `WhitespacePickedFile` opened. A copy that reads it goes on. */
export const closePicked = (source: string): void => native.closePicked(source);

/** Deletes the file at `path` if it really lies in one of `folders`, which are those of the pickers. Any other may be the person's own. */
export const removePickerCopy = (path: string, folders: readonly string[]): void =>
  native.removePickerCopy(path, [...folders]);

const factsOf = ({ contentIdText, size, durationMillis }: native.CleanFile): CopyFacts => ({
  contentId: contentIdText,
  size: Number(size),
  durationMillis: Number(durationMillis),
});

async function run<Facts extends CopyFacts>(
  { source, folder }: CopyPlace,
  maxDurationSecs: number | undefined,
  { signal, onProgress }: CopyOptions,
  made: (state: native.CopyState) => Facts | null,
): Promise<CopyResult<Facts, CopyFile>> {
  if (signal?.aborted) return { kind: "aborted" };
  const copy = native.CleanCopy.start(source, folder, maxDurationSecs);
  try {
    for (;;) {
      const state = copy.state();
      const facts = made(state);
      if (facts !== null) {
        onProgress?.(1);
        return { kind: "copied", copy: copyOf(copy, facts) };
      }
      if (state.refused !== undefined) {
        const code = copyRefusals.find((one) => one === state.refused) ?? "unexpected";
        return { kind: "refused", code };
      }
      onProgress?.(state.share);
      await new Promise((resolve) => setTimeout(resolve, LOOK));
      if (signal?.aborted) {
        copy.remove();
        return { kind: "aborted" };
      }
    }
  } catch (error) {
    copy.remove();
    throw error;
  }
}

function copyOf<Facts extends CopyFacts>(
  copy: native.CleanCopyLike,
  facts: Facts,
): CleanCopy<Facts, CopyFile> {
  const { size } = facts;
  const slice = (start: number, end: number) => ({
    arrayBuffer: async () => {
      const bytes = copy.read(BigInt(start), Math.min(end, size) - start);
      if (bytes === undefined) throw new Error("the copy is not what was written");
      return bytes.slice().buffer;
    },
  });
  const file = { size, slice, arrayBuffer: () => slice(0, size).arrayBuffer(), path: copy.path() };
  return { ...facts, file, release: async () => copy.remove() };
}
