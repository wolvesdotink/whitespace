// Writes one clean copy in a worker of its own, where a read of a file may
// block. The parser asks for parts of the source with `FileReaderSync`, and
// the copy goes to a file of the origin private file system, so neither is
// ever whole in memory.

import {
  type CopyAnswer,
  type CopyFacts,
  type CopyJob,
  type CopyRefusal,
  copiesFolder,
  copyRefusals,
  removeCopy,
  type VideoFacts,
} from "./cleanCopyJob.ts";
import * as glue from "./generated/ws_ffi.js";

function answer(message: CopyAnswer<CopyFacts | VideoFacts>): void {
  postMessage(message);
}

self.onmessage = ({ data }: MessageEvent<CopyJob>) => {
  // The lock says that somebody still wants the copy. It ends with the
  // worker, whatever ends that: the page's `release`, or a closed tab.
  void navigator.locks.request(data.name, async () => {
    answer(await work(data));
    await new Promise(() => {});
  });
};

async function work(job: CopyJob): Promise<CopyAnswer<CopyFacts | VideoFacts>> {
  let copy: FileSystemSyncAccessHandle | undefined;
  try {
    const root = await navigator.storage.getDirectory();
    const folder = await root.getDirectoryHandle(copiesFolder, { create: true });
    await removeLeftovers(folder);
    const entry = await folder.getFileHandle(job.name, { create: true });
    copy = await entry.createSyncAccessHandle();
    await glue.default({ module_or_path: job.module });
    const facts = write(job, copy);
    copy.flush();
    copy.close();
    const file = await entry.getFile();
    if (file.size !== facts.size) return { kind: "refused", code: "not_written" };
    return { kind: "copied", file, facts };
  } catch (error: unknown) {
    // The browser gave no file system, or none a worker can write to.
    if (copy === undefined) return { kind: "refused", code: "not_written" };
    copy.close();
    return { kind: "refused", code: refusalOf(error) };
  }
}

/** Deletes the copies of tabs that closed before they could. */
async function removeLeftovers(folder: FileSystemDirectoryHandle): Promise<void> {
  for await (const name of folder.keys()) {
    await navigator.locks.request(name, { ifAvailable: true }, async (free) => {
      if (free !== null) await removeCopy(name);
    });
  }
}

function write(job: CopyJob, copy: FileSystemSyncAccessHandle): CopyFacts | VideoFacts {
  const { source, maxDurationSecs } = job;
  const reader = new FileReaderSync();
  let written = 0;
  let share = 0;
  const host: glue.CopyHost = {
    sourceLength: source.size,
    readSource(offset, length) {
      // The parser goes through the source twice and writes the second time.
      share = Math.max(share, (written === 0 ? 0 : 0.5) + offset / source.size / 2);
      answer({ kind: "progress", share });
      return new Uint8Array(reader.readAsArrayBuffer(source.slice(offset, offset + length)));
    },
    writeCopy(piece) {
      if (copy.write(piece, { at: written }) !== piece.length) throw new Error("not written");
      written += piece.length;
    },
  };
  if (maxDurationSecs === null) return factsOf(glue.cleanSound(host));
  const video = glue.cleanVideo(host, maxDurationSecs);
  const { width, height, hasSound } = video;
  return { ...factsOf(video.file), width, height, hasSound };
}

function factsOf({ contentIdText: contentId, size, durationMillis }: glue.CleanFile): CopyFacts {
  return { contentId, size, durationMillis };
}

function refusalOf(error: unknown): CopyRefusal {
  // The browser gave no room.
  if (error instanceof DOMException) return "not_written";
  const message = error instanceof Error ? error.message : "";
  return copyRefusals.find((code) => code === message) ?? "unexpected";
}
