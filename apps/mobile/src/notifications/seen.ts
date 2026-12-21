// The highest notification id this device showed the signed-in account, and
// nothing else: no time, no count. The hub keeps no record of what a person
// read (notifications README, "Decisions"), so whether something is new is
// worked out here, from this id and the hub's answer to `newer_than`.

import type { Outcome } from "../session/controller";
import type { KeyValue } from "../stories/opened";

const KEY = "whitespace.seenNotification";

/** The highest notification id one account was shown on this device. */
export type SeenStorage = {
  /** The id; null when none is stored for the account or the storage fails. */
  readonly read: () => number | null;
  /** Replaces the id. */
  readonly write: (id: number) => void;
};

/** This device's remembered id. It holds the id of one account at most. */
export type DeviceSeen = {
  readonly of: (account: string) => SeenStorage;
  /** Forgets the id of `account`. That of another account stays. */
  readonly clear: (account: string) => void;
};

/**
 * The remembered id in `storage`, under one key that names its account, so
 * a write for another account replaces it and a read for another account
 * finds none. Without a storage, or where it fails, nothing is remembered.
 */
export function storedSeen(storage: KeyValue | undefined): DeviceSeen {
  const entry = (): { account: string; id: number } | null => {
    try {
      const parsed: unknown = JSON.parse(storage?.getItem(KEY) ?? "null");
      return typeof parsed === "object" &&
        parsed !== null &&
        "account" in parsed &&
        typeof parsed.account === "string" &&
        "id" in parsed &&
        typeof parsed.id === "number"
        ? { account: parsed.account, id: parsed.id }
        : null;
    } catch {
      return null;
    }
  };
  return {
    of: (account) => ({
      read: () => {
        const stored = entry();
        return stored?.account === account ? stored.id : null;
      },
      write: (id) => {
        try {
          storage?.setItem(KEY, JSON.stringify({ account, id }));
        } catch {
          // A storage that fails remembers nothing; the page's memory does.
        }
      },
    }),
    clear: (account) => {
      if (entry()?.account !== account) return;
      try {
        storage?.removeItem(KEY);
      } catch {
        // A storage that fails holds nothing this app can read back.
      }
    },
  };
}

/** Asks the hub for the highest id above `newerThan`, or null when it holds none. */
export type AskNewest = (newerThan: number | null) => Promise<Outcome<number | null>>;

/**
 * Whether the hub holds a notification newer than the highest this device
 * showed: the account page's mark. The snapshot is worked out from the two
 * ids each time, so showing the list takes the mark away at once.
 */
export class NewNotifications {
  readonly #storage: SeenStorage;
  readonly #ask: AskNewest;
  readonly #listeners = new Set<() => void>();
  /** The highest id shown, here or, as the storage says, in another tab. */
  #seen: number | null;
  /** The highest id the hub named in the last answer; null before one, or when it named none. */
  #newest: number | null = null;

  constructor(storage: SeenStorage, ask: AskNewest) {
    this.#storage = storage;
    this.#ask = ask;
    this.#seen = storage.read();
  }

  getSnapshot = (): boolean =>
    this.#newest !== null && (this.#seen === null || this.#newest > this.#seen);

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** Asks the hub once. A failed answer leaves the mark as it was. */
  async check(): Promise<void> {
    this.#seen = highest(this.#seen, this.#storage.read());
    const answer = await this.#ask(this.#seen);
    if (!answer.ok) return;
    this.#newest = answer.value;
    this.#changed();
  }

  /** Remembers `id`, once the list showed it. */
  shown(id: number): void {
    const seen = highest(highest(this.#seen, this.#storage.read()), id);
    this.#storage.write(seen ?? id);
    this.#seen = seen;
    this.#changed();
  }

  #changed(): void {
    for (const listener of this.#listeners) listener();
  }
}

function highest(a: number | null, b: number | null): number | null {
  if (a === null) return b;
  if (b === null) return a;
  return Math.max(a, b);
}
