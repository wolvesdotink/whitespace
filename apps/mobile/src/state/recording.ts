// The video or the sound of a draft, of a post as of a story: its copy as it
// is made, its picture, and the files of both. One `RecordingFiles` owns the
// files of one draft; the draft holds what the screen shows of them.

import type { FileBytes } from "../photos/prepare";
import type {
  PickedRecording,
  Poster,
  RecordingCopy,
  RecordingKit,
  RecordingRefusal,
  RecordingUse,
} from "../recordings/prepare";
import type { ComposedRecording } from "../session/controller";

/** The video or the sound of a draft. */
export type DraftRecording = {
  /** Its own name in this draft, for focus. */
  readonly key: string;
  /** The picked file's name. */
  readonly name: string;
  /** A video's description or a sound's title, as typed. */
  readonly words: string;
  /** The copy to publish, and the video's picture; `null` for sound. */
  readonly copy:
    | { readonly kind: "making"; readonly percent: number }
    | {
        readonly kind: "ready";
        readonly size: number;
        readonly durationMillis: number;
        /** As `RecordingCopy` says. */
        readonly hiddenStart: boolean;
        /** Where the screen plays the copy, until it leaves the draft. */
        readonly uri: string;
        readonly poster: Pick<Poster, "uri" | "width" | "height"> | null;
        /** Whether the video gets another picture, which publishing waits for. */
        readonly drawing: boolean;
      };
};

/** Whether nothing is left to make of it, so that it can be published. */
export function recordingReady({ copy }: DraftRecording): boolean {
  return copy.kind === "ready" && !copy.drawing;
}

/** The draft that holds the recording. */
export type RecordingHost = {
  readonly kit: RecordingKit | undefined;
  /** The recording, or `null` without one or while the person may not change it. */
  readonly get: () => DraftRecording | null;
  /** Holds `next`, as the work on it goes on. */
  readonly show: (next: DraftRecording) => void;
  /** Holds `next`, which the person changed. */
  readonly edit: (next: DraftRecording) => void;
  readonly say: (
    id:
      | "compose.recording.ready"
      | "compose.recording.pictureKept"
      | "compose.recording.pictureChosen",
  ) => void;
};

export class RecordingFiles {
  readonly #host: RecordingHost;
  /** The files, once they are ready. */
  #files: { readonly copy: RecordingCopy; readonly poster: Poster | null } | null = null;
  /** Stops the work on the copy, as it leaves the draft. */
  #copying: AbortController | null = null;
  #keys = 0;

  constructor(host: RecordingHost) {
    this.#host = host;
  }

  /**
   * Makes the clean copy of `picked`, and for a video a picture from a tenth
   * of its length, past a fade from black. Resolves to the reason if there is
   * none, and to `null` once it is ready or dropped. Nothing is sent.
   */
  async make(
    { name, blob }: PickedRecording,
    use: RecordingUse,
  ): Promise<{ readonly key: string; readonly why: RecordingRefusal } | null> {
    const { kit, show, say } = this.#host;
    if (kit === undefined) return null;
    this.#keys += 1;
    const key = `recording-${this.#keys}`;
    const stop = new AbortController();
    this.#copying = stop;
    const making = (percent: number) =>
      show({ key, name, words: "", copy: { kind: "making", percent } });
    making(0);
    let last = 0;
    let made = await kit
      .copy(blob, use, stop.signal, (share) => {
        const percent = Math.floor(share * 100);
        if (stop.signal.aborted || percent === last) return;
        last = percent;
        making(percent);
      })
      .catch((): RecordingRefusal => "damaged");
    let poster: Poster | null = null;
    if (made !== null && typeof made === "object" && made.picture !== null) {
      poster = await kit.poster(made, made.durationMillis / 10_000);
      if (poster === null) {
        made.release();
        made = "no_picture";
      }
    }
    if (stop.signal.aborted || made === null) {
      if (typeof made === "object") made?.release();
      poster?.release();
      return null;
    }
    if (typeof made === "string") return { key, why: made };
    this.#files = { copy: made, poster };
    const { size, durationMillis, hiddenStart, uri } = made;
    const facts = { size, durationMillis, hiddenStart, uri, poster };
    show({ key, name, words: "", copy: { kind: "ready", ...facts, drawing: false } });
    say("compose.recording.ready");
    return null;
  }

  /** Takes the picture of the video at `seconds` in place of the one it has. */
  async choosePicture(seconds: number): Promise<void> {
    const { kit, get, edit, say } = this.#host;
    const files = this.#files;
    const before = get();
    if (files === null || before?.copy.kind !== "ready" || before.copy.drawing) return;
    edit({ ...before, copy: { ...before.copy, drawing: true } });
    const poster = await kit?.poster(files.copy, seconds);
    const recording = get();
    // The person removed the video or published it meanwhile.
    if (this.#files !== files || recording?.copy.kind !== "ready") {
      poster?.release();
      return;
    }
    const copy = { ...recording.copy, drawing: false };
    if (!poster) {
      edit({ ...recording, copy });
      say("compose.recording.pictureKept");
      return;
    }
    files.poster?.release();
    this.#files = { copy: files.copy, poster };
    edit({ ...recording, copy: { ...copy, poster } });
    say("compose.recording.pictureChosen");
  }

  /** Stops the work on the files and deletes them. */
  drop(): void {
    this.#copying?.abort();
    this.#files?.copy.release();
    this.#files?.poster?.release();
    this.#files = null;
  }

  /** The content id of the copy, once it is ready. */
  get contentId(): string | undefined {
    return this.#files?.copy.contentId;
  }

  /** The file with this content id, if it is one of these. */
  bytesOf(contentId: string): FileBytes | undefined {
    const { copy, poster } = this.#files ?? {};
    return [copy, poster].find((file) => file?.contentId === contentId)?.blob;
  }

  /** What to publish, described by `words`, or `null` until it is ready. */
  composed(words: string): ComposedRecording | null {
    if (this.#files === null) return null;
    const { copy, poster } = this.#files;
    const { contentId, size, durationMillis } = copy;
    const picture = poster && { ...poster, size: poster.blob.size };
    return { contentId, size, durationMillis, words, poster: picture };
  }
}
