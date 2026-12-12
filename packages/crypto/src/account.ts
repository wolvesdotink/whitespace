// Account creation from start to end: the flow of identity protocol
// sections 5 and 6 over the typed client, with one account record that
// keeps the keys from before the creation request is sent.

import {
  type ApiClient,
  type ApiError,
  createApiClient,
  type FetchFunction,
} from "@whitespace/api-client";
import { fromHex, toHex } from "./bytes.ts";
import {
  type Clock,
  type NewAccountBody,
  type RootKey,
  type Session,
  systemClock,
  type WhitespaceCrypto,
} from "./core.ts";
import { CryptoError } from "./errors.ts";
import type { SecretStore } from "./store.ts";

export interface CreateAccountOptions {
  /** The hub's base URL, as `createApiClient` takes it. */
  readonly baseUrl: string;
  /** The hub's encoded ML-DSA-87 root key, from a source the app trusts. */
  readonly hubRootKey: Uint8Array;
  /**
   * Where the account record goes, under the name `account`. It is stored
   * before the creation request is sent.
   */
  readonly store: SecretStore;
  /** The device clock. Defaults to `systemClock`. */
  readonly clock?: Clock;
  readonly fetch?: FetchFunction;
  /** Passed to `createApiClient`. Only for a hub on the same machine. */
  readonly allowCleartextSigning?: boolean;
}

/**
 * Where the account record stands:
 *
 * - `pending`: the creation request may have been sent, and no matching
 *   acknowledgement has come back.
 * - `acknowledged`: the hub answered with an acknowledgement that names
 *   this account and both of its keys. The answer is unsigned (identity
 *   protocol section 18), so the record keeps the enrolment body and
 *   `resumeAccount` can still send it.
 * - `finalized`: the app called `finalizeAccount`. The enrolment body is
 *   gone, and `loadRootKey` and `loadSession` return the keys.
 */
export type AccountState = "pending" | "acknowledged" | "finalized";

/**
 * One version of the account record, without its keys. The account helpers
 * that change the record take this, and change it only while the stored
 * record still has the same `id` and `revision`, so a call cannot act on a
 * record it did not read.
 */
export interface AccountRecord {
  /** Random, fixed when the record is made. 32 lowercase hex digits. */
  readonly id: string;
  /** Starts at 0 and grows by one with every change of the record. */
  readonly revision: number;
  readonly state: AccountState;
  /** The account id, 32 lowercase hex digits. */
  readonly account: string;
}

/** Why an answer to the creation request was not taken as an acknowledgement. */
export type AcknowledgementReason =
  /** The body is not an `AccountCreated` object. */
  | "invalid_shape"
  /** It names another account. */
  | "wrong_account"
  /** It names another root key. */
  | "wrong_root_key"
  /** It names another device key. */
  | "wrong_device_key";

/**
 * The hub answered the creation request with a success status, but the body
 * is not an acknowledgement of this account and these keys. The record
 * stays `pending`.
 */
export class AcknowledgementError extends Error {
  readonly kind = "acknowledgement";
  readonly status: number;
  readonly reason: AcknowledgementReason;

  constructor(status: number, reason: AcknowledgementReason) {
    super(`The hub's answer does not acknowledge this account: ${reason}.`);
    this.status = status;
    this.reason = reason;
  }

  override get name(): string {
    return "AcknowledgementError";
  }
}

export type CreateAccountResult =
  | {
      readonly ok: true;
      /** The record, now `acknowledged` or already `finalized`. */
      readonly record: AccountRecord;
      /** The root key. The record holds it. */
      readonly rootKey: RootKey;
      /** The first device's session. The record holds it. */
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
      /**
       * `createAccount` could not build or sign the creation request, so
       * this call sent none. The record stays with the keys. A
       * `resumeAccount` that read the record in the meantime may have sent
       * its own copy. If none did, no account exists for this record: the
       * app can call `resumeAccount` to try again, or
       * `discardPendingAccount`.
       */
      readonly outcome: "not_sent";
      readonly record: AccountRecord;
      readonly error: ApiError;
    }
  | {
      readonly ok: false;
      readonly step: "account";
      /**
       * The hub may have created the account. The record stays with the
       * keys. `error` says what the hub answered, if it answered: the app
       * can call `resumeAccount` to send the enrolment again, or ask the
       * person and call `discardPendingAccount`.
       */
      readonly outcome: "unknown";
      readonly record: AccountRecord;
      readonly error: ApiError | AcknowledgementError;
    };

