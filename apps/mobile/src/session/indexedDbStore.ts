// The web build's SecretStore: IndexedDB in this browser profile. See the
// app README, "Where the web build keeps the keys", for what this protects.

import type { SecretStore, StoreName } from "@whitespace/crypto";
import { IndexedDb } from "./indexedDb";

function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  let difference = 0;
  for (let i = 0; i < a.length; i++) difference |= (a[i] ?? 0) ^ (b[i] ?? 0);
  return difference === 0;
}

function bytesOf(value: unknown): Uint8Array | null {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  return null;
}

/**
 * A `SecretStore` over one IndexedDB object store.
 *
 * - Atomicity: each call is one transaction of `IndexedDb`. `replace` reads,
 *   compares and writes in one.
 * - Copies: values are copied when the call starts, and `get` returns a new
 *   array.
 */
export class IndexedDbSecretStore implements SecretStore {
  readonly #db: IndexedDb;

  constructor(
    factory: IDBFactory,
    name = "whitespace",
    { openTimeout }: { openTimeout?: number } = {},
  ) {
    this.#db = new IndexedDb(factory, name, "secrets", openTimeout);
  }

  get(name: StoreName): Promise<Uint8Array | null> {
    return this.#db.run<Uint8Array | null>("readonly", (objects, done) => {
      const request = objects.get(name);
      request.onsuccess = () => {
        const stored = bytesOf(request.result);
        done(stored === null ? null : new Uint8Array(stored));
      };
    });
  }

  set(name: StoreName, value: Uint8Array): Promise<void> {
    const copy = new Uint8Array(value);
    return this.#db.run<void>("readwrite", (objects, done) => {
      objects.put(copy, name).onsuccess = () => done(undefined);
    });
  }

  delete(name: StoreName): Promise<void> {
    return this.#db.run<void>("readwrite", (objects, done) => {
      objects.delete(name).onsuccess = () => done(undefined);
    });
  }

  replace(name: StoreName, expected: Uint8Array | null, next: Uint8Array | null): Promise<boolean> {
    const want = expected === null ? null : new Uint8Array(expected);
    const copy = next === null ? null : new Uint8Array(next);
    return this.#db.run<boolean>("readwrite", (objects, done) => {
      const read = objects.get(name);
      read.onsuccess = () => {
        const current = bytesOf(read.result);
        const matches =
          current === null || want === null ? current === want : sameBytes(current, want);
        want?.fill(0);
        if (!matches) {
          copy?.fill(0);
          done(false);
          return;
        }
        const write = copy === null ? objects.delete(name) : objects.put(copy, name);
        write.onsuccess = () => done(true);
      };
    });
  }

  toJSON(): { readonly type: "IndexedDbSecretStore" } {
    return { type: "IndexedDbSecretStore" };
  }
}
