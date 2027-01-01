// The one owner of the cost page's state: the months read so far, where the
// first page and the next one stand, and what the ledger said about itself.
// Screens read its snapshot and call its methods; nothing else keeps a copy.

import type { Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { publicHubUrl } from "../session/publicHub";
import { timedFetch } from "../session/transport";
import {
  type Commission,
  type CostMonth,
  type CostPage,
  type CostReader,
  costReader,
  type Stated,
} from "./months";

export type CostSnapshot = Stated & {
  /**
   * Where the newest page stands. `ready` carries what the ledger said of
   * itself in that page, so an empty ledger reads apart from a ledger whose
   * months are not over yet. The months stay while a refresh runs or after
   * one failed.
   */
  readonly first:
    | { readonly kind: "idle" | "loading" }
    | { readonly kind: "ready"; readonly ledger: "empty" | "open" }
    | { readonly kind: "error"; readonly problem: Problem };
  /** Newest first, as the hub ordered them, every page read so far. */
  readonly months: readonly CostMonth[];
  /** The commission rate, as the newest page said it. */
  readonly commission: Commission | null;
  /** Where the next page stands: the month it starts before, or `end` after the last. */
  readonly more:
    | { readonly kind: "end" }
    | { readonly kind: "idle" | "loading"; readonly before: string }
    | { readonly kind: "error"; readonly before: string; readonly problem: Problem };
  /** A refresh with months on screen runs. */
  readonly refreshing: boolean;
};

const INITIAL: CostSnapshot = {
  first: { kind: "idle" },
  months: [],
  commission: null,
  hosting: null,
  prices: null,
  electricity: null,
  more: { kind: "end" },
  refreshing: false,
};

/**
 * The platform's costs in pages, as the hub pages them. It reads only when
 * asked and never on a timer. One read of a kind runs at a time: a second
 * `load`, `retry` or `loadMore` while one runs does nothing, and an answer to
 * a read that a newer read of the first page replaced is dropped. Every read
 * is unsigned and the same for everyone, so asking twice changes nothing at
 * the hub.
 */
export class CostStore {
  #snapshot: CostSnapshot = INITIAL;
  readonly #listeners = new Set<() => void>();
  readonly #read: CostReader;
  /** Counts the reads of the first page: a new one drops the answers of the last. */
  #walk = 0;

  constructor(read: CostReader) {
    this.#read = read;
  }

  getSnapshot = (): CostSnapshot => this.#snapshot;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  #set(next: CostSnapshot): void {
    this.#snapshot = next;
    for (const listener of this.#listeners) listener();
  }

  /** A reader that throws gives a problem like any other, so nothing stays loading. */
  async #page(before: string | null, fresh = false): Promise<Outcome<CostPage>> {
    try {
      return await this.#read(before, fresh);
    } catch {
      return { ok: false, problem: { kind: "unexpected" } };
    }
  }

  /** Reads the newest page, once: the months stay for the life of the store. */
  load(): Promise<void> {
    return this.#snapshot.first.kind === "idle" ? this.#first(false, false) : Promise.resolve();
  }

  /** After a failed first read: shows loading and reads the newest page again. */
  retry(): Promise<void> {
    return this.#snapshot.first.kind === "loading" ? Promise.resolve() : this.#first(false, false);
  }

  /**
   * Reads the newest page again from the hub itself, past any cache, and
   * replaces the months with it, keeping them on screen meanwhile.
   */
  refresh(): Promise<void> {
    return this.#first(this.#snapshot.months.length > 0, true);
  }

  async #first(keep: boolean, fresh: boolean): Promise<void> {
    const walk = ++this.#walk;
    this.#set(
      keep ? { ...this.#snapshot, refreshing: true } : { ...INITIAL, first: { kind: "loading" } },
    );
    const answer = await this.#page(null, fresh);
    if (walk !== this.#walk) return;
    if (answer.ok) {
      const { ledger, months, next, commission, hosting, prices, electricity } = answer.value;
      this.#set({
        first: { kind: "ready", ledger },
        months,
        commission,
        hosting,
        prices,
        electricity,
        more: next === null ? { kind: "end" } : { kind: "idle", before: next },
        refreshing: false,
      });
    } else {
      this.#set(
        keep
          ? {
              ...this.#snapshot,
              first: { kind: "error", problem: answer.problem },
              refreshing: false,
            }
          : { ...INITIAL, first: { kind: "error", problem: answer.problem } },
      );
    }
  }

  /** Reads the next page, if there is one, none runs, and no refresh is replacing the months. */
  async loadMore(): Promise<void> {
    const { more, refreshing } = this.#snapshot;
    if (refreshing || (more.kind !== "idle" && more.kind !== "error")) return;
    const walk = this.#walk;
    const { before } = more;
    this.#set({ ...this.#snapshot, more: { kind: "loading", before } });
    const answer = await this.#page(before);
    const current = this.#snapshot;
    if (walk !== this.#walk) {
      // A new read of the first page began. Its answer sets the next page;
      // until it arrives, or if it fails and keeps these months, the next
      // page still starts before `before`.
      if (current.more.kind === "loading")
        this.#set({ ...current, more: { kind: "idle", before } });
      return;
    }
    if (!answer.ok) {
      this.#set({ ...current, more: { kind: "error", before, problem: answer.problem } });
      return;
    }
    const { months, next } = answer.value;
    this.#set({
      ...current,
      months: [...current.months, ...months],
      more: next === null ? { kind: "end" } : { kind: "idle", before: next },
    });
  }
}

let shared: CostStore | undefined;

/**
 * The store of this tab, made on first use with the hub of the build. It
 * belongs to no account: the page is public, so a sign-in, a sign-out or
 * another account keeps what it read. A reload starts from nothing. A build
 * that names no hub gets a store whose reads fail.
 */
export function publicCosts(): CostStore {
  shared ??= new CostStore(publicReader());
  return shared;
}

function publicReader(): CostReader {
  const baseUrl = publicHubUrl();
  if (baseUrl === null) return async () => ({ ok: false, problem: { kind: "unexpected" } });
  return costReader(baseUrl, timedFetch());
}
