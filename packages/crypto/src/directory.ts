// What a reader learns from the hub's directory before it verifies what
// an answer holds: the hub key certificates served beside it and the root
// key of the account it is about.

import { type ApiClient, type ApiError, ApiProblem } from "@whitespace/api-client";
import { Halt, need } from "./answers.ts";
import { fromBase64, fromHex, toHex } from "./bytes.ts";
import type { UnixSeconds, ViewerState, WhitespaceCrypto } from "./core.ts";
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
 * `ViewerState.pinRootKey` does, with one exception. Only an organisation can
 * replace a root key it lost, and this takes every account for a person's: a
 * replacement counts as a changed root key (directory protocol section 8.7),
 * so nobody is asked to agree to it.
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
  try {
    return viewer.pinRootKey(account, decode(answer.statement), changes);
  } catch (error: unknown) {
    const replaced = error instanceof CryptoError && error.code === "root_key_replaced";
    throw replaced ? new CryptoError("root_key_changed") : error;
  }
}

/**
 * How many root keys one read asks for at a time: fewer than the hub looks
 * up at once (`ROUTE_LOOKUPS` in crates/modules/directory), so that one
 * reader leaves a place for others.
 */
const KEYS_AT_ONCE = 3;
/**
 * How often `pinAccounts` asks again for the keys the hub was too busy for, and
 * the milliseconds before each time: the `Retry-After` of the hub's `busy`.
 */
const BUSY_RETRIES = 2;
const BUSY_PAUSE = 1000;

/** Resolves after `ms` milliseconds, or as soon as `signal` aborts. */
function pause(ms: number, signal: AbortSignal | undefined): Promise<void> {
  return new Promise((resolve) => {
    const done = () => {
      clearTimeout(timer);
      signal?.removeEventListener("abort", done);
      resolve();
    };
    const timer = setTimeout(done, ms);
    signal?.addEventListener("abort", done);
    if (signal?.aborted) done();
  });
}

/**
 * Pins the root keys of `accounts` (hex) in `viewer` from the hub's signed
 * statements (`GET /directory/accounts/{account}/root-key`), `KEYS_AT_ONCE`
 * at a time. One that does not verify pins nothing. Asks again, `retries`
 * times, for those the hub answers `busy`, all after one pause, so a busy hub
 * holds a page up for no more than that many pauses however many accounts it
 * names. Answers why statements could not be read.
 */
async function readRootKeys(
  client: ApiClient,
  viewer: ViewerState,
  accounts: readonly string[],
  signal: AbortSignal | undefined,
  retries: number,
  cache?: "reload",
): Promise<ApiError[]> {
  const errors: ApiError[] = [];
  const request = { ...(cache && { cache }), ...(signal && { signal }) };
  let left = accounts;
  for (let again = retries; left.length > 0; again--) {
    const queue = left.values();
    const busy: string[] = [];
    const work = async () => {
      for (const account of queue) {
        const answer = await client.get("/directory/accounts/{account}/root-key", {
          path: { account },
          ...request,
        });
        if (answer.ok) {
          try {
            pinServedRootKey(viewer, fromHex(account), answer.data);
          } catch {
            // Pins nothing.
          }
        } else if (again > 0 && answer.error instanceof ApiProblem && answer.error.is("busy")) {
          busy.push(account);
        } else errors.push(answer.error);
      }
    };
    await Promise.all(Array.from({ length: KEYS_AT_ONCE }, work));
    if (busy.length > 0) await pause(BUSY_PAUSE, signal);
    left = busy;
  }
  return errors;
}

/**
 * Pins the root key of each of `accounts` (hex) that `viewer` has not pinned
 * (`readRootKeys`). What an account without a pin signed then fails on its
 * own. Answers why statements could not be read: an abort of `signal` if
 * there was one, else the first reason, or `null`.
 */
export async function pinAccounts(
  client: ApiClient,
  viewer: ViewerState,
  accounts: Iterable<string>,
  signal: AbortSignal | undefined,
): Promise<ApiError | null> {
  const missing = [...accounts].filter((id) => viewer.pinnedRootKey(fromHex(id)) === null);
  const errors = await readRootKeys(client, viewer, missing, signal, BUSY_RETRIES);
  return errors.find((error) => error.kind === "network" && error.aborted) ?? errors[0] ?? null;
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
  const accounts = [...stale];
  const pins = () =>
    accounts
      .map(fromHex)
      .flatMap((id) => [viewer.pinnedRootKey(id) ?? new Uint8Array(), ...viewer.rootKeyChanges(id)])
      .map(toHex)
      .join();
  const before = pins();
  // Once: what failed for want of a pin has waited for a busy hub already.
  await readRootKeys(client, viewer, accounts, signal, 0, "reload");
  return pins() === before ? first : check(() => {});
}

/**
 * The keys that act or acted for `account` (hex) by the directory's answers,
 * verified, for `Messenger.learn` and `deviceKeys`. Throws a `Halt` if the
 * hub did not answer.
 */
export async function accountStandings(
  client: ApiClient,
  viewer: ViewerState,
  account: string,
): Promise<string> {
  addCertificates(viewer, need(await client.get("/directory/hub-keys")).certificates);
  const read = { path: { account }, cache: "reload" } as const;
  const answer = await client.get("/directory/accounts/{account}/key-standings", read);
  const standings = need(answer, "unknown_account")?.answers ?? [];
  if (standings.length > 0) {
    const error = await pinAccounts(client, viewer, [account], undefined);
    if (error !== null) throw new Halt(error);
  }
  let verified = "";
  const failure = await checkWithPins(client, viewer, undefined, (failed) => {
    try {
      verified = viewer.keyStandings(fromHex(account), standings.map(fromBase64));
      return null;
    } catch (error) {
      failed(account, error);
      return error;
    }
  });
  if (failure !== null) throw failure;
  return verified;
}

/** A key that acts or acted for an account. */
export interface DeviceKey {
  readonly key: Uint8Array;
  readonly active: boolean;
}

/** The keys in `standings` by their ids, also those that are revoked. */
export function deviceKeys(crypto: WhitespaceCrypto, standings: string): Map<string, DeviceKey> {
  const listed: (readonly [key: string, revokedAt: number | null])[] = JSON.parse(standings);
  return new Map(
    listed.map(([text, revokedAt]) => {
      const key = fromBase64(text);
      return [keyHash(crypto, key), { key, active: revokedAt === null }];
    }),
  );
}

/** The id of a key: its hash without the tag that a content id has in front. */
export const keyHash = (crypto: WhitespaceCrypto, key: Uint8Array): string =>
  crypto.contentIdText(key).slice(2);
