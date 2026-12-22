// The session environment of the iOS and Android builds: the native client
// core, and storage sealed under keys of the Keychain or the Android Keystore
// (modules/vault). Photos, images on screen and saving a file are still
// missing here: each needs a native picker, decoder or share sheet.

import { deviceStore, type Vault } from "@whitespace/crypto/device-store";
import { requireNativeModule } from "expo";
import { storedSeen } from "../notifications/seen";
import { storedOpened } from "../stories/opened";
import { buildHubSettings, readHubConfig } from "./config";
import type { SessionEnvironment } from "./environment-types";
import { localStorageProgress } from "./progress";
import { timedFetch } from "./transport";

export function defaultEnvironment(): SessionEnvironment {
  const hub = readHubConfig(buildHubSettings());
  if (!hub.ok) return { kind: "unavailable", reason: "no_hub" };
  const { secrets, values } = deviceStore(requireNativeModule<Vault>("WhitespaceVault"));
  return {
    kind: "available",
    loadCore: () => import("@whitespace/crypto"),
    store: secrets,
    progress: localStorageProgress(values),
    opened: storedOpened(values),
    seen: storedSeen(values),
    hub: hub.config,
    fetch: timedFetch(),
  };
}