/** `createAccount` found an account record in the store, or lost the claim to another call. */
export class StoreOccupiedError extends Error {
  constructor() {
    super("the store already holds an account record");
  }

  override get name(): string {
    return "StoreOccupiedError";
  }
}

/**
 * The account record changed while `createAccount` or `resumeAccount` was
 * waiting for the hub: it was discarded, or another record took its place.
 * The call did not write to the store.
 */
export class AccountRecordChangedError extends Error {
  constructor() {
    super("the account record changed during the call");
  }

  override get name(): string {
    return "AccountRecordChangedError";
  }
}

/** The bytes under `account` are not an account record. */
export class AccountRecordDamagedError extends Error {
  constructor() {
    super("the account record is damaged");
  }

  override get name(): string {
    return "AccountRecordDamagedError";
  }
}

/**
 * Generates a root key, reserves an account for it, generates the first
 * device key, certifies it and creates the account.
 *
 * Before it sends the creation request, it creates the account record in
 * the `pending` state with the root key, the session and the enrolment
 * body, using `replace` so that it never overwrites another record. The
 * request can reach the hub and create the account even when no answer
 * comes back, and those keys are then the only way into it. So once the
 * record exists, only `discardPendingAccount` removes it:
 *
 * - An acknowledgement that names this account and both keys moves the
 *   record to `acknowledged` and returns `ok: true`. The record keeps the
 *   enrolment body until the app calls `finalizeAccount`.
 * - If the client could not build or sign the request, this call sent
 *   none: the outcome is `not_sent`. The record stays, because a
 *   `resumeAccount` running at the same time may have sent it.
 * - Anything else, a refusal included, is outcome `unknown` and leaves the
 *   record as it is. A refusal describes only the copy of the request that
 *   received it, and the answer is unsigned.
 *
 * It fails with a `StoreOccupiedError` while the store holds an account
 * record, also when another call created one first. In that case it sent
 * no creation request. If the store rejects a write after the record was
 * created, the record stays: call `resumeAccount`.
 *
 * The device signs the creation request for the audience derived from
 * `hubRootKey`. A conforming hub with a different configured audience
 * rejects it.
 */
export async function createAccount(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
): Promise<CreateAccountResult> {
  const existing = await options.store.get("account");
  if (existing !== null) {
    existing.fill(0);
    throw new StoreOccupiedError();
  }
  const clock = options.clock ?? systemClock;
  const transport = options.fetch === undefined ? {} : { fetch: options.fetch };
  const unsigned = createApiClient({ baseUrl: options.baseUrl, ...transport });

  const rootKey = crypto.generateRootKey();
  let session: Session | undefined;
  let record: Uint8Array | undefined;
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
    // can create the account, so the record is created first, and only if
    // no record exists.
    const id = globalThis.crypto.getRandomValues(new Uint8Array(16));
    record = encodeRecord({ id, revision: 0, state: "pending", account }, rootKey, session, body);
    if (!(await options.store.replace("account", null, record))) throw new StoreOccupiedError();

    const held: Held = { rootKey, session, body, bytes: record, info: infoOf(record) };
    const result = await submit(options, held, true);
    handedOut = result.ok;
    return result;
  } finally {
    record?.fill(0);
    if (!handedOut) {
      rootKey.dispose();
      session?.dispose();
    }
  }
}

/**
 * Sends the enrolment of a `pending` or `acknowledged` account record
 * again, signed anew, and finishes as `createAccount` does. The hub accepts
 * the same certificate again once the account exists (identity protocol
 * section 10.8), so this recovers an account whose creation answer was
 * lost. Nothing deletes the record here either. A failure to build or sign
 * the request is outcome `unknown`, because an earlier copy may have
 * created the account.
 *
 * Returns `null` if the store holds no account record or a `finalized` one.
 * Fails with `wrong_hub` if the record was made for another hub, and with
 * an `AccountRecordDamagedError` if the bytes are not an account record or
 * hold a key that does not load. The record then stays.
 */
