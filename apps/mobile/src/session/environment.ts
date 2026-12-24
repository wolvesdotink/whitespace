// The session environment of the web build: the WebAssembly client core,
// IndexedDB for the keys and the hub named by the build.

import { webDecoder } from "@whitespace/crypto/web-decoder";
import { storedDismissed } from "../devices/devices";
import { storedFeedSeen } from "../feed/rules";
import { storedPayment } from "../money/api";
import { storedSeen } from "../notifications/seen";
import { webPhotoEncoder, webPickPhotos } from "../photos/webPhotos";
import { storedPushChoice } from "../push/push";
import { webPush } from "../push/webPush";
import { RECORDINGS_OFFERED, VIDEO_STORIES_OFFERED } from "../recordings/offered";
import { removeCopies, webRecordings } from "../recordings/webRecordings";
import { storedNodes } from "../state/nodeChoices";
import { storedOpened } from "../stories/opened";
import type { ExportFile } from "./accountExport";
import { buildHubSettings, readHubConfig } from "./config";
import type { SessionChannel, SessionEnvironment } from "./environment-types";
import { IndexedDbMessageStore } from "./indexedDbMessages";
import { IndexedDbSecretStore } from "./indexedDbStore";
import { isReason, localStorageProgress, memoryProgress } from "./progress";
import { timedFetch } from "./transport";

/** The name of the channel the tabs of this origin tell each other about record changes on. */
export const CHANNEL_NAME = "whitespace.session";

const loadCleanCopy = () => import("@whitespace/crypto/clean-copy");

export function defaultEnvironment(): SessionEnvironment {
  if (typeof WebAssembly === "undefined") return { kind: "unavailable", reason: "no_webassembly" };
  if (typeof indexedDB === "undefined") return { kind: "unavailable", reason: "no_storage" };
  const origin = typeof location === "undefined" ? undefined : location.origin;
  const hub = readHubConfig(buildHubSettings(), origin);
  if (!hub.ok) return { kind: "unavailable", reason: "no_hub" };
  const channel = broadcastChannel();
  const storage = typeof localStorage === "undefined" ? undefined : localStorage;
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
    dismissed: storedDismissed(storage),
    pushChoice: storedPushChoice(storage),
    payment: storedPayment(storage),
    hub: hub.config,
    fetch: timedFetch(),
    ...(typeof location !== "undefined" && { reload: () => location.reload() }),
    persist: () => askToPersist(typeof navigator === "undefined" ? undefined : navigator.storage),
    ...(typeof document !== "undefined" && {
      saveFile: download,
      decodeImage: webDecoder,
      pickPhotos: webPickPhotos,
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

/**
 * How long the address of a downloaded file stays valid: one minute. No
 * browser says when it has read the address, and one that asks where to
 * save the file can read it only after the person answered, so the address
 * stays for a time a person takes to answer. A minute is a margin, not a
 * measured number: an answer after it gets a failed download, and the
 * person exports again. The page keeps the file in memory until then, or
 * until it closes. The browser suite checks that it is gone after it.
 */
const DOWNLOAD_URL_LIFETIME_MS = 60_000;

/**
 * Downloads `file` from memory through a link with `download`. The browser
 * writes it where the person keeps downloads; nothing goes into the site's
 * storage. The bytes are copied into a `Blob`, so the caller can wipe its
 * array once this resolves.
 */
export async function download(file: ExportFile): Promise<void> {
  // A `Blob` takes only arrays over an `ArrayBuffer`, so the bytes go
  // through a copy of their own, which is wiped once the Blob holds them.
  const copy = new Uint8Array(file.bytes);
  let blob: Blob;
  try {
    blob = new Blob([copy], { type: file.mediaType });
  } finally {
    copy.fill(0);
  }
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = file.name;
  link.rel = "noopener";
  document.body.append(link);
  try {
    link.click();
  } finally {
    link.remove();
    setTimeout(() => URL.revokeObjectURL(url), DOWNLOAD_URL_LIFETIME_MS);
  }
}
