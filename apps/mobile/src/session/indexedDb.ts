// One IndexedDB database with one object store, as the web build's stores use it.

/** A storage call that failed. It says nothing about the bytes. */
export class StorageError extends Error {
  constructor() {
    super("the secret store failed");
  }

  override get name(): string {
    return "StorageError";
  }
}

/** How long opening the database may take before a call fails. */
export const OPEN_TIMEOUT_MS = 10_000;

/**
 * The connection of a store to its database.
 *
 * - Durability: `run` resolves only when its transaction completes, and
 *   writes ask for `strict` durability, so the browser flushes them before
 *   it reports completion. The browser runs `readwrite` transactions on the
 *   same object store one after another, also across tabs of the same origin.
 * - Failure: a transaction that fails or aborts changes nothing, and the call
 *   rejects with a `StorageError` that holds no data. So does an open that
 *   throws, fails, is blocked by another tab, or does not finish within
 *   `openTimeout` milliseconds. The next call opens again.
 */
export class IndexedDb {
  readonly #factory: IDBFactory;
  readonly #name: string;
  readonly #objects: string;
  readonly #openTimeout: number;
  #db: Promise<IDBDatabase> | undefined;

  constructor(factory: IDBFactory, name: string, objects: string, openTimeout = OPEN_TIMEOUT_MS) {
    this.#factory = factory;
    this.#name = name;
    this.#objects = objects;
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
          if (!request.result.objectStoreNames.contains(this.#objects)) {
            request.result.createObjectStore(this.#objects);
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
  async run<T>(
    mode: IDBTransactionMode,
    work: (objects: IDBObjectStore, done: (value: T) => void) => void,
  ): Promise<T> {
    const db = await this.#open();
    return new Promise<T>((resolve, reject) => {
      let transaction: IDBTransaction;
      try {
        transaction =
          mode === "readwrite"
            ? db.transaction(this.#objects, mode, { durability: "strict" })
            : db.transaction(this.#objects, mode);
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
        work(transaction.objectStore(this.#objects), (value) => {
          result = { value };
        });
      } catch {
        transaction.abort();
      }
    });
  }
}
