// What the app stored in this browser profile, read from the page.

import type { Page } from "@playwright/test";

export interface Stored {
  /** The keys of every IndexedDB object store of the origin, as `database/store/key`. */
  readonly keys: string[];
  /** The `step` of the onboarding entry in local storage (`whitespace.onboarding`), or `null`. */
  readonly onboardingStep: string | null;
}

/** Reads the origin's IndexedDB keys and the onboarding entry. */
export async function stored(page: Page): Promise<Stored> {
  const { keys, onboarding } = await page.evaluate(async () => {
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
    return { keys: keys.sort(), onboarding: localStorage.getItem("whitespace.onboarding") };
  });
  const entry: unknown = onboarding === null ? null : JSON.parse(onboarding);
  const step =
    typeof entry === "object" && entry !== null && "step" in entry && typeof entry.step === "string"
      ? entry.step
      : null;
  return { keys, onboardingStep: step };
}
