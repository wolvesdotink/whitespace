// The files of a photo of a post, a story or a message. The JPEG is made and shown first.
// Where the platform can, an AVIF of the same picture is made after it, which
// goes out in its place if it is done and smaller when the person posts.

import type { AspectRatioCode } from "@whitespace/crypto";
import { type FileBytes, type PhotoEncoder, type PreparedPhoto, preparePhoto } from "./prepare";

/** As `PhotoEncoder`, but it writes an AVIF, and stops once `signal` aborts. */
export type AvifEncoder = (
  ...args: [...Parameters<PhotoEncoder>, signal: AbortSignal]
) => ReturnType<PhotoEncoder>;

/**
 * What a hub without a decoder, or whose decoder does not read a file, answers to
 * an AVIF, and one that does not know the colour profile that an iPhone wrote.
 */
const REFUSALS: readonly string[] = [
  "media_type_not_supported",
  "image_malformed",
  "image_personal_metadata",
  "scan_failed",
];

/** Writes photos as AVIF, one at a time, since the pixels of each are 10 to 14 MB. */
export class AvifPhotos {
  readonly #encode: AvifEncoder;
  readonly #contentId: (bytes: Uint8Array) => string;
  readonly #hub: { refusesAvif: boolean };
  #queue: Promise<unknown> = Promise.resolve();

  /** `hub` outlives this, which ends with the session: what a hub refused, it refuses until the app starts again. */
  constructor(
    encode: AvifEncoder,
    contentId: (bytes: Uint8Array) => string,
    hub: { refusesAvif: boolean },
  ) {
    this.#encode = encode;
    this.#contentId = contentId;
    this.#hub = hub;
  }

  /** Whether the hub refused one. Only JPEG goes out then. */
  get isRefused(): boolean {
    return this.#hub.refusesAvif;
  }

  refuse(): void {
    this.#hub.refusesAvif = true;
  }

  /** The AVIF of `source` in the frame `aspect`, or `null`, also once `signal` aborted. */
  make(
    source: FileBytes,
    aspect: AspectRatioCode,
    signal: AbortSignal,
  ): Promise<PreparedPhoto | null> {
    const made = this.#queue.then(async () => {
      if (signal.aborted || this.isRefused) return null;
      const encode: PhotoEncoder = (...args) => this.#encode(...args, signal);
      const tools = { encode, contentId: this.#contentId, writes: "image/avif" } as const;
      try {
        const prep = await preparePhoto(source, aspect, tools);
        return prep.ok && !signal.aborted ? prep.photo : null;
      } catch {
        // The picked file went with its photo.
        return null;
      }
    });
    const done = () => {};
    this.#queue = made.then(done, done);
    return made;
  }
}

export class PhotoFile {
  /** What the screen draws: the JPEG, or the file that a last draft had. */
  readonly shown: PreparedPhoto;
  readonly #photos: AvifPhotos | undefined;
  readonly #work = new AbortController();
  #avif: PreparedPhoto | null = null;
  #sent: PreparedPhoto;

  /** Without `photos` it stays the one file that it is. */
  constructor(shown: PreparedPhoto, photos?: AvifPhotos) {
    this.shown = shown;
    this.#sent = shown;
    this.#photos = photos;
  }

  /** The file that goes out, as `choose` left it. */
  get sent(): PreparedPhoto {
    return this.#sent;
  }

  /** Whether the one that goes out has a JPEG beside it. */
  get hasOther(): boolean {
    return this.#sent !== this.shown;
  }

  /** Whether one of its files is `contentId`. */
  isOf(contentId: string): boolean {
    return [this.shown, this.#sent, this.#avif].some((file) => file?.contentId === contentId);
  }

  /** Makes the AVIF from the picked file. Resolves to its content id if it is there and smaller. */
  async encode(source: FileBytes): Promise<string | null> {
    const { signal } = this.#work;
    const made = (await this.#photos?.make(source, this.shown.aspect, signal)) ?? null;
    const { size, width, height } = this.shown;
    const fits = made !== null && made.width === width && made.height === height;
    if (!fits || made.size >= size || signal.aborted) return null;
    this.#avif = made;
    return made.contentId;
  }

  /**
   * Chooses what goes out, before anything is signed: the AVIF if it is there,
   * else the JPEG. What is not done by then stops, so a later press keeps the
   * choice. `isTaken` says whether another photo of the post has the file.
   */
  choose(isTaken: (contentId: string) => boolean = () => false): void {
    this.#work.abort();
    if (this.#avif !== null && !isTaken(this.#avif.contentId)) this.#sent = this.#avif;
    this.#avif = null;
    if (this.#photos?.isRefused) this.#sent = this.shown;
  }

  /**
   * Whether the refusal `code` of the files `objects`, or of no named one, is
   * about the AVIF that went out, and there is a JPEG to send.
   */
  isRefusedBy(code: string | undefined, objects: readonly string[]): boolean {
    if (!this.hasOther || code === undefined || !REFUSALS.includes(code)) return false;
    return objects.length === 0 || objects.includes(this.#sent.contentId);
  }

  /** Lets go of everything, and stops what is being made. */
  release(): void {
    this.#work.abort();
    this.#avif = null;
    this.#sent = this.shown;
    this.shown.release();
  }
}
