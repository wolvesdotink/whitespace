// The device keys of the account, as the hub lists them, and what the app
// tells the person about them (identity protocol section 6.5, "Notices").

import { type DeviceValue, storedValue } from "../session/deviceValue";
import type { KeyValue } from "../stories/opened";

/** The list's address. `public/push-worker.js` opens it too. */
export const DEVICES_PATH = "/signed-in-devices";

/** A device key of the account. The hub knows no name and no place of the device. */
export type Device = {
  /** The key id, 64 lowercase hex digits. */
  readonly id: string;
  /** Whether it is the key of this device. */
  readonly own: boolean;
  /** When the hub recorded it, in seconds since the Unix epoch. */
  readonly signedInAt: number;
  /** When it stopped acting for the account, and whether by its own sign-out. */
  readonly ended: { readonly at: number; readonly signedOut: boolean } | null;
};

/** The key ids whose sign-in the person dismissed on this device. */
export function storedDismissed(storage: KeyValue | undefined): DeviceValue<readonly string[]> {
  return storedValue<readonly string[]>(storage, "whitespace.dismissedDevices", (value) =>
    Array.isArray(value) ? value.filter((id: unknown) => typeof id === "string") : null,
  );
}

/**
 * What the app shows until the person dismisses it on this device: the keys
 * it is about, and when the hub recorded the last of them. Section 6.5 has
 * more kinds, for what this version of the protocol cannot do yet.
 */
export type AccountNotice = {
  readonly kind: "signed_in";
  readonly ids: readonly string[];
  readonly lastAt: number;
};

/**
 * The notice that `devices` give, without those `dismissed`. A key recorded
 * before this device's own was there when this device signed in, so only
 * later ones count: also those that ended again, and one of the same
 * second, whose order nobody knows.
 */
export function noticeOf(
  devices: readonly Device[],
  dismissed: readonly string[],
): AccountNotice | null {
  const since = devices.find((device) => device.own)?.signedInAt;
  if (since === undefined) return null;
  const untold = devices.filter(
    ({ id, own, signedInAt }) => !own && signedInAt >= since && !dismissed.includes(id),
  );
  if (untold.length === 0) return null;
  return {
    kind: "signed_in",
    ids: untold.map(({ id }) => id),
    lastAt: Math.max(...untold.map(({ signedInAt }) => signedInAt)),
  };
}
