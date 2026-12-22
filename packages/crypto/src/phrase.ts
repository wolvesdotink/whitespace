// Replacing the recovery phrase and blocking a device, on a signed-in
// device: identity protocol sections 6.5, 9.6 and 9.7.

import {
  type ApiClient,
  type ApiError,
  type components,
  createApiClient,
} from "@whitespace/api-client";
import {
  type AccountRecord,
  AccountRecordChangedError,
  AccountRecordDamagedError,
  type CreateAccountOptions,
  keyIdOf,
  type OpenRootKeyResult,
  openKeys,
  openRootKey,
  reencode,
  rewrite,
  type StoredReplacement,
  sameBytes,
  withRecord,
} from "./account.ts";
import { fromHex, toHex } from "./bytes.ts";
import {
  type Session,
  systemClock,
  type UnixSeconds,
  type ViewerState,
  type WhitespaceCrypto,
} from "./core.ts";
import { addCertificates, pinServedRootKey } from "./directory.ts";
import { CryptoError, type ErrorCode } from "./errors.ts";
import { loadViewerState, saveViewerState } from "./store.ts";

/** A device key of the account in the hub's list, which the hub does not sign. */
export type ListedDevice = components["schemas"]["ListedDevice"];

/** The account's root key was replaced, and not by a change of this device. */
type ReplacedElsewhere = { readonly ok: false; readonly step: "replaced_elsewhere" };

/** Why the phrase cannot be replaced now. Nothing was signed. */
export type NotReady =
  /** The store holds no `finalized` record. */
  | { readonly ok: false; readonly step: "not_signed_in" }
  /** The hub did not answer one of the reads. */
  | { readonly ok: false; readonly step: "read"; readonly error: ApiError }
  /** What the hub's directory answered does not verify. `code` is what failed. */
  | { readonly ok: false; readonly step: "unverified"; readonly code: ErrorCode }
  | ReplacedElsewhere
  /** This device signed in too recently. From `until` on it can. */
  | { readonly ok: false; readonly step: "too_new"; readonly until: number }
  /** The account has had as many root keys as it can. */
  | { readonly ok: false; readonly step: "too_many_changes" };

export type PreparationResult =
  /** Every device key that acts or acted since the last change, this device's too. */
  | { readonly ok: true; readonly devices: readonly ListedDevice[] }
  | NotReady
  /** The change this device sent earlier was recorded: the new phrase holds. */
  | { readonly ok: false; readonly step: "replaced_here" };

const maxChanges = 32;

/** The open account record of a signed-in device. */
interface Own {
  readonly info: AccountRecord;
  readonly rootPublic: Uint8Array;
  readonly session: Session;
  readonly replacement: StoredReplacement | null;
}

/** What the directory says of the account, verified from its pinned root key. */
interface Seen {
  readonly viewer: ViewerState;
  readonly current: Uint8Array;
  readonly changes: readonly string[];
  readonly answeredAt: UnixSeconds;
}

/**
 * Reads what a person needs to see before they replace the phrase: steps 1
 * and 4 of section 6.5. It signs and changes nothing, except that it takes
 * over a root key that the directory shows as the account's new one.
 */
export async function prepareReplacement(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
): Promise<PreparationResult> {
  return signedIn(crypto, options, async (own) => {
    const ready = await prepare(crypto, options, own);
    if (!ready.ok) return ready;
    ready.seen.viewer.dispose();
    return { ok: true, devices: ready.devices };
  });
}

export interface BlockDeviceOptions extends CreateAccountOptions {
  /** The account's phrase as the person typed it. */
  readonly phrase: string;
  /** The key id of the other device, 64 lowercase hex digits. */
  readonly device: string;
}

export type BlockDeviceResult =
  /** The device is signed out for good since `endedAt`. */
  | { readonly ok: true; readonly endedAt: number }
  /**
   * This device is new, so the other one is paused, and signed out for good
   * at `dueAt`. Only a replaced phrase lifts that.
   */
  | { readonly ok: true; readonly dueAt: number }
  | Exclude<OpenRootKeyResult, { readonly ok: true }>
  /** The hub did not take the revocation, or its answer was lost. Sending it again is safe. */
  | { readonly ok: false; readonly step: "revocation"; readonly error: ApiError };

/** Revokes another device of the account with the phrase (section 9.7). */
export async function blockDevice(
  crypto: WhitespaceCrypto,
  options: BlockDeviceOptions,
): Promise<BlockDeviceResult> {
  return signedIn(crypto, options, async ({ session }) => {
    const opened = await openRootKey(crypto, options.store, options.phrase);
    if (!opened.ok) return opened;
    const { rootKey } = opened;
    try {
      const now = (options.clock ?? systemClock)();
      const { body } = rootKey.revokeDevice(session.account, fromHex(options.device), now);
      const answer = await signing(options, session).post(
        "/identity/accounts/{account}/revocations",
        { path: { account: session.accountText }, body },
      );
      if (!answer.ok) return { ok: false, step: "revocation", error: answer.error };
      return "due_at" in answer.data
        ? { ok: true, dueAt: answer.data.due_at }
        : { ok: true, endedAt: answer.data.recorded_at };
    } finally {
      rootKey.dispose();
    }
  });
}

