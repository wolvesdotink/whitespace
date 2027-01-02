// The session environment of the web build: the WebAssembly client core,
// IndexedDB for the keys and the hub named by the build.

import { browserPasskeys, type Passkeys, passkeyHost } from "@whitespace/crypto/passkey";
import { webDecoder, webDrawsAvif } from "@whitespace/crypto/web-decoder";
import { download } from "@whitespace/ui";
import { storedDismissed } from "../devices/devices";
import { storedTakeover } from "../devices/takeover";
import { storedAddress } from "../email/known";
import { storedFeedSeen } from "../feed/rules";
import { storedPayment } from "../money/api";
import { storedSeen } from "../notifications/seen";
import { storedKnown } from "../passkeys/known";
import { storedWish } from "../passkeys/wish";
import { webCamera } from "../photos/webCamera";
import { webPhotoEncoder, webPickPhotos, webPickSmallFile } from "../photos/webPhotos";
import { storedPushChoice } from "../push/push";
import { webPush } from "../push/webPush";
import { RECORDINGS_OFFERED, VIDEO_STORIES_OFFERED } from "../recordings/offered";
import { removeCopies, webRecordings } from "../recordings/webRecordings";
import { storedNodes } from "../state/nodeChoices";
import { storedQuality } from "../state/quality";
import { storedOpened } from "../stories/opened";
import { buildHubSettings, buildWebUrl, readHubConfig } from "./config";
import type { OneTab, SessionChannel, SessionEnvironment } from "./environment-types";
import { IndexedDbMessageStore } from "./indexedDbMessages";
import { IndexedDbSecretStore } from "./indexedDbStore";
import { isReason, localStorageProgress, memoryProgress } from "./progress";
import { timedFetch } from "./transport";

/** The name of the channel the tabs of this origin tell each other about record changes on. */
export const CHANNEL_NAME = "whitespace.session";

/**
 * A module of one function that takes an `externref`, as the client core has
 * them: the newest thing the core needs of a browser.
 */
const NEWEST_NEED = Uint8Array.from([
  0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 1, 111, 0, 3, 2, 1, 0, 10, 4, 1, 2, 0, 11,
]);

/**
 * Whether this browser can start the client core. One that does not know the
 * policy's `'wasm-unsafe-eval'`, as Safari before 16, reads the module and
 * refuses to start it.
 */
function startsModules(): boolean {
  try {
    return new WebAssembly.Instance(new WebAssembly.Module(NEWEST_NEED)) !== null;
  } catch {
    return false;
  }
}

const loadCleanCopy = () => import("@whitespace/crypto/clean-copy");

export function defaultEnvironment(): SessionEnvironment {
  if (typeof WebAssembly === "undefined") return { kind: "unavailable", reason: "no_webassembly" };
  if (!startsModules()) return { kind: "unavailable", reason: "old_browser" };
  if (typeof indexedDB === "undefined") return { kind: "unavailable", reason: "no_storage" };
  let storage: Storage | undefined;
  try {
    storage = typeof localStorage === "undefined" ? undefined : localStorage;
  } catch {
    // A browser that blocks all cookies throws at the name alone, and opens no IndexedDB either.
    return { kind: "unavailable", reason: "no_storage" };
  }
  const origin = typeof location === "undefined" ? undefined : location.origin;
  const hub = readHubConfig(buildHubSettings(), origin);
  if (!hub.ok) return { kind: "unavailable", reason: "no_hub" };
  const channel = broadcastChannel();
  return {
    kind: "available",
    loadCore: () => import("@whitespace/crypto"),
    store: new IndexedDbSecretStore(indexedDB),
    messages: new IndexedDbMessageStore(indexedDB),
    // A database of its own: hundreds of megabytes stay out of the one with the keys.
    archive: new IndexedDbSecretStore(indexedDB, "whitespace-archive"),
    progress: storage === undefined ? memoryProgress() : localStorageProgress(storage),
    opened: storedOpened(storage),
    seen: storedSeen(storage),
    feedSeen: storedFeedSeen(storage),
    nodes: storedNodes(storage),
    quality: storedQuality(storage),
    dismissed: storedDismissed(storage),
    knownPasskeys: storedKnown(storage),
    knownAddress: storedAddress(storage),
    passkeyWish: storedWish(storage),
    takeover: storedTakeover(storage),
    pushChoice: storedPushChoice(storage),
    payment: storedPayment(storage),
    hub: hub.config,
    ...pagePasskeys(),
    fetch: timedFetch(),
    ...(typeof location !== "undefined" && { reload: () => location.reload() }),
    persist: () => askToPersist(typeof navigator === "undefined" ? undefined : navigator.storage),
    ...(typeof document !== "undefined" && {
      saveFile: download,
      pickSmallFile: webPickSmallFile,
      decodeImage: webDecoder,
      drawsAvif: webDrawsAvif,
      pickPhotos: webPickPhotos,
      camera: webCamera,
      encodePhoto: webPhotoEncoder,
      push: webPush(),
      ...(RECORDINGS_OFFERED && {
        recordings: (crypto) => webRecordings(loadCleanCopy, crypto, VIDEO_STORIES_OFFERED),
        removeRecordings: () => removeCopies(loadCleanCopy),
      }),
    }),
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

/**
 * None where the browser would refuse each one: without WebAuthn, or on another
 * host than theirs. A browser with WebAuthn and without locks is older than
 * the secret of a passkey.
 */
function pagePasskeys(): { passkeys?: Passkeys; oneTab?: OneTab } {
  if (typeof PublicKeyCredential === "undefined" || typeof location === "undefined") return {};
  if (typeof navigator === "undefined" || typeof navigator.locks?.request !== "function") return {};
  const host = passkeyHost(buildWebUrl());
  const here = location.hostname;
  return here === host || here.endsWith(`.${host}`)
    ? { passkeys: browserPasskeys(host), oneTab }
    : {};
}

/** The browser gives the lock back when a tab closes or crashes. */
const oneTab: OneTab = () =>
  new Promise((resolve, reject) => {
    navigator.locks
      .request("whitespace.passkey", { ifAvailable: true }, (lock) =>
        lock === null ? resolve(null) : new Promise<void>((free) => resolve(free)),
      )
      .catch(reject);
  });

/** A `BroadcastChannel` between the tabs of this origin, where the browser has one. */
export function broadcastChannel(): (SessionChannel & { close(): void }) | undefined {
  if (typeof BroadcastChannel === "undefined") return undefined;
  const channel = new BroadcastChannel(CHANNEL_NAME);
  return {
    post: (ended) => channel.postMessage(ended ?? "record"),
    listen: (onChange) => {
      const handler = ({ data }: MessageEvent<unknown>) =>
        onChange(data === "signed_out" || isReason(data) ? data : undefined);
      channel.addEventListener("message", handler);
      return () => channel.removeEventListener("message", handler);
    },
    close: () => channel.close(),
  };
}
