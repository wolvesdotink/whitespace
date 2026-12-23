// What a reader learns from the hub's directory before it verifies what
// an answer holds: the hub key certificates served beside it and the root
// key of the account it is about.

import type { ApiClient, ApiError } from "@whitespace/api-client";
import { fromBase64, fromHex, toHex } from "./bytes.ts";
import type { UnixSeconds, ViewerState } from "./core.ts";
import { CryptoError } from "./errors.ts";

/**
 * Adds the hub key certificates `certificates` to `viewer`. One that does
 * not verify adds nothing, and what it would have covered then fails on
 * its own.
 */
export function addCertificates(viewer: ViewerState, certificates: readonly string[]): void {
  for (const certificate of certificates) {
    try {
      viewer.addHubKeyCertificate(fromBase64(certificate));
    } catch {
      // Adds nothing.
    }
  }
}

/** The bytes of the `standings` that decode. One that does not stands for no key. */
export function readableStandings(standings: readonly string[]): Uint8Array[] {
  return standings.flatMap((standing) => {
    try {
      return [fromBase64(standing)];
    } catch {
      return [];
    }
  });
}

/**
 * Pins the root key of `account` in `viewer` from the hub's answer to
 * `GET /directory/accounts/{account}/root-key`: the statement and the root
 * key changes served with it. Returns and throws what
 * `ViewerState.pinRootKey` does.
 *
 * `changes` can be missing: a browser keeps an answer for up to 12 hours,
 * also one from before the hub served them.
 */
export function pinServedRootKey(
  viewer: ViewerState,
  account: Uint8Array,
  answer: { readonly statement: string; readonly changes?: readonly string[] },
): UnixSeconds {
  const decode = (text: string) => {
    try {
      return fromBase64(text);
    } catch {
      throw new CryptoError("malformed");
    }
  };
  const changes = (answer.changes ?? []).map(decode);
  return viewer.pinRootKey(account, decode(answer.statement), changes);
}

/**
 * Pins the root key of `account` (hex) in `viewer` from the hub's signed
 * statement (`GET /directory/accounts/{account}/root-key`), unless it is
 * pinned. A statement that does not verify pins nothing, and what the
 * account signed then fails on its own. Answers why the statement could
 * not be read, or `null`.
 */
export async function pinAccount(
  client: ApiClient,
  viewer: ViewerState,
  account: string,
  signal: AbortSignal | undefined,
): Promise<ApiError | null> {
  const id = fromHex(account);
  if (viewer.pinnedRootKey(id) !== null) return null;
  const statement = await client.get("/directory/accounts/{account}/root-key", {
    path: { account },
    ...(signal !== undefined && { signal }),
  });
  if (!statement.ok) return statement.error;
  try {
    pinServedRootKey(viewer, id, statement.data);
  } catch {
    // Pins nothing.
  }
  return null;
}

/**
 * Runs `check`, which verifies what an answer holds with `viewer` and calls
 * `failed` with the account (hex) of each entry that fails and why. If one
 * fails with `wrong_signer`, its account may have a new root key: this reads
 * the account's root key statement and changes again, past the HTTP cache,
 * and runs `check` once more if a pin moved (directory protocol section 8.6).
 */
export async function checkWithPins<T>(
  client: ApiClient,
  viewer: ViewerState,
  signal: AbortSignal | undefined,
  check: (failed: (account: string, error: unknown) => void) => T,
): Promise<T> {
  const stale = new Set<string>();
  const first = check((account, error) => {
    if (error instanceof CryptoError && error.code === "wrong_signer") stale.add(account);
  });
  const moved = await Promise.all(
    [...stale].map(async (account) => {
      const id = fromHex(account);
      const pin = () =>
        [viewer.pinnedRootKey(id) ?? new Uint8Array(), ...viewer.rootKeyChanges(id)]
          .map(toHex)
          .join();
      const before = pin();
      const answer = await client.get("/directory/accounts/{account}/root-key", {
        path: { account },
        cache: "reload",
        ...(signal !== undefined && { signal }),
      });
      if (!answer.ok) return false;
      try {
        pinServedRootKey(viewer, id, answer.data);
      } catch {
        // The pin stays as it is.
      }
      return pin() !== before;
    }),
  );
  return moved.includes(true) ? check(() => {}) : first;
}
