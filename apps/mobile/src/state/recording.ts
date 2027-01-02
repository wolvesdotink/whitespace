// The video or the sound of a draft, of a post as of a story: its copy as it
// is made, its picture, and the files of both. One `RecordingFiles` owns the
// files of one draft; the draft holds what the screen shows of them.

import type { PendingPost } from "@whitespace/crypto";
import type { FileBytes, PhotoRefusal, PreparedPhoto } from "../photos/prepare";
import type { PostRecording } from "../player/read";
import type {
  PickedRecording,
  Poster,
  RecordingCopy,
  RecordingKit,
  RecordingRefusal,
  RecordingUse,
} from "../recordings/prepare";
import type { AccountApi, ComposedRecording, PhotoKit } from "../session/controller";
import type { LastRecording, LoadPicture } from "./lastDraft";

/** The video or the sound of a draft. */
export type DraftRecording = {
  /** Its own name in this draft, for focus. */
  readonly key: string;
  /** The picked file's name. */
  readonly name: string;
  /** A video's description or a sound's title, as typed. */
  readonly words: string;
  /** Whether the person ticked that they may publish the file. It leaves with the file, and no request carries it. */
  readonly rights: boolean;
  /** Whether this device converts the video for the post, or has. */
  readonly converted: boolean;
  /** The picture beside a sound, with its description as typed; `null` without one, and for a video. */
  readonly cover: (Pick<PreparedPhoto, "uri" | "contentId"> & { readonly altText: string }) | null;
  /** The copy to publish, and the video's picture; `null` for sound. */
  readonly copy:
    | { readonly kind: "making"; readonly percent: number }
    | {
        readonly kind: "ready";
        /** The content id of the copy. The same file gets the same one again. */
        readonly contentId: string;
        readonly size: number;
        readonly durationMillis: number;
        /** As `RecordingCopy` says. */
        readonly hiddenStart: boolean;
        /** Where the screen plays the copy, until it leaves the draft: an address in this page, or for one that this device does not have as its draft plays. */
        readonly open: PostRecording["open"];
        readonly poster: Pick<Poster, "uri" | "contentId" | "width" | "height"> | null;
        /** Whether the video gets another picture or the sound a cover, which publishing waits for. */
        readonly drawing: boolean;
      };
};

/** What a picked file begins with. */
const NEW = { words: "", rights: false, converted: false, cover: null } as const;

/** Whether this device has the file of the recording: not of one that the last draft of a part brought. */
export function isHere({ copy }: DraftRecording): boolean {
  return copy.kind === "making" || typeof copy.open === "string";
}

/** Whether nothing is left to make of it, so that it can be published. */
export function recordingReady({ copy }: DraftRecording): boolean {
  return copy.kind === "ready" && !copy.drawing;
}

/** What a run uploaded, where, and for whom. */
export type UploadedBy = Pick<PendingPost, "uploads" | "provider" | "organisation">;

/**
 * As `recording` leaves a draft: takes back what a run for the account or
 * organisation of `run` uploaded of it.
 */
export function takeBack(
  api: Pick<AccountApi, "takeBackRecording">,
  { contentId }: RecordingFiles,
  { copy }: DraftRecording,
  run: UploadedBy | null,
): void {
  if (contentId === undefined || copy.kind !== "ready") return;
  // A run lists its files before it sends them. The hub takes back what never came as well.
  if (run?.uploads[contentId] === undefined) return;
  api.takeBackRecording(contentId, copy.poster === null, run);
}

/** The draft that holds the recording. */
export type RecordingHost = {
  readonly kit: RecordingKit | undefined;
  /** What makes the cover of a sound, where the draft can have one. */
  readonly photos?: PhotoKit | undefined;
  /** The recording, or `null` without one or while the person may not change it. */
  readonly get: () => DraftRecording | null;
  /** Holds `next`, as the work on it goes on. */
  readonly show: (next: DraftRecording) => void;
  /** Holds `next`, which the person changed. */
  readonly edit: (next: DraftRecording) => void;
  readonly say: (
    id:
      | "compose.recording.ready"
      | "compose.recording.coverReady"
      | "compose.recording.pictureKept"
      | "compose.recording.pictureChosen",
  ) => void;
};