export async function resumeAccount(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
): Promise<CreateAccountResult | null> {
  const bytes = await options.store.get("account");
  if (bytes === null) return null;
  let held: Held | undefined;
  let handedOut = false;
  try {
    const parsed = parseRecord(bytes);
    if (parsed.body === null) return null;
    const rootKey = fromRecord(() => crypto.restoreRootKey(parsed.root));
    try {
      const session = fromRecord(() => crypto.restoreSession(parsed.device, options.hubRootKey));
      held = { rootKey, session, body: parsed.body, bytes, info: parsed.info };
    } catch (error: unknown) {
      rootKey.dispose();
      throw error;
    }
    if (held.session.accountText !== held.info.account) throw new AccountRecordDamagedError();
    const result = await submit(options, held, false);
    handedOut = result.ok;
    return result;
  } finally {
    bytes.fill(0);
    if (!handedOut) {
      held?.rootKey.dispose();
      held?.session.dispose();
    }
  }
}

/**
 * The account record in the store, without its keys, or `null` if there is
 * none. Fails with an `AccountRecordDamagedError` if the bytes are not an
 * account record.
 */
export async function readAccountRecord(store: SecretStore): Promise<AccountRecord | null> {
  const bytes = await store.get("account");
  if (bytes === null) return null;
  try {
    return parseRecord(bytes).info;
  } finally {
    bytes.fill(0);
  }
}

/**
 * Marks the account record that `record` names as `finalized` and drops its
 * enrolment body, once the app decides the account is established. The
 * hub's acknowledgement is unsigned, so it proves nothing by itself. A later
 * branch can make this decision from a hub-signed directory answer that
 * lists the account's root key and device key.
 *
 * It takes a `pending` or `acknowledged` record. It returns the finalized
 * record, or `null` if the stored record is no longer the version `record`
 * names (another id or revision, or no record). A record that is already
 * finalized with the same id is returned as it is.
 */
export async function finalizeAccount(
  store: SecretStore,
  record: AccountRecord,
): Promise<AccountRecord | null> {
  const bytes = await store.get("account");
  if (bytes === null) return null;
  let next: Uint8Array | undefined;
  try {
    const parsed = parseRecord(bytes);
    if (parsed.info.id !== record.id) return null;
    if (parsed.info.state === "finalized") return parsed.info;
    if (parsed.info.revision !== record.revision) return null;
    next = reencode(parsed, "finalized", null);
    return (await store.replace("account", bytes, next)) ? infoOf(next) : null;
  } finally {
    bytes.fill(0);
    next?.fill(0);
  }
}

/**
 * Deletes the account record that `record` names, if it has not been
 * finalized. If the hub created the account and the record holds the only
 * copies of its keys, access to that account is lost.
 *
 * It deletes only while the stored record has the id and the revision of
 * `record`, and resolves `false` without a change otherwise. A
 * `createAccount` or `resumeAccount` that is waiting for the hub when the
 * record goes fails with an `AccountRecordChangedError`.
 */
export async function discardPendingAccount(
  store: SecretStore,
  record: AccountRecord,
): Promise<boolean> {
  const bytes = await store.get("account");
  if (bytes === null) return false;
  try {
    const { info } = parseRecord(bytes);
    if (info.id !== record.id || info.revision !== record.revision) return false;
    if (info.state === "finalized") return false;
    return await store.replace("account", bytes, null);
  } finally {
    bytes.fill(0);
  }
}

/**
 * The root key of a `finalized` account record, or `null` if the store
 * holds no record or one that is not finalized.
 */
export async function loadRootKey(
  crypto: WhitespaceCrypto,
  store: SecretStore,
): Promise<RootKey | null> {
  const bytes = await store.get("account");
  if (bytes === null) return null;
  try {
    const parsed = parseRecord(bytes);
    if (parsed.info.state !== "finalized") return null;
    return fromRecord(() => crypto.restoreRootKey(parsed.root));
  } finally {
    bytes.fill(0);
  }
}

/**
 * The session of a `finalized` account record, or `null` if the store holds
 * no record or one that is not finalized. Fails with `wrong_hub` if it
 * belongs to another hub.
 */
export async function loadSession(
  crypto: WhitespaceCrypto,
  store: SecretStore,
  hubRootKey: Uint8Array,
): Promise<Session | null> {
  const bytes = await store.get("account");
  if (bytes === null) return null;
  try {
    const parsed = parseRecord(bytes);
    if (parsed.info.state !== "finalized") return null;
    return fromRecord(() => crypto.restoreSession(parsed.device, hubRootKey));
  } finally {
    bytes.fill(0);
  }
}

/**
 * Restores a key from the record. A stored form that does not load is a
 * damaged record, except a session made for another hub, which stays
 * `wrong_hub`.
 */
