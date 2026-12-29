// The passkeys that open the account, as the hub lists them and this device
// verified them (identity protocol section 21).

import type { KeyFrom, NewOpeners, OwnOpener } from "@whitespace/crypto";
import type { OpenedPasskey, PasskeyQuestion } from "@whitespace/crypto/passkey";
import type { IntlShape } from "react-intl";
import { isolate } from "../i18n/isolate";
import type { Outcome } from "../session/controller";
import { PagedList } from "../state/pagedList";

export const PASSKEYS_PATH = "/passkeys";

const DAY = 86_400;

/** A day of a passkey is one in UTC, wherever the reader is. */
export const dayOf = (intl: IntlShape, seconds: number) =>
  intl.formatDate(seconds * 1000, { dateStyle: "long", timeZone: "UTC" });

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

/** What the hub lists, and the signed list itself, which the next one follows. */
export type PasskeyList = {
  readonly passkeys: readonly Passkey[];
  readonly list: string | null;
  /** Whether this device still holds the key to the account, from before it had a passkey. */
  readonly holdsRootKey: boolean;
};

/** A passkey that no list has yet. `secret`: `null` until it was used, where its provider gives it only then. */
export type NewPasskey = { readonly id: Uint8Array; readonly secret: Uint8Array | null };

/** What a new list changes: `before` is the one that the person saw. */
export type PasskeyChange = {
  readonly before: string | null;
  readonly add?: { readonly id: Uint8Array; readonly secret: Uint8Array };
  /** The id of the one that goes. */
  readonly remove?: string;
};

export type PasskeyApi = {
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
  /** Signs the next list. `from` opens the key to the account, and stays on the list. */
  sign(from: KeyFrom, change: PasskeyChange): Promise<Outcome<NewOpeners>>;
  /** Sends a signed list. After a lost answer send the same one again. */
  send(list: NewOpeners): Promise<Outcome<null>>;
};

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
