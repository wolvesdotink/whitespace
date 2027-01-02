// What a reader learns from the hub's directory before it verifies what
// an answer holds: the hub key certificates served beside it and the root
// key of the account it is about.

import {
  type ApiClient,
  type ApiError,
  ApiProblem,
  ApiResponseError,
  accountLists,
} from "@whitespace/api-client";
import { Halt, need } from "./answers.ts";
import { fromBase64, fromHex, toHex } from "./bytes.ts";
import type { Recovery, UnixSeconds, ViewerState, WhitespaceCrypto } from "./core.ts";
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

/** The hub's answer to `GET /directory/accounts/{account}/root-key`. */
export interface ServedRootKey {
  readonly statement: string;
  readonly changes?: readonly string[];
}

/** What `read` takes out of an answer of the hub. One of another shape is `malformed`. */
export function shaped<T>(read: () => T): T {
  try {
    return read();
  } catch (error: unknown) {
    throw error instanceof CryptoError ? error : new CryptoError("malformed");
  }
}

/** The bytes of `answer`. Text that is no base64 fails with `malformed`. */
export const decoded = (answer: ServedRootKey) =>
  shaped(() => ({
    statement: fromBase64(answer.statement),
    changes: (answer.changes ?? []).map((change) => fromBase64(change)),
  }));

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
  answer: ServedRootKey,
): UnixSeconds {
  const { statement, changes } = decoded(answer);
  try {
    return viewer.pinRootKey(account, statement, changes);
  } catch (error: unknown) {
    const replaced = error instanceof CryptoError && error.code === "root_key_replaced";
    throw replaced ? new CryptoError("root_key_changed") : error;
  }
}

/**
 * The way back by mail in the hub's answer about a person, for which
 * `pinServedRootKey` fails with `root_key_recovered`, or `null` if nobody has
 * to be told. Pins nothing: `viewer.takeRecovery` does, once the person was
 * told (directory protocol section 8.8).
 */
export function servedRecovery(
  viewer: ViewerState,
  account: Uint8Array,
  answer: ServedRootKey,
): Recovery | null {
  const { statement, changes } = decoded(answer);
  return viewer.recovery(account, statement, changes);
}

/**
 * As `pinServedRootKey`, and takes a person's way back by mail, but for an
 * account that `viewer` keeps. For reads whose result says so: `cameBackAt` of
 * what `viewer` verifies (directory protocol section 8.8).
 */
function pinToRead(viewer: ViewerState, account: Uint8Array, answer: ServedRootKey): void {
  try {
    pinServedRootKey(viewer, account, answer);
  } catch (error: unknown) {
    const cameBack = error instanceof CryptoError && error.code === "root_key_recovered";
    const recovery = cameBack && !viewer.keeps(account) && servedRecovery(viewer, account, answer);
    if (!recovery) throw error;
    try {
      viewer.takeRecovery(recovery);
    } finally {
      recovery.dispose();
    }
  }
}

/**
 * Whether the way back by mail is what ended the device key `keyId` (hex) of
 * `account`, by `standing`, the hub's signed answer about that key. The answer
 * holds, byte for byte, whatever ended the key first: a block or a sign-out
 * from before the way back is there in its place (identity protocol, section
 * 23.4). Throws a `CryptoError` for an answer that does not verify.
 *
 * `viewer` knows nothing of the account. It takes the root key from `served`,
 * of which the caller checked that it follows the pin of this device.
 */
export function endedByWayBack(
  crypto: WhitespaceCrypto,
  viewer: ViewerState,
  account: Uint8Array,
  keyId: string,
  served: ServedRootKey,
  standing: Uint8Array,
): boolean {
  pinToRead(viewer, account, served);
  const verified = viewer.keyStandings(account, [standing], "asked");
  if (!deviceKeys(crypto, verified).has(keyId)) return false;
  // Whatever else the account signed in the answer is older, so none of it holds the recovery.
  const answer = toHex(standing);
  return viewer
    .rootKeyChanges(account)
    .some((change) => change[5] === RECOVERY_TYPE && answer.includes(toHex(change)));
}

