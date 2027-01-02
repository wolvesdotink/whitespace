// What the session layer needs from the platform. The web build passes the
// WebAssembly client core and the phone builds the native one, behind the
// same interface.

import type { FetchFunction } from "@whitespace/api-client";
import type * as Core from "@whitespace/crypto";
import type { MessageStore, SecretStore } from "@whitespace/crypto";
import type { Wish } from "@whitespace/crypto/feed";
import type { Passkeys } from "@whitespace/crypto/passkey";
import type { Takeover } from "../devices/takeover";
import type { KnownAddress } from "../email/known";
import type { ImageDecoder } from "../images/read";
import type { DeviceSeen } from "../notifications/seen";
import type { KnownPasskey } from "../passkeys/known";
import type { PasskeyWish } from "../passkeys/wish";
import type { Camera } from "../photos/camera";
import type { AvifEncoder } from "../photos/photoFile";
import type { PhotoEncoder, PickedPhoto } from "../photos/prepare";
import type { PushPlatform } from "../push/push";
import type { RecordingKit } from "../recordings/prepare";
import type { Kept } from "../state/keptWords";
import type { DeviceOpened } from "../stories/opened";
import type { ExportFile } from "./accountExport";
import type { HubConfig } from "./config";
import type { DeviceValue } from "./deviceValue";
import type { Ended, ProgressStore } from "./progress";
import type { ScreenLock } from "./screenLock";

/** The functions of `@whitespace/crypto` the session layer calls. */
export type CryptoCore = Pick<
  typeof Core,
  | "loadCrypto"
  | "createAccount"
  | "signInWithPhrase"
  | "signInWithPasskey"
  | "signInByApproval"
  | "approveDevice"
  | "readOpeners"
  | "signOpeners"
  | "signPasskey"
  | "KEY_FILE_MAX_BYTES"
  | "newKeyFile"
  | "openKeyFile"
  | "sendOpeners"
  | "requestPasskey"
  | "endPasskeyRequest"
  | "provePasskey"
  | "readAddress"
  | "signAddress"
  | "sendAddress"
  | "resumeAccount"
  | "finalizeAccount"
  | "discardPendingAccount"
  | "discardDamagedAccountRecord"
  | "markSignedOut"
  | "readAccountRecord"
  | "loadSession"
  | "loadRootKey"
  | "loadRootPublicKey"
  | "deleteViewerState"
  | "forgetRootKey"
  | "openRootKeyFrom"
  | "readReplacements"
  | "prepareReplacement"
  | "replaceRootKey"
  | "resumeReplacement"
  | "resealBackups"
  | "blockDevice"
  | "listDevices"
  | "loadViewerState"
  | "pinAccounts"
  | "pinFirstContact"
  | "checkWithPins"
  | "readCameBack"
  | "saveViewerState"
  | "unixSeconds"
  | "unixSecondsFromMillis"
  | "fromBase64"
  | "fromHex"
  | "namesSigner"
  | "toHex"
  | "imagesOf"
  | "pictureOf"
  | "readPlayback"
  | "peaksOf"
  | "directoryAddresses"
  | "downloadImage"
  | "hintsFit"
  | "preparePost"
  | "revisePost"
  | "publishPost"
  | "abandonPost"
  | "dropUpload"
  | "readPostComments"
  | "readHiddenComments"
  | "readAccountStories"
  | "readDeviceStories"
  | "readFollowedStories"
  | "readProjectStories"
  | "publishStory"
  | "publishApprovedStory"
  | "publishImageStory"
  | "publishVideoStory"
  | "deleteStory"
  | "endStoryMention"
  | "readOwnComments"
  | "readTermsOf"
  | "signTermsOf"
  | "verifyOwnComments"
  | "sendComment"
  | "deleteComment"
  | "setCommentHidden"
  | "setCommentPinned"
  | "setCommentsFrom"
  | "MemoryPendingStore"
  | "Messages"
  | "OrganisationKeys"
  | "waysBack"
  | "beginWayBack"
  | "readWayBack"
  | "forgetWayBack"
  | "askWayBackCode"
  | "finishWayBack"
