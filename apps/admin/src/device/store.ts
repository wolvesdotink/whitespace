// What this device keeps: the staff key in its stored form and, once the
// hub accepted it, the staff id. Both live in one IndexedDB object store of
// this origin, in software, readable by any script that runs on the origin.
// See "Where the key lives" in the README.

/** What `DeviceStore.read` finds. */
export interface Device {
  /** The staff key as `StaffKey.exportForDeviceStorage` gave it, or `null`. */
  readonly key: Uint8Array | null;
  /** The staff id the hub accepted with this key, or `null`. */
  readonly staffId: string | null;
}

const DATABASE = "whitespace-admin";
const OBJECTS = "device";

/** A call that failed. It holds nothing of what was stored. */
export class StorageError extends Error {
  constructor() {
    super("the device store failed");
  }
}

function done<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(new StorageError());
  });
}

/** The device record in IndexedDB. Each call is one transaction and resolves once it completed. */
export class DeviceStore {
  readonly #db: Promise<IDBDatabase>;

  constructor(factory: IDBFactory) {
    const request = factory.open(DATABASE, 1);
    request.onupgradeneeded = () => request.result.createObjectStore(OBJECTS);
    this.#db = done(request);
    // A failed open shows on the first call, not as an unhandled rejection.
    this.#db.catch(() => {});
  }

  async #run(mode: IDBTransactionMode, work: (objects: IDBObjectStore) => void): Promise<void> {
    const transaction = (await this.#db).transaction(OBJECTS, mode);
    const finished = new Promise<void>((resolve, reject) => {
      transaction.oncomplete = () => resolve();
      transaction.onerror = () => reject(new StorageError());
      transaction.onabort = () => reject(new StorageError());
    });
    work(transaction.objectStore(OBJECTS));
    await finished;
  }

  async read(): Promise<Device> {
    let key: unknown = null;
    let staffId: unknown = null;
    await this.#run("readonly", (objects) => {
      objects.get("key").onsuccess = (event) => {
        key = event.target instanceof IDBRequest ? event.target.result : null;
      };
      objects.get("staff").onsuccess = (event) => {
        staffId = event.target instanceof IDBRequest ? event.target.result : null;
      };
    });
    return {
      key: key instanceof Uint8Array ? key : null,
      staffId: typeof staffId === "string" ? staffId : null,
    };
  }

  /** Keeps a new key and drops any staff id kept for an earlier one. */
  saveKey(stored: Uint8Array): Promise<void> {
    const copy = new Uint8Array(stored);
    return this.#run("readwrite", (objects) => {
      // `put` clones the bytes at once, so the copy can be wiped.
      objects.put(copy, "key");
      copy.fill(0);
      objects.delete("staff");
    });
  }

  saveStaffId(staffId: string): Promise<void> {
    return this.#run("readwrite", (objects) => {
      objects.put(staffId, "staff");
    });
  }

  /** Removes the key and the staff id. */
  forget(): Promise<void> {
    return this.#run("readwrite", (objects) => {
      objects.clear();
    });
  }
}
