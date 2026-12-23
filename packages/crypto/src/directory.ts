// What a reader learns from the hub's directory before it verifies what
// an answer holds: the hub key certificates served beside it and the root
// key of the account it is about.

import type { ApiClient, ApiError } from "@whitespace/api-client";
import { fromBase64, fromHex } from "./bytes.ts";
import type { ViewerState } from "./core.ts";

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
 * key changes served with it. Throws what `ViewerState.pinRootKey` throws.
 *
 * `changes` can be missing: a browser keeps an answer for up to 12 hours,
 * also one from before the hub served them.
 */
export function pinServedRootKey(
  viewer: ViewerState,
  account: Uint8Array,
  answer: { readonly statement: string; readonly changes?: readonly string[] },
): void {
  const changes = (answer.changes ?? []).map(fromBase64);
  viewer.pinRootKey(account, fromBase64(answer.statement), changes);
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
