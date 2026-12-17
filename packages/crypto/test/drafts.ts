// The package's in-memory draft store, as the tests use it: each kept value
// is a JSON copy, as a store writes it, and the tests read every value kept.

import { MemoryPendingStore, type PendingPost, type SavePending } from "../src/index.ts";

export class Drafts {
  readonly store = new MemoryPendingStore();
  /** Every value kept, in order. */
  readonly saved: PendingPost[] = [];

  /** Puts `pending` in the store, as the app does with a value it prepared. */
  put(pending: PendingPost): PendingPost {
    return this.store.put(pending);
  }

  readonly save: SavePending = async (next) => {
    const copy = JSON.parse(JSON.stringify(next)) as PendingPost;
    const kept = await this.store.save(copy);
    if (kept) this.saved.push(copy);
    return kept;
  };

  /** The value the store holds. */
  current(): PendingPost {
    const value = this.store.value;
    if (value === null) throw new Error("the store holds no value");
    return value;
  }
}
