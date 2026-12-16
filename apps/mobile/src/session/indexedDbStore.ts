// The web build's SecretStore: IndexedDB in this browser profile. See the
// app README, "Where the web build keeps the keys", for what this protects.

import type { SecretStore, StoreName } from "@whitespace/crypto";

/** A storage call that failed. It says nothing about the bytes. */
export class StorageError extends Error {
  constructor() {
    super("the secret store failed");
  }

  override get name(): string {
    return "StorageError";
  }
}

const OBJECTS = "secrets";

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

/** How long opening the database may take before a call fails. */
export const OPEN_TIMEOUT_MS = 10_000;

/**
 * A `SecretStore` over one IndexedDB object store.
 *
 * - Atomicity: each call is one transaction. `replace` reads, compares and
 *   writes in one `readwrite` transaction, and the browser runs `readwrite`
 *   transactions on the same object store one after another, also across
 *   tabs of the same origin.
 * - Durability: a call resolves only when its transaction completes, and
 *   writes ask for `strict` durability, so the browser flushes them before
 *   it reports completion.
 * - Failure: a transaction that fails or aborts changes nothing, and the call
 *   rejects with a `StorageError` that holds no data. So does an open that
 *   throws, fails, is blocked by another tab, or does not finish within
 *   `openTimeout` milliseconds. The next call opens again.
 * - Copies: values are copied when the call starts, and `get` returns a new
 *   array.
 */
export class IndexedDbSecretStore implements SecretStore {
  readonly #factory: IDBFactory;
  readonly #name: string;
  readonly #openTimeout: number;
  #db: Promise<IDBDatabase> | undefined;

  constructor(
    factory: IDBFactory,
    name = "whitespace",
    { openTimeout = OPEN_TIMEOUT_MS }: { openTimeout?: number } = {},
  ) {
    this.#factory = factory;
    this.#name = name;
    this.#openTimeout = openTimeout;
  }

  #open(): Promise<IDBDatabase> {
    if (this.#db === undefined) {
      const opening = new Promise<IDBDatabase>((resolve, reject) => {
        // Set once this attempt has failed. A database that still opens
        // afterwards is closed at once, so it holds up no other tab's
        // upgrade and no later attempt.
        let given = false;
        const fail = () => {
          if (given) return;
          given = true;
          clearTimeout(timer);
          reject(new StorageError());
        };
        const timer = setTimeout(fail, this.#openTimeout);
        let request: IDBOpenDBRequest;
        try {
          // Throws in some old private modes, and for a version the browser rejects.
          request = this.#factory.open(this.#name, 1);
        } catch {
          fail();
          return;
        }
        request.onupgradeneeded = () => {
          if (!request.result.objectStoreNames.contains(OBJECTS)) {
            request.result.createObjectStore(OBJECTS);
          }
        };
        request.onsuccess = () => {
          const db = request.result;
          if (given) {
            db.close();
            return;
          }
          given = true;
          clearTimeout(timer);
          const forget = () => {
            if (this.#db === opening) this.#db = undefined;
          };
          // Another tab that upgrades the database asks this one to close.
          db.onversionchange = () => {
            db.close();
            forget();
          };
          // The browser closed it, for example after the site's data was
          // cleared. The next call opens again.
          db.onclose = forget;
          resolve(db);
        };
        // A VersionError, for a database a later version of the app upgraded,
        // lands here too.
        request.onerror = fail;
        // Another tab holds an older version open. The request stays, and
        // `onsuccess` closes what it opens after this.
        request.onblocked = fail;
      });
      this.#db = opening;
      opening.catch(() => {
        if (this.#db === opening) this.#db = undefined;
      });
    }
    return this.#db;
  }

  /** Runs `work` in one transaction and resolves with its result once the transaction completes. */
  async #run<T>(
    mode: IDBTransactionMode,
    work: (objects: IDBObjectStore, done: (value: T) => void) => void,
  ): Promise<T> {
    const db = await this.#open();
    return new Promise<T>((resolve, reject) => {
      let transaction: IDBTransaction;
      try {
        transaction =
          mode === "readwrite"
            ? db.transaction(OBJECTS, mode, { durability: "strict" })
            : db.transaction(OBJECTS, mode);
      } catch {
        reject(new StorageError());
        return;
      }
      let result: { value: T } | undefined;
      transaction.oncomplete = () => {
        if (result === undefined) reject(new StorageError());
        else resolve(result.value);
      };
      transaction.onerror = () => reject(new StorageError());
      transaction.onabort = () => reject(new StorageError());
      try {
        work(transaction.objectStore(OBJECTS), (value) => {
          result = { value };
        });
      } catch {
        transaction.abort();
      }
    });
  }

  get(name: StoreName): Promise<Uint8Array | null> {
    return this.#run<Uint8Array | null>("readonly", (objects, done) => {
      const request = objects.get(name);
      request.onsuccess = () => {
        const stored = bytesOf(request.result);
        done(stored === null ? null : new Uint8Array(stored));
      };
    });
  }

  set(name: StoreName, value: Uint8Array): Promise<void> {
    const copy = new Uint8Array(value);
    return this.#run<void>("readwrite", (objects, done) => {
      objects.put(copy, name).onsuccess = () => done(undefined);
    });
  }

  delete(name: StoreName): Promise<void> {
    return this.#run<void>("readwrite", (objects, done) => {
      objects.delete(name).onsuccess = () => done(undefined);
    });
  }

  replace(name: StoreName, expected: Uint8Array | null, next: Uint8Array | null): Promise<boolean> {
    const want = expected === null ? null : new Uint8Array(expected);
    const copy = next === null ? null : new Uint8Array(next);
    return this.#run<boolean>("readwrite", (objects, done) => {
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
