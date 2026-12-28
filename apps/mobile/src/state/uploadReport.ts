// The upload of a video or a sound, as the screens show it and as screen
// readers hear it. A run goes on where the one before stopped, so one report
// follows all of them.

import type { PublishProgress, RetryReason } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";

/** How far an upload is. `again`: what had arrived was lost, and it began anew. */
export type Upload = {
  readonly arrived: number;
  /** The bytes of all files of the post or the story. */
  readonly size: number;
  readonly again: boolean;
};

/** Whether `now` tells a screen more than that bytes arrived, of which `UploadReport` tells. */
export function isStep(before: PublishProgress | null, now: PublishProgress): boolean {
  return before?.stage !== now.stage || before.held !== now.held;
}

/**
 * How far the upload is, for the one line that shows it: a part can arrive
 * many times a second, and the screen around the line stays as it is. It also
 * says four things by itself: that the upload began, that half of it is there, that the
 * connection went and that the upload goes on. A sentence at each part would
 * talk over the person up to 256 times; the bar can be read at any time.
 */
export class UploadReport {
  readonly #say: (message: MessageId) => void;
  /** Whether the draft has a video or a sound. Photos have a line of their own. */
  readonly #isRecording: boolean;
  /** How far it was at last. It outlives the upload: files that were lost since go up once more. */
  #upload: Upload | null = null;
  #isUploading = false;
  #saidHalf = false;
  #paused = false;
  readonly #listeners = new Set<() => void>();

  constructor(say: (message: MessageId) => void, isRecording: boolean) {
    this.#say = say;
    this.#isRecording = isRecording;
  }

  /** What the screen shows, or `null` while nothing of a video or a sound uploads. */
  get upload(): Upload | null {
    return this.#isRecording && this.#isUploading ? this.#upload : null;
  }

  getSnapshot = (): Upload | null => this.upload;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** Takes what a run tells. Answers whether more bytes arrived than before. */
  told(progress: PublishProgress): boolean {
    const arrived = this.#take(progress);
    for (const listener of this.#listeners) listener();
    return arrived;
  }

  #take(progress: PublishProgress): boolean {
    this.#isUploading = progress.stage === "uploading";
    if (!this.#isUploading) return false;
    const { heldBytes: arrived } = progress;
    const size = progress.totalBytes;
    const before = this.#upload;
    const again = before !== null && (before.again || arrived < before.arrived);
    this.#upload = { arrived, size, again };
    if (this.#isRecording) this.#sayOf(before, arrived, size);
    return before !== null && arrived > before.arrived;
  }

  /** A run stopped and can go on. Answers whether this said so, in place of the caller. */
  pause(reason: RetryReason): boolean {
    this.#paused = true;
    if (!isCut(reason, this.upload)) return false;
    this.#say("compose.upload.gone");
    return true;
  }

  #sayOf(before: Upload | null, arrived: number, size: number): void {
    if (before === null) {
      this.#saidHalf = arrived * 2 >= size;
      this.#say(arrived === 0 ? "compose.upload.begins" : "compose.upload.goesOn");
    } else if (arrived < before.arrived) {
      this.#paused = false;
      this.#say("compose.upload.again");
    } else if (arrived > before.arrived && this.#paused) {
      this.#paused = false;
      this.#say("compose.upload.goesOn");
    } else if (!this.#saidHalf && arrived * 2 >= size && arrived < size) {
      this.#saidHalf = true;
      this.#say("compose.upload.half");
    }
  }
}

/** Whether a run that waits for `reason` lost the connection in the middle of `upload`. */
export function isCut(reason: RetryReason, upload: Upload | null): boolean {
  return reason === "network" && upload !== null && upload.arrived > 0;
}
