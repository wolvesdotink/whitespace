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
import { type Session, systemClock, type WhitespaceCrypto } from "./core.ts";

/** The open account record of a signed-in device. */
export interface Own {
  readonly info: AccountRecord;
  readonly rootPublic: Uint8Array;
  readonly session: Session;
  readonly replacement: StoredReplacement | null;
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
    return { info: parsed.info, rootPublic, session, replacement: parsed.replacement };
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
