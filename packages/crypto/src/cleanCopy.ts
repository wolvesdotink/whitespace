// The clean copy of a video or of a sound file in the browser, which is
// what a device uploads. The work is in cleanCopy.worker.ts, and before it in
// convertVideo.worker.ts for a video that the hub would refuse; this side
// starts the workers, reports from them and deletes their files.

import {
  type ConvertAnswer,
  type ConvertJob,
  type CopyAnswer,
  type CopyFacts,
  type CopyJob,
  type CopyRefusal,
  type EncodedFile,
  removeCopy,
  type VideoFacts,
} from "./cleanCopyJob.ts";
import type { WhitespaceCrypto } from "./core.ts";

export {
  type CopyFacts,
  type CopyRefusal,
  copyRefusals,
  removeLeftovers,
  type VideoFacts,
} from "./cleanCopyJob.ts";

/** A whole clean copy. */
export type CleanCopy<Facts extends CopyFacts, Kept = Blob> = Facts & {
  /** The bytes of the copy, on the disk and not in memory. Gone after `release`. */
  readonly file: Kept;
  /** Deletes the copy. Call it once the upload is done or given up. */
  release(): Promise<void>;
};

export type CopyResult<Facts extends CopyFacts, Kept = Blob> =
  | { readonly kind: "copied"; readonly copy: CleanCopy<Facts, Kept> }
  | { readonly kind: "refused"; readonly code: CopyRefusal }
  | { readonly kind: "aborted" };

export interface CopyOptions {
  /** Cancels the copy and deletes what there is of it. */
  readonly signal?: AbortSignal;
  /** Gets the share of the work that is done, from 0 to 1. */
  readonly onProgress?: (share: number) => void;
}

/**
 * Writes the clean copy of a video of at most `maxDurationSecs` seconds, 600
 * for a post and 60 for a story: a new file without the place, the names and
 * whatever else the recording holds beside picture and sound. Upload
 * `copy.file` and never `source`.
 */
export function copyVideo(
  crypto: WhitespaceCrypto,
  source: Blob,
  maxDurationSecs: number,
  options: CopyOptions = {},
): Promise<CopyResult<VideoFacts>> {
  return run(crypto, source, maxDurationSecs, options);
}

/** Writes the clean copy of a file of sound, or of the sound of a video. */
export function copySound(
  crypto: WhitespaceCrypto,
  source: Blob,
  options: CopyOptions = {},
): Promise<CopyResult<CopyFacts>> {
  return run(crypto, source, null, options);
}

/** The share of the work that a conversion is. The clean copy of its result is the rest. */
const CONVERTING = 0.9;

/** The refusals that are about the disk and not about what was written. */
const DEVICE: ReadonlySet<CopyRefusal> = new Set<CopyRefusal>([
  ...(["unreadable", "not_written", "changed"] as const),
]);

export type ConvertResult =
  | CopyResult<VideoFacts>
  /** The video has a shape that `fits` refuses. */
  | { readonly kind: "misfit" }
  /** This browser cannot convert the video, or not rightly. */
  | { readonly kind: "unable" };

/**
 * Converts a video that `copyVideo` refuses for its codec, its colours or its
 * size into H.264 of at most 1080p with the browser's own decoder and encoder,
 * and writes the clean copy of that, with the sound that `source` has. `fits`
 * hears the size the video shows at before the work begins.
 */
