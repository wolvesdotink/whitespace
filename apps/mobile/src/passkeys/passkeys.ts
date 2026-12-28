// The passkeys that open the account, as the hub lists them and this device
// verified them (identity protocol section 21).

import type { OwnOpener } from "@whitespace/crypto";
import type { OpenedPasskey, PasskeyQuestion } from "@whitespace/crypto/passkey";
import type { Outcome } from "../session/controller";
import { PagedList } from "../state/pagedList";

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
};

export const passkeyOf =
  (toHex: (bytes: Uint8Array) => string) =>
  ({ id, credentialId, name, madeOn, opened }: OwnOpener): Passkey => ({
    ...{ id: toHex(id), credentialId, name, opened },
    madeAt: madeOn * 86_400,
  });

export type PasskeyApi = {
  /** Whether this device can use one. */
  readonly offered: boolean;
  /** The system's question that `use` opens. Missing where `offered` is false. */
  readonly question: PasskeyQuestion | undefined;
  read(): Promise<Outcome<readonly Passkey[]>>;
  /**
   * Opens the system's sheet in the same moment, so call it straight from a
   * press. `among`: only one of these does.
   */
  use(among: readonly Passkey[]): Promise<Outcome<OpenedPasskey>>;
};

/** The passkeys of the account. The hub answers all of them at once. */
export const passkeyList = (api: { readonly passkeys: PasskeyApi }) =>
  new PagedList<Passkey>(async () => {
    const answer = await api.passkeys.read();
    return answer.ok ? { ok: true, value: { items: answer.value, nextCursor: null } } : answer;
  });