/** A root key that took the place of a lost one, and what the replacement says about when. */
export interface Replacement {
  readonly rootKey: Uint8Array;
  /** Whoever made the replacement chose it. */
  readonly replacedAt: UnixSeconds;
}

/**
 * Pins the root key of an organisation in `viewer`, which has none of it, from
 * the hub's answer (directory protocol section 8.7). `kept` is the root key
 * that this device kept of it, or `null` at first contact, where it can only
 * believe the hub. Returns a replacement for which somebody has to be asked, or
 * `null`. `agreed` says whether they said yes to that root key already.
 * `viewer` has to be one that nothing else reads with: it pins a replacement
 * before anybody agreed, to verify it and to read its time.
 */
export function pinOrganisation(
  viewer: ViewerState,
  organisation: Uint8Array,
  answer: ServedRootKey,
  kept: Uint8Array | null,
  agreed: (rootKey: Uint8Array) => boolean,
): Replacement | null {
  // Such as the own account, if the hub calls it an organisation.
  if (viewer.rootKeyPin(organisation) !== null) throw new CryptoError("invalid_input");
  const { statement, changes } = decoded(answer);
  if (kept !== null) viewer.pinOwnRootKey(organisation, kept);
  try {
    viewer.pinRootKey(organisation, statement, changes);
    return null;
  } catch (error: unknown) {
    const code = error instanceof CryptoError ? error.code : null;
    // An organisation has its website for this, and no way back by mail.
    if (code === "root_key_recovered") throw new CryptoError("root_key_changed");
    if (code !== "root_key_replaced") throw error;
  }
  const rootKey = viewer.statedRootKey(organisation, statement);
  viewer.pinReplacedRootKey(organisation, statement, changes, rootKey);
  const replacedAt = viewer.lostKeyReplacedAt(organisation);
  if (replacedAt === null) throw new CryptoError("unexpected");
  return kept === null || agreed(rootKey) ? null : { rootKey, replacedAt };
}

/**
 * Pins the root key `agreed` of an organisation in `viewer`, which can have an
 * older one and the certificate of the hub key that signed `answer`.
 */
export function pinAgreed(
  viewer: ViewerState,
  organisation: Uint8Array,
  answer: ServedRootKey,
  agreed: Uint8Array,
): void {
  const { statement, changes } = decoded(answer);
  viewer.pinReplacedRootKey(organisation, statement, changes, agreed);
}

/**
 * Pins the root key that the directory shows for `organisation` (hex) in
 * `viewer`, also one that took the place of a lost one, which `pinAccounts`
 * refuses (directory protocol section 8.7). Only for first contact with an
 * account that the hub names as an organisation: one that `viewer` has pinned
 * stays as it is, and the caller checks that this device keeps no root key of
 * it. What fails pins nothing.
 */
export async function pinFirstContact(
  client: ApiClient,
  viewer: ViewerState,
  organisation: string,
): Promise<void> {
  const path = { account: organisation };
  const answer = await client.get("/directory/accounts/{account}/root-key", { path });
  const id = fromHex(organisation);
  if (!answer.ok || viewer.rootKeyPin(id) !== null) return;
  try {
    const { statement } = decoded(answer.data);
    pinAgreed(viewer, id, answer.data, viewer.statedRootKey(id, statement));
  } catch {
    // Pins nothing.
  }
}

/**
 * How often `pinAccounts` asks again for the keys the hub was too busy for, and
 * the milliseconds before each time: the `Retry-After` of the hub's `busy`.
 */
const BUSY_RETRIES = 2;
const BUSY_PAUSE = 1000;

