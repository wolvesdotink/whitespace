// The web build's MessageStore, in a database of its own. See the app README,
// "Where the web build keeps the keys".

import type { MessageStore, RowChanges } from "@whitespace/crypto";
import { HEAD, MESSAGE, sameHead } from "@whitespace/crypto/message-store";
import { IndexedDb } from "./indexedDb";

/** The rows of every device, each under the key `[device, name]`. */
export class IndexedDbMessageStore implements MessageStore {
  readonly #db: IndexedDb;

  constructor(factory: IDBFactory) {
    this.#db = new IndexedDb(factory, "whitespace-messages", "rows");
  }

  load(device: string): Promise<ReadonlyMap<string, Uint8Array>> {
    const found = new Map<string, Uint8Array>();
    return this.#db.run("readonly", (rows, done) => {
      const others = IDBKeyRange.bound([device], [device, MESSAGE], false, true);
      const keys = rows.getAllKeys(others);
      const values = rows.getAll(others);
      values.onsuccess = () => {
        for (const [i, key] of keys.result.entries()) {
          if (Array.isArray(key)) found.set(String(key[1]), values.result[i]);
        }
      };
      done(found);
    });
  }

  read(device: string, names: readonly string[]): Promise<(Uint8Array | null)[]> {
    const found: (Uint8Array | null)[] = names.map(() => null);
    return this.#db.run("readonly", (rows, done) => {
      for (const [i, name] of names.entries()) {
        const row = rows.get([device, name]);
        row.onsuccess = () => {
          found[i] = row.result ?? null;
        };
      }
      done(found);
    });
  }

  write(device: string, expected: Uint8Array | null, changes: RowChanges): Promise<boolean> {
    return this.#db.run("readwrite", (rows, done) => {
      const head = rows.get([device, HEAD]);
      head.onsuccess = () => {
        const same = sameHead(head.result ?? null, expected);
        if (same) {
          for (const [name, value] of changes) {
            if (value === null) rows.delete([device, name]);
            else rows.put(value, [device, name]);
          }
        }
        done(same);
      };
    });
  }

  erase(): Promise<void> {
    return this.#db.run("readwrite", (rows, done) => {
      rows.clear();
      done(undefined);
    });
  }
}
