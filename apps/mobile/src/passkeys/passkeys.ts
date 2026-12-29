// The passkeys that open the account, as the hub lists them and this device
// verified them (identity protocol section 21).

import type {
  KeyFrom,
  NewKeyFile,
  NewOpeners,
  OpenedKeyFile,
  OpenerRequest,
  OwnOpener,
} from "@whitespace/crypto";
import type { OpenedPasskey, PasskeyQuestion } from "@whitespace/crypto/passkey";
import type { IntlShape } from "react-intl";
import { isolate } from "../i18n/isolate";
import type { Outcome } from "../session/controller";
import { PagedList } from "../state/pagedList";

export const PASSKEYS_PATH = "/passkeys";
export const KEY_AWAY_PATH = "/key-off-phone";

const DAY = 86_400;

/** A day of a passkey is one in UTC, wherever the reader is. */
export const dayOf = (intl: IntlShape, seconds: number) =>
  intl.formatDate(seconds * 1000, { dateStyle: "long", timeZone: "UTC" });

/** How many passkeys and key files a list holds (identity protocol section 14). */
export const MOST = 16;

export type Passkey = {
  /** The id of its opener, 64 lowercase hex digits. */
  readonly id: string;
  /** What the system knows it by. A key file has none. */
  readonly credentialId: Uint8Array | null;
  /** The name that the device gave it which made it. */
  readonly name: string;
  /** The day it was made, by that device's clock, in seconds since the Unix epoch. */
  readonly madeAt: number;
  /** Whether a device ever told the hub that it opened the account. */
  readonly opened: boolean;
  /** The day the hub took it, in seconds since the Unix epoch, or `null` if it does not say. */
  readonly takenAt: number | null;
  /** The key id of the device that sent it, by the hub's word, or `null`. */
  readonly takenBy: string | null;
};

export const passkeyOf =
  (toHex: (bytes: Uint8Array) => string) =>
  ({ id, credentialId, name, madeOn, opened, takenOn, takenBy }: OwnOpener): Passkey => ({
    ...{ id: toHex(id), credentialId, name, opened, takenBy },
    madeAt: madeOn * DAY,
    takenAt: takenOn === null ? null : takenOn * DAY,
  });

/** A device of the account wants a passkey of its own on the list. This device verified that it asks. */
export type PasskeyRequest = {
  /** The id that its passkey gets on the list. */
  readonly id: string;
  /** The key id of the device. */
  readonly device: string;
  /** Whether this device asks. */
  readonly own: boolean;
  /** When the device signed in, in seconds since the Unix epoch. */
  readonly signedInAt: number;
  /** The name that whoever asks gave it. */
  readonly name: string;
  readonly sent: OpenerRequest;
};

export const requestOf =
  (toHex: (bytes: Uint8Array) => string, own: string) =>
  (sent: OpenerRequest): PasskeyRequest => ({
    ...{ id: toHex(sent.opener.id), device: sent.device, own: sent.device === own },
    ...{ signedInAt: sent.recordedAt, name: sent.opener.name, sent },
  });

/** The id that puts off the notice of `request` on this device (`AccountApi.dismissedStorage`). */
export const wantsId = ({ device, id }: PasskeyRequest) => `wants:${device}:${id}`;

/** What the hub lists, and the signed list itself, which the next one follows. */
export type PasskeyList = {
  readonly passkeys: readonly Passkey[];
  readonly requests: readonly PasskeyRequest[];
  readonly list: string | null;
  /** Whether this device still holds the key to the account, from before it had a passkey. */
  readonly holdsRootKey: boolean;
};

/** A passkey that no list has yet. `secret`: `null` until it was used, where its provider gives it only then. */
export type NewPasskey = { readonly id: Uint8Array; readonly secret: Uint8Array | null };

/** A new passkey with its secret. Whoever takes it wipes the secret. */
export type MadePasskey = { readonly id: Uint8Array; readonly secret: Uint8Array };