/** Resolves after `ms` milliseconds, or as soon as `signal` aborts. */
export function pause(ms: number, signal: AbortSignal | undefined): Promise<void> {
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

function isAbort(error: ApiError): boolean {
  return error.kind === "network" && error.aborted;
}

/** The refusal of `GET /directory/accounts/{account}/root-key` for an account that does not exist. */
function unknownAccount(): ApiProblem {
  const none = { title: null, detail: null, instance: null, pointer: null };
  const members = { ...none, type: "about:blank", block: null, objects: null };
  return new ApiProblem(404, { ...members, code: "unknown_account" }, {}, new Headers());
}

/**
 * What the hub serves about the root keys of `accounts` (hex), which one
 * request can name, by account. One account goes by its own route, whose
 * answer an HTTP cache has for every page with that account.
 */
async function readServed(
  client: ApiClient,
  accounts: readonly string[],
  request: { readonly cache?: "reload"; readonly signal?: AbortSignal },
): Promise<ReadonlyMap<string, ServedRootKey> | ApiError> {
  const [account, ...others] = accounts;
  if (account !== undefined && others.length === 0) {
    const route = "/directory/accounts/{account}/root-key";
    const answer = await client.get(route, { path: { account }, ...request });
    return answer.ok ? new Map([[account, answer.data]]) : answer.error;
  }
  const query = { account: [...accounts] };
  const answer = await client.get("/directory/root-keys", { query, ...request });
  if (!answer.ok) return answer.error;
  const listed = answer.data?.root_keys;
  if (!Array.isArray(listed)) {
    return new ApiResponseError(answer.status, "invalid_json", answer.headers);
  }
  // An entry of another shape names nobody.
  return new Map(listed.map((entry) => [entry?.account, entry]));
}

/**
 * Pins the root keys of `accounts` (hex) in `viewer` from the hub's signed
 * statements: one request for as many as a list can name, and one list after
 * the other, so that one reader leaves places of the hub's directory for
 * others. One that does not verify pins nothing, and a way back by mail pins
 * the new root key (`pinToRead`). Asks again, `retries` times, for the lists
 * the hub answers `busy`, all after one pause, so a busy hub holds a page up
 * for no more than that many pauses however many accounts it names. Pins
 * nothing before `certified`, which adds the certificates of the hub's keys.
 * Asks for nothing more after an abort. Answers why statements could not be
 * read: for an account that a list leaves out what its own route says of one
 * that does not exist.
 */
async function readRootKeys(
  client: ApiClient,
  viewer: ViewerState,
  accounts: readonly string[],
  signal: AbortSignal | undefined,
  retries: number,
  cache?: "reload",
  certified?: Promise<void>,
): Promise<ApiError[]> {
  const errors: ApiError[] = [];
  const request = { ...(cache && { cache }), ...(signal && { signal }) };
  // Sorted, so that the same accounts have the same address in an HTTP cache.
  let left = accountLists([...new Set(accounts)].sort());
  for (let again = retries; left.length > 0; again--) {
    const busy: string[][] = [];
    for (const list of left) {
      const served = await readServed(client, list, request);
      await certified;
      if ("kind" in served) {
        if (isAbort(served)) return [served];
        const isBusy = served instanceof ApiProblem && served.is("busy");
        if (again > 0 && isBusy) busy.push(list);
        else errors.push(served);
        continue;
      }
      for (const account of list) {
        const answer = served.get(account);
        if (answer === undefined) {
          errors.push(unknownAccount());
          continue;
        }
        try {
          pinToRead(viewer, fromHex(account), answer);
        } catch {
          // Pins nothing.
        }
      }
    }
    if (busy.length > 0) await pause(BUSY_PAUSE, signal);
    left = busy;
  }
  return errors;
}

/**
 * Pins the root key of each of `accounts` (hex) that `viewer` has not pinned
 * (`readRootKeys`). What an account without a pin signed then fails on its
 * own. Answers why statements could not be read: an abort of `signal` if
 * there was one, else the first failure, else that an account does not exist,
 * or `null`.
 *
 * It also pins the root key of a person who came back by mail, which counts only
 * for a caller of `viewer` that says it shows `cameBackAt`.
 */
export async function pinAccounts(
  client: ApiClient,
  viewer: ViewerState,
  accounts: Iterable<string>,
  signal: AbortSignal | undefined,
): Promise<ApiError | null> {
  const missing = [...accounts].filter((id) => viewer.rootKeyPin(fromHex(id)) === null);
  const errors = await readRootKeys(client, viewer, missing, signal, BUSY_RETRIES);
  const isMissing = (error: ApiError) => error instanceof ApiProblem && error.status === 404;
  return errors.find((error) => !isMissing(error)) ?? errors[0] ?? null;
}

/**
 * The date of the way back by mail of `account` (hex), while its page has to
 * say so, or `null`. Reads the root key also where `viewer` has one, which can
 * be older. `null` too if the hub does not answer: then nothing that the
 * account signed verifies either.
 */
export async function readCameBack(
  client: ApiClient,
  viewer: ViewerState,
  account: string,
): Promise<UnixSeconds | null> {
  const certified = client.get("/directory/hub-keys").then((keys) => {
    if (keys.ok) addCertificates(viewer, keys.data.certificates);
  });
  await readRootKeys(client, viewer, [account], undefined, BUSY_RETRIES, undefined, certified);
  return viewer.cameBackAt(fromHex(account));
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
      .flatMap((id) => [viewer.rootKeyPin(id) ?? new Uint8Array(), ...viewer.rootKeyChanges(id)])
      .map(toHex)
      .join();
  const before = pins();
  // Once: what failed for want of a pin has waited for a busy hub already.
  await readRootKeys(client, viewer, accounts, signal, 0, "reload");
  return pins() === before ? first : check(() => {});
}

/** The structure type of a root key recovery (identity protocol section 23). */
const RECOVERY_TYPE = 29;

/** How an account came to its root key, for a conversation. */
export interface RootKeyPast {
  /** The id of the last root key change, or `null` for an account without one. */
  readonly last: string | null;
  /**
   * When the person came back by mail, if they did so after the change that the
   * caller `agreed` to. Also if a post took the new root key before, and however
   * long ago it was.
   */
  readonly cameBackAt: UnixSeconds | null;
}

/**
 * What became of the root key of `account` (hex) since the change with the id
 * `agreed`, or since its first one for `null`. A later change that the root key
 * signed itself, such as for new words, is none that a person has to hear of.
 *
 * It goes by the place in the chain and not by the times in it: whoever comes
 * back writes the time, and could choose one that lies before what was agreed.
 * An `agreed` that the chain does not have counts as none.
 */
export function rootKeyPast(
  crypto: WhitespaceCrypto,
  viewer: ViewerState,
  account: string,
  agreed: string | null,
): RootKeyPast {
  const id = fromHex(account);
  const changes = viewer.rootKeyChanges(id);
  const ids = changes.map((change) => crypto.contentIdText(change));
  const since = changes.slice(agreed === null ? 0 : ids.indexOf(agreed) + 1);
  // The viewer state verified each of them.
  const cameBack = since.some((change) => change[5] === RECOVERY_TYPE);
  return {
    last: ids.at(-1) ?? null,
    cameBackAt: cameBack ? viewer.recoveredAt(id) : null,
  };
}

/**
 * The keys that act or acted for `account` (hex) by the directory's answers,
 * verified, for `Messenger.learn` and `deviceKeys`. Throws a `Halt` if the
 * hub did not answer.
 *
 * Fails with `root_key_recovered` for a person who came back by mail. Only a
 * conversation says `cameBack`: before it brings in a device of these, it has
 * to ask `rootKeyPast` (directory protocol section 8.8).
 */
export async function accountStandings(
  client: ApiClient,
  viewer: ViewerState,
  account: string,
  cameBack?: "asked",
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
      verified = viewer.keyStandings(fromHex(account), standings.map(fromBase64), cameBack);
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
