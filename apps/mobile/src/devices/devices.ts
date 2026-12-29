// The device keys of the account, as the hub lists them, and what the app
// tells the person about them (identity protocol section 6.5, "Notices").

import type { ListedDevice } from "@whitespace/crypto";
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
  /** While another device's block pauses it: when that signs it out for good. */
  readonly pausedUntil: number | null;
  /** When it stopped acting for the account, or null while it acts. */
  readonly endedAt: number | null;
};

/** The hub's entry of a device, on the device whose key id is `own`. */
export const deviceOf =
  (own: string) =>
  (listed: ListedDevice): Device => ({
    id: listed.key_id,
    own: listed.key_id === own,
    signedInAt: listed.recorded_at,
    newUntil: listed.new_until ?? null,
    pausedUntil: listed.revocation_due_at ?? null,
    endedAt: listed.revoked_at ?? null,
  });

/** What the hub says of an account to its own devices. */
export type DeviceList = {
  readonly devices: readonly Device[];
  /** The versions of the hub's terms, one for each language, if the account accepted none of them. */
  readonly changedTerms: readonly string[];
  /** Another one with each statement about the account's email address, or `null` (`email/known.ts`). */
  readonly emailMark: string | null;
};

/** What the replacements of the recovery words say of this device (`AccountApi.readReplacements`). */
export type Replacements = {
  readonly kept: readonly number[];
  readonly endedAt: number | null;
  /** When somebody came back into the account by mail, which signed out every device before. */
  readonly recoveredAt: number | null;
  /** That itself signed this device out, and no other device blocked it before. */
  readonly endedByWayBack?: true;
};

/**
 * From when `own`, this device, can block `device`, or `null` if it can now.
 * A new device cannot block one that is new too and signed in before it
 * (section 9.7).
 */
export function blockableFrom(device: Device, own: Device | undefined): number | null {
  if (own === undefined || own.newUntil === null || device.newUntil === null) return null;
  const order = device.signedInAt - own.signedInAt;
  // The one that signed in before also stops being new before.
  return order < 0 || (order === 0 && device.id < own.id) ? device.newUntil : null;
}

/** How many devices the page shows before it offers more. */
export const SHOWN = 50;

/**
 * The devices of the account, a part at a time. A refresh reads every page of
 * the hub's list, and all of it is the list's `meta`: the notice goes by that,
 * so it also tells of a sign-in that the page does not show yet.
 */
export function devicesList(api: Pick<AccountApi, "readDevices">): PagedList<Device, DeviceList> {
  let all: DeviceList = { devices: [], changedTerms: [], emailMark: null };
  return new PagedList(async (cursor) => {
    if (cursor === null) {
      const answer = await api.readDevices();
      if (!answer.ok) return answer;
      all = answer.value;
    }
    const from = Number(cursor ?? 0);
    const to = from + SHOWN;
    const nextCursor = to < all.devices.length ? String(to) : null;
    return { ok: true, value: { items: all.devices.slice(from, to), nextCursor, meta: all } };
  });
}

/** What the person dismissed on this device: the `ids` of notices, `someoneElse`, and versions of the terms. */
export function storedDismissed(storage: KeyValue | undefined): DeviceValue<readonly string[]> {
  return storedValue<readonly string[]>(storage, "whitespace.dismissedDevices", (value) =>
    Array.isArray(value) ? value.filter((id: unknown) => typeof id === "string") : null,
  );
}

/**
 * What the app shows until the person dismisses it on this device: what
 * happened, the last time that it did (or, for `blocked`, when the first
 * device ends), and the `ids` that dismiss it. Those of `signed_in` are key
 * ids.
 */
export type AccountNotice = {
  readonly kind: "signed_in" | "blocked" | "replaced";
  readonly ids: readonly string[];
  readonly at: number;
};

/** The id that dismisses the notice of the replacement signed at `at`. */
export const replacedId = (at: number) => `replaced:${at}`;

/** The id that dismisses the notice of the block that signs `device` out at `until`. */
export const blockedId = (device: string, until: number) => `blocked:${device}:${until}`;

/**
 * The id that says a person answered "It was someone else", until the words
 * are replaced: that someone has the words of the last of `replacements`.
 */
export const someoneElse = (replacements: Replacements) =>
  `someone:${replacements.kept.at(-1) ?? 0}`;

/**
 * The notices that the account's `devices` and `replacements` give, without
 * what is `dismissed`. A key recorded before this device's own was there
 * when this device signed in, so only later ones count: also those that
 * ended again, and one of the same second, whose order nobody knows.
 */
export function noticesOf(
  devices: readonly Device[],
  replacements: Replacements | null,
  dismissed: readonly string[],
): readonly AccountNotice[] {
  const since = devices.find((device) => device.own)?.signedInAt;
  if (since === undefined) return [];
  const others = devices.filter(({ own }) => !own);
  const found = {
    replaced: (replacements?.kept ?? []).map((at) => ({ id: replacedId(at), at })),
    blocked: others.flatMap(({ id, pausedUntil, endedAt }) =>
      pausedUntil !== null && endedAt === null
        ? [{ id: blockedId(id, pausedUntil), at: pausedUntil }]
        : [],
    ),
    signed_in: others
      .filter(({ signedInAt }) => signedInAt >= since)
      .map(({ id, signedInAt }) => ({ id, at: signedInAt })),
  };
  return (["replaced", "blocked", "signed_in"] as const).flatMap((kind) => {
    const untold = found[kind].filter(({ id }) => !dismissed.includes(id));
    if (untold.length === 0) return [];
    const times = untold.map(({ at }) => at);
    const at = kind === "blocked" ? Math.min(...times) : Math.max(...times);
    return [{ kind, ids: untold.map(({ id }) => id), at }];
  });
}
