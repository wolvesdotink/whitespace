// Account creation from start to end: the flow of identity protocol
// sections 5 and 6 over the typed client, with a pending record that keeps
// the keys while the hub's answer is unknown.

import {
  type ApiClient,
  type ApiError,
  createApiClient,
  type FetchFunction,
} from "@whitespace/api-client";
import { fromHex } from "./bytes.ts";
import {
  type Clock,
  type NewAccountBody,
  type RootKey,
  type Session,
  systemClock,
  type WhitespaceCrypto,
} from "./core.ts";
import { put, type SecretStore, type StoreName, take } from "./store.ts";

export interface CreateAccountOptions {
  /** The hub's base URL, as `createApiClient` takes it. */
  readonly baseUrl: string;
  /** The hub's encoded ML-DSA-87 root key, from a source the app trusts. */
  readonly hubRootKey: Uint8Array;
  /**
   * Where the keys go. The pending account is stored here before the
   * creation request is sent, and the root key and the session once the hub
   * has created the account.
   */
  readonly store: SecretStore;
  /** The device clock. Defaults to `systemClock`. */
  readonly clock?: Clock;
  readonly fetch?: FetchFunction;
  /** Passed to `createApiClient`. Only for a hub on the same machine. */
  readonly allowCleartextSigning?: boolean;
}

/**
 * What the creation request came to, when it failed:
 *
 * - `not_created`: the hub refused it in a way that shows no account exists
 *   for these keys, or it was never sent. The pending record is deleted and
 *   the keys are dropped. Call `createAccount` again.
 * - `unknown`: the hub may have created the account. The pending record
 *   stays in the store with the keys. Call `resumeAccount` to send the same
 *   enrolment again.
 */
export type AccountOutcome = "not_created" | "unknown";

export type CreateAccountResult =
  | {
      readonly ok: true;
      /** The new root key. The store holds it under `root-key`. */
      readonly rootKey: RootKey;
      /** The first device's session. The store holds it under `session`. */
      readonly session: Session;
      /** A client that signs with `session`. */
      readonly client: ApiClient;
    }
  | {
      readonly ok: false;
      /** The reservation failed. No account exists and nothing was stored. */
      readonly step: "reservation";
      readonly error: ApiError;
    }
  | {
      readonly ok: false;
      readonly step: "account";
      readonly outcome: AccountOutcome;
      readonly error: ApiError;
    };

/** `createAccount` found keys in the store that it would overwrite. */
export class StoreOccupiedError extends Error {
  /** The names that already hold bytes. */
  readonly names: readonly StoreName[];

  constructor(names: readonly StoreName[]) {
    super(`the store already holds ${names.join(", ")}`);
    this.names = Object.freeze([...names]);
  }

  override get name(): string {
    return "StoreOccupiedError";
  }
}

/**
 * Generates a root key, reserves an account for it, generates the first
 * device key, certifies it and creates the account.
 *
 * Before it sends the creation request, it stores the root key, the session
 * and the enrolment body under `pending-account`. The request can reach the
 * hub and create the account even when no answer comes back, and those keys
 * are then the only way into it. So the record stays until the outcome is
 * known: on success the root key and the session move to `root-key` and
 * `session` and the record is deleted; on a refusal that shows no account
 * exists the record is deleted; on anything else it stays and
 * `resumeAccount` sends the same enrolment again with a new signature.
 *
 * It refuses to start, with a `StoreOccupiedError`, while the store holds a
 * pending account, a root key or a session.
 *
 * If it throws after storing the pending record, the record stays: call
 * `resumeAccount`.
 *
 * The device signs the creation request for the audience derived from
 * `hubRootKey`. A conforming hub with a different configured audience
 * rejects it.
 */
