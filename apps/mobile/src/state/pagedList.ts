// A list the hub hands out in pages, newest first: the following feed, a
// page's posts, and the account's own lists. One instance owns one list,
// and the screens that show it read its snapshot and call its methods.

import type { Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { isBlocked, onceUnblocked } from "./afterBlock";

/** One page as the list's reader returns it, with optional metadata. */
export type Page<T, M = undefined> = {
  readonly items: readonly T[];
  readonly nextCursor: string | null;
  readonly meta?: M;
};

/**
 * The two lists of one page of the hub, such as reports of posts and of
 * comments, as one list in the hub's order: newest first by `at`, and by
 * `id` descending within a second. The hub cuts one page from both lists
 * and its cursor follows the last of both, so the page merged is in order
 * with the pages before and after.
 */
export function newestFirst<T>(
  lists: readonly (readonly T[])[],
  at: (item: T) => number,
  id: (item: T) => string,
): T[] {
  return lists.flat().sort((a, b) => at(b) - at(a) || (id(a) < id(b) ? 1 : id(a) > id(b) ? -1 : 0));
}

/** Every item of `list`, or `null` if a page of it cannot be read. */
export async function readAll<T>(list: (cursor: string | null) => Promise<Outcome<Page<T>>>) {
  const all: T[] = [];
  let cursor: string | null = null;
  do {
    const page: Outcome<Page<T>> = await list(cursor);
    if (!page.ok) return null;
    all.push(...page.value.items);
    cursor = page.value.nextCursor;
  } while (cursor !== null);
  return all;
}

/** Reads one page. `null` asks for the first. */
export type PageReader<T, M = undefined> = (cursor: string | null) => Promise<Outcome<Page<T, M>>>;

export type ListSnapshot<T, M = undefined> = {
  /**
   * Where the first page stands. `idle` before anything was asked; a list
   * keeps its items while it reads the first page again.
   */
  readonly first:
    | { readonly kind: "idle" | "loading" | "ready" }
    | { readonly kind: "error"; readonly problem: Problem };
  readonly items: readonly T[];
  /**
   * Where the next page stands. `end` after the last page. `loading` only
   * while the read of `cursor` runs: if a new walk drops its answer, the
   * cursor goes back to `idle`, unless the new walk replaced the list.
   */
  readonly more:
    | { readonly kind: "idle" | "loading"; readonly cursor: string }
    | { readonly kind: "end" }
    | { readonly kind: "error"; readonly cursor: string; readonly problem: Problem };
  /** A refresh with items on screen runs. */
  readonly refreshing: boolean;
  /**
   * Something this tab did may have changed the list, such as a follow:
   * the next `load` reads the first page again.
   */
  readonly stale: boolean;
  /** Metadata from the most recently accepted page, or what `setMeta` set since. */
  readonly meta: M | undefined;
};

const INITIAL = {
  first: { kind: "idle" },
  items: [],
  more: { kind: "end" },
  refreshing: false,
  stale: false,
  meta: undefined,
} as const;

/**
 * A list in pages. It reads only when asked: `load` reads the first page
 * once (and again only after `markStale`), `refresh` reads it again, and
 * `loadMore` reads the next page. It never polls. An answer to a read that
 * a newer read replaced is dropped.
 */
export class PagedList<T extends { readonly id: string }, M = undefined> {
  #snapshot: ListSnapshot<T, M> = { ...INITIAL, items: [], meta: undefined };
  readonly #listeners = new Set<() => void>();
  readonly #read: PageReader<T, M>;
  /** Counts the walks: a new first page starts one, and drops answers of the last. */
  #walk = 0;
  /**
   * The filters and updates given while reads ran, in order, so an answer
   * that was in flight when an item was filtered out or changed does not
   * bring back the old one. Emptied when no read runs.
   */
  #edits: ((items: readonly T[]) => readonly T[])[] = [];
  #reading = 0;
  /**
   * Counts the calls of `setMeta`: a page whose read began before one
   * carries metadata older than what was set, so it does not replace it.
   */
  #metaSet = 0;

  constructor(read: PageReader<T, M>) {
    this.#read = read;
  }

  getSnapshot = (): ListSnapshot<T, M> => this.#snapshot;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /**
   * Reads a page. A reader that throws, as on an answer the app cannot
   * read, gives a problem like any other, so the list never stays loading.
   */
  async #page(cursor: string | null): Promise<Outcome<Page<T, M>>> {
    const from = this.#edits.length;
    this.#reading += 1;
    let answer: Outcome<Page<T, M>>;
    try {
      answer = await this.#read(cursor);
    } catch {
      answer = { ok: false, problem: { kind: "unexpected" } };
    }
    const edits = this.#edits.slice(from);
    this.#reading -= 1;
    if (this.#reading === 0) this.#edits = [];
    if (isBlocked(answer)) onceUnblocked(this.#afterBlock);
    if (!answer.ok || edits.length === 0) return answer;
    const items = edits.reduce((list, edit) => edit(list), answer.value.items);
    return { ok: true, value: { ...answer.value, items } };
  }

  #set(next: ListSnapshot<T, M>): void {
    this.#snapshot = next;
    for (const listener of this.#listeners) listener();
  }

  /** Reads the first page if the list has none yet, or if it is stale. */
  load(): Promise<void> {
    const { first, stale } = this.#snapshot;
    if (first.kind === "loading") return Promise.resolve();
    if (first.kind === "idle") return this.#first({ keep: false });
    if (stale) return this.#first({ keep: true });
    return Promise.resolve();
  }

  /** Reads the first page again and replaces the list with it. */
  refresh(): Promise<void> {
    return this.#first({ keep: this.#snapshot.items.length > 0 });
  }

  /** After a failed first page: shows loading and reads it again. */
  retry(): Promise<void> {
    return this.#first({ keep: false });
  }

  /** Reads again what the hub refused because another device blocked this one. */
  readonly #afterBlock = (): void => {
    const { first, more } = this.#snapshot;
    if (first.kind === "error" && first.problem.kind === "device_paused") void this.refresh();
    else if (more.kind === "error" && more.problem.kind === "device_paused") void this.loadMore();
  };

  async #first({ keep }: { keep: boolean }): Promise<void> {
    const walk = ++this.#walk;
    const metaSet = this.#metaSet;
    const current = this.#snapshot;
    // The metadata stays until a page brings its own: an empty list is not
    // kept, but what is known about it still holds.
    this.#set(
      keep
        ? { ...current, refreshing: true, stale: false }
        : { ...INITIAL, first: { kind: "loading" }, meta: current.meta },
    );
    const answer = await this.#page(null);
    if (walk !== this.#walk) return;
    if (answer.ok) {
      this.#set({
        first: { kind: "ready" },
        items: unique(answer.value.items),
        more: moreAfter(answer.value.nextCursor),
        refreshing: false,
        // A mark given while the page was read may be newer than the page.
        stale: this.#snapshot.stale,
        meta: this.#metaAfter(answer.value, metaSet),
      });
    } else if (keep) {
      // The list stays as it was, with the problem where its first page
      // is, so a failed refresh does not empty a list on screen.
      this.#set({
        ...this.#snapshot,
        first: { kind: "error", problem: answer.problem },
        refreshing: false,
      });
    } else {
      this.#set({
        ...INITIAL,
        first: { kind: "error", problem: answer.problem },
        meta: this.#snapshot.meta,
      });
    }
  }

  /** The metadata after an accepted page whose read began at `metaSet`. */
  #metaAfter(page: Page<T, M>, metaSet: number): M | undefined {
    return page.meta !== undefined && metaSet === this.#metaSet ? page.meta : this.#snapshot.meta;
  }

  /**
   * Reads the next page, if there is one and no read of it runs. Not while
   * a refresh runs: its cursor belongs to the list the refresh replaces.
   */
  async loadMore(): Promise<void> {
    const { more, refreshing } = this.#snapshot;
    if (refreshing || (more.kind !== "idle" && more.kind !== "error")) return;
    const walk = this.#walk;
    const metaSet = this.#metaSet;
    const cursor = more.cursor;
    const loading = { kind: "loading", cursor } as const;
    this.#set({ ...this.#snapshot, more: loading });
    const answer = await this.#page(cursor);
    const current = this.#snapshot;
    if (walk !== this.#walk) {
      // A new walk began. Its answer replaces `more`; until it does, or if
      // it fails and keeps these items, their next page is still `cursor`.
      if (current.more === loading) this.#set({ ...current, more: { kind: "idle", cursor } });
      return;
    }
    this.#set(
      answer.ok
        ? {
            ...current,
            // An item can move to the next page while the list is read; it
            // shows once.
            items: unique([...current.items, ...answer.value.items]),
            more: moreAfter(answer.value.nextCursor),
            meta: this.#metaAfter(answer.value, metaSet),
          }
        : { ...current, more: { kind: "error", cursor, problem: answer.problem } },
    );
  }

  /**
   * Keeps only the items `keep` accepts, without asking the hub, also in
   * the answers of reads that run now.
   */
  filter(keep: (item: T) => boolean): void {
    this.#edit((items) => items.filter(keep));
  }

  /**
   * Replaces the item `id` names with what `change` makes of it, without
   * asking the hub, also in the answers of reads that run now. `change`
   * keeps the id.
   */
  update(id: string, change: (item: T) => T): void {
    this.#edit((items) => items.map((item) => (item.id === id ? change(item) : item)));
  }

  #edit(edit: (items: readonly T[]) => readonly T[]): void {
    if (this.#reading > 0) this.#edits.push(edit);
    const current = this.#snapshot;
    const items = edit(current.items);
    if (
      items.some((item, index) => item !== current.items[index]) ||
      items.length !== current.items.length
    )
      this.#set({ ...current, items });
  }

  /**
   * Sets the metadata without a read, as the author's toggle does. A page
   * whose read runs now does not replace it; a read that starts later does.
   */
  setMeta(meta: M): void {
    this.#metaSet += 1;
    this.#set({ ...this.#snapshot, meta });
  }

  /** Says that the list may have changed: the next `load` reads it again. */
  markStale(): void {
    if (!this.#snapshot.stale) this.#set({ ...this.#snapshot, stale: true });
  }
}

function moreAfter(cursor: string | null): ListSnapshot<never, never>["more"] {
  return cursor === null ? { kind: "end" } : { kind: "idle", cursor };
}

function unique<T extends { readonly id: string }>(items: readonly T[]): readonly T[] {
  const seen = new Set<string>();
  return items.filter((item) => {
    if (seen.has(item.id)) return false;
    seen.add(item.id);
    return true;
  });
}