function fromRecord<T>(restore: () => T): T {
  try {
    return restore();
  } catch (error: unknown) {
    if (error instanceof CryptoError && error.code === "wrong_hub") throw error;
    throw new AccountRecordDamagedError();
  }
}

/** The keys, the body and the stored bytes of the record a call works on. */
interface Held {
  readonly rootKey: RootKey;
  readonly session: Session;
  readonly body: NewAccountBody;
  /** The record as stored when the call read or wrote it. */
  readonly bytes: Uint8Array;
  readonly info: AccountRecord;
}

async function submit(
  options: CreateAccountOptions,
  held: Held,
  firstAttempt: boolean,
): Promise<CreateAccountResult> {
  const { store } = options;
  const client = createApiClient({
    baseUrl: options.baseUrl,
    // The signer draws a new nonce and reads the clock for every request.
    signer: held.session.signer(options.clock ?? systemClock),
    allowCleartextSigning: options.allowCleartextSigning === true,
    ...(options.fetch === undefined ? {} : { fetch: options.fetch }),
  });
  const created = await client.post("/identity/accounts", { body: held.body });

  if (!created.ok) {
    const { error } = created;
    await requireSameRecord(store, held.info);
    if (firstAttempt && (error.kind === "request" || error.kind === "signature")) {
      // The client builds and signs before it calls `fetch`, so this call
      // sent nothing. The record stays: a resume that read it since the
      // claim may have sent its own copy, and deleting here would drop the
      // only keys of an account that copy created.
      return { ok: false, step: "account", outcome: "not_sent", record: held.info, error };
    }
    return { ok: false, step: "account", outcome: "unknown", record: held.info, error };
  }

  const mismatch = acknowledgementMismatch(created.data, held);
  if (mismatch !== null) {
    await requireSameRecord(store, held.info);
    return {
      ok: false,
      step: "account",
      outcome: "unknown",
      record: held.info,
      error: new AcknowledgementError(created.status, mismatch),
    };
  }

  const record = await acknowledge(store, held);
  return { ok: true, record, rootKey: held.rootKey, session: held.session, client };
}

/** Moves the held record to `acknowledged`, unless it is there already. */
async function acknowledge(store: SecretStore, held: Held): Promise<AccountRecord> {
  if (held.info.state !== "pending") return held.info;
  const parsed = parseRecord(held.bytes);
  const next = reencode(parsed, "acknowledged", parsed.json);
  try {
    if (await store.replace("account", held.bytes, next)) return infoOf(next);
  } finally {
    next.fill(0);
  }
  // Another call changed the record first, such as a second resume that got
  // the same answer, or the app finalized it.
  const current = await readAccountRecord(store);
  if (current !== null && current.id === held.info.id && current.state !== "pending") {
    return current;
  }
  throw new AccountRecordChangedError();
}

/** Fails if the stored record is no longer the one the call works on. */
async function requireSameRecord(store: SecretStore, info: AccountRecord): Promise<void> {
  const current = await readAccountRecord(store);
  if (current === null || current.id !== info.id) throw new AccountRecordChangedError();
}

/**
 * Why `data` does not acknowledge the held account, or `null` if it does.
 * Matching catches malformed and unrelated answers. It does not
 * authenticate the hub.
 */
function acknowledgementMismatch(data: unknown, held: Held): AcknowledgementReason | null {
  if (typeof data !== "object" || data === null) return "invalid_shape";
  const fields = data as {
    account?: unknown;
    root_key_id?: unknown;
    device_key_id?: unknown;
    recorded_at?: unknown;
  };
  const hex = (value: unknown, length: number) =>
    typeof value === "string" && value.length === length && /^[0-9a-f]*$/.test(value);
  if (
    !hex(fields.account, 32) ||
    !hex(fields.root_key_id, 64) ||
    !hex(fields.device_key_id, 64) ||
    typeof fields.recorded_at !== "number" ||
    !Number.isInteger(fields.recorded_at)
  ) {
    return "invalid_shape";
  }
  if (fields.account !== held.info.account) return "wrong_account";
  if (fields.root_key_id !== toHex(held.rootKey.keyId)) return "wrong_root_key";
  if (fields.device_key_id !== toHex(held.session.deviceKeyId)) return "wrong_device_key";
  return null;
}

