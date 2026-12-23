// The web build's key store over IndexedDB and its onboarding progress over
// local storage. fake-indexeddb runs IndexedDB in memory, with the same
// transaction rules as a browser.

import {
  createAccount,
  loadCrypto,
  readAccountRecord,
  unixSecondsFromMillis,
} from "@whitespace/crypto";
import { IDBFactory } from "fake-indexeddb";
import { SessionController } from "../session/controller";
import { OPEN_TIMEOUT_MS } from "../session/indexedDb";
import { IndexedDbSecretStore } from "../session/indexedDbStore";
import { localStorageProgress } from "../session/progress";
import { storedOpened } from "../stories/opened";
import { fakeHub } from "../testing/fakeHub";
import { memoryStorage } from "../testing/memoryStorage";
import { environmentFor, newDevice } from "../testing/session";

const bytes = (...values: number[]) => new Uint8Array(values);
const list = (value: Uint8Array | null) => (value === null ? null : [...value]);

describe("IndexedDbSecretStore", () => {
  it("keeps values across instances on the same database, as across reloads", async () => {
    const factory = new IDBFactory();
    await new IndexedDbSecretStore(factory).set("account", bytes(1, 2, 3));
    const again = new IndexedDbSecretStore(factory);
    expect(list(await again.get("account"))).toEqual([1, 2, 3]);
    expect(await again.get("viewer-state-2")).toBeNull();
    await again.delete("account");
    expect(await new IndexedDbSecretStore(factory).get("account")).toBeNull();
  });

  it("keeps copies, so changing an argument or a result changes nothing stored", async () => {
    const store = new IndexedDbSecretStore(new IDBFactory());
    const value = bytes(1, 2, 3);
    const writing = store.set("account", value);
    value.fill(9);
    await writing;
    const read = await store.get("account");
    read?.fill(0);
    expect(list(await store.get("account"))).toEqual([1, 2, 3]);
  });

  it("replaces a value only when it is the one expected", async () => {
    const store = new IndexedDbSecretStore(new IDBFactory());
    expect(await store.replace("account", null, bytes(1))).toBe(true);
    expect(await store.replace("account", null, bytes(2))).toBe(false);
    expect(await store.replace("account", bytes(9), bytes(2))).toBe(false);
    expect(await store.replace("account", bytes(1, 0), bytes(2))).toBe(false);
    expect(await store.replace("account", bytes(1), bytes(2))).toBe(true);
    expect(list(await store.get("account"))).toEqual([2]);
    expect(await store.replace("account", bytes(2), null)).toBe(true);
    expect(await store.get("account")).toBeNull();
  });

  it("lets one of two replaces that expect the same value win, also from two tabs", async () => {
    const factory = new IDBFactory();
    const tabs = [new IndexedDbSecretStore(factory), new IndexedDbSecretStore(factory)];
    const results = await Promise.all(
      tabs.map((tab, i) => tab.replace("account", null, bytes(i + 1))),
    );
    expect(results.filter(Boolean)).toHaveLength(1);
    const winner = results.indexOf(true) + 1;
    expect(list(await (tabs[0] as IndexedDbSecretStore).get("account"))).toEqual([winner]);
  });

  it("rejects with an error that holds no data when the database cannot open", async () => {
    const factory = new IDBFactory();
    const broken = {
      open: () => {
        const request = factory.open("x", 1);
        // The real request fails the way a browser without storage fails.
        queueMicrotask(() => {
          Object.defineProperty(request, "error", { value: new Error("denied") });
          request.onsuccess = null;
          request.onerror?.(new Event("error"));
        });
        return request;
      },
    } as unknown as IDBFactory;
    const store = new IndexedDbSecretStore(broken);
    const failure = await store.get("account").catch((error: unknown) => error);
    expect(failure).toMatchObject({ name: "StorageError" });
    expect(JSON.stringify(store)).toBe('{"type":"IndexedDbSecretStore"}');
  });

  it("rejects with a StorageError when opening throws", async () => {
    const throwing = {
      open: () => {
        throw new DOMException("The operation is insecure.", "SecurityError");
      },
    } as unknown as IDBFactory;
    const failure = await new IndexedDbSecretStore(throwing)
      .get("account")
      .catch((error: unknown) => error);
    expect(failure).toMatchObject({ name: "StorageError" });
  });

  it("rejects with a StorageError for a database a later version upgraded", async () => {
    const factory = new IDBFactory();
    await new Promise<void>((resolve, reject) => {
      const request = factory.open("whitespace", 2);
      request.onsuccess = () => {
        request.result.close();
        resolve();
      };
      request.onerror = () => reject(request.error);
    });
    const failure = await new IndexedDbSecretStore(factory)
      .get("account")
      .catch((error: unknown) => error);
    expect(failure).toMatchObject({ name: "StorageError" });
  });

  describe("an open that does not finish", () => {
    beforeEach(() => {
      jest.useFakeTimers();
    });
    afterEach(() => {
      jest.useRealTimers();
    });

    it("fails after the time limit, closes a late database and opens again", async () => {
      const real = new IDBFactory();
      const requests: { request: IDBOpenDBRequest; late: () => void }[] = [];
      const stalling = {
        open: (name: string, version: number) => {
          // The first open never answers until the test lets it.
          if (requests.length > 0) return real.open(name, version);
          const request = {} as IDBOpenDBRequest;
          const db = { close: jest.fn() } as unknown as IDBDatabase;
          requests.push({
            request,
            late: () => {
              Object.defineProperty(request, "result", { value: db });
              (request.onsuccess as () => void)();
            },
          });
          return request;
        },
      } as unknown as IDBFactory;
      const store = new IndexedDbSecretStore(stalling);
      const failure = store.get("account").catch((error: unknown) => error);
      await jest.advanceTimersByTimeAsync(OPEN_TIMEOUT_MS - 1);
      let settled = false;
      void failure.then(() => {
        settled = true;
      });
      await Promise.resolve();
      expect(settled).toBe(false);
      await jest.advanceTimersByTimeAsync(1);
      expect(await failure).toMatchObject({ name: "StorageError" });
      // The first open answers after all: that database is closed at once.
      const first = requests[0];
      if (first === undefined) throw new Error("the store did not open");
      first.late();
      expect((first.request.result as unknown as { close: jest.Mock }).close).toHaveBeenCalled();
      // The next call opens again.
      jest.useRealTimers();
      await store.set("account", bytes(7));
      expect(list(await store.get("account"))).toEqual([7]);
    });
  });

  it("opens again after the browser closed the database", async () => {
    const real = new IDBFactory();
    const opened: IDBDatabase[] = [];
    const watching = {
      open: (name: string, version: number) => {
        const request = real.open(name, version);
        request.addEventListener("success", () => opened.push(request.result));
        return request;
      },
    } as unknown as IDBFactory;
    const store = new IndexedDbSecretStore(watching);
    await store.set("account", bytes(1));
    expect(opened).toHaveLength(1);
    const db = opened[0] as IDBDatabase;
    db.close();
    (db.onclose as (() => void) | null)?.();
    expect(list(await store.get("account"))).toEqual([1]);
    expect(opened).toHaveLength(2);
  });

  it("puts the session in store_failed, not in onboarding, when the database does not open", async () => {
    const factory = new IDBFactory();
    await new Promise<void>((resolve) => {
      const request = factory.open("whitespace", 2);
      request.onsuccess = () => {
        request.result.close();
        resolve();
      };
    });
    const crypto = await loadCrypto();
    const root = crypto.generateRootKey();
    const hubRootKey = root.verifyingKey;
    root.dispose();
    const environment = environmentFor(
      newDevice(),
      { fetch: fakeHub(crypto).fetch, hubRootKey },
      { store: new IndexedDbSecretStore(factory) },
    );
    const controller = new SessionController(environment);
    await controller.start();
    expect(controller.getState()).toMatchObject({ status: "store_failed" });
  });

  it("holds an account the client core creates", async () => {
    const crypto = await loadCrypto();
    const root = crypto.generateRootKey();
    const hubRootKey = root.verifyingKey;
    root.dispose();
    const hub = fakeHub(crypto);
    const store = new IndexedDbSecretStore(new IDBFactory());
    const result = await createAccount(crypto, {
      baseUrl: "https://hub.example",
      hubRootKey,
      store,
      fetch: hub.fetch,
      clock: () => unixSecondsFromMillis(1_800_000_000_000),
    });
    expect(result.ok).toBe(true);
    expect(await readAccountRecord(store)).toMatchObject({ state: "acknowledged" });
  });
});