export async function convertVideo(
  crypto: WhitespaceCrypto,
  source: Blob,
  maxDurationSecs: number,
  fits: (width: number, height: number) => boolean,
  { signal, onProgress }: CopyOptions = {},
): Promise<ConvertResult> {
  // The bundler finds the worker by this very form.
  const start = () =>
    new Worker(new URL("./convertVideo.worker.ts", import.meta.url), { type: "module" });
  type Converted = Extract<ConvertAnswer, { kind: "converted" }>;
  const made = await work<ConvertJob, ConvertAnswer, Converted | ConvertResult>(
    crypto,
    start,
    (module, name) => ({ module, source, name, maxDurationSecs }),
    (answer) => {
      switch (answer.kind) {
        case "progress":
          onProgress?.(answer.share * CONVERTING);
          return null;
        case "shape":
          if (!fits(answer.width, answer.height)) return { kind: "misfit" };
          // The colours are tried before the first share of the work.
          onProgress?.(0);
          return null;
        default:
          return answer;
      }
    },
    signal,
  );
  const { result, release } = made;
  if (result.kind !== "converted") {
    await release();
    return result;
  }
  try {
    const both = new Blob([source, result.pictures]);
    const made = await run<VideoFacts>(
      crypto,
      both,
      maxDurationSecs,
      {
        ...(signal && { signal }),
        onProgress: (share) => onProgress?.(CONVERTING + share * (1 - CONVERTING)),
      },
      result.encoded,
    );
    // What is wrong with the pictures of the encoder is nothing of the file.
    const isOurs = made.kind === "refused" && !DEVICE.has(made.code);
    return isOurs ? { kind: "unable" } : made;
  } finally {
    await release();
  }
}

async function run<Facts extends CopyFacts>(
  crypto: WhitespaceCrypto,
  source: Blob,
  maxDurationSecs: number | null,
  { signal, onProgress }: CopyOptions,
  encoded?: EncodedFile,
): Promise<CopyResult<Facts>> {
  // The bundler finds the worker by this very form.
  const start = () =>
    new Worker(new URL("./cleanCopy.worker.ts", import.meta.url), { type: "module" });
  type Copied = Extract<CopyAnswer<Facts>, { kind: "copied" }>;
  const { result, release } = await work<CopyJob, CopyAnswer<Facts>, Copied | CopyResult<Facts>>(
    crypto,
    start,
    (module, name) => ({ module, source, name, maxDurationSecs, ...(encoded && { encoded }) }),
    (answer) => {
      if (answer.kind !== "progress") return answer;
      onProgress?.(answer.share);
      return null;
    },
    signal,
  );
  if (result.kind === "copied" && "facts" in result) {
    onProgress?.(1);
    return { kind: "copied", copy: { ...result.facts, file: result.file, release } };
  }
  await release();
  return result;
}

type Ended =
  | { readonly kind: "aborted" }
  | { readonly kind: "refused"; readonly code: CopyRefusal };

/**
 * Lets a worker write a file, until `take` makes a result of an answer, `signal`
 * aborts or the worker breaks. `release` ends the worker and deletes its file.
 */
async function work<Job, Answer, Result>(
  crypto: WhitespaceCrypto,
  start: () => Worker,
  jobOf: (module: WebAssembly.Module, name: string) => Job,
  take: (answer: Answer) => Result | null,
  signal: AbortSignal | undefined,
): Promise<{ readonly result: Result | Ended; release(): Promise<void> }> {
  const nothing = async () => {};
  if (signal?.aborted) return { result: { kind: "aborted" }, release: nothing };
  const module = crypto.compiled;
  if (module === null || !("locks" in navigator)) {
    return { result: { kind: "refused", code: "not_written" }, release: nothing };
  }
  const name = globalThis.crypto.randomUUID();
  const worker = start();
  const release = async () => {
    worker.terminate();
    await navigator.locks.request(name, () => removeCopy(name));
  };
  let abort = () => {};
  const result = await new Promise<Result | Ended>((resolve) => {
    abort = () => resolve({ kind: "aborted" });
    signal?.addEventListener("abort", abort);
    const broken = () => resolve({ kind: "refused", code: "unexpected" });
    worker.onerror = broken;
    worker.onmessageerror = broken;
    worker.onmessage = ({ data }: MessageEvent<Answer>) => {
      const made = take(data);
      if (made !== null) resolve(made);
    };
    worker.postMessage(jobOf(module, name));
  });
  signal?.removeEventListener("abort", abort);
  return { result, release };
}