/** What a new list changes: `before` is the one that the person saw. */
export type PasskeyChange = {
  readonly before: string | null;
  /** One of this device, a key file, or the one that a device asks for. */
  readonly add?: MadePasskey | OpenedKeyFile | PasskeyRequest;
  /** The id of the one that goes. */
  readonly remove?: string;
};

/** The id and the name that a key file gets on the list. */
export type SavedKeyFile = Pick<NewKeyFile, "opener" | "name">;

/** Key files on this device. Both open the system's dialog at once, so call them straight from a press. */
export type KeyFileApi = {
  /**
   * Makes a key and hands it to the person as a file, which begins with
   * `notice`. `null` if they chose no place for it. Only the file has the key.
   */
  save(notice: string): Promise<Outcome<SavedKeyFile | null>>;
  /** Lets the person choose a key file. Whoever takes it wipes the secret. */
  open(): Promise<Outcome<OpenedKeyFile>>;
};

export type PasskeyApi = {
  /** Missing where this device can save or choose no file. */
  readonly keyFile?: KeyFileApi | undefined;
  /** Whether this device can use one. */
  readonly offered: boolean;
  /** The system's question that `use` and `make` open. Missing where `offered` is false. */
  readonly question: PasskeyQuestion | undefined;
  read(): Promise<Outcome<PasskeyList>>;
  /**
   * Opens the system's sheet in the same moment, so call it straight from a
   * press. `among`: only one of these does, or any of the app with `null`,
   * while nobody knows which there are.
   */
  use(among: readonly Pick<Passkey, "credentialId">[] | null): Promise<Outcome<OpenedPasskey>>;
  /**
   * Makes one that a person finds by `handle`, in a provider that has none of
   * `known`. It opens the sheet as `use` does, and opens nothing before a list has it.
   */
  make(handle: string, known: readonly Passkey[]): Promise<Outcome<NewPasskey>>;
  /**
   * Signs the next list. `from` opens the key to the account, and stays on the
   * list. It is `null` for the key that this device still holds, which removes
   * nothing and adds only while nothing on the list has opened the account.
   */
  sign(from: KeyFrom | null, change: PasskeyChange): Promise<Outcome<NewOpeners>>;
  /** Sends a signed list. After a lost answer send the same one again. */
  send(list: NewOpeners): Promise<Outcome<null>>;
  /**
   * Lets a key file on the list open the account, on a device that still holds
   * the key to it. After a yes the device holds that key no more. Wipes the secret.
   */
  prove(file: OpenedKeyFile): Promise<Outcome<null>>;
  /** Asks the other devices to put this one on the list. After a lost answer ask again. */
  request(passkey: MadePasskey): Promise<Outcome<null>>;
  /** Ends what `device` asks: a no, or this device takes back its own. */
  endRequest(device: string): Promise<Outcome<null>>;
};

/** What a device can check of what the hub lists: that it opens the account. */
export type WaySaved = "passkey" | "keyFile";

/**
 * What a device that holds the key to the account asks for, to see that it
 * opens the account: a passkey where the device can use one, else a key file.
 */
export function toCheck(
  listed: readonly Pick<Passkey, "credentialId">[],
  hasPasskeys: boolean,
): WaySaved | null {
  if (hasPasskeys && listed.some(({ credentialId }) => credentialId !== null)) return "passkey";
  return listed.some(({ credentialId }) => credentialId === null) ? "keyFile" : null;
}

/** The passkeys of the account, with the signed list. The hub answers all of them at once. */
export const passkeyList = (api: { readonly passkeys: PasskeyApi }) =>
  new PagedList<Passkey, PasskeyList>(async () => {
    const answer = await api.passkeys.read();
    if (!answer.ok) return answer;
    const { value } = answer;
    return { ok: true, value: { items: value.passkeys, nextCursor: null, meta: value } };
  });

/**
 * The name for a sentence. Its maker chose it, and it can hold nothing that
 * anybody sees (identity protocol section 21.6).
 */
export const namedOr = (name: string, none: string) =>
  /[\p{L}\p{N}\p{P}\p{S}]/u.test(name) ? isolate(name) : none;