export async function createAccount(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
): Promise<CreateAccountResult> {
  await refuseOccupied(options.store);
  const clock = options.clock ?? systemClock;
  const transport = options.fetch === undefined ? {} : { fetch: options.fetch };
  const unsigned = createApiClient({ baseUrl: options.baseUrl, ...transport });

  const rootKey = crypto.generateRootKey();
  let session: Session | undefined;
  let handedOut = false;
  try {
    const reserved = await unsigned.post("/identity/reservations", {
      body: rootKey.reservationBody(),
    });
    if (!reserved.ok) return { ok: false, step: "reservation", error: reserved.error };

    const account = fromHex(reserved.data.account);
    session = crypto.generateSession(account, options.hubRootKey);
    const certificate = rootKey.certifyDevice(account, session.deviceKey, clock());
    const body = session.createAccountBody(certificate, rootKey.verifyingKey, clock());

    // Nothing irreversible has happened yet. From the next step on the hub
    // can create the account, so the keys are stored first.
    await put(options.store, "pending-account", encodePending(rootKey, session, body));

    const result = await submit(options, rootKey, session, body, true);
    handedOut = result.ok;
    return result;
  } finally {
    if (!handedOut) {
      rootKey.dispose();
      session?.dispose();
    }
  }
}

/**
 * Sends the enrolment of the pending account again, signed anew, and
 * finishes as `createAccount` does. The hub accepts the same certificate
 * again once the account exists (identity protocol section 10.8), so this
 * recovers an account whose creation answer was lost.
 *
 * Returns `null` if the store holds no pending account. Fails with
 * `wrong_hub` if the pending account was made for another hub; the record
 * then stays.
 *
 * Only a hub answer that shows no account exists for these keys
 * (`unknown_account`: no open reservation and no account with the id)
 * deletes the record here. Any other refusal could answer this copy while an
 * earlier copy created the account, so the record stays. Call
 * `discardPendingAccount` to give it up for good.
 */
export async function resumeAccount(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
): Promise<CreateAccountResult | null> {
  const pending = await take(options.store, "pending-account", (bytes) =>
    decodePending(crypto, bytes, options.hubRootKey),
  );
  if (pending === null) return null;
  let handedOut = false;
  try {
    const result = await submit(options, pending.rootKey, pending.session, pending.body, false);
    handedOut = result.ok;
    return result;
  } finally {
    if (!handedOut) {
      pending.rootKey.dispose();
      pending.session.dispose();
    }
  }
}

/** Whether the store holds a pending account for `resumeAccount`. */
export async function hasPendingAccount(store: SecretStore): Promise<boolean> {
  const bytes = await store.get("pending-account");
  bytes?.fill(0);
  return bytes !== null;
}

/**
 * Deletes the pending account and its keys. If the hub created the account,
 * nothing can reach it afterwards.
 */
export function discardPendingAccount(store: SecretStore): Promise<void> {
  return store.delete("pending-account");
}

async function refuseOccupied(store: SecretStore): Promise<void> {
  const names: StoreName[] = ["pending-account", "root-key", "session"];
  const taken: StoreName[] = [];
  for (const name of names) {
    const bytes = await store.get(name);
    if (bytes !== null) {
      bytes.fill(0);
      taken.push(name);
    }
  }
  if (taken.length > 0) throw new StoreOccupiedError(taken);
}

async function submit(
  options: CreateAccountOptions,
  rootKey: RootKey,
  session: Session,
  body: NewAccountBody,
  firstAttempt: boolean,
): Promise<CreateAccountResult> {
  const client = createApiClient({
    baseUrl: options.baseUrl,
    // The signer draws a new nonce and reads the clock for every request.
    signer: session.signer(options.clock ?? systemClock),
    allowCleartextSigning: options.allowCleartextSigning === true,
    ...(options.fetch === undefined ? {} : { fetch: options.fetch }),
  });
  const created = await client.post("/identity/accounts", { body });
  if (created.ok) {
    // If storing fails here, the pending record still holds the keys and
    // `resumeAccount` gets the hub's retry answer.
    await put(options.store, "root-key", rootKey.exportForDeviceStorage());
    await put(options.store, "session", session.exportForDeviceStorage());
    await options.store.delete("pending-account");
    return { ok: true, rootKey, session, client };
  }
  const outcome = outcomeOf(created.error, firstAttempt);
  if (outcome === "not_created") await options.store.delete("pending-account");
  return { ok: false, step: "account", outcome, error: created.error };
}

/**
 * Codes that can answer one copy of the enrolment while another copy of it
 * created the account: a copy that arrives late, or after a copy an attacker
 * delivered first (identity protocol section 10.8).
 */
