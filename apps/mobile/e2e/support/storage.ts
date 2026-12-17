// What the app stored in this browser profile, read from the page.

import type { Page } from "@playwright/test";

export interface Stored {
  /** The keys of every IndexedDB object store of the origin, as `database/store/key`. */
  readonly keys: string[];
  /** The `step` of the onboarding entry in local storage (`whitespace.onboarding`), or `null`. */
  readonly onboardingStep: string | null;
  /** Every entry of local and session storage, as `local/key=value` and `session/key=value`. */
  readonly entries: string[];
  /** Every request the Cache API holds, as `cache/url`. */
  readonly cached: string[];
}

/** Reads what the origin keeps: IndexedDB keys, web storage entries and the Cache API. */
export async function stored(page: Page): Promise<Stored> {
  const { keys, onboarding, entries, cached } = await page.evaluate(async () => {
    const keys: string[] = [];
    for (const info of await indexedDB.databases()) {
      const name = info.name ?? "";
      const db = await new Promise<IDBDatabase>((resolve, reject) => {
        const request = indexedDB.open(name);
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
      });
      for (const store of Array.from(db.objectStoreNames)) {
        const found = await new Promise<IDBValidKey[]>((resolve, reject) => {
          const request = db.transaction(store).objectStore(store).getAllKeys();
          request.onsuccess = () => resolve(request.result);
          request.onerror = () => reject(request.error);
        });
        for (const key of found) keys.push(`${name}/${store}/${String(key)}`);
      }
      db.close();
    }
    const entries: string[] = [];
    for (const [area, storage] of [
      ["local", localStorage],
      ["session", sessionStorage],
    ] as const) {
      for (let index = 0; index < storage.length; index += 1) {
        const key = storage.key(index) ?? "";
        entries.push(`${area}/${key}=${storage.getItem(key) ?? ""}`);
      }
    }
    const cached: string[] = [];
    for (const name of await caches.keys()) {
      for (const request of await (await caches.open(name)).keys()) {
        cached.push(`${name}/${request.url}`);
      }
    }
    return {
      keys: keys.sort(),
      onboarding: localStorage.getItem("whitespace.onboarding"),
      entries: entries.sort(),
      cached: cached.sort(),
    };
  });
  const entry: unknown = onboarding === null ? null : JSON.parse(onboarding);
  const step =
    typeof entry === "object" && entry !== null && "step" in entry && typeof entry.step === "string"
      ? entry.step
      : null;
  return { keys, onboardingStep: step, entries, cached };
}