export class RecordingFiles {
  readonly #host: RecordingHost;
  /** The files, once they are ready. */
  #files: {
    readonly copy:
      | RecordingCopy
      | (LastRecording["file"] & Partial<Record<"blob" | "release", undefined>>);
    readonly poster: Poster | null;
    readonly cover: PreparedPhoto | null;
  } | null = null;
  /** Stops the work on the copy, as it leaves the draft. */
  #copying: AbortController | null = null;
  #keys = 0;

  constructor(host: RecordingHost) {
    this.#host = host;
  }

  /**
   * Makes the clean copy of `picked`, and for a video a picture from a tenth
   * of its length, past a fade from black. Resolves to the reason if there is
   * none, with the size of the file it is about, and to `null` once it is
   * ready or dropped. Nothing is sent.
   */
  async make(
    { name, blob }: PickedRecording,
    use: RecordingUse,
  ): Promise<{
    readonly key: string;
    readonly why: RecordingRefusal;
    readonly size: number;
  } | null> {
    const { kit, show, say } = this.#host;
    if (kit === undefined) return null;
    this.#keys += 1;
    const key = `recording-${this.#keys}`;
    const stop = new AbortController();
    this.#copying = stop;
    const making = (percent: number) =>
      show({ ...NEW, key, name, converted, copy: { kind: "making", percent } });
    let converted = false;
    let last = 0;
    making(last);
    let made = await kit
      .copy(blob, use, stop.signal, (share, converts = false) => {
        const percent = Math.floor(share * 100);
        if (stop.signal.aborted || (percent === last && converts === converted)) return;
        last = percent;
        converted = converts;
        making(percent);
      })
      .catch((): RecordingRefusal => "damaged");
    let { size: refusedSize } = blob;
    if (made !== null && typeof made === "object" && "noRoomFor" in made) {
      refusedSize = made.noRoomFor;
      made = "no_room";
    }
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
    if (typeof made === "string") return { key, why: made, size: refusedSize };
    this.#files = { copy: made, poster, cover: null };
    const { contentId, size, durationMillis, hiddenStart, uri: open } = made;
    const facts = { contentId, size, durationMillis, hiddenStart, open, poster };
    const copy = { kind: "ready", ...facts, drawing: false } as const;
    show({ ...NEW, key, name, converted, copy });
    say("compose.recording.ready");
    return null;
  }

  /**
   * Takes the recording of the last draft over, without the tick that no
   * request carries. Its file stays at the provider, and `load` brings its
   * picture. Resolves to whether nothing is missing, or the draft let go of it.
   */
  async takeOver({ shown, file }: LastRecording, load: LoadPicture): Promise<boolean> {
    const { show } = this.#host;
    this.#keys += 1;
    const stop = new AbortController();
    this.#copying = stop;
    const { picture, medium, title, altText, open } = shown;
    const video = medium === "video";
    const words = video ? altText : title;
    const name = video ? "video.mp4" : "sound.m4a";
    const begun = { ...NEW, key: `recording-${this.#keys}`, name, words };
    show({ ...begun, copy: { kind: "making", percent: 0 } });
    // A cover is square, and nothing reads the frame of a video's picture.
    const loaded = picture && typeof picture !== "string" ? await load(picture, 1) : null;
    if (stop.signal.aborted) {
      loaded?.release();
      return true;
    }
    if (video && loaded === null) return false;
    const poster = video ? loaded : null;
    const cover = video ? null : loaded;
    this.#files = { copy: file, poster, cover };
    show({
      ...{ ...begun, cover: cover && { uri: cover.uri, contentId: cover.contentId, altText } },
      copy: { kind: "ready", ...file, hiddenStart: false, open, poster, drawing: false },
    });
    return video || picture === null || cover !== null;
  }

  /** Whether the person says that they may publish the file. */
  setRights(rights: boolean): void {
    const recording = this.#host.get();
    if (recording !== null) this.#host.edit({ ...recording, rights });
  }

  /** Takes the picture of the video at `seconds` in place of the one it has. */
  async choosePicture(seconds: number): Promise<void> {
    const { kit, get, edit, say } = this.#host;
    const files = this.#files;
    const before = get();
    if (!files?.copy.blob || before?.copy.kind !== "ready" || before.copy.drawing) return;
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
    this.#files = { ...files, poster };
    edit({ ...recording, copy: { ...copy, poster } });
    say("compose.recording.pictureChosen");
  }

  /**
   * Makes a square copy of `source`, around its centre, the cover of the
   * sound. Resolves to the reason if there is none, and to `null` once the
   * sound has it or left the draft. `shown` says whether the post holds a
   * picture already: an original has one place in a post.
   */
  async chooseCover(
    source: FileBytes,
    shown: (contentId: string) => boolean,
  ): Promise<PhotoRefusal | { readonly kind: "duplicate" } | null> {
    const { photos, get, edit, say } = this.#host;
    const files = this.#files;
    const before = get();
    if (!photos || files === null || before?.copy.kind !== "ready" || before.copy.drawing) {
      source.release?.();
      return null;
    }
    edit({ ...before, copy: { ...before.copy, drawing: true } });
    const made = await photos
      .prepare(source, 1)
      .catch(() => ({ ok: false, refusal: { kind: "undecodable" } }) as const);
    source.release?.();
    const recording = get();
    // The person removed the sound meanwhile, or the session ended.
    if (this.#files !== files || recording?.copy.kind !== "ready") {
      if (made.ok) made.photo.release();
      return null;
    }
    const next = { ...recording, copy: { ...recording.copy, drawing: false } };
    if (!made.ok || shown(made.photo.contentId)) {
      edit(next);
      if (!made.ok) return made.refusal;
      made.photo.release();
      return { kind: "duplicate" };
    }
    this.#files = { ...files, cover: made.photo };
    const { uri, contentId } = made.photo;
    edit({ ...next, cover: { uri, contentId, altText: "" } });
    say("compose.recording.coverReady");
    return null;
  }

  removeCover(): void {
    const { get, edit } = this.#host;
    const recording = get();
    if (this.#files === null || recording === null) return;
    this.#files.cover?.release();
    this.#files = { ...this.#files, cover: null };
    edit({ ...recording, cover: null });
  }

  /** Stops the work on the files and deletes them. */
  drop(): void {
    this.#copying?.abort();
    this.#files?.copy.release?.();
    this.#files?.poster?.release();
    this.#files?.cover?.release();
    this.#files = null;
  }

  /** The content id of the copy, once it is ready. */
  get contentId(): string | undefined {
    return this.#files?.copy.contentId;
  }

  /** The content ids of the files, once they are ready. */
  get contentIds(): readonly string[] {
    const { copy, poster, cover } = this.#files ?? {};
    return [copy, poster, cover].flatMap((file) => file?.contentId ?? []);
  }

  /** The file with this content id, if it is one of these. */
  bytesOf(contentId: string): FileBytes | undefined {
    const { copy, poster, cover } = this.#files ?? {};
    return [copy, poster, cover].find((file) => file?.contentId === contentId)?.blob;
  }

  /** What to publish, with the words typed beside it, or `null` until it is ready. */
  composed({ words, cover: beside }: DraftRecording): ComposedRecording | null {
    if (this.#files === null) return null;
    const { copy, poster, cover } = this.#files;
    const { contentId, size, durationMillis } = copy;
    const picture = poster && { ...poster, size: poster.blob.size };
    const altText = beside?.altText ?? "";
    const ofCover = cover && { contentId: cover.contentId, size: cover.size, altText };
    return { contentId, size, durationMillis, words, poster: picture, cover: ofCover };
  }
}
