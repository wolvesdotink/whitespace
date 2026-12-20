// The stories the viewer showed on this device, for the signed-in account:
// their ids and nothing else, no time, no count and no order. The story row
// draws its ring from them (plan, "Seen state stays on the phone"). No
// request carries them, and nothing sent depends on them.

const KEY = "whitespace.openedStories";

/** The ids of the stories one account opened on this device. */
export type OpenedStorage = {
  /** The ids; empty when none are stored for the account or the storage fails. */
  readonly read: () => ReadonlySet<string>;
  /** Replaces the ids, and says whether the storage took them. */
  readonly write: (ids: ReadonlySet<string>) => boolean;
};

/** This device's opened stories. It holds the ids of one account at most. */
export type DeviceOpened = {
  readonly of: (account: string) => OpenedStorage;
  /** Forgets the ids of `account`. Those of another account stay. */
  readonly clear: (account: string) => void;
};

/** The part of `Storage` the store uses. */
export type KeyValue = Pick<Storage, "getItem" | "setItem" | "removeItem">;

/**
 * The opened stories in `storage`, under one key that names its account,
 * so a write for another account replaces them and a read for another
 * account finds none. Without a storage, or where it fails, nothing is
 * remembered.
 */
export function storedOpened(storage: KeyValue | undefined): DeviceOpened {
  const entry = (): { account: string; ids: string[] } | null => {
    try {
      const parsed: unknown = JSON.parse(storage?.getItem(KEY) ?? "null");
      return typeof parsed === "object" &&
        parsed !== null &&
        "account" in parsed &&
        typeof parsed.account === "string" &&
        "ids" in parsed &&
        Array.isArray(parsed.ids)
        ? {
            account: parsed.account,
            ids: parsed.ids.filter((id: unknown): id is string => typeof id === "string"),
          }
        : null;
    } catch {
      return null;
    }
  };
  return {
    of: (account) => ({
      read: () => {
        const stored = entry();
        return new Set(stored?.account === account ? stored.ids : []);
      },
      write: (ids) => {
        if (storage === undefined) return false;
        try {
          storage.setItem(KEY, JSON.stringify({ account, ids: [...ids] }));
          return true;
        } catch {
          return false;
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

/**
 * The opened stories of the signed-in account, for its screens. The
 * storage is the owner: the snapshot changes only once the storage took a
 * change, so where it fails every story shows as unopened. Each change
 * reads the storage first, so another tab's opens are kept.
 */
export class OpenedStories {
  readonly #storage: OpenedStorage;
  readonly #listeners = new Set<() => void>();
  #ids: ReadonlySet<string>;

  constructor(storage: OpenedStorage) {
    this.#storage = storage;
    this.#ids = storage.read();
  }

  getSnapshot = (): ReadonlySet<string> => this.#ids;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** Remembers `id`, when the viewer put that story on screen. */
  open(id: string): void {
    const ids = new Set(this.#storage.read());
    if (ids.has(id) && this.#ids.has(id)) return;
    ids.add(id);
    this.#save(ids);
  }

  /**
   * Forgets every id that `named` lacks. The row's answer names the newest
   * story of each account in it, at most 500 (stories protocol section
   * 15), so after each row read the ids are bounded by that answer and
   * the stories opened since.
   */
  keep(named: readonly string[]): void {
    const names = new Set(named);
    this.#save(new Set([...this.#storage.read()].filter((id) => names.has(id))));
  }

  #save(ids: ReadonlySet<string>): void {
    if (!this.#storage.write(ids)) return;
    this.#ids = ids;
    for (const listener of this.#listeners) listener();
  }
}
