// The drafts of parts of a collaboration that the account writes, each in a
// store like that of a post or a story. In memory only, as the post itself on
// the web.

import type { PartToDeliver } from "./draft";

/** What a closed tab or a sign-out would leave behind: nothing, words, or a draft that is on its way. */
export type Unsent = "none" | "words" | "pending";

/** The store of one draft, as that of a post or of a story. */
type Store<T> = {
  setPart(part: PartToDeliver): void;
  subscribe(listener: () => void): () => void;
  getSnapshot(): T;
};

export class PartDrafts<T, S extends Store<T>> {
  readonly #stores = new Map<string, S>();
  readonly #listeners = new Set<() => void>();
  readonly #make: (part: PartToDeliver) => S;
  readonly #unsent: (draft: T) => Unsent;

  constructor(make: (part: PartToDeliver) => S, unsent: (draft: T) => Unsent) {
    this.#make = make;
    this.#unsent = unsent;
  }

  /** The draft under `key`, which names the same part in every version of the terms. */
  of(key: string, part: PartToDeliver): S {
    const held = this.#stores.get(key);
    if (held !== undefined) {
      held.setPart(part);
      return held;
    }
    const made = this.#make(part);
    made.subscribe(() => {
      for (const listener of this.#listeners) listener();
    });
    this.#stores.set(key, made);
    return made;
  }

  all = (): readonly S[] => [...this.#stores.values()];

  getSnapshot = (): Unsent => {
    const left = this.all().map((store) => this.#unsent(store.getSnapshot()));
    return left.find((one) => one === "pending") ?? left.find((one) => one === "words") ?? "none";
  };

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };
}
