// The device that is signed in, and the clients with which it asks the hub.

import { type ApiClient, createApiClient } from "@whitespace/api-client";
import {
  type AccountRecord,
  AccountRecordDamagedError,
  type CreateAccountOptions,
  openKeys,
  type StoredReplacement,
  withRecord,
} from "./account.ts";
import { type Session, systemClock, type ViewerState, type WhitespaceCrypto } from "./core.ts";
import { CryptoError } from "./errors.ts";
import { loadViewerState, saveViewerState } from "./store.ts";

/** The open account record of a signed-in device. */
export interface Own {
  readonly info: AccountRecord;
  readonly rootPublic: Uint8Array;
  readonly session: Session;
  readonly replacement: StoredReplacement | null;
  /** The signed list without the last opener that waits for the hub's answer. */
  readonly leaving: string | null;
}

/** Runs `run` with the keys of the `finalized` record, and releases them. */
export async function signedIn<T>(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  run: (own: Own) => Promise<T>,
): Promise<T | { readonly ok: false; readonly step: "not_signed_in" }> {
  const own = await withRecord<Own>(options.store, (parsed) => {
    if (parsed.info.state !== "finalized") return null;
    const { rootPublic, session } = openKeys(crypto, options.hubRootKey, parsed);
    if (session === null) throw new AccountRecordDamagedError();
    const { info, replacement, leaving } = parsed;
    return { info, rootPublic, session, replacement, leaving };
  });
  if (own === null) return { ok: false, step: "not_signed_in" };
  try {
    return await run(own);
  } finally {
    own.session.dispose();
  }
}

/** A client whose requests `session` signs. */
export function signing(options: CreateAccountOptions, session: Session): ApiClient {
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
export function directory(options: CreateAccountOptions): ApiClient {
  const send = options.fetch ?? ((input: string, init: RequestInit) => fetch(input, init));
  return createApiClient({
    baseUrl: options.baseUrl,
    fetch: (input, init) => send(input, { ...init, cache: "reload" }),
  });
}

/** Runs `read` on the stored viewer state and stores the state after it. */
export async function learn<T>(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  read: (viewer: ViewerState) => T,
): Promise<T> {
  const viewer = await storedViewer(crypto, options);
  try {
    const result = read(viewer);
    await saveViewerState(options.store, viewer);
    return result;
  } finally {
    viewer.dispose();
  }
}

/** The stored viewer state, or a new one if there is none that loads. */
export async function storedViewer(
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
