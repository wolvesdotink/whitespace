// A passkey of its own for a device that another one let in: it has none at
// hand, and one that it makes opens nothing until another device agrees.

import { useReducer } from "react";
import type { AccountApi } from "../session/controller";
import { type DeviceValue, storedValue } from "../session/deviceValue";
import type { KeyValue } from "../stories/opened";
import { without } from "./known";
import type { Passkey } from "./passkeys";

/**
 * `offer`: the app has not offered one yet. Otherwise the credential id of the
 * one that this device made and asked the others for, until it opened the
 * account here once or the person gives it up.
 */
export type PasskeyWish = "offer" | readonly number[];

export function storedWish(storage: KeyValue | undefined): DeviceValue<PasskeyWish> {
  return storedValue<PasskeyWish>(storage, "whitespace.passkeyWish", (value) =>
    value === "offer" ||
    (Array.isArray(value) && value.every((byte: unknown) => typeof byte === "number"))
      ? value
      : null,
  );
}

/** The wish of this device, and that of `passkeys` which it asked for. */
export function useWish(api: AccountApi, passkeys: readonly Passkey[]) {
  const [, changed] = useReducer((times: number) => times + 1, 0);
  const stored = api.passkeyWish();
  const wish = stored.read();
  const asked = wish === null || wish === "offer" ? null : new Uint8Array(wish);
  const listed =
    asked === null
      ? null
      : (passkeys.find(({ credentialId }) => String(credentialId) === String(asked)) ?? null);
  const end = () => {
    stored.clear();
    changed();
  };
  return {
    isOffered: wish === "offer",
    asked,
    listed,
    ask: (credentialId: Uint8Array) => {
      stored.write([...credentialId]);
      changed();
    },
    end,
    /** The person knows of `passkey`, which `listed` was, so no notice tells of it. */
    settle: (passkey: Passkey) => {
      const known = api.knownPasskeys();
      const before = known.read();
      // A device that knows of no list yet has no news to hold back.
      if (before !== null) known.write([...before, ...without([passkey], before)]);
      end();
    },
  };
}
