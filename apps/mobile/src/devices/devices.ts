// The device keys of the account, as the hub lists them, and what the app
// tells the person about them (identity protocol section 6.5, "Notices").

import type { AccountApi } from "../session/controller";
import { type DeviceValue, storedValue } from "../session/deviceValue";
import { PagedList } from "../state/pagedList";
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
  /** Until when the hub counts it as new (identity protocol section 9.7), or null. */
  readonly newUntil: number | null;
  /** When it stopped acting for the account, or null while it acts. */
  readonly endedAt: number | null;
};

/** How many devices the page shows before it offers more. */
const SHOWN = 50;

/**
 * The devices of the account, a part at a time. A refresh reads every page of
 * the hub's list, and all of it is the list's `meta`: the notice goes by that,
 * so it also tells of a sign-in that the page does not show yet.
 */
export function devicesList(
  api: Pick<AccountApi, "readDevices">,
): PagedList<Device, readonly Device[]> {
  let all: readonly Device[] = [];
  return new PagedList(async (cursor) => {
    if (cursor === null) {
      const answer = await api.readDevices();
      if (!answer.ok) return answer;
      all = answer.value;
    }
    const from = Number(cursor ?? 0);
    const to = from + SHOWN;
    const nextCursor = to < all.length ? String(to) : null;
    return { ok: true, value: { items: all.slice(from, to), nextCursor, meta: all } };
  });
}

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