>;

/** Why this build cannot hold an account. */
export type Unavailable =
  /** The engine has no WebAssembly at all. */
  | "no_webassembly"
  /** The browser is too old for the client core, or for the policy the page is served with. */
  | "old_browser"
  /**
   * The client core did not load, for example offline or after a deploy
   * replaced its chunk. Trying again can help.
   */
  | "core_failed"
  /**
   * The client core has not arrived within the time limit, and the load
   * goes on, as on a slow connection. The app starts once it arrives.
   */
  | "core_slow"
  /** The browser offers no IndexedDB, for example in some private windows. */
  | "no_storage"
  /** The build names no hub, or names one the app cannot use. */
  | "no_hub";

/**
 * Tells the other tabs of this browser that the account record changed, and
 * hears when they say so. Tabs share the record on disk but not what each
 * holds in memory, so each one reads the record again on a message.
 */
export interface SessionChannel {
  /** Says that this tab wrote the record, and how the account left if the record is gone. */
  post(ended?: Ended): void;
  /** Calls `onChange` when another tab wrote it. Returns a function that stops listening. */
  listen(onChange: (ended?: Ended) => void): () => void;
}

/**
 * Keeps the other tabs away from the passkey until the function it gives is
 * called, or resolves `null` at once if one of them is at it.
 */
export type OneTab = () => Promise<(() => void) | null>;