// The account record. Local storage, not a protocol structure:
//
// | Bytes | Field |
// |-------|-------|
// | 4 | magic, ASCII `wsac` |
// | 1 | format version, 1 |
// | 1 | state: 1 pending, 2 acknowledged, 3 finalized |
// | 16 | record id |
// | 4 | revision |
// | 16 | account id |
// | 4 + n | the root key's stored form |
// | 4 + n | the session's stored form |
// | 4 + n | the enrolment body, UTF-8 JSON; empty once finalized |
//
// Lengths and the revision are big-endian `u32`. The stored forms carry
// their own checks.

const magic = [0x77, 0x73, 0x61, 0x63];
const headerLength = 4 + 1 + 1 + 16 + 4 + 16;
const states: readonly AccountState[] = ["pending", "acknowledged", "finalized"];

interface Header {
  readonly id: Uint8Array;
  readonly revision: number;
  readonly state: AccountState;
  readonly account: Uint8Array;
}

function encode(header: Header, parts: readonly Uint8Array[]): Uint8Array {
  const total = headerLength + parts.reduce((sum, part) => sum + 4 + part.length, 0);
  const out = new Uint8Array(total);
  const view = new DataView(out.buffer);
  out.set(magic, 0);
  out[4] = 1;
  out[5] = states.indexOf(header.state) + 1;
  out.set(header.id, 6);
  view.setUint32(22, header.revision);
  out.set(header.account, 26);
  let at = headerLength;
  for (const part of parts) {
    view.setUint32(at, part.length);
    out.set(part, at + 4);
    at += 4 + part.length;
  }
  return out;
}

function encodeRecord(
  header: Header,
  rootKey: RootKey,
  session: Session,
  body: NewAccountBody,
): Uint8Array {
  const root = rootKey.exportForDeviceStorage();
  const device = session.exportForDeviceStorage();
  try {
    return encode(header, [root, device, new TextEncoder().encode(JSON.stringify(body))]);
  } finally {
    root.fill(0);
    device.fill(0);
  }
}

interface Parsed {
  readonly info: AccountRecord;
  readonly header: Header;
  /** Views into the parsed bytes. */
  readonly root: Uint8Array;
  readonly device: Uint8Array;
  readonly json: Uint8Array;
  /** The enrolment body, or `null` once finalized. */
  readonly body: NewAccountBody | null;
}

/** A new version of a parsed record with the next revision. */
function reencode(parsed: Parsed, state: AccountState, json: Uint8Array | null): Uint8Array {
  const header = { ...parsed.header, state, revision: parsed.header.revision + 1 };
  return encode(header, [parsed.root, parsed.device, json ?? new Uint8Array()]);
}

function infoOf(bytes: Uint8Array): AccountRecord {
  return parseRecord(bytes).info;
}

/** Parses a record. Every failure is the same `AccountRecordDamagedError`. */
function parseRecord(bytes: Uint8Array): Parsed {
  try {
    return parseUnchecked(bytes);
  } catch {
    throw new AccountRecordDamagedError();
  }
}

function parseUnchecked(bytes: Uint8Array): Parsed {
  const damaged = () => new AccountRecordDamagedError();
  if (bytes.length < headerLength || magic.some((b, i) => bytes[i] !== b) || bytes[4] !== 1) {
    throw damaged();
  }
  const state = states[(bytes[5] ?? 0) - 1];
  if (state === undefined) throw damaged();
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const header: Header = {
    id: bytes.subarray(6, 22),
    revision: view.getUint32(22),
    state,
    account: bytes.subarray(26, 42),
  };
  const parts: Uint8Array[] = [];
  let at = headerLength;
  for (let i = 0; i < 3; i++) {
    if (at + 4 > bytes.length) throw damaged();
    const length = view.getUint32(at);
    if (at + 4 + length > bytes.length) throw damaged();
    parts.push(bytes.subarray(at + 4, at + 4 + length));
    at += 4 + length;
  }
  const [root, device, json] = parts;
  if (at !== bytes.length || root === undefined || device === undefined || json === undefined) {
    throw damaged();
  }
  const account = toHex(header.account);
  let body: NewAccountBody | null = null;
  if (state === "finalized") {
    if (json.length !== 0) throw damaged();
  } else {
    const value: unknown = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(json));
    if (typeof value !== "object" || value === null) throw damaged();
    const fields = value as { account?: unknown; certificate?: unknown };
    if (typeof fields.certificate !== "string" || fields.account !== account) throw damaged();
    body = value as NewAccountBody;
  }
  const info: AccountRecord = Object.freeze({
    id: toHex(header.id),
    revision: header.revision,
    state,
    account,
  });
  return { info, header, root, device, json, body };
}
