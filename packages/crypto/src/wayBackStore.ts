// What this device keeps of the ways back by mail that it began
// (`wayBack.ts`), in a file of its own because the account record cleans up
// here too.

import type { components } from "@whitespace/api-client";
import type { UnixSeconds } from "./core.ts";
import type { SecretStore } from "./store.ts";

/** By the hub's clock. */
export interface WayBackTimes {
  readonly startedAt: UnixSeconds;
  /** From then on this device can take the account. */
  readonly opensAt: UnixSeconds;
  readonly endsAt: UnixSeconds;
}

/** A way back that this device began, without its key. */
export interface OwnWayBack {
  /** The account id, 32 hex digits. */
  readonly account: string;
  /** As the hub named the account when it began. */
  readonly handle: string | null;
  /** `null` while no answer said that the hub took it. */
  readonly times: WayBackTimes | null;
}

/**
 * What the new root key signed for the last step, base64url. The hub knows the
 * step again by its bytes, so after a lost answer the same ones go out.
 */
export type SignedStep = Pick<
  components["schemas"]["RecoveryFinish"],
  "recovery" | "certificate" | "email_consent" | "email_salt"
>;

interface Kept {
  readonly known: OwnWayBack;
  /** The key id of the device key, in hex. It tells one way back into an account from the next. */
  readonly device: string;
  readonly key: Uint8Array;
  /**
   * From before the last step goes out until its answer. It stands beside the
   * device key, so that one write ends both. `step` is `null` if it has to be
   * signed anew.
   */
  readonly last: { readonly rootKey: Uint8Array; readonly step: SignedStep | null } | null;
}

/** How an entry stands in the head: what is no secret, and the lengths of its keys. */
interface Head {
  readonly known: OwnWayBack;
  readonly device: string;
  readonly size: number;
  readonly last: { readonly size: number; readonly step: SignedStep | null } | null;
}

const wipe = (kept: readonly Kept[]) => {
  for (const { key, last } of kept) {
    key.fill(0);
    last?.rootKey.fill(0);
  }
};

/** What is known as JSON after its length, then the keys, which so are in no string. */
function encode(kept: readonly Kept[]): Uint8Array | null {
  if (kept.length === 0) return null;
  const entries = kept.map(
    ({ known, device, key, last }): Head => ({
      ...{ known, device, size: key.length },
      last: last && { size: last.rootKey.length, step: last.step },
    }),
  );
  const head = new TextEncoder().encode(JSON.stringify(entries));
  const keys = kept.flatMap(({ key, last }) => (last === null ? [key] : [key, last.rootKey]));
  const length = keys.reduce((sum, key) => sum + key.length, 0);
  const bytes = new Uint8Array(4 + head.length + length);
  new DataView(bytes.buffer).setUint32(0, head.length);
  bytes.set(head, 4);
  let at = 4 + head.length;
  for (const key of keys) {
    bytes.set(key, at);
    at += key.length;
  }
  return bytes;
}

function decode(bytes: Uint8Array | null): readonly Kept[] {
  if (bytes === null) return [];
  let at = 4 + new DataView(bytes.buffer, bytes.byteOffset).getUint32(0);
  const head: readonly Head[] = JSON.parse(new TextDecoder().decode(bytes.subarray(4, at)));
  const next = (size: number) => {
    at += size;
    return bytes.slice(at - size, at);
  };
  return head.map(({ known, device, size, last }) => ({
    ...{ known, device, key: next(size) },
    last: last && { rootKey: next(last.size), step: last.step },
  }));
}

/** Whether the value of `way-back` holds a new root key that waits for the answer to its last step. */
export function holdsRootKey(bytes: Uint8Array | null): boolean {
  const kept = decode(bytes);
  wipe(kept);
  return kept.some(({ last }) => last !== null);
}

/** Runs `use` on what the store keeps, and wipes the keys. */
export async function withKept<T>(
  store: SecretStore,
  use: (kept: readonly Kept[], bytes: Uint8Array | null) => Promise<T> | T,
): Promise<T> {
  const bytes = await store.get("way-back");
  const kept = decode(bytes);
  try {
    return await use(kept, bytes);
  } finally {
    bytes?.fill(0);
    wipe(kept);
  }
}

/** Stores what `next` makes of it. Another tab can write at the same time. */
export async function change(
  store: SecretStore,
  next: (kept: readonly Kept[]) => readonly Kept[],
): Promise<void> {
  for (;;) {
    const stored = await withKept(store, async (kept, bytes) => {
      const then = next(kept);
      const after = encode(then);
      try {
        return await store.replace("way-back", bytes, after);
      } finally {
        after?.fill(0);
        wipe(then);
      }
    });
    if (stored) return;
  }
}

export const of =
  (account: string) =>
  ({ known }: Kept) =>
    known.account === account;

export const without = (account: string) => (kept: readonly Kept[]) =>
  kept.filter(({ known }) => known.account !== account);

/** The ones this device began, also those that are over. Asks nobody. */
export function waysBack(store: SecretStore): Promise<readonly OwnWayBack[]> {
  return withKept(store, (kept) => kept.map(({ known }) => known));
}

/** Deletes the keys of one. Without them this device cannot take the account any more. */
export async function forgetWayBack(store: SecretStore, account: string): Promise<void> {
  await change(store, without(account));
}
