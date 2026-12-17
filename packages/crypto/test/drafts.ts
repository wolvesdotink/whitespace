// A draft store as `SavePending` asks for it: it holds one value, and keeps
// a new one only if it holds the revision before it. The check and the
// write happen with no `await` between them, so two calls in one JavaScript
// realm are ordered. Each kept value is a JSON copy, as a store writes it.

import type { PendingPost, SavePending } from "../src/index.ts";

export class Drafts {
  value: PendingPost | null = null;
  /** Every value kept, in order. */
  readonly saved: PendingPost[] = [];

  /** Puts `pending` in the store, as the app does with a value it prepared or revised. */
  put(pending: PendingPost): PendingPost {
    this.value = pending;
    return pending;
  }

  readonly save: SavePending = async (next) => {
    if (this.value === null || next.revision !== this.value.revision + 1) return false;
    this.value = JSON.parse(JSON.stringify(next)) as PendingPost;
    this.saved.push(this.value);
    return true;
  };

  /** The value the store holds. */
  current(): PendingPost {
    if (this.value === null) throw new Error("the store holds no value");
    return this.value;
  }
}
