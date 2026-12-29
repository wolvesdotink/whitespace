// The way back by mail for somebody who lost every device and every way in
// (identity protocol section 23.4), up to the wait: this device makes the key
// that begins it, and the hub takes the last step only from the same key.

import { type ApiError, ApiProblem, type components } from "@whitespace/api-client";
import type { CreateAccountOptions } from "./account.ts";
import { fromHex, toBase64Url } from "./bytes.ts";
import { type Session, type UnixSeconds, unixSeconds, type WhitespaceCrypto } from "./core.ts";
import { signing } from "./own.ts";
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

interface Kept extends OwnWayBack {
  readonly session: Uint8Array;
}

/** The names and times as JSON after their length, then the keys, which so are in no string. */
function encode(kept: readonly Kept[]): Uint8Array | null {
  if (kept.length === 0) return null;
  const head = new TextEncoder().encode(
    JSON.stringify(kept.map(({ session, ...known }) => ({ ...known, size: session.length }))),
  );
  const keys = kept.reduce((sum, { session }) => sum + session.length, 0);
  const bytes = new Uint8Array(4 + head.length + keys);
  new DataView(bytes.buffer).setUint32(0, head.length);
  bytes.set(head, 4);
  let at = 4 + head.length;
  for (const { session } of kept) {
    bytes.set(session, at);
    at += session.length;
  }
  return bytes;
}

function decode(bytes: Uint8Array | null): readonly Kept[] {
  if (bytes === null) return [];
  let at = 4 + new DataView(bytes.buffer, bytes.byteOffset).getUint32(0);
  const known: readonly (OwnWayBack & { readonly size: number })[] = JSON.parse(
    new TextDecoder().decode(bytes.subarray(4, at)),
  );
  return known.map(({ size, ...rest }) => {
    at += size;
    return { ...rest, session: bytes.slice(at - size, at) };
  });
}

/** Runs `use` on what the store keeps, and wipes the keys. */
async function withKept<T>(
  store: SecretStore,
  use: (kept: readonly Kept[], bytes: Uint8Array | null) => Promise<T> | T,
): Promise<T> {
  const bytes = await store.get("way-back");
  const kept = decode(bytes);
  try {
    return await use(kept, bytes);
  } finally {
    bytes?.fill(0);
    for (const { session } of kept) session.fill(0);
  }
}

/** Stores what `next` makes of it. Another tab can write at the same time. */
async function change(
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
        for (const { session } of then) session.fill(0);
      }
    });
    if (stored) return;
  }
}

const without = (account: string) => (kept: readonly Kept[]) =>
  kept.filter((one) => one.account !== account);

/** The ones this device began, also those that are over. Asks nobody. */
export function waysBack(store: SecretStore): Promise<readonly OwnWayBack[]> {
  return withKept(store, (kept) => kept.map(({ session: _, ...known }) => known));
}

/** Deletes the key of one. Without it this device cannot take the account any more. */
export function forgetWayBack(store: SecretStore, account: string): Promise<void> {
  return change(store, without(account));
}

export interface WayBackOptions extends CreateAccountOptions {
  /** The account id, 32 hex digits. */
  readonly account: string;
}

export interface BeginWayBackOptions extends WayBackOptions {
  readonly handle: string | null;
  readonly address: string;
  /** The code from the mail. */
  readonly code: string;
}

type Failed = { readonly ok: false; readonly error: ApiError };

const timesOf = (view: components["schemas"]["RecoveryView"]): WayBackTimes => ({
  startedAt: unixSeconds(view.started_at),
  opensAt: unixSeconds(view.opens_at),
  endsAt: unixSeconds(view.ends_at),
});

/**
 * Begins the way back into `account`. The key is stored before the hub hears of
 * it, so after a lost answer the same call goes on with the same key, and the
 * hub takes it as a repeat. A refusal leaves nothing behind that this call made,
 * unless the hub took the key from another tab meanwhile.
 */
export async function beginWayBack(
  crypto: WhitespaceCrypto,
  options: BeginWayBackOptions,
): Promise<{ readonly ok: true; readonly times: WayBackTimes } | Failed> {
  const { store, account, handle, address, code } = options;
  const made = crypto.generateSession(fromHex(account), options.hubRootKey);
  const before: { session: Session | null } = { session: null };
  const entry = (session: Session, times: WayBackTimes | null): Kept => ({
    ...{ account, handle, times },
    session: session.exportForDeviceStorage(),
  });
  try {
    await change(store, (kept) => {
      const own = kept.find((one) => one.account === account);
      before.session?.dispose();
      before.session = own ? crypto.restoreSession(own.session, options.hubRootKey) : null;
      return own ? kept : [...kept, entry(made, null)];
    });
    const session = before.session ?? made;
    const answer = await signing(options, session).put("/identity/accounts/{account}/recovery", {
      path: { account },
      body: { address, code, device_key: toBase64Url(session.deviceKey) },
    });
    if (answer.ok) {
      const times = timesOf(answer.data);
      // Another tab may have deleted the key since. The hub waits for this one.
      await change(store, (kept) => [...without(account)(kept), entry(session, times)]);
      return { ok: true, times };
    }
    const { error } = answer;
    if (before.session === null && error instanceof ApiProblem && error.status < 500) {
      await change(store, (kept) =>
        kept.filter((one) => one.account !== account || one.times !== null),
      );
    }
    return answer;
  } finally {
    made.dispose();
    before.session?.dispose();
  }
}

/**
 * Asks the hub about one that this device began. `times` is `null` if none
 * runs. The key stays then: only the person gives it up, with `forgetWayBack`.
 */
export async function readWayBack(
  crypto: WhitespaceCrypto,
  options: WayBackOptions,
): Promise<{ readonly ok: true; readonly times: WayBackTimes | null } | Failed> {
  const { store, account } = options;
  const session = await withKept(store, (kept) => {
    const own = kept.find((one) => one.account === account);
    return own ? crypto.restoreSession(own.session, options.hubRootKey) : null;
  });
  if (session === null) return { ok: true, times: null };
  try {
    const hub = signing(options, session);
    const answer = await hub.get("/identity/accounts/{account}/recovery", { path: { account } });
    if (answer.ok) {
      const times = timesOf(answer.data);
      await change(store, (kept) =>
        kept.map((one) => (one.account === account ? { ...one, times } : one)),
      );
      return { ok: true, times };
    }
    const { error } = answer;
    if (!(error instanceof ApiProblem)) return answer;
    // The hub forgets the key with the attempt, and then knows no such signer.
    const over = error.is("recovery_over") || error.is("wrong_signer");
    return over ? { ok: true, times: null } : answer;
  } finally {
    session.dispose();
  }
}
