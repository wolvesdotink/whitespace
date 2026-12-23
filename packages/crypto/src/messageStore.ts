// Where a device keeps its conversations. It imports nothing, so the app can
// use it before the client core is there.

/** The rows to write, by name: the new bytes, or `null` to delete the row. */
export type RowChanges = ReadonlyMap<string, Uint8Array | null>;

/** The row that every write replaces, so that a write can tell whether another tab wrote since. */
export const HEAD = "head";

/** What the names of the messages start with. Those of all other rows sort before it. */
export const MESSAGE = "message-";

/**
 * The rows of a device's conversations. All but `head` are sealed under a
 * key that comes from the device key. `device` is the id of that key in hex:
 * each has rows of its own, so a tab that still holds an old session reaches
 * nothing of the next one. An implementation keeps one value for a name and
 * hands out no older one, and it keeps the rows out of every backup.
 */
export interface MessageStore {
  /** Every row but the messages. */
  load(device: string): Promise<ReadonlyMap<string, Uint8Array>>;
  /** The rows of these names, `null` for one that is not there. */
  read(device: string, names: readonly string[]): Promise<(Uint8Array | null)[]>;
  /**
   * If the row `head` is still `expected`, makes all of `changes` in one step
   * that is durable once this resolves `true`. Else it changes nothing and
   * resolves `false`. This must hold between tabs that share the storage. A
   * call that rejects made all changes or none.
   */
  write(device: string, expected: Uint8Array | null, changes: RowChanges): Promise<boolean>;
  /**
   * Removes every row, of all devices. One that is interrupted leaves of each
   * device all rows or none, and the next one removes them.
   */
  erase(): Promise<void>;
}

/** @internal */
export function sameHead(a: Uint8Array | null, b: Uint8Array | null): boolean {
  if (a === null || b === null) return a === b;
  return a.length === b.length && a.every((byte, i) => byte === b[i]);
}

/** A `MessageStore` in JavaScript memory, for tests and for sessions that end with the page. */
export class MemoryMessageStore implements MessageStore {
  readonly #devices = new Map<string, Map<string, Uint8Array>>();

  async load(device: string): Promise<ReadonlyMap<string, Uint8Array>> {
    return new Map([...this.#rows(device)].filter(([name]) => name < MESSAGE));
  }

  async read(device: string, names: readonly string[]): Promise<(Uint8Array | null)[]> {
    return names.map((name) => this.#rows(device).get(name) ?? null);
  }

  async write(device: string, expected: Uint8Array | null, changes: RowChanges): Promise<boolean> {
    const rows = this.#rows(device);
    if (!sameHead(rows.get(HEAD) ?? null, expected)) return false;
    for (const [name, value] of changes) {
      if (value === null) rows.delete(name);
      else rows.set(name, value);
    }
    this.#devices.set(device, rows);
    return true;
  }

  async erase(): Promise<void> {
    this.#devices.clear();
  }

  #rows(device: string): Map<string, Uint8Array> {
    return this.#devices.get(device) ?? new Map<string, Uint8Array>();
  }
}
