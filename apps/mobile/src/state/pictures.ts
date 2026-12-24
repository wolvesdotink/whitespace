// The pictures of people, organisations and projects that a screen shows, in
// memory. The hub answers each only to whoever reads its page, so the app asks
// for every one, with the reading pass that brought the page.

import type { DecodedImage } from "../images/read";
import type { ReaderApi } from "../session/controller";

/** The picture an answer of the hub names for a page. */
export type PagePicture = {
  /** The account, the organisation or the project. */
  readonly page: string;
  /** Its content id, so another picture is another address. */
  readonly id: string;
  /** Whether the page is one that only its members read: they sign the read. */
  readonly member?: boolean;
};

/**
 * The picture that `page` names as `id`, as a member to spread, or nothing for
 * a page without one. `member` where the account's own page is meant, or one
 * as only its members read it.
 */
export function pictureOf(
  page: string,
  id: string | null | undefined,
  member = false,
): { readonly picture?: PagePicture } {
  return id == null ? {} : { picture: { page, id, ...(member && { member }) } };
}

type Entry = {
  /** How many places on screen show it. */
  watchers: number;
  readonly stop: AbortController;
  drawn: DecodedImage | undefined;
};

const keyOf = ({ page, id, member }: PagePicture) => `${member === true} ${page} ${id}`;

/**
 * Reads each picture once while any place on screen shows it, and lets it go
 * with the last one. It keeps nothing beyond that: the HTTP cache of the
 * platform does for the five minutes the hub allows, and a picture that was
 * removed must not outlive them here. One that cannot be read is left out, and
 * the initials stay.
 */
export class PictureStore {
  readonly #read: ReaderApi["readPicture"];
  readonly #entries = new Map<string, Entry>();
  readonly #listeners = new Set<() => void>();
  #arrived = 0;

  constructor(read: ReaderApi["readPicture"]) {
    this.#read = read;
  }

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** The address to draw `picture` from, once it is here. */
  uriOf = (picture: PagePicture): string | undefined =>
    this.#entries.get(keyOf(picture))?.drawn?.uri;

  /** Changes with every picture that arrives, for a place that shows several. */
  arrived = (): number => this.#arrived;

  /** Says that a place on screen shows `picture`, and returns what says that it no longer does. */
  want(picture: PagePicture): () => void {
    const key = keyOf(picture);
    const known = this.#entries.get(key);
    const entry = known ?? { watchers: 0, stop: new AbortController(), drawn: undefined };
    entry.watchers += 1;
    if (known === undefined) {
      this.#entries.set(key, entry);
      void this.#load(picture, entry);
    }
    let done = false;
    return () => {
      if (done) return;
      done = true;
      entry.watchers -= 1;
      // The next screen or the next drawing of this one may want it in the same moment.
      queueMicrotask(() => {
        if (entry.watchers === 0) this.#drop(key, entry);
      });
    };
  }

  /** Lets every picture go, once the account left the device. */
  end(): void {
    for (const [key, entry] of this.#entries) this.#drop(key, entry);
  }

  #drop(key: string, entry: Entry): void {
    if (this.#entries.get(key) === entry) this.#entries.delete(key);
    entry.stop.abort();
    entry.drawn?.release();
    entry.drawn = undefined;
  }

  async #load(picture: PagePicture, entry: Entry): Promise<void> {
    const drawn = await this.#read(picture, entry.stop.signal);
    if (drawn === null) return;
    if (entry.stop.signal.aborted) {
      drawn.release();
      return;
    }
    entry.drawn = drawn;
    this.#arrived += 1;
    for (const listener of this.#listeners) listener();
  }
}

const stores = new WeakMap<ReaderApi, PictureStore>();

/** The pictures `api` reads, made on first use: of an account, or of a visitor. */
export function picturesFor(api: ReaderApi): PictureStore {
  const known = stores.get(api);
  if (known !== undefined) return known;
  const made = new PictureStore(api.readPicture);
  stores.set(api, made);
  return made;
}