/** Runs `run` with the keys of the `finalized` record, and releases them. */
async function signedIn<T>(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  run: (own: Own) => Promise<T>,
): Promise<T | { readonly ok: false; readonly step: "not_signed_in" }> {
  const own = await withRecord<Own>(options.store, (parsed) => {
    if (parsed.info.state !== "finalized") return null;
    const { rootPublic, session } = openKeys(crypto, options.hubRootKey, parsed);
    if (session === null) throw new AccountRecordDamagedError();
    return { info: parsed.info, rootPublic, session, replacement: parsed.replacement };
  });
  if (own === null) return { ok: false, step: "not_signed_in" };
  try {
    return await run(own);
  } finally {
    own.session.dispose();
  }
}

function signing(options: CreateAccountOptions, session: Session): ApiClient {
  return createApiClient({
    baseUrl: options.baseUrl,
    signer: session.signer(options.clock ?? systemClock),
    allowCleartextSigning: options.allowCleartextSigning === true,
    ...(options.fetch !== undefined && { fetch: options.fetch }),
  });
}

/**
 * A client for the directory that goes past the browser's HTTP cache, which
 * can hold an answer from before the change for 12 hours.
 */
function directory(options: CreateAccountOptions): ApiClient {
  const send = options.fetch ?? ((input: string, init: RequestInit) => fetch(input, init));
  return createApiClient({
    baseUrl: options.baseUrl,
    fetch: (input, init) => send(input, { ...init, cache: "reload" }),
  });
}

/** Reads the root key statement and the changes, and follows them from the own pin. */
async function lookUp(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
): Promise<Seen | Extract<NotReady, { readonly step: "read" | "unverified" }>> {
  const hub = directory(options);
  const keys = await hub.get("/directory/hub-keys");
  if (!keys.ok) return { ok: false, step: "read", error: keys.error };
  const answer = await hub.get("/directory/accounts/{account}/root-key", {
    path: { account: own.info.account },
  });
  if (!answer.ok) return { ok: false, step: "read", error: answer.error };
  const viewer = await storedViewer(crypto, options);
  try {
    const { account } = own.session;
    if (viewer.pinnedRootKey(account) === null) viewer.pinOwnRootKey(account, own.rootPublic);
    addCertificates(viewer, keys.data.certificates);
    const answeredAt = pinServedRootKey(viewer, account, answer.data);
    const current = viewer.pinnedRootKey(account) ?? own.rootPublic;
    return { viewer, current, changes: answer.data.changes, answeredAt };
  } catch (error: unknown) {
    viewer.dispose();
    if (error instanceof CryptoError) return { ok: false, step: "unverified", code: error.code };
    throw error;
  }
}

/** The stored viewer state, or a new one if there is none that loads. */
async function storedViewer(
  crypto: WhitespaceCrypto,
  { store, hubRootKey, clock }: CreateAccountOptions,
): Promise<ViewerState> {
  try {
    const stored = await loadViewerState(crypto, store, hubRootKey, clock);
    if (stored !== null) return stored;
  } catch (error: unknown) {
    if (!(error instanceof CryptoError)) throw error;
  }
  return crypto.createViewerState(hubRootKey, clock);
}

/**
 * Step 7 of section 6.5 if the account has another root key than the record
 * knows: stores the new pin, then the new public half in the record, and
 * drops the stored change with the same write. A crash between the two
 * leaves the record as it was, so the next call does this again.
 */
async function follow(
  crypto: WhitespaceCrypto,
  { store }: CreateAccountOptions,
  own: Own,
  { viewer, current }: Seen,
): Promise<"replaced_here" | "replaced_elsewhere" | null> {
  if (sameBytes(current, own.rootPublic)) return null;
  await saveViewerState(store, viewer);
  const written = await rewrite(store, own.info, (parsed) => {
    if (parsed.info.state !== "finalized") return { done: null };
    // Another tab did it, and may have stored a change of the new key since.
    if (sameBytes(parsed.root, current)) return { done: parsed.info };
    return { write: reencode(parsed, { rootPublic: current, replacement: null }) };
  });
  if (written === null) throw new AccountRecordChangedError();
  return own.replacement?.root_key_id === keyIdOf(crypto, current)
    ? "replaced_here"
    : "replaced_elsewhere";
}

interface Ready {
  readonly ok: true;
  readonly seen: Seen;
  readonly devices: readonly ListedDevice[];
}

/** Step 1 of section 6.5. The caller disposes the viewer of the result. */
async function prepare(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
): Promise<Ready | Exclude<PreparationResult, { readonly ok: true }>> {
  const seen = await lookUp(crypto, options, own);
  if ("ok" in seen) return seen;
  let ready = false;
  try {
    const replaced = await follow(crypto, options, own, seen);
    if (replaced !== null) return { ok: false, step: replaced };
    if (seen.changes.length >= maxChanges) return { ok: false, step: "too_many_changes" };

    const hub = signing(options, own.session);
    const path = { account: own.info.account };
    const devices: ListedDevice[] = [];
    let cursor: string | null | undefined;
    do {
      const query = cursor === undefined || cursor === null ? {} : { cursor };
      const page = await hub.get("/identity/accounts/{account}/keys", { path, query });
      if (!page.ok) return { ok: false, step: "read", error: page.error };
      devices.push(...page.data.devices);
      cursor = page.data.next_cursor;
    } while (cursor !== undefined && cursor !== null);

    const until = devices.find((d) => d.key_id === toHex(own.session.deviceKeyId))?.new_until;
    if (until !== undefined && until !== null) return { ok: false, step: "too_new", until };
    ready = true;
    return { ok: true, seen, devices };
  } finally {
    if (!ready) seen.viewer.dispose();
  }
}