export type SessionEnvironment =
  | { readonly kind: "unavailable"; readonly reason: Unavailable }
  | {
      readonly kind: "available";
      /**
       * Loads the client core. The web build loads it as its own bundle,
       * asked for before the first paint (src/ahead.ts), and draws before it
       * is here.
       */
      readonly loadCore: () => Promise<CryptoCore>;
      readonly store: SecretStore;
      /** The conversations of this device, which `AccountApi.openMessages` opens. */
      readonly messages: MessageStore;
      /** The stories the person keeps on this device (`state/storyArchive.ts`). */
      readonly archive: SecretStore;
      readonly progress: ProgressStore;
      /** The ids of the stories the signed-in account opened on this device. */
      readonly opened: DeviceOpened;
      /** The highest notification id the signed-in account was shown on this device. */
      readonly seen: DeviceSeen;
      /** Up to when the signed-in account has seen its feed on this device (`feed/rules.ts`). */
      readonly feedSeen: DeviceValue<number>;
      /** From whose own computers the signed-in account always loads photos on this device. */
      readonly nodes: DeviceValue<readonly string[]>;
      /** How good photos and videos look for the signed-in account on this device. */
      readonly quality: DeviceValue<Wish>;
      /** The device keys whose sign-in the person dismissed on this device. */
      readonly dismissed: DeviceValue<readonly string[]>;
      /** The passkeys of the signed-in account that the person knows of on this device. */
      readonly knownPasskeys: DeviceValue<readonly KnownPasskey[]>;
      /** The email address of the signed-in account that the person knows of on this device. */
      readonly knownAddress: DeviceValue<KnownAddress>;
      /** Whether this device waits for a passkey of its own (`passkeys/wish.ts`). */
      readonly passkeyWish: DeviceValue<PasskeyWish>;
      /** The way back by mail that ran when this device asked last (`devices/takeover.ts`). */
      readonly takeover: DeviceValue<Takeover>;
      /** What the person chose about pushes on this device (`push/push.ts`). */
      readonly pushChoice: DeviceValue<string>;
      /** The id of the payment that the signed-in account has under way (`money/api.ts`). */
      readonly payment: DeviceValue<string>;
      /** The words the person did not send. A browser, which asks before it closes a page, has none. */
      readonly kept?: DeviceValue<Kept>;
      /** How this device takes a push. Without it, it takes none. */
      readonly push?: PushPlatform;
      readonly hub: HubConfig;
      /** The passkeys of this device or browser. Without them the app offers the recovery phrase alone. */
      readonly passkeys?: Passkeys;
      /** Asks who holds the phone before an act with the root key that it holds itself. A browser has none. */
      readonly screenLock?: ScreenLock;
      /** Keeps the tabs of a browser apart. Left out where the app runs once, as on a phone. */
      readonly oneTab?: OneTab;
      /** The transport for every hub request, with a timeout. */
      readonly fetch: FetchFunction;
      /**
       * Asks the platform to keep the stored keys under storage pressure,
       * where it can, and resolves whether it will: `true` or `false`, or
       * `null` where the platform cannot say. Called on every start that
       * finds an account, signed in or signed out.
       */
      readonly persist?: () => Promise<boolean | null>;
      /** Where the record changes of other tabs arrive. Without it, each tab learns of them at its next action. */
      readonly channel?: SessionChannel;
      /**
       * Loads the page again. "Try again" calls it after the wait for the
       * client core ran out of time twice: the loader keeps a request that
       * hangs, so a second import would wait for the same one.
       */
      readonly reload?: () => void;
      /**
       * Hands a file to the person to keep, such as the account export.
       * The web build downloads it from memory; the phones show the system's
       * file dialog and resolve `false` if the person closes it without a
       * place. It must not keep a copy where the app or the site could read
       * it later, and it resolves once it holds what it needs of
       * `file.bytes`, which the caller then wipes. Where it is missing, the
       * export sends nothing and ends on the `unexpected` problem.
       */
      readonly saveFile?: (file: ExportFile) => Promise<unknown>;
      /**
       * Lets the person choose a small file, such as a key file, and resolves
       * its bytes, `null` if they choose none, or no bytes at all for a file
       * larger than `most`. No copy of the file and no right to read it again
       * stays with the app. Call it straight from a press.
       */
      readonly pickSmallFile?: (most: number) => Promise<Uint8Array | null>;
      /**
       * Decodes verified image bytes for the screen. The web build's makes
       * an object address of a Blob; without one, a
       * post's images say that this build cannot show them.
       */
      readonly decodeImage?: ImageDecoder;
      /**
       * Whether `decodeImage` decodes AVIF, in which the hub writes the
       * smaller versions of photos. Asked once, while the client core loads.
       * Where it does not, or is not there, viewers get the original.
       */
      readonly drawsAvif?: () => Promise<boolean>;
      /**
       * Lets the person pick photos for a post, or with `multiple` false one
       * for a story, and resolves the files in the order chosen, or none.
       * The web build's is the browser's file input, the phones' the system's
       * photo picker, which needs no permission to the library. Without it
       * and `encodePhoto` the composer offers no photos.
       */
      readonly pickPhotos?: (multiple?: boolean) => Promise<readonly PickedPhoto[]>;
      /** The camera of `account`, for a photo beside the picked ones, where the platform gives the app one. */
      readonly camera?: ((account: string) => Camera | undefined) | undefined;
      /**
       * Writes the copy of a picked photo that the composer publishes: a
       * new JPEG from decoded pixels (`PhotoEncoder`).
       */
      readonly encodePhoto?: PhotoEncoder;
      /**
       * Writes the same copy as AVIF, for posts and stories. Without it they go
       * out as JPEG, as from the web app.
       */
      readonly encodeAvif?: AvifEncoder;
      /**
       * Picks a video or a sound for a post and makes what the composer
       * publishes of it. Without it the composer offers neither.
       */
      readonly recordings?: (crypto: Core.WhitespaceCrypto, account: string) => RecordingKit;
      /** Deletes the copies of videos and sound that this device still holds. */
      readonly removeRecordings?: () => Promise<void>;
      /**
       * Empties what the platform keeps of answers and images by itself. Called
       * when a session ends. A browser lets no page do that.
       */
      readonly emptyCaches?: () => void;
      /** The device clock in milliseconds. Defaults to `Date.now`. */
      readonly now?: () => number;
    };
