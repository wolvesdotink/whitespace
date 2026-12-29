// The passkeys that the person knows of on this device. What differs from the
// hub's list is news: a passkey that somebody added, or took off. This device
// notes what it changed itself. The hub says too which device sent a passkey,
// but nobody signs that, so it hides no news.

import { type DeviceValue, storedValue } from "../session/deviceValue";
import type { KeyValue } from "../stories/opened";
import type { Passkey } from "./passkeys";

/** The name stays here, since a list without the passkey does not say it any more. */
export type KnownPasskey = Pick<Passkey, "id" | "name">;

export function storedKnown(storage: KeyValue | undefined): DeviceValue<readonly KnownPasskey[]> {
  return storedValue<readonly KnownPasskey[]>(storage, "whitespace.knownPasskeys", (value) =>
    Array.isArray(value)
      ? value.flatMap((one: unknown) =>
          typeof one === "object" &&
          one !== null &&
          "id" in one &&
          "name" in one &&
          typeof one.id === "string" &&
          typeof one.name === "string"
            ? [{ id: one.id, name: one.name }]
            : [],
        )
      : null,
  );
}

export const knownOf = (passkeys: readonly Passkey[]): readonly KnownPasskey[] =>
  passkeys.map(({ id, name }) => ({ id, name }));

/** What came and went since the person looked. Nothing did on a device that knows of no list yet. */
export function changesSince(
  known: readonly KnownPasskey[] | null,
  passkeys: readonly KnownPasskey[],
): { readonly came: readonly KnownPasskey[]; readonly went: readonly KnownPasskey[] } {
  if (known === null) return { came: [], went: [] };
  return { came: without(passkeys, known), went: without(known, passkeys) };
}

/** `all` but those of `these`. */
export function without(
  all: readonly KnownPasskey[],
  these: readonly KnownPasskey[],
): readonly KnownPasskey[] {
  const ids = new Set(these.map(({ id }) => id));
  return all.filter(({ id }) => !ids.has(id)).map(({ id, name }) => ({ id, name }));
}
