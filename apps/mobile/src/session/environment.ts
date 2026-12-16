// The session environment of the web build: the WebAssembly client core,
// IndexedDB for the keys and the hub named by the build.

import { buildHubSettings, readHubConfig } from "./config";
import type { SessionChannel, SessionEnvironment } from "./environment-types";
import { IndexedDbSecretStore } from "./indexedDbStore";
import { localStorageProgress, memoryProgress } from "./progress";
import { timedFetch } from "./transport";

/** The name of the channel the tabs of this origin tell each other about record changes on. */
export const CHANNEL_NAME = "whitespace.session";

export function defaultEnvironment(): SessionEnvironment {
  if (typeof WebAssembly === "undefined") return { kind: "unavailable", reason: "no_webassembly" };
  if (typeof indexedDB === "undefined") return { kind: "unavailable", reason: "no_storage" };
  const origin = typeof location === "undefined" ? undefined : location.origin;
  const hub = readHubConfig(buildHubSettings(), origin);
  if (!hub.ok) return { kind: "unavailable", reason: "no_hub" };
  const channel = broadcastChannel();
  return {
    kind: "available",
    loadCore: () => import("@whitespace/crypto"),
    store: new IndexedDbSecretStore(indexedDB),
    progress:
      typeof localStorage === "undefined" ? memoryProgress() : localStorageProgress(localStorage),
    hub: hub.config,
    fetch: timedFetch(),
    ...(typeof location !== "undefined" && { reload: () => location.reload() }),
    persist: () => askToPersist(typeof navigator === "undefined" ? undefined : navigator.storage),
    ...(channel !== undefined && { channel }),
  };
}

/**
 * Asks the browser not to evict the site's storage, which holds the only
 * copy of the account's keys, and resolves whether it will. The browser
 * decides: it can say no, and Safari still deletes script-written storage
 * of a site the person has not opened for some days.
 */
export async function askToPersist(
  storage: Pick<StorageManager, "persist" | "persisted"> | undefined,
): Promise<boolean | null> {
  if (storage?.persist === undefined) return null;
  try {
    if (await storage.persist()) return true;
    return storage.persisted === undefined ? false : await storage.persisted();
  } catch {
    return null;
  }
}

/** A `BroadcastChannel` between the tabs of this origin, where the browser has one. */
export function broadcastChannel(): (SessionChannel & { close(): void }) | undefined {
  if (typeof BroadcastChannel === "undefined") return undefined;
  const channel = new BroadcastChannel(CHANNEL_NAME);
  return {
    post: () => channel.postMessage("record"),
    listen: (onChange) => {
      const handler = () => onChange();
      channel.addEventListener("message", handler);
      return () => channel.removeEventListener("message", handler);
    },
    close: () => channel.close(),
  };
}
