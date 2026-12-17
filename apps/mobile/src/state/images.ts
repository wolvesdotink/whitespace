// The one owner of downloaded images, by content id, for one signed-in
// account. Every screen that shows an image asks here, so an image seen in
// the feed is not fetched again on the author's page, and nothing else
// holds a copy of the bytes or of their address.

import type { DecodedImage, ImageFailure, ImageRead, PostImage } from "../images/read";
import { canRetry } from "../images/read";

/** What a screen shows in the place of one image. */
export type ImageState =
  /** Not fetched yet: no screen shows it, or it waits for a free download. */
  | { readonly kind: "waiting" }
  | { readonly kind: "loading" }
  | {
      readonly kind: "shown";
      readonly uri: string;
      /** The size the platform decoded. */
      readonly width: number;
      readonly height: number;
      /** Whether the hub's hints agree with that size, so their placeholder may stay behind it. */
      readonly hintsFit: boolean;
    }
  | { readonly kind: "failed"; readonly failure: ImageFailure; readonly retry: boolean };

export type ReadImage = (image: PostImage, signal: AbortSignal) => Promise<ImageRead>;

/**
 * How many downloads run at once. A screen 360 pt wide shows one or two
 * photos, and a post either side of them is near enough to fetch, so about
 * four to six images are wanted at a time. Three at once lets the first of
 * them, which the list asks for first, finish before the others start, and
 * keeps the burst a provider sees small.
 */
export const DOWNLOADS_AT_ONCE = 3;

/**
 * The bytes the store keeps of images no screen shows, so scrolling back a
 * few posts shows them again without another request: 32 MiB, about eight
 * photos of 4 MiB or sixty of 512 KiB. Images on screen are never dropped,
 * whatever their size; the least recently shown are dropped first.
 */
export const IMAGE_BUDGET_BYTES = 32 * 1024 * 1024;

type Entry = {
  readonly image: PostImage;
  state: ImageState;
  /** How many places on screen show it now. */
  watchers: number;
  /** The download, while one runs. */
  stop: AbortController | undefined;
  decoded: DecodedImage | undefined;
  /** When it last left the screen, by the store's own counter. */
  left: number;
};

const WAITING: ImageState = Object.freeze({ kind: "waiting" });
const LOADING: ImageState = Object.freeze({ kind: "loading" });

/**
 * Downloads an image only while a screen shows it or is about to (`want`),
 * at most `DOWNLOADS_AT_ONCE` at a time, and stops a download whose image
 * left every screen. It keeps what it decoded within `IMAGE_BUDGET_BYTES`
 * and releases an image only when no screen shows it, so an address is
 * never revoked under a drawn image. `end` releases everything, for a
 * sign-out. Nothing is kept across a reload: it lives in memory only.
 */
export class ImageStore {
  readonly #read: ReadImage;
  readonly #budget: number;
  readonly #atOnce: number;
  readonly #entries = new Map<string, Entry>();
  /** Wanted images that wait for a download, in the order they were wanted. */
  #queue: Entry[] = [];
  #running = 0;
  #clock = 0;
  #ended = false;
  readonly #listeners = new Set<() => void>();

  constructor(
    read: ReadImage,
    {
      budget = IMAGE_BUDGET_BYTES,
      atOnce = DOWNLOADS_AT_ONCE,
    }: { budget?: number; atOnce?: number } = {},
  ) {
    this.#read = read;
    this.#budget = budget;
    this.#atOnce = atOnce;
  }

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** The state of the image with this content id. The same object until it changes. */
  stateOf = (original: string): ImageState => this.#entries.get(original)?.state ?? WAITING;