describe("localStorageProgress", () => {
  function storage(): Storage & { data: Map<string, string> } {
    const data = new Map<string, string>();
    return {
      data,
      get length() {
        return data.size;
      },
      key: (i: number) => [...data.keys()][i] ?? null,
      getItem: (key: string) => data.get(key) ?? null,
      setItem: (key: string, value: string) => void data.set(key, value),
      removeItem: (key: string) => void data.delete(key),
      clear: () => data.clear(),
    };
  }

  it("keeps the step of one account across reloads and only for that account", () => {
    const backing = storage();
    localStorageProgress(backing).set("a1", "profile");
    const reloaded = localStorageProgress(backing);
    expect(reloaded.get("a1")).toBe("profile");
    expect(reloaded.get("a2")).toBeNull();
    // Clearing another account's step leaves this one.
    reloaded.clear("a2");
    expect(localStorageProgress(backing).get("a1")).toBe("profile");
    reloaded.clear("a1");
    expect(localStorageProgress(backing).get("a1")).toBeNull();
  });

  it.each(["account_deleted", "unknown_account", "deletion_accepted"] as const)(
    "keeps why the device is signed out (%s) across a reload, in place of the step",
    (reason) => {
      const backing = storage();
      localStorageProgress(backing).set("a1", "done");
      localStorageProgress(backing).setGone("a1", reason);
      const reloaded = localStorageProgress(backing);
      expect(reloaded.gone("a1")).toBe(reason);
      expect(reloaded.get("a1")).toBeNull();
      expect(reloaded.gone("a2")).toBeNull();
      reloaded.clear("a1");
      expect(localStorageProgress(backing).gone("a1")).toBeNull();
    },
  );

  it("ignores a stored value it does not understand", () => {
    const backing = storage();
    backing.setItem("whitespace.onboarding", '{"account":"a1","step":"elsewhere"}');
    expect(localStorageProgress(backing).get("a1")).toBeNull();
    backing.setItem("whitespace.onboarding", "not json");
    expect(localStorageProgress(backing).get("a1")).toBeNull();
  });

  it("loses the reason of a sign-out when the storage refuses the write, so the ordinary screen comes back", () => {
    const backing = storage();
    localStorageProgress(backing).set("a1", "done");
    // The storage reads, but refuses writes, as on a full disk.
    const full = {
      ...backing,
      getItem: backing.getItem,
      setItem: () => {
        throw new Error("QuotaExceededError");
      },
    } as unknown as Storage;
    const progress = localStorageProgress(full);
    progress.setGone("a1", "account_deleted");
    // This page still knows, over the older entry the storage holds.
    expect(progress.gone("a1")).toBe("account_deleted");
    expect(progress.get("a1")).toBeNull();
    // After a reload only the old step reads, and the signed-out screen
    // falls back to its ordinary text, which must stay true for a deleted
    // account (see onboarding-screens.test.tsx).
    expect(localStorageProgress(full).gone("a1")).toBeNull();
  });

  it("works for the page when the storage refuses", () => {
    const refusing = {
      getItem: () => {
        throw new Error("blocked");
      },
      setItem: () => {
        throw new Error("blocked");
      },
      removeItem: () => {
        throw new Error("blocked");
      },
    } as unknown as Storage;
    const progress = localStorageProgress(refusing);
    progress.set("a1", "profile");
    expect(progress.get("a1")).toBe("profile");
  });
});

describe("storedOpened", () => {
  it("keeps the opened stories of one account, and nothing of it for another", () => {
    const backing = memoryStorage();
    storedOpened(backing)
      .of("a1")
      .write(new Set(["s1"]));
    expect([...storedOpened(backing).of("a1").read()]).toEqual(["s1"]);
    expect(storedOpened(backing).of("a2").read().size).toBe(0);
    // Clearing another account touches nothing; a second account's write replaces the first's.
    storedOpened(backing).clear("a2");
    expect(storedOpened(backing).of("a1").read().size).toBe(1);
    storedOpened(backing)
      .of("a2")
      .write(new Set(["s2"]));
    expect(storedOpened(backing).of("a1").read().size).toBe(0);
  });
});
