// The session environment of the iOS and Android builds: the native client
// core, and storage sealed under keys of the Keychain or the Android Keystore
// (modules/vault), and the phone's own picker, decoder and file dialog.

import { deviceStore, type Vault } from "@whitespace/crypto/device-store";
import {
  nativePasskeys,
  type PasskeyModule,
  type Passkeys,
  passkeyHost,
} from "@whitespace/crypto/passkey";
import { DEFAULT_LOCALE, MESSAGES, resolveLocale, SUPPORTED_LOCALES } from "@whitespace/i18n";
import { requireNativeModule } from "expo";
import { Directory, File, Paths } from "expo-file-system";
import { Image } from "expo-image";
import { getLocales } from "expo-localization";
import { Platform } from "react-native";
import { storedDismissed } from "../devices/devices";
import { storedTakeover } from "../devices/takeover";
import { storedAddress } from "../email/known";
import { storedFeedSeen } from "../feed/rules";
import { storedPayment } from "../money/api";
import { storedSeen } from "../notifications/seen";
import { storedKnown } from "../passkeys/known";
import { storedWish } from "../passkeys/wish";
import {
  clearImages,
  nativeAvifEncoder,
  nativeDecoder,
  nativePhotoEncoder,
  nativePickPhotos,
  photoCamera,
  systemCamera,
} from "../photos/nativePhotos";
import { nativePush } from "../push/nativePush";
import { storedPushChoice } from "../push/push";
import {
  clearPicked,
  nativePickSmallFile,
  nativeRecordings,
  removeCopies,
} from "../recordings/nativeRecordings";
import { RECORDINGS_OFFERED } from "../recordings/offered";
import { storedWords } from "../state/keptWords";
import { storedNodes } from "../state/nodeChoices";
import { storedQuality } from "../state/quality";
import { storedOpened } from "../stories/opened";
import type { ExportFile } from "./accountExport";
import { buildHubSettings, buildWebUrl, readHubConfig } from "./config";
import type { SessionEnvironment } from "./environment-types";
import { localStorageProgress } from "./progress";
import { type LockModule, phoneLock } from "./screenLock";
import { timedFetch } from "./transport";

type SaveFile = { save(name: string, mediaType: string, bytes: Uint8Array): Promise<boolean> };

const saveFile = ({ name, mediaType, bytes }: ExportFile) =>
  requireNativeModule<SaveFile>("WhitespaceSaveFile").save(name, mediaType, bytes);

const phoneCode = {
  copies: () => import("@whitespace/crypto/phone-copy"),
  photos: () => import("@whitespace/crypto/phone-photo"),
  player: () => import("expo-video"),
};

function emptyCaches(): void {
  void Image.clearMemoryCache();
  void Image.clearDiskCache();
  if (Platform.OS === "ios") {
    requireNativeModule<{ emptyNetworkCache(): void }>("WhitespaceVault").emptyNetworkCache();
    return;
  }
  // React Native's OkHttp cache, which takes a missing file for a missing answer. The journal is
  // open, and names each address by a hash alone.
  const kept = new Directory(Paths.cache, "http-cache");
  for (const file of kept.exists ? kept.list() : []) {
    if (!(file instanceof File) || file.name.startsWith("journal")) continue;
    try {
      file.delete();
    } catch {
      // OkHttp deleted it first.
    }
  }
}

/** None in a build for `localhost`: a phone gives an app the passkeys of a host that names it alone. */
function phonePasskeys(): { passkeys?: Passkeys } {
  const host = passkeyHost(buildWebUrl());
  if (host === "localhost") return {};
  const module = requireNativeModule<PasskeyModule>("WhitespacePasskey");
  return { passkeys: nativePasskeys(module, host) };
}

/** What the system's question says it is for, in the language of the app. */
function lockReason(): string {
  const preferred = getLocales().map(({ languageTag }) => languageTag);
  const locale = resolveLocale(preferred, SUPPORTED_LOCALES, DEFAULT_LOCALE);
  return MESSAGES[locale]["lock.reason"];
}

export function defaultEnvironment(): SessionEnvironment {
  const hub = readHubConfig(buildHubSettings());
  if (!hub.ok) return { kind: "unavailable", reason: "no_hub" };
  const vault = requireNativeModule<Vault & LockModule>("WhitespaceVault");
  const { secrets, values, messages } = deviceStore(vault);
  const camera = systemCamera(values);
  if (!camera.mayHold) clearImages();
  clearPicked();
  if (RECORDINGS_OFFERED) void removeCopies(phoneCode).catch(() => undefined);
  return {
    kind: "available",
    loadCore: () => import("@whitespace/crypto"),
    store: secrets,
    messages,
    archive: secrets,
    progress: localStorageProgress(values),
    opened: storedOpened(values),
    seen: storedSeen(values),
    feedSeen: storedFeedSeen(values),
    nodes: storedNodes(values),
    quality: storedQuality(values),
    dismissed: storedDismissed(values),
    knownPasskeys: storedKnown(values),
    knownAddress: storedAddress(values),
    passkeyWish: storedWish(values),
    takeover: storedTakeover(values),
    pushChoice: storedPushChoice(values),
    payment: storedPayment(values),
    kept: storedWords(values),
    hub: hub.config,
    ...phonePasskeys(),
    screenLock: phoneLock(vault, lockReason),
    fetch: timedFetch(),
    saveFile,
    pickSmallFile: (most) => nativePickSmallFile(phoneCode, most),
    decodeImage: nativeDecoder,
    // iOS draws it from 16.4, the oldest we support. On Android Glide does,
    // with the decoder that expo-image brings, so also before Android 12.
    drawsAvif: async () => true,
    pickPhotos: nativePickPhotos,
    camera: (account) => photoCamera(camera, account),
    encodePhoto: nativePhotoEncoder,
    encodeAvif: nativeAvifEncoder(phoneCode.photos),
    ...(RECORDINGS_OFFERED && {
      recordings: (crypto, account) => nativeRecordings(phoneCode, crypto, camera, account),
      removeRecordings: () => removeCopies(phoneCode),
    }),
    push: nativePush(),
    emptyCaches,
  };
}
