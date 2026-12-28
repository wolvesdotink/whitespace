// The clean copy of a video or of a sound file in the browser, which is
// what a device uploads. The work is in cleanCopy.worker.ts; this side
// starts the worker, reports from it and deletes its file.

import {
  type CopyAnswer,
  type CopyFacts,
  type CopyJob,
  type CopyRefusal,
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

async function run<Facts extends CopyFacts>(
  crypto: WhitespaceCrypto,
  source: Blob,
  maxDurationSecs: number | null,
  { signal, onProgress }: CopyOptions,
): Promise<CopyResult<Facts>> {
  if (signal?.aborted) return { kind: "aborted" };
  const module = crypto.compiled;
  if (module === null || !("locks" in navigator)) return { kind: "refused", code: "not_written" };
  const name = globalThis.crypto.randomUUID();
  // The bundler finds the worker by this very form.
  const worker = new Worker(new URL("./cleanCopy.worker.ts", import.meta.url), { type: "module" });
  const release = async () => {
    worker.terminate();
    await navigator.locks.request(name, () => removeCopy(name));
  };
  let abort = () => {};
  const result = await new Promise<CopyResult<Facts>>((resolve) => {
    abort = () => resolve({ kind: "aborted" });
    signal?.addEventListener("abort", abort);
    const broken = () => resolve({ kind: "refused", code: "unexpected" });
    worker.onerror = broken;
    worker.onmessageerror = broken;
    worker.onmessage = ({ data }: MessageEvent<CopyAnswer<Facts>>) => {
      switch (data.kind) {
        case "progress":
          onProgress?.(data.share);
          break;
        case "copied":
          resolve({ kind: "copied", copy: { ...data.facts, file: data.file, release } });
          onProgress?.(1);
          break;
        case "refused":
          resolve(data);
      }
    };
    const job: CopyJob = { module, source, name, maxDurationSecs };
    worker.postMessage(job);
  });
  signal?.removeEventListener("abort", abort);
  if (result.kind !== "copied") await release();
  return result;
}