const copyDependentCodes = ["expired", "not_yet_valid", "replayed", "account_exists", "key_in_use"];

/**
 * Whether a failed creation request shows that no account exists.
 *
 * `unknown_account` always does: the hub has no open reservation and no
 * account with the id. On the first attempt, a request that was never sent
 * does too, and so does any other refusal (a 4xx problem) that a copy of the
 * same request would also get, because a refused enrolment leaves nothing
 * behind. Everything else may follow a creation: no answer, an unusable
 * answer, a server error, a redirect, and the codes above.
 */
function outcomeOf(error: ApiError, firstAttempt: boolean): AccountOutcome {
  switch (error.kind) {
    case "request":
    case "signature":
      // Nothing was sent. On a resume an earlier copy may still have been.
      return firstAttempt ? "not_created" : "unknown";
    case "problem": {
      if (error.is("unknown_account")) return "not_created";
      const refused =
        error.status >= 400 &&
        error.status < 500 &&
        error.status !== 408 &&
        error.status !== 409 &&
        error.status !== 429 &&
        !copyDependentCodes.some((code) => error.is(code));
      return firstAttempt && refused ? "not_created" : "unknown";
    }
    default:
      return "unknown";
  }
}

// The pending record. Local storage, not a protocol structure:
//
// | Bytes | Field |
// |-------|-------|
// | 4 | magic, ASCII `wspa` |
// | 1 | version, 1 |
// | 4 + n | the root key's stored form |
// | 4 + n | the session's stored form |
// | 4 + n | the enrolment body, UTF-8 JSON |
//
// Lengths are big-endian `u32`. The stored forms carry their own checks.

const magic = [0x77, 0x73, 0x70, 0x61];

function encodePending(rootKey: RootKey, session: Session, body: NewAccountBody): Uint8Array {
  const root = rootKey.exportForDeviceStorage();
  const device = session.exportForDeviceStorage();
  const json = new TextEncoder().encode(JSON.stringify(body));
  try {
    const out = new Uint8Array(5 + 12 + root.length + device.length + json.length);
    const view = new DataView(out.buffer);
    out.set(magic, 0);
    out[4] = 1;
    let at = 5;
    for (const part of [root, device, json]) {
      view.setUint32(at, part.length);
      out.set(part, at + 4);
      at += 4 + part.length;
    }
    return out;
  } finally {
    root.fill(0);
    device.fill(0);
  }
}

interface Pending {
  readonly rootKey: RootKey;
  readonly session: Session;
  readonly body: NewAccountBody;
}

function decodePending(
  crypto: WhitespaceCrypto,
  bytes: Uint8Array,
  hubRootKey: Uint8Array,
): Pending {
  const corrupt = () => new TypeError("the pending account record is damaged");
  if (bytes.length < 17 || magic.some((b, i) => bytes[i] !== b) || bytes[4] !== 1) {
    throw corrupt();
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const parts: Uint8Array[] = [];
  let at = 5;
  for (let i = 0; i < 3; i++) {
    if (at + 4 > bytes.length) throw corrupt();
    const length = view.getUint32(at);
    if (at + 4 + length > bytes.length) throw corrupt();
    parts.push(bytes.subarray(at + 4, at + 4 + length));
    at += 4 + length;
  }
  const [root, device, json] = parts;
  if (at !== bytes.length || root === undefined || device === undefined || json === undefined) {
    throw corrupt();
  }
  const body = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(json)) as unknown;
  if (typeof body !== "object" || body === null) throw corrupt();
  const fields = body as { account?: unknown; certificate?: unknown };
  if (typeof fields.account !== "string" || typeof fields.certificate !== "string") {
    throw corrupt();
  }
  const rootKey = crypto.restoreRootKey(root);
  try {
    const session = crypto.restoreSession(device, hubRootKey);
    if (session.accountText !== (body as NewAccountBody).account) {
      session.dispose();
      throw corrupt();
    }
    return { rootKey, session, body: body as NewAccountBody };
  } catch (error: unknown) {
    rootKey.dispose();
    throw error;
  }
}