  /** The bytes held for decoded images, on screen or not. */
  get heldBytes(): number {
    let held = 0;
    for (const entry of this.#entries.values()) held += entry.decoded?.bytes ?? 0;
    return held;
  }

  /**
   * Says that a place on screen shows `image`, or is about to. Returns the
   * function that says it no longer does; calling it twice counts once.
   */
  want(image: PostImage): () => void {
    if (this.#ended) return () => undefined;
    let entry = this.#entries.get(image.original);
    if (entry === undefined) {
      entry = { image, state: WAITING, watchers: 0, stop: undefined, decoded: undefined, left: 0 };
      this.#entries.set(image.original, entry);
    }
    const wanted = entry;
    wanted.watchers += 1;
    if (wanted.state.kind === "waiting" && !this.#queue.includes(wanted)) {
      this.#queue.push(wanted);
      this.#pump();
    }
    let done = false;
    return () => {
      if (done) return;
      done = true;
      this.#unwant(wanted);
    };
  }

  /** Fetches an image again after a failure that another try can change. */
  retry(original: string): void {
    const entry = this.#entries.get(original);
    if (entry === undefined || entry.state.kind !== "failed" || !entry.state.retry) return;
    this.#set(entry, WAITING);
    if (entry.watchers > 0) {
      this.#queue.push(entry);
      this.#pump();
    }
  }

  /**
   * Stops every download and releases every image, for a sign-out or a
   * deleted account. Later calls change nothing.
   */
  end(): void {
    if (this.#ended) return;
    this.#ended = true;
    for (const entry of this.#entries.values()) {
      entry.stop?.abort();
      entry.decoded?.release();
    }
    this.#entries.clear();
    this.#queue = [];
    this.#notify();
  }

  #unwant(entry: Entry): void {
    if (this.#ended || this.#entries.get(entry.image.original) !== entry) return;
    entry.watchers -= 1;
    if (entry.watchers > 0) return;
    this.#queue = this.#queue.filter((queued) => queued !== entry);
    // The download stops at once; its answer sets the state back to waiting.
    entry.stop?.abort();
    this.#clock += 1;
    entry.left = this.#clock;
    this.#trim();
  }

  #pump(): void {
    while (this.#running < this.#atOnce) {
      const entry = this.#queue.shift();
      if (entry === undefined) return;
      if (entry.watchers === 0 || entry.state.kind !== "waiting") continue;
      void this.#load(entry);
    }
  }

  async #load(entry: Entry): Promise<void> {
    const stop = new AbortController();
    entry.stop = stop;
    this.#running += 1;
    this.#set(entry, LOADING);
    let result: ImageRead;
    try {
      result = await this.#read(entry.image, stop.signal);
    } catch {
      result = { kind: "failed", failure: "unreachable" };
    } finally {
      this.#running -= 1;
      entry.stop = undefined;
    }
    if (this.#ended || this.#entries.get(entry.image.original) !== entry) {
      if (result.kind === "shown") result.image.release();
      return;
    }
    switch (result.kind) {
      case "shown": {
        const { uri, width, height } = result.image;
        entry.decoded = result.image;
        this.#set(entry, { kind: "shown", uri, width, height, hintsFit: result.hintsFit });
        break;
      }
      case "failed":
        this.#set(entry, {
          kind: "failed",
          failure: result.failure,
          retry: canRetry(result.failure),
        });
        break;
      case "aborted":
        this.#set(entry, WAITING);
        // Wanted again while its download stopped: it goes back in line.
        if (entry.watchers > 0) this.#queue.push(entry);
        break;
    }
    this.#pump();
    this.#trim();
  }

  /**
   * Drops the images that left the screen longest ago, until what the store
   * holds fits the budget. An image on screen is never dropped.
   */
  #trim(): void {
    let held = this.heldBytes;
    if (held <= this.#budget) return;
    const idle = [...this.#entries.values()]
      .filter((entry) => entry.watchers === 0 && entry.decoded !== undefined)
      .sort((a, b) => a.left - b.left);
    for (const entry of idle) {
      if (held <= this.#budget) break;
      held -= entry.decoded?.bytes ?? 0;
      entry.decoded?.release();
      this.#entries.delete(entry.image.original);
    }
    this.#notify();
  }

  #set(entry: Entry, state: ImageState): void {
    entry.state = state;
    this.#notify();
  }

  #notify(): void {
    for (const listener of this.#listeners) listener();
  }
}
