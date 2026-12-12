// Account creation from start to end: the flow of identity protocol
// sections 5 and 6 over the typed client.

import {
  type ApiClient,
  type ApiError,
  createApiClient,
  type FetchFunction,
} from "@whitespace/api-client";
import { fromHex } from "./bytes.ts";
import {
  type Clock,
  type RootKey,
  type Session,
  systemClock,
  type WhitespaceCrypto,
} from "./core.ts";

export interface CreateAccountOptions {
  /** The hub's base URL, as `createApiClient` takes it. */
  readonly baseUrl: string;
  /** The hub's encoded ML-DSA-87 root key, from a source the app trusts. */
  readonly hubRootKey: Uint8Array;
  /** The device clock. Defaults to `systemClock`. */
  readonly clock?: Clock;
  readonly fetch?: FetchFunction;
  /** Passed to `createApiClient`. Only for a hub on the same machine. */
  readonly allowCleartextSigning?: boolean;
}

export type CreateAccountResult =
  | {
      readonly ok: true;
      /** The new root key. Store it, or the account cannot add devices. */
      readonly rootKey: RootKey;
      /** The first device's session. */
      readonly session: Session;
      /** A client that signs with `session`. */
      readonly client: ApiClient;
    }
  | {
      readonly ok: false;
      /** Which request failed. The keys made so far are freed. */
      readonly step: "reservation" | "account";
      readonly error: ApiError;
    };

/**
 * Generates a root key, reserves an account for it, generates the first
 * device key, certifies it and creates the account. The device key signs
 * the creation request, so a hub that does not hold `hubRootKey` refuses it.
 */
export async function createAccount(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
): Promise<CreateAccountResult> {
  const clock = options.clock ?? systemClock;
  const transport = options.fetch === undefined ? {} : { fetch: options.fetch };
  const unsigned = createApiClient({ baseUrl: options.baseUrl, ...transport });

  const rootKey = crypto.generateRootKey();
  const reserved = await unsigned.post("/identity/reservations", {
    body: rootKey.reservationBody(),
  });
  if (!reserved.ok) {
    rootKey.dispose();
    return { ok: false, step: "reservation", error: reserved.error };
  }

  let session: Session | undefined;
  try {
    const account = fromHex(reserved.data.account);
    session = crypto.generateSession(account, options.hubRootKey);
    const certificate = rootKey.certifyDevice(account, session.deviceKey, clock());
    const body = session.createAccountBody(certificate, rootKey.verifyingKey, clock());
    const client = createApiClient({
      baseUrl: options.baseUrl,
      signer: session.signer(clock),
      allowCleartextSigning: options.allowCleartextSigning === true,
      ...transport,
    });
    const created = await client.post("/identity/accounts", { body });
    if (!created.ok) {
      rootKey.dispose();
      session.dispose();
      return { ok: false, step: "account", error: created.error };
    }
    return { ok: true, rootKey, session, client };
  } catch (error: unknown) {
    rootKey.dispose();
    session?.dispose();
    throw error;
  }
}
