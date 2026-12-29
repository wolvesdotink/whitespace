// Account creation from start to end, and signing in with the recovery
// phrase: the flows of identity protocol sections 5 and 6 over the typed
// client, with one account record that keeps the keys from before the
// request that enrols the device is sent.

import {
  type ApiClient,
  type ApiError,
  ApiProblem,
  type components,
  createApiClient,
  type FetchFunction,
} from "@whitespace/api-client";
import { fromBase64, fromHex, toBase64Url, toHex } from "./bytes.ts";
import {
  type Clock,
  maxUnixSeconds,
  type NewAccountBody,
  type NewCertificateBody,
  type PhraseFault,
  type RootKey,
  type Session,
  systemClock,
  unixSeconds,
  type WhitespaceCrypto,
} from "./core.ts";
import { addCertificates, pinServedRootKey, servedRecovery, shaped } from "./directory.ts";
import { CryptoError, type ErrorCode } from "./errors.ts";
import type { SecretStore } from "./store.ts";
import { forgetWayBack } from "./wayBackStore.ts";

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

/** What the person agreed to on the screen that makes the account. */
export interface AcceptedTerms {
  /** The answer to `GET /legal/terms/{language}`, as the app got it and showed it. */
  readonly text: components["schemas"]["LegalText"];
  /** The age, in years, that the person confirmed to have reached. */
  readonly minimumAge: number;
}

/**
 * Where the account record stands:
 *
 * - `pending`: no matching acknowledgement has come back. `attempts` says
 *   whether a creation request may have been sent.
 * - `acknowledged`: the hub answered with an acknowledgement that names
 *   this account and both of its keys. The answer is unsigned (identity
 *   protocol section 18), so the record keeps the enrolment body and
 *   `resumeAccount` can still send it.
 * - `finalized`: the app called `finalizeAccount`. The enrolment body is
 *   gone, and `loadSession` returns the session.
 * - `signed_out`: the app called `markSignedOut` while the record held the
 *   root key. The device key is gone, and the root key stays, because it
 *   can be the only copy. A record without the root key is removed instead.
 *   `signInAgain` makes a new `pending` record of it.
 */
export type AccountState = "pending" | "acknowledged" | "finalized" | "signed_out";

/**
 * Where the account's root key is (identity protocol section 6.2):
 *
 * - `held`: in the record, on the device that created the account, until
 *   the person has confirmed that they kept the phrase, or a passkey opened
 *   the account (`provePasskey`), and on the device that took the last opener
 *   off (`removeLastOpener`). `loadRootKey` returns it.
 * - `phrase_only`: only the person's recovery phrase or passkey gives it. The
 *   record holds the public half, and `openRootKey` opens the root key from
 *   the phrase.
 */
export type RootKeyPlace = "held" | "phrase_only";

/**
 * One version of the account record, without its keys. The explicit
 * finalize and discard helpers use the ID and revision to guard writes.
 */
export interface AccountRecord {
  /** Random, fixed when the record is made. 32 lowercase hex digits. */
  readonly id: string;
  /**
   * The initial write sets it to zero, and each replacement that updates the
   * record increments it. A write must leave enough revision increments
   * through `2^32 - 1` for the remaining transitions. Those are
   * acknowledge, finalize, and sign out or forget the root key, and a write
   * that would not leave them throws a `RangeError`.
   */
  readonly revision: number;
  /**
   * How many times a helper has been permitted to send the creation
   * request. Each helper records its attempt in the record before it
   * sends, so while this is 0 no helper has sent the request. A request
   * may have reached the hub for each attempt, also when the helper then
   * failed.
   */
  readonly attempts: number;
  readonly state: AccountState;
  readonly rootKey: RootKeyPlace;
  /** The account id, 32 lowercase hex digits. */
  readonly account: string;
  /**
   * Whether the record holds a root key change whose result is not known
   * yet: either phrase can hold, and `resumeReplacement` sends the change
   * again. Only a `finalized` record does.
   */
  readonly replacing: boolean;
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
 * is not an acknowledgement of this account and these keys. An invalid
 * acknowledgement leaves the record's state unchanged by this call, and the
 * attempt remains recorded.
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
      /** This device's session. The record holds it. */
      readonly session: Session;
      /** A client that signs with `session`. */
      readonly client: ApiClient;
    }
  | {
      readonly ok: false;
      /**
       * The reservation failed before this call wrote an account record or
       * sent an enrolment request.
       */
      readonly step: "reservation";
      readonly error: ApiError;
    }
  | {
      readonly ok: false;
      /**
       * The hub answered that it deleted the account this device was signing
       * in to. The record is gone: the person has the phrase, so it held
       * nothing that is lost with it. After `signInAgain` the record is
       * `signed_out` again and keeps the root key, because nobody signed that
       * answer.
       */
      readonly step: "deleted";
      readonly error: ApiError;
    }
  | {
      readonly ok: false;
      readonly step: "account";
      /**
       * `createAccount` could not build or sign the creation request, so
       * this call sent none and recorded no attempt. The record stays with
       * the keys. A `resumeAccount` running at the same time may have sent
       * its own copy, which `record.attempts` then counts. Read the current
       * record before asking the app to finalize or discard it.
       */
      readonly outcome: "not_sent";
      /** The record as this call last read it. */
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
       * person and call `discardPendingAccount`. Read the current record
       * before asking the app to finalize or discard it.
       */
      readonly outcome: "unknown";
      /** The record as this call last read it. */
      readonly record: AccountRecord;
      readonly error: ApiError | AcknowledgementError;
    }
  | {
      readonly ok: false;
      readonly step: "account";
      /**
       * After `signInAgain` alone: the hub refused the device, and its signed
       * statement says that the account has another root key. The record is
       * `signed_out` again and keeps the root key.
       */
      readonly outcome: "ended";
      readonly record: AccountRecord;
      readonly error: ApiError;
      /** What became of the root key. */
      readonly why: RootKeyEnded;
    };

/** The root key was the account's, until a new one took its place. */
export type RootKeyEnded = Extract<SignInResult, { readonly step: "replaced" | "recovered" }>;

export interface SignInOptions extends CreateAccountOptions {
  /** The recovery phrase as the person typed it. */
  readonly phrase: string;
}

/** Any answer of the hub, or why there is none. */
export type HubAnswer = { readonly ok: true } | { readonly ok: false; readonly error: ApiError };

/** The results after the request that enrols the device was built. */
export type EnrolmentResult = Exclude<CreateAccountResult, { readonly step: "reservation" }>;

/** With any of the results below `EnrolmentResult`, the device sent no enrolment and stored nothing. */
export type SignInResult =
  | EnrolmentResult
  /** The text is no recovery phrase. No request was sent. */
  | { readonly ok: false; readonly step: "phrase"; readonly fault: PhraseFault }
  /** The hub did not say which account the root key has, or did not state that account's root key. */
  | { readonly ok: false; readonly step: "lookup"; readonly error: ApiError }
  /**
   * No account of this hub has the phrase's root key: a word is wrong, or
   * the phrase is of an account at another hub or of a wallet. A deleted
   * account looks the same.
   */
  | { readonly ok: false; readonly step: "no_account" }
  /**
   * The phrase was the account's until a newer one replaced it, as the root
   * key change says that both phrases signed. `at` is when they signed it.
   */
  | { readonly ok: false; readonly step: "replaced"; readonly at: number }
  /**
   * The phrase was the account's until somebody who reads the mail of its
   * address opened the account again, with a new root key (identity protocol
   * section 23). The holder of the phrase signed nothing of it. `at` is when
   * the last one who did so says that it was.
   */
  | { readonly ok: false; readonly step: "recovered"; readonly at: number }
  /**
   * The hub's signed statement does not confirm the account it named:
   * another hub answers at `baseUrl`, the device clock is wrong, or the
   * statement names another root key. `code` is what failed.
   */
  | { readonly ok: false; readonly step: "unverified"; readonly code: ErrorCode };

export type SignInAgainResult =
  | EnrolmentResult
  /** The store holds no `signed_out` record. Another tab can have signed in. */
  | { readonly ok: false; readonly step: "not_signed_out" }
  /** The hub does not confirm the root key. The record is as it was, and no enrolment was sent. */
  | NotStated;

/** Why the hub's signed statement does not name the root key that this device has. */
type NotStated = Extract<
  SignInResult,
  { readonly step: "lookup" | "replaced" | "recovered" | "unverified" }
>;

/** `createAccount` or `signInWithPhrase` found an account record in the store, or lost the claim to another call. */
export class StoreOccupiedError extends Error {
  constructor() {
    super("the store already holds an account record");
  }

  override get name(): string {
    return "StoreOccupiedError";
  }
}

/**
 * `AccountRecordChangedError` means the call could not obtain send
 * permission or record the acknowledgement because the record was absent,
 * replaced, in an incompatible state, or changed too often to complete the
 * write.
 */
export class AccountRecordChangedError extends Error {
  constructor() {
    super("the account record changed during the call");
  }

  override get name(): string {
    return "AccountRecordChangedError";
  }
}

/**
 * The bytes under `account` are not an intact account record: the structure
 * is malformed or the checksum fails, or a stored key fails a
 * deterministic check because it does not load or does not match the
 * record.
 */
export class AccountRecordDamagedError extends Error {
  constructor() {
    super("the account record is damaged");
  }

  override get name(): string {
    return "AccountRecordDamagedError";
  }
}

// Store errors and clock exceptions during local certificate or body
// construction propagate. A clock exception when the API client invokes the
// signer becomes a `signer_failed` result. An invalid hub key fails with its
// own `CryptoError`. A malformed record structure or a failed checksum
// throws `AccountRecordDamagedError`, and a helper that restores a key also
// throws it if a deterministic check of a stored key fails.

/**
 * Generates a root key, reserves an account for it, generates the first
 * device key, certifies it and creates the account.
 *
 * Before the creation request is sent, the account helpers store both keys
 * together under `account`, the root key until `forgetRootKey`: this call
 * creates the record in the `pending` state with no attempts, using `replace` so that it never overwrites
 * another record. After the client has built and signed the request, and
 * before it sends it, this call records its attempt in the record with a
 * compare-and-write on the version it holds. If the comparison loses to a
 * write on the same sendable record with the same keys and enrolment body,
 * the call retries on the newer bytes, up to 32 writes total. If the record
 * disappears, is replaced, becomes unsendable, or the call exhausts those
 * writes, it throws `AccountRecordChangedError` before invoking the
 * transport. If the store rejects that write, the store's error comes back
 * and nothing was sent.
 *
 * - A matching acknowledgement moves a pending record to `acknowledged`,
 *   or returns the same record if another call already acknowledged or
 *   finalized it.
 * - If the client could not build or sign the request, this call sent
 *   none: the outcome is `not_sent`.
 * - If the transport or response cannot confirm creation, the outcome is
 *   `unknown` and this call makes no acknowledgement write. A refusal is
 *   `unknown` too: it describes only the copy of the request that received
 *   it, and the answer is unsigned.
 *
 * If another call claims the slot first, `createAccount` throws
 * `StoreOccupiedError` before sending an enrolment request. If the store
 * rejects an acknowledgement write, read the current record before
 * retrying.
 *
 * The device signs the creation request for the audience derived from
 * `hubRootKey`. A conforming hub with a different configured audience
 * rejects it.
 */
export async function createAccount(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions & {
    readonly terms?: AcceptedTerms;
    /** The invitation code as the person typed it, for a hub that asks for one. */
    readonly invitation?: string;
  },
): Promise<CreateAccountResult> {
  checkHubKey(crypto, options.hubRootKey);
  await checkSlotFree(options.store);
  const unsigned = createApiClient({ baseUrl: options.baseUrl, ...transportOf(options) });
  const terms = options.terms && acceptanceOf(crypto, options.terms);

  const rootKey = crypto.generateRootKey();
  let held: Held;
  try {
    const reserved = await unsigned.post("/identity/reservations", {
      body: {
        ...rootKey.reservationBody(),
        ...(options.invitation !== undefined && { invitation: options.invitation }),
      },
    });
    if (!reserved.ok) return { ok: false, step: "reservation", error: reserved.error };

    const account = fromHex(reserved.data.account);
    held = await claim(crypto, options, rootKey, "held", account, { terms });
  } finally {
    rootKey.dispose();
  }
  return enrol(options, held, true);
}

/**
 * Signs this device in to an existing account with its recovery phrase, as
 * identity protocol section 6.3 says: it finds the account by the phrase's
 * public root key, checks that the hub's directory states this key for it,
 * and only then makes a device key, certifies it and enrols it.
 * Other devices of the account stay as they are.
 *
 * The root key is in memory only until the device key is certified. The
 * record is `phrase_only`, is written before the enrolment is sent, and goes
 * the way of a creation: `resumeAccount` sends an enrolment again whose
 * answer was lost, with the certificate in the record, and
 * `finalizeAccount` ends it. One result differs: when the hub answers that
 * it deleted the account, the record goes.
 *
 * Throws `StoreOccupiedError` if the store holds a record.
 */
export async function signInWithPhrase(
  crypto: WhitespaceCrypto,
  options: SignInOptions,
): Promise<SignInResult> {
  checkHubKey(crypto, options.hubRootKey);
  await checkSlotFree(options.store);
  const reading = crypto.readPhrase(options.phrase);
  if (!reading.ok) return { ok: false, step: "phrase", fault: reading.fault };
  const { rootKey } = reading;
  let held: Held;
  try {
    const found = await findAccount(crypto, options, rootKey);
    if (!(found instanceof Uint8Array)) return found;
    held = await claim(crypto, options, rootKey, "phrase_only", found);
  } finally {
    rootKey.dispose();
  }
  return enrol(options, held, true);
}

/**
 * Signs this device in once more with the root key that its `signed_out`
 * record kept: it checks that the hub's directory states this key for the
 * account, and then enrols a new device key as `signInWithPhrase` does.
 *
 * One write turns the `signed_out` record into a new `pending` one, before
 * anything is sent, and both hold the root key. From there on it goes the way
 * of a sign-in, with one difference: whatever ends it before the hub took the
 * device (`account_deleted`, another root key, `discardPendingAccount`) turns
 * the record back into a `signed_out` one with the root key. Only
 * `forgetRootKey` deletes that.
 *
 * Throws `AccountRecordChangedError` if another tab was first. Nothing was
 * sent then.
 */
export async function signInAgain(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
): Promise<SignInAgainResult> {
  checkHubKey(crypto, options.hubRootKey);
  const before = await options.store.get("account");
  try {
    const parsed = before && parseRecord(before);
    if (parsed?.info.state !== "signed_out") return { ok: false, step: "not_signed_out" };
    const rootKey = heldRootKey(crypto, parsed);
    let held: Held;
    try {
      const { account } = parsed.header;
      const not = await notStated(crypto, options, account, rootKey.verifyingKey);
      if (not !== null) return not;
      held = await claim(crypto, options, rootKey, "held", account, { before });
    } finally {
      rootKey.dispose();
    }
    return await enrolKnown(crypto, options, held, true);
  } finally {
    before?.fill(0);
  }
}

/**
 * The account id of `rootKey`, once the hub's signed root key statement
 * names that key for it, or why this device cannot sign in.
 */
async function findAccount(
  crypto: WhitespaceCrypto,
  options: SignInOptions,
  rootKey: RootKey,
): Promise<Uint8Array | Exclude<SignInResult, { readonly ok: true }>> {
  const client = createApiClient({ baseUrl: options.baseUrl, ...transportOf(options) });
  const lookup = (error: ApiError) => ({ ok: false, step: "lookup", error }) as const;
  const found = await client.post("/identity/account-lookups", {
    body: { root_key: toBase64Url(rootKey.verifyingKey) },
  });
  if (!found.ok) {
    const { error } = found;
    if (!(error instanceof ApiProblem && error.is("unknown_account"))) return lookup(error);
    return { ok: false, step: "no_account" };
  }
  const { account } = found.data;
  const id = fromHex(account);
  const not = await notStated(crypto, options, id, rootKey.verifyingKey);
  return not ?? id;
}

/**
 * Reads the root key that the hub's directory states for `account`, and answers
 * why it is not `rootPublic`, or `null` if it is. `ask` sends each request, for
 * a caller that sends one again.
 */
export async function notStated(
  crypto: WhitespaceCrypto,
  options: Omit<CreateAccountOptions, "store"> & { readonly signal?: AbortSignal },
  account: Uint8Array,
  rootPublic: Uint8Array,
  ask: <T extends HubAnswer>(request: () => Promise<T>) => Promise<T> = (request) => request(),
): Promise<NotStated | null> {
  const client = createApiClient({ baseUrl: options.baseUrl, ...transportOf(options) });
  // A browser can keep an answer from before the words were replaced for 12 hours.
  const cache = "reload";
  const signal = options.signal && { signal: options.signal };
  const keys = await ask(() => client.get("/directory/hub-keys", { cache, ...signal }));
  if (!keys.ok) return { ok: false, step: "lookup", error: keys.error };
  const path = { account: toHex(account) };
  const statement = await ask(() =>
    client.get("/directory/accounts/{account}/root-key", { path, cache, ...signal }),
  );
  if (!statement.ok) return { ok: false, step: "lookup", error: statement.error };

  const viewer = crypto.createViewerState(options.hubRootKey, options.clock);
  try {
    shaped(() => addCertificates(viewer, keys.data.certificates));
    viewer.pinOwnRootKey(account, rootPublic);
    const recovery = servedRecovery(viewer, account, statement.data);
    if (recovery !== null) {
      try {
        return { ok: false, step: "recovered", at: recovery.recoveredAt };
      } finally {
        recovery.dispose();
      }
    }
    pinServedRootKey(viewer, account, statement.data);
    const at = viewer.rootKeyReplacedAt(account, rootPublic);
    return at === null ? null : { ok: false, step: "replaced", at };
  } catch (error: unknown) {
    if (!(error instanceof CryptoError)) throw error;
    return { ok: false, step: "unverified", code: error.code };
  } finally {
    viewer.dispose();
  }
}

/**
 * Stores a device that is enrolled already, as a `finalized` record: with the
 * root key, or with its public half on a device that another one let in. Throws
 * `StoreOccupiedError` if the store holds a record.
 */
export async function storeEnrolled(
  store: SecretStore,
  session: Session,
  rootKey: RootKey | Uint8Array,
): Promise<AccountRecord> {
  const id = globalThis.crypto.getRandomValues(new Uint8Array(16));
  const header: Header = {
    id,
    revision: 0,
    attempts: 0,
    state: "finalized",
    account: session.account,
    rootKey: rootKey instanceof Uint8Array ? "phrase_only" : "held",
  };
  const device = session.exportForDeviceStorage();
  const none = new Uint8Array();
  const [rootPublic, held] =
    rootKey instanceof Uint8Array
      ? [rootKey, none]
      : [rootKey.verifyingKey, rootKey.exportForDeviceStorage()];
  const record = encode(header, [rootPublic, held, device, none, none]);
  try {
    if (!(await store.replace("account", null, record))) throw new StoreOccupiedError();
    return infoOf(record);
  } finally {
    device.fill(0);
    held.fill(0);
    record.fill(0);
  }
}

function acceptanceOf(crypto: WhitespaceCrypto, { text, minimumAge }: AcceptedTerms): Acceptance {
  return { version: crypto.legalTextVersion(text), minimum_age: minimumAge };
}

export async function checkSlotFree(store: SecretStore): Promise<void> {
  const existing = await store.get("account");
  // No new root key is sealed under a key that is due to end.
  if (existing === null && (await store.forgetRootKey?.(null)) !== false) return;
  existing?.fill(0);
  throw new StoreOccupiedError();
}

/**
 * Makes a device key for `account`, certifies it with `rootKey`, and stores
 * the record: with the root key if `place` is `held`, and else with its public
 * half. The body is a new account's if the device holds its root key and had no
 * record, and else a further device's. `before` is the `signed_out` record whose
 * place the new one takes, in the same write. Without it the slot has to be free.
 */
export async function claim(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  rootKey: RootKey,
  place: RootKeyPlace,
  account: Uint8Array,
  {
    terms,
    before = null,
  }: { readonly terms?: Acceptance | undefined; readonly before?: Uint8Array | null } = {},
): Promise<Held> {
  const clock = options.clock ?? systemClock;
  const session = crypto.generateSession(account, options.hubRootKey);
  let record: Uint8Array | undefined;
  try {
    const certificate = rootKey.certifyDevice(account, session.deviceKey, clock());
    const rootPublic = rootKey.verifyingKey;
    const body =
      place === "held" && before === null
        ? {
            ...session.createAccountBody(certificate, rootPublic, clock()),
            ...(terms && { terms }),
          }
        : session.addDeviceBody(certificate, rootPublic, clock());

    // Nothing irreversible has happened yet. From the next step on the hub
    // can record the device key, so the record is created first, and only
    // if the store holds what it did before. The id is new also in the place
    // of a signed-out record, so a tab that still has that one ends nothing.
    const id = globalThis.crypto.getRandomValues(new Uint8Array(16));
    const header: Header = {
      id,
      revision: 0,
      attempts: 0,
      state: "pending",
      account,
      rootKey: place,
    };
    record = encodeRecord(header, rootKey, session, body);
    if (!(await options.store.replace("account", before, record))) {
      throw before === null ? new StoreOccupiedError() : new AccountRecordChangedError();
    }
    const rootKeyId = keyIdOf(crypto, rootPublic);
    return { rootKeyId, session, body, parsed: parseRecord(record) };
  } catch (error: unknown) {
    record?.fill(0);
    session.dispose();
    throw error;
  }
}

/**
 * Sends the enrolment of the held record. It wipes the record's parts, and
 * releases the session unless the result hands it out.
 */
export async function enrol(
  options: CreateAccountOptions,
  held: Held,
  firstAttempt: boolean,
): Promise<EnrolmentResult> {
  let handedOut = false;
  try {
    const result = await submit(options, held, firstAttempt);
    handedOut = result.ok;
    return result;
  } finally {
    for (const part of partsOf(held.parsed)) part.fill(0);
    if (!handedOut) held.session.dispose();
  }
}

/**
 * `enrol`, for a record that can be one of `signInAgain`. If the hub refuses
 * that device because the account has another root key, no later try can
 * succeed. The refusal is unsigned, so the hub's signed statement decides.
 */
async function enrolKnown(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  held: Held,
  firstAttempt: boolean,
): Promise<EnrolmentResult> {
  const isAgain = isSignInAgain(held.parsed);
  const { account } = held.session;
  const rootPublic = held.parsed.root.slice();
  const result = await enrol(options, held, firstAttempt);
  if (!isAgain || result.ok || result.step !== "account") return result;
  const { error } = result;
  const isRefused =
    error instanceof ApiProblem && (error.is("wrong_signer") || error.is("bad_signature"));
  if (!isRefused) return result;
  const why = await notStated(crypto, options, account, rootPublic);
  if (why?.step !== "replaced" && why?.step !== "recovered") return result;
  const record = await giveUp(options.store, result.record);
  // Another call finished this sign-in, so its record stands.
  if (record === null || record === "removed") throw new AccountRecordChangedError();
  return { ok: false, step: "account", outcome: "ended", record, error, why };
}

/** Whether the record is one that `signInAgain` made and nobody finalized. */
const isSignInAgain = ({ info, body }: Parsed): boolean =>
  info.rootKey === "held" && body !== null && !("account" in body);

/** What an enrolment that ends leaves: after `signInAgain` the root key, and else nothing. */
const endedEnrolment = (parsed: Parsed): Uint8Array | null => {
  if (!isSignInAgain(parsed)) return null;
  const none = new Uint8Array();
  return reencode(parsed, { state: "signed_out", device: none, json: none });
};

/** Ends the enrolment of a sign-in, unless another call finished it, and then the result is `null`. */
const giveUp = (store: SecretStore, record: AccountRecord) =>
  rewrite(store, record, (parsed) =>
    parsed.body === null ? { done: null } : { write: endedEnrolment(parsed) },
  );

/**
 * Sends the enrolment of a `pending` or `acknowledged` account record
 * again, signed anew, and finishes as `createAccount` does. Before it
 * sends, it records its attempt with a compare-and-write, so a record that
 * was discarded in the meantime is not sent.
 *
 * Discarding a version with zero attempts prevents any helper from sending
 * its enrolment. With a recorded attempt, a sender may still invoke the
 * transport after discard, or its request may already have reached the
 * hub. A call whose result processing observes the missing or replaced
 * record throws `AccountRecordChangedError` without writing an
 * acknowledgement. Concurrent resumes can both succeed if they obtain send
 * permission and observe a compatible record while processing their
 * responses.
 *
 * A fresh retry of the same certificate can return 200 if it passes the
 * enrolment checks and the device key has no recorded revocation (identity
 * protocol section 10.8), so this recovers an account whose creation answer
 * was lost. Nothing deletes a root key here. A resume that cannot build or
 * sign its request returns `unknown` because an earlier copy may have
 * reached the hub.
 *
 * Returns `null` if the store holds no account record, or one that is
 * `finalized` or `signed_out`. Fails with `wrong_hub` if the record was made
 * for another hub, and with an `AccountRecordDamagedError` if the record is
 * damaged. The record then stays.
 */
export async function resumeAccount(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
): Promise<EnrolmentResult | null> {
  checkHubKey(crypto, options.hubRootKey);
  const bytes = await options.store.get("account");
  if (bytes === null) return null;
  try {
    const parsed = parseRecord(bytes);
    if (parsed.body === null) return null;
    const { rootPublic, session } = openKeys(crypto, options.hubRootKey, parsed);
    if (session === null) throw new AccountRecordDamagedError();
    const held: Held = {
      rootKeyId: keyIdOf(crypto, rootPublic),
      session,
      body: parsed.body,
      parsed,
    };
    return await enrolKnown(crypto, options, held, false);
  } finally {
    bytes.fill(0);
  }
}

/**
 * Returns the record without its keys, or `null` if the slot is empty. It
 * checks the record's structure and checksum. It loads no key, so a record
 * whose keys do not load still reads here.
 *
 * If no root key is in the slot, it also has the store make old copies of
 * one unreadable. A start reads the record first, so this catches up on a
 * run that ended after the record lost its root key and before the store
 * followed. It reads again if another write came between the two, and throws
 * `AccountRecordChangedError` if that never ends.
 */
export async function readAccountRecord(store: SecretStore): Promise<AccountRecord | null> {
  for (let round = 0; round < maxWriteRounds; round++) {
    const bytes = await store.get("account");
    try {
      const record = bytes === null ? null : parseRecord(bytes).info;
      if (record?.rootKey === "held") return record;
      if ((await store.forgetRootKey?.(bytes)) !== false) return record;
    } finally {
      bytes?.fill(0);
    }
  }
  throw new AccountRecordChangedError();
}

/**
 * Marks the account record that `record` names as `finalized` and drops its
 * enrolment body, once the app decides the account is established. The
 * hub's acknowledgement is unsigned, so it proves nothing by itself. A later
 * branch can make this decision from a hub-signed directory answer that
 * lists the account's root key and device key.
 *
 * It takes a `pending` or `acknowledged` record and first checks that its
 * keys load for `hubRootKey`, belong to the record's account and match the
 * enrolment body. Returns the finalized record, or `null` if the requested
 * version is unavailable. It also returns an already finalized record with
 * the same ID, after checking that its keys load for `hubRootKey` and
 * belong to the record's account. A version read earlier can lose a race with a later write,
 * such as a resume that records its attempt, and `null` then asks the app
 * to read the record again.
 */
export async function finalizeAccount(
  crypto: WhitespaceCrypto,
  store: SecretStore,
  hubRootKey: Uint8Array,
  record: AccountRecord,
): Promise<AccountRecord | null> {
  checkHubKey(crypto, hubRootKey);
  const bytes = await store.get("account");
  if (bytes === null) return null;
  let next: Uint8Array | undefined;
  try {
    const parsed = parseRecord(bytes);
    if (parsed.info.id !== record.id) return null;
    if (parsed.info.state === "finalized") {
      checkKeys(crypto, hubRootKey, parsed);
      return parsed.info;
    }
    if (parsed.body === null || parsed.info.revision !== record.revision) return null;
    checkKeys(crypto, hubRootKey, parsed);
    next = reencode(parsed, { state: "finalized", json: new Uint8Array() });
    if (await store.replace("account", bytes, next)) return infoOf(next);
  } finally {
    bytes.fill(0);
    next?.fill(0);
  }
  // Another write came first. A same-ID finalized record is the result, once
  // its keys pass the same checks.
  const current = await store.get("account");
  if (current === null) return null;
  try {
    const parsed = parseRecord(current);
    if (parsed.info.id !== record.id || parsed.info.state !== "finalized") return null;
    checkKeys(crypto, hubRootKey, parsed);
    return parsed.info;
  } finally {
    current.fill(0);
  }
}

/**
 * Deletes the account record that `record` names, if it has not been
 * finalized. Returns `true` if the supplied unfinalized version was deleted
 * and `false` otherwise. A record of `signInAgain` is not deleted: it becomes
 * the `signed_out` record again, with the root key.
 *
 * If `record.attempts` is 0, no helper has sent this record's creation
 * request, and none can send it afterwards: each send first writes a newer
 * version. If it is above 0, a request may already have reached the hub.
 * Discard cannot retract an enrolment that reaches the hub. If the hub
 * created the account and the record holds the only copies of its keys,
 * access to that account is lost.
 */
export async function discardPendingAccount(
  store: SecretStore,
  record: AccountRecord,
): Promise<boolean> {
  const bytes = await store.get("account");
  if (bytes === null) return false;
  let next: Uint8Array | null = null;
  try {
    const parsed = parseRecord(bytes);
    const { info } = parsed;
    if (info.id !== record.id || info.revision !== record.revision) return false;
    if (info.state !== "pending" && info.state !== "acknowledged") return false;
    next = endedEnrolment(parsed);
    return await store.replace("account", bytes, next);
  } finally {
    bytes.fill(0);
    next?.fill(0);
  }
}

/**
 * Ends the `finalized` record that `record` names, after the hub accepted
 * this device's sign-out or the deletion of the account.
 *
 * - If only the phrase has the root key, nothing worth keeping is left: the
 *   record goes, the slot is free for the next sign-in, and the result is
 *   `removed`.
 * - If the record holds the root key, it can be the only copy. The device
 *   key goes, and the result is the `signed_out` record, also when it was
 *   signed out before. `loadRootKey` still returns the root key, until
 *   `forgetRootKey` removes the record.
 *
 * Returns `null` if the store holds no such record, or one that is not
 * finalized.
 */
export async function markSignedOut(
  store: SecretStore,
  record: AccountRecord,
): Promise<AccountRecord | "removed" | null> {
  return rewrite(store, record, (parsed) => {
    const { state, rootKey } = parsed.info;
    if (state === "signed_out") return { done: parsed.info };
    if (state !== "finalized") return { done: null };
    if (rootKey === "phrase_only") return { write: null };
    const device = new Uint8Array();
    return { write: reencode(parsed, { state: "signed_out", device, replacement: null }) };
  });
}

/**
 * Deletes the root key from the record that `record` names, once the person
 * has confirmed that they kept the phrase, or removes a signed-out account from
 * this device. For a passkey or a key file that opened the account call
 * `provePasskey`, which also sees that nothing changed since the proof began.
 * From then on this device has no copy. Returns the `phrase_only` record, also when the root key was
 * gone before, so a repeated call and one from another tab end the same way.
 * A `signed_out` record holds nothing else, so it goes, and the result is
 * `removed`.
 *
 * Returns `null` and changes nothing if the store holds no such record, or
 * if it is `pending`: the hub has not acknowledged the account, and a
 * creation that is given up and made again has another phrase. Neither does it
 * while a list without the last opener can be on its way (`removeLastOpener`).
 */
export function forgetRootKey(
  crypto: WhitespaceCrypto,
  store: SecretStore,
  record: AccountRecord,
): Promise<AccountRecord | "removed" | null> {
  return forgetHeld(crypto, store, record, () => true);
}

/**
 * `forgetRootKey` for a passkey that opened the account: only if nothing wrote
 * the record since `record`. Another tab can have taken that passkey off the
 * list meanwhile, and then this root key is what opens the account.
 */
export function forgetProvenRootKey(
  crypto: WhitespaceCrypto,
  store: SecretStore,
  record: AccountRecord,
): Promise<AccountRecord | "removed" | null> {
  return forgetHeld(crypto, store, record, ({ revision }) => revision === record.revision);
}

async function forgetHeld(
  crypto: WhitespaceCrypto,
  store: SecretStore,
  record: AccountRecord,
  isProven: (current: AccountRecord) => boolean,
): Promise<AccountRecord | "removed" | null> {
  // The app can have ended before `finishWayBack` deleted its copy.
  const holds = await withRecord(
    store,
    ({ info, leaving }) =>
      info.id === record.id &&
      info.state !== "pending" &&
      info.rootKey === "held" &&
      leaving === null &&
      isProven(info),
  );
  if (holds) await forgetWayBack(store, record.account);
  const forgotten = await rewrite(store, record, (parsed) => {
    const { state, rootKey } = parsed.info;
    if (state === "pending") return { done: null };
    if (rootKey === "phrase_only") return { done: parsed.info };
    if (parsed.leaving !== null || !isProven(parsed.info)) return { done: null };
    if (state === "signed_out") return { write: null };
    return { write: reencode(parsed, { rootPublic: rootPublicOf(crypto, parsed) }) };
  });
  // The record is first: the other way round, a crash between the two would
  // leave a record whose root key no longer opens.
  if (store.forgetRootKey !== undefined) await readAccountRecord(store);
  return forgotten;
}

/**
 * Puts `rootKey` back into the `finalized` record that `record` names, and in
 * the same write `leaving`, the signed list without the last opener. So the
 * device holds the root key before that list goes out, and as long as it can
 * be on its way. Throws `AccountRecordChangedError` if another tab went on, also
 * if it put a new root key in the record.
 */
export async function holdRootKey(
  crypto: WhitespaceCrypto,
  store: SecretStore,
  record: AccountRecord,
  rootKey: RootKey,
  leaving: string,
): Promise<void> {
  const stored = await rewrite(store, record, (parsed) => {
    const goesOn =
      parsed.info.state === "finalized" &&
      parsed.replacing.length === 0 &&
      sameBytes(parsed.root, rootKey.verifyingKey);
    if (!goesOn) return { done: null };
    const held = rootKey.exportForDeviceStorage();
    let write: Uint8Array | undefined;
    try {
      write = reencode(parsed, { held, leaving });
      // What the record is about to hold has to open: a phone can lock in between.
      heldRootKey(crypto, parseRecord(write)).dispose();
      return { write };
    } catch (error: unknown) {
      write?.fill(0);
      throw error;
    } finally {
      held.fill(0);
    }
  });
  if (stored === null) throw new AccountRecordChangedError();
}

/** Drops the list `leaving` once the hub took or refused it. The root key stays. */
export async function dropLeaving(
  store: SecretStore,
  record: AccountRecord,
  leaving: string,
): Promise<void> {
  await rewrite(store, record, (parsed) =>
    parsed.leaving === leaving
      ? { write: reencode(parsed, { replacement: null }) }
      : { done: parsed.info },
  );
}

/**
 * Writes what `step` makes of the current version of the record that
 * `record` names, and starts again if another write came first. `write` is
 * the next version, or `null` to remove the record, and `done` ends without
 * a write.
 */
export async function rewrite(
  store: SecretStore,
  record: AccountRecord,
  step: (
    parsed: Parsed,
  ) => { readonly done: AccountRecord | null } | { readonly write: Uint8Array | null },
): Promise<AccountRecord | "removed" | null> {
  for (let round = 0; round < maxWriteRounds; round++) {
    const bytes = await store.get("account");
    if (bytes === null) return null;
    let next: Uint8Array | null = null;
    try {
      const parsed = parseRecord(bytes);
      if (parsed.info.id !== record.id) return null;
      const made = step(parsed);
      if ("done" in made) return made.done;
      next = made.write;
      if (await store.replace("account", bytes, next)) {
        return next === null ? "removed" : infoOf(next);
      }
    } finally {
      bytes.fill(0);
      next?.fill(0);
    }
  }
  throw new AccountRecordChangedError();
}

/**
 * Deletes a damaged account record, in any state, once the app chooses to.
 * `snapshot` is the value the app read with `store.get("account")`.
 *
 * The helper checks the snapshot's structure and checksum, the public half of
 * the root key, the session with its account, and any enrolment body. It does
 * not open the root key that the record may hold. It deletes only the bytes it
 * validated, and only after a deterministic damage check fails.
 *
 * It returns whether it deleted: `false` for an intact record or if the
 * store no longer holds exactly these bytes. A record made for another hub
 * fails with `wrong_hub`, and a failure of the module that is not a damage
 * check, such as `unexpected`, passes through. `snapshot` is not changed.
 *
 * A damaged record can still hold a key the app can recover by other
 * means, so the app keeps the bytes it needs before it calls this.
 */
export async function discardDamagedAccountRecord(
  crypto: WhitespaceCrypto,
  store: SecretStore,
  hubRootKey: Uint8Array,
  snapshot: Uint8Array,
): Promise<boolean> {
  checkHubKey(crypto, hubRootKey);
  if (!(snapshot instanceof Uint8Array)) throw new CryptoError("invalid_input");
  // The store compares against this private copy, so a change to
  // `snapshot` after the check cannot change what is deleted.
  const copy = new Uint8Array(snapshot);
  try {
    try {
      checkKeys(crypto, hubRootKey, parseRecord(copy));
      return false;
    } catch (error: unknown) {
      if (!(error instanceof AccountRecordDamagedError)) throw error;
    }
    return await store.replace("account", copy, null);
  } finally {
    copy.fill(0);
  }
}

/**
 * The root key while the record holds it, to show its phrase or to sign with
 * it. `null` if the store holds no record, a `pending` one, or one whose
 * root key only the phrase has. The caller disposes it. A key that is not the
 * one of the public half beside it makes the record damaged: the app trusts
 * that half at each start, without opening the key.
 */
export async function loadRootKey(
  crypto: WhitespaceCrypto,
  store: SecretStore,
): Promise<RootKey | null> {
  return withRecord(store, (parsed) =>
    parsed.info.state === "pending" || parsed.info.rootKey !== "held"
      ? null
      : heldRootKey(crypto, parsed),
  );
}

function heldRootKey(crypto: WhitespaceCrypto, parsed: Parsed): RootKey {
  const rootKey = fromRecord(() => crypto.restoreRootKey(parsed.held));
  if (sameBytes(rootKey.verifyingKey, parsed.root)) return rootKey;
  rootKey.dispose();
  throw new AccountRecordDamagedError();
}

/**
 * The encoded public half of the account's root key, for
 * `ViewerState.pinOwnRootKey`. Every record has it. `null` if the store
 * holds no record or a `pending` one.
 */
export async function loadRootPublicKey(
  crypto: WhitespaceCrypto,
  store: SecretStore,
): Promise<Uint8Array | null> {
  return withRecord(store, (parsed) =>
    parsed.info.state === "pending" ? null : rootPublicOf(crypto, parsed),
  );
}

export type OpenRootKeyResult =
  /** The caller signs one statement with `rootKey` and disposes it. */
  | { readonly ok: true; readonly rootKey: RootKey }
  /** The text is no recovery phrase. */
  | { readonly ok: false; readonly step: "phrase"; readonly fault: PhraseFault }
  /** The phrase belongs to another account, or to a wallet. */
  | { readonly ok: false; readonly step: "other_root_key" }
  /** The store holds no `finalized` record. */
  | { readonly ok: false; readonly step: "not_signed_in" };

/**
 * Opens the root key of the signed-in account from the phrase the person
 * typed, for one action: deleting the account or blocking a device. It
 * stores nothing and sends nothing.
 */
export async function openRootKey(
  crypto: WhitespaceCrypto,
  store: SecretStore,
  phrase: string,
): Promise<OpenRootKeyResult> {
  const own = await withRecord(store, (parsed) =>
    parsed.info.state === "finalized" ? rootPublicOf(crypto, parsed) : null,
  );
  if (own === null) return { ok: false, step: "not_signed_in" };
  const reading = crypto.readPhrase(phrase);
  if (!reading.ok) return { ok: false, step: "phrase", fault: reading.fault };
  if (sameBytes(reading.rootKey.verifyingKey, own)) return reading;
  reading.rootKey.dispose();
  return { ok: false, step: "other_root_key" };
}

/** What `read` takes from the stored record, or `null` if there is none. */
export async function withRecord<T>(
  store: SecretStore,
  read: (parsed: Parsed) => T | null,
): Promise<T | null> {
  const bytes = await store.get("account");
  if (bytes === null) return null;
  try {
    return read(parseRecord(bytes));
  } finally {
    bytes.fill(0);
  }
}

/**
 * The session of a `finalized` account record, or `null` if the store holds
 * no record or one in another state. Fails with `wrong_hub` if it belongs
 * to another hub.
 */
export async function loadSession(
  crypto: WhitespaceCrypto,
  store: SecretStore,
  hubRootKey: Uint8Array,
): Promise<Session | null> {
  checkHubKey(crypto, hubRootKey);
  return withRecord(store, (parsed) => {
    if (parsed.info.state !== "finalized") return null;
    const { session } = openKeys(crypto, hubRootKey, parsed);
    if (session === null) throw new AccountRecordDamagedError();
    return session;
  });
}

/**
 * Checks the hub key the caller supplied, outside the record checks, so an
 * invalid key fails with its own code and is never taken for a damaged
 * record.
 */
export function checkHubKey(crypto: WhitespaceCrypto, hubRootKey: Uint8Array): void {
  if (!(hubRootKey instanceof Uint8Array)) throw new CryptoError("invalid_input");
  crypto.hubAudience(hubRootKey);
}

/**
 * The codes with which the module rejects stored bytes deterministically: a
 * stored key form that does not load (`state_corrupt`, `wrong_key_kind`),
 * and a certificate that fails the checks of identity protocol section 8.
 * `not_yet_valid` counts only for the stored certificate, which is checked
 * against the latest time, so `openKeys` adds it there.
 */
const damageCodes: ReadonlySet<ErrorCode> = new Set<ErrorCode>([
  "state_corrupt",
  "wrong_key_kind",
  "malformed",
  "over_limit",
  "unknown_version",
  "unknown_critical_extension",
  "unsupported_algorithm",
  "wrong_structure_type",
  "wrong_signer",
  "bad_signature",
  "wrong_account",
]);

/**
 * Restores a key from the record. Only a code of `damageCodes`, or
 * `alsoDamage`, makes the record damaged. Any other failure, such as
 * `unexpected` from a trap in the module or `wrong_hub` for a session of
 * another hub, passes through, so it never authorizes deleting the record.
 * The hub key was checked before.
 */
function fromRecord<T>(restore: () => T, alsoDamage?: ErrorCode): T {
  try {
    return restore();
  } catch (error: unknown) {
    if (
      error instanceof CryptoError &&
      (damageCodes.has(error.code) || error.code === alsoDamage)
    ) {
      throw new AccountRecordDamagedError();
    }
    throw error;
  }
}

/**
 * The encoded public half of a parsed record's root key, in a copy. One that
 * does not load makes the record damaged.
 */
export function rootPublicOf(crypto: WhitespaceCrypto, parsed: Parsed): Uint8Array {
  fromRecord(() => keyIdOf(crypto, parsed.root), "invalid_input");
  return parsed.root.slice();
}

/** The key id of an encoded root key. A hub's audience is its root key's key id. */
export function keyIdOf(crypto: WhitespaceCrypto, rootPublic: Uint8Array): string {
  return toHex(crypto.hubAudience(rootPublic));
}

interface Keys {
  readonly rootPublic: Uint8Array;
  /** `null` for a `signed_out` record. */
  readonly session: Session | null;
}

/**
 * Loads the keys of a parsed record and checks that they belong to it: the
 * session is for the record's account, and an enrolment body is exactly the
 * one this session builds from its certificate, with the terms the record
 * names, so the certificate is signed by this root key for this account and
 * this device key.
 */
export function openKeys(crypto: WhitespaceCrypto, hubRootKey: Uint8Array, parsed: Parsed): Keys {
  const rootPublic = rootPublicOf(crypto, parsed);
  if (parsed.info.state === "signed_out") return { rootPublic, session: null };
  let session: Session | undefined;
  try {
    session = fromRecord(() => crypto.restoreSession(parsed.device, hubRootKey));
    if (session.accountText !== parsed.info.account) throw new AccountRecordDamagedError();
    const body = parsed.body;
    if (body !== null) {
      // Base64url without padding, as the module writes it, so decoding
      // cannot fail.
      if (!/^[A-Za-z0-9_-]*$/.test(body.certificate) || body.certificate.length % 4 === 1) {
        throw new AccountRecordDamagedError();
      }
      const own = session;
      // The certificate check is only that it is not from the future, so
      // the latest time leaves the signature, account and key checks. A
      // certificate from after that time is damaged.
      const rebuilt = fromRecord(() => {
        const certificate = fromBase64(body.certificate);
        const latest = unixSeconds(maxUnixSeconds);
        return "account" in body
          ? {
              ...own.createAccountBody(certificate, rootPublic, latest),
              ...(body.terms && { terms: body.terms }),
            }
          : own.addDeviceBody(certificate, rootPublic, latest);
      }, "not_yet_valid");
      if (JSON.stringify(rebuilt) !== JSON.stringify(body)) throw new AccountRecordDamagedError();
    }
    return { rootPublic, session };
  } catch (error: unknown) {
    session?.dispose();
    throw error;
  }
}

/** Checks that the keys of a parsed record load and belong to it, and releases them. */
function checkKeys(crypto: WhitespaceCrypto, hubRootKey: Uint8Array, parsed: Parsed): void {
  openKeys(crypto, hubRootKey, parsed).session?.dispose();
}

/**
 * The body that enrols the device key, which also says at which route: an
 * account's first device names the account in it (`POST
 * /identity/accounts`), and a device that signs in to an existing account
 * does not (`POST /identity/accounts/{account}/certificates`).
 */
type EnrolmentBody = NewAccountBody | NewCertificateBody;

type Acceptance = NonNullable<NewAccountBody["terms"]>;

/** The keys, the body and the parsed bytes of the record a call works on. */
interface Held {
  /** 64 lowercase hex digits. */
  readonly rootKeyId: string;
  readonly session: Session;
  readonly body: EnrolmentBody;
  /** The record as the call read or wrote it. */
  readonly parsed: Parsed;
}

export function transportOf(options: Pick<CreateAccountOptions, "fetch">): {
  fetch?: FetchFunction;
} {
  return options.fetch === undefined ? {} : { fetch: options.fetch };
}

async function submit(
  options: CreateAccountOptions,
  held: Held,
  firstAttempt: boolean,
): Promise<EnrolmentResult> {
  const { store } = options;
  const { body } = held;
  const send: FetchFunction = options.fetch ?? ((input, init) => fetch(input, init));
  // The client builds and signs the request before it calls fetch, and
  // calls it once. So the attempt is recorded only for a request that is
  // about to leave, and a refusal to record it stops the request.
  const seen: { reachedFetch: boolean; refusal?: { readonly error: unknown } } = {
    reachedFetch: false,
  };
  const guarded: FetchFunction = async (input, init) => {
    seen.reachedFetch = true;
    try {
      await recordAttempt(store, held);
    } catch (error: unknown) {
      seen.refusal = { error };
      throw error;
    }
    return send(input, init);
  };
  const signer = held.session.signer(options.clock ?? systemClock);
  const config = {
    baseUrl: options.baseUrl,
    // The signer draws a new nonce and reads the clock for every request.
    signer,
    allowCleartextSigning: options.allowCleartextSigning === true,
  };
  const creating = createApiClient({ ...config, fetch: guarded });
  const created =
    "account" in body
      ? await creating.post("/identity/accounts", { body })
      : await creating.post("/identity/accounts/{account}/certificates", {
          path: { account: held.session.accountText },
          body,
        });
  if (seen.refusal !== undefined) throw seen.refusal.error;

  if (!created.ok) {
    const record = await currentRecord(store, held.parsed.info.id);
    const { error } = created;
    if (!("account" in body) && error instanceof ApiProblem && error.is("account_deleted")) {
      // Another call finished this sign-in, so its record stands.
      if ((await giveUp(store, record)) === null) throw new AccountRecordChangedError();
      return { ok: false, step: "deleted", error };
    }
    const outcome = firstAttempt && !seen.reachedFetch ? "not_sent" : "unknown";
    return { ok: false, step: "account", outcome, record, error };
  }

  const mismatch = acknowledgementMismatch(created.data, held);
  if (mismatch !== null) {
    const record = await currentRecord(store, held.parsed.info.id);
    const error = new AcknowledgementError(created.status, mismatch);
    return { ok: false, step: "account", outcome: "unknown", record, error };
  }

  const record = await acknowledge(store, held);
  // The client the app gets records no attempts.
  const client = createApiClient({ ...config, ...transportOf(options) });
  return { ok: true, record, session: held.session, client };
}

/** How many writes a helper makes at most, the first one included. */
const maxWriteRounds = 32;

/** Reads the record of `id` again, also checking that it holds the held keys. */
async function reread(
  store: SecretStore,
  held: Held,
): Promise<{ bytes: Uint8Array; parsed: Parsed }> {
  const bytes = await store.get("account");
  if (bytes === null) throw new AccountRecordChangedError();
  try {
    const parsed = parseRecord(bytes);
    if (parsed.info.id !== held.parsed.info.id) throw new AccountRecordChangedError();
    return { bytes, parsed };
  } catch (error: unknown) {
    bytes.fill(0);
    throw error;
  }
}

/** Whether `parsed` holds the keys and the enrolment body of `held`. */
function sameKeys(parsed: Parsed, held: Held): boolean {
  return (
    sameBytes(parsed.root, held.parsed.root) &&
    sameBytes(parsed.held, held.parsed.held) &&
    sameBytes(parsed.device, held.parsed.device) &&
    sameBytes(parsed.json, held.parsed.json)
  );
}

/**
 * Records one more attempt in the held record, with a compare-and-write on
 * the version the call holds. A concurrent sender's write makes it try
 * again on the current version. A record that is gone, replaced, or no
 * longer sendable throws `AccountRecordChangedError`, and nothing is sent.
 */
async function recordAttempt(store: SecretStore, held: Held): Promise<void> {
  let expected = encode(held.parsed.header, partsOf(held.parsed));
  try {
    for (let write = 1; ; write++) {
      const next = reencode(parseRecord(expected), { attempt: true });
      try {
        if (await store.replace("account", expected, next)) return;
      } finally {
        next.fill(0);
      }
      // The last write failed: no read follows, so nothing hides this error.
      if (write === maxWriteRounds) throw new AccountRecordChangedError();
      expected.fill(0);
      const current = await reread(store, held);
      expected = current.bytes;
      const { state } = current.parsed.info;
      if ((state !== "pending" && state !== "acknowledged") || !sameKeys(current.parsed, held)) {
        throw new AccountRecordChangedError();
      }
    }
  } finally {
    expected.fill(0);
  }
}

/**
 * Moves the held record to `acknowledged`. It reads the current version
 * first, so a record that was discarded or replaced in the meantime throws
 * `AccountRecordChangedError`, and a record that another call acknowledged
 * or finalized is returned as it is now.
 */
async function acknowledge(store: SecretStore, held: Held): Promise<AccountRecord> {
  for (let round = 0; round < maxWriteRounds; round++) {
    const { bytes, parsed } = await reread(store, held);
    let next: Uint8Array | undefined;
    try {
      const { state } = parsed.info;
      if (state === "acknowledged" || state === "finalized") return parsed.info;
      if (state !== "pending" || !sameKeys(parsed, held)) throw new AccountRecordChangedError();
      next = reencode(parsed, { state: "acknowledged" });
      if (await store.replace("account", bytes, next)) return infoOf(next);
    } finally {
      bytes.fill(0);
      next?.fill(0);
    }
  }
  throw new AccountRecordChangedError();
}

/**
 * The current version of the record `id`, for a failure result. Fails if
 * the record is gone or another one took its place. A later write can still
 * change it before the app acts on it.
 */
async function currentRecord(store: SecretStore, id: string): Promise<AccountRecord> {
  const current = await readAccountRecord(store);
  if (current === null || current.id !== id) throw new AccountRecordChangedError();
  return current;
}

/**
 * Why `data` does not acknowledge the held account, or `null` if it does.
 * Matching catches malformed and unrelated answers. It does not
 * authenticate the hub.
 */
function acknowledgementMismatch(data: unknown, held: Held): AcknowledgementReason | null {
  if (typeof data !== "object" || data === null) return "invalid_shape";
  const answer = data as {
    account?: unknown;
    root_key_id?: unknown;
    device_key_id?: unknown;
    key_id?: unknown;
    recorded_at?: unknown;
  };
  // The answer to a new device of an existing account names only the device
  // key, and a key id names at most one account (identity section 6).
  const fields =
    "account" in held.body
      ? answer
      : {
          account: held.parsed.info.account,
          root_key_id: held.rootKeyId,
          device_key_id: answer.key_id,
          recorded_at: answer.recorded_at,
        };
  const hex = (value: unknown, length: number) =>
    typeof value === "string" && value.length === length && /^[0-9a-f]*$/.test(value);
  if (
    !hex(fields.account, 32) ||
    !hex(fields.root_key_id, 64) ||
    !hex(fields.device_key_id, 64) ||
    // An unsigned integer that JSON parsing kept exactly.
    !Number.isSafeInteger(fields.recorded_at) ||
    (fields.recorded_at as number) < 0
  ) {
    return "invalid_shape";
  }
  if (fields.account !== held.parsed.info.account) return "wrong_account";
  if (fields.root_key_id !== held.rootKeyId) return "wrong_root_key";
  if (fields.device_key_id !== toHex(held.session.deviceKeyId)) return "wrong_device_key";
  return null;
}

// The account record. Local storage, not a protocol structure:
//
// | Bytes | Field |
// |-------|-------|
// | 4 | magic, ASCII `wsac` |
// | 1 | format version, 6 |
// | 1 | state: 1 pending, 2 acknowledged, 3 finalized, 4 signed out |
// | 16 | record id |
// | 4 | revision |
// | 4 | attempts |
// | 16 | account id |
// | 1 | the root key's place: 1 held, 2 phrase only |
// | 4 + n | the root key's encoded public half |
// | 4 + n | the root key's stored form if held, else empty |
// | 4 + n | the session's stored form; empty once signed out |
// | 4 + n | the enrolment body (`EnrolmentBody`), UTF-8 JSON; empty once finalized |
// | 4 + n | the root key change (`StoredReplacement`) or the list of openers (`StoredLeaving`) under way, UTF-8 JSON, or empty |
// | 4 | CRC-32 of every byte before it |
//
// Lengths, the revision, the attempts and the checksum are big-endian
// `u32`. The checksum finds accidental damage, such as a changed seed byte
// that would still load. It is computed in JavaScript, so it copies no
// secret into WebAssembly memory. It does not stop a deliberate change,
// which a writer of the store could make in any case.
//
// A record of an earlier format version reads as damaged. No release wrote
// one, so nothing converts it.

const magic = [0x77, 0x73, 0x61, 0x63];
const formatVersion = 6;
const headerLength = 4 + 1 + 1 + 16 + 4 + 4 + 16 + 1;
const checksumLength = 4;
const states: readonly AccountState[] = ["pending", "acknowledged", "finalized", "signed_out"];
const places: readonly RootKeyPlace[] = ["held", "phrase_only"];
const maxCounter = 0xffff_ffff;

/**
 * The writes a record in each state may still need: acknowledge, finalize
 * and one more while it holds the root key, which signs out or forgets the
 * root key. Every write keeps that many revisions free, so an attempt can
 * never use up the revisions that the later ones need. Without the root key
 * the last one is not needed: signing out then removes the record. A record
 * with a root key change or a list under way needs one more, which drops it.
 */
const laterWrites: Readonly<Record<AccountState, number>> = {
  pending: 3,
  acknowledged: 2,
  finalized: 1,
  signed_out: 0,
};

interface Header {
  readonly id: Uint8Array;
  readonly revision: number;
  readonly attempts: number;
  readonly state: AccountState;
  readonly account: Uint8Array;
  readonly rootKey: RootKeyPlace;
}

const crcTable = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb8_8320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  return table;
})();

/** CRC-32 (IEEE 802.3) of `bytes`. */
function crc32(bytes: Uint8Array): number {
  let c = 0xffff_ffff;
  for (const byte of bytes) c = (crcTable[(c ^ byte) & 0xff] ?? 0) ^ (c >>> 8);
  return (c ^ 0xffff_ffff) >>> 0;
}

export function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  let difference = 0;
  for (let i = 0; i < a.length; i++) difference |= (a[i] ?? 0) ^ (b[i] ?? 0);
  return difference === 0;
}

function encode(header: Header, parts: readonly Uint8Array[]): Uint8Array {
  const body = parts.reduce((sum, part) => sum + 4 + part.length, 0);
  const out = new Uint8Array(headerLength + body + checksumLength);
  const view = new DataView(out.buffer);
  out.set(magic, 0);
  out[4] = formatVersion;
  out[5] = states.indexOf(header.state) + 1;
  out.set(header.id, 6);
  view.setUint32(22, header.revision);
  view.setUint32(26, header.attempts);
  out.set(header.account, 30);
  out[46] = places.indexOf(header.rootKey) + 1;
  let at = headerLength;
  for (const part of parts) {
    view.setUint32(at, part.length);
    out.set(part, at + 4);
    at += 4 + part.length;
  }
  view.setUint32(at, crc32(out.subarray(0, at)));
  return out;
}

function encodeRecord(
  header: Header,
  rootKey: RootKey,
  session: Session,
  body: EnrolmentBody,
): Uint8Array {
  let held: Uint8Array | undefined;
  let device: Uint8Array | undefined;
  try {
    held = header.rootKey === "held" ? rootKey.exportForDeviceStorage() : new Uint8Array();
    device = session.exportForDeviceStorage();
    return encode(header, [rootKey.verifyingKey, held, device, jsonOf(body), new Uint8Array()]);
  } finally {
    held?.fill(0);
    device?.fill(0);
  }
}

/**
 * A signed root key change, from before it is sent until the directory decides.
 * No key can be read from it. The salt in `email` is for the hub alone.
 */
export interface StoredReplacement {
  /** The envelope, base64url. */
  readonly change: string;
  /** The key id of the new root key, 64 lowercase hex digits. */
  readonly root_key_id: string;
  /** The signed at of the envelope. */
  readonly signed_at: number;
  /** The new root key's statement of the key for backups, base64url, and the hash of that key. */
  readonly backup: { readonly statement: string; readonly recipient: string };
  /** The keys of the backups so far, sealed for the new root key, base64url (section 21.8). */
  readonly earlier_backups: string;
  /** What the account's openers get, if it has any. The copies are sealed to them. */
  readonly openers?: {
    readonly list: string;
    readonly shares: readonly string[];
    /** The new root key's public half, base64url, with which an opener opens its copy. */
    readonly root_key: string;
    /** The id in hex of the one that opened its copy here, before the change was stored. */
    readonly opened?: string;
  };
  /** Nobody has a phrase of the new root key, so an opener alone opens the account. */
  readonly only_openers?: true;
  /** What the new root key says of the email address, if the account has one, base64url. */
  readonly email?: { readonly consent: string; readonly salt: string };
  /** Nobody could read that address, so the new root key says nothing of it. */
  readonly address_unread?: true;
}

/** The signed list without the last opener, base64url, until the hub took or refused it. */
interface StoredLeaving {
  readonly leaving: string;
}

export interface Parsed {
  readonly info: AccountRecord;
  readonly header: Header;
  /** The root key's public half, a view into the parsed bytes as the next ones. */
  readonly root: Uint8Array;
  /** The root key's stored form, or empty. */
  readonly held: Uint8Array;
  readonly device: Uint8Array;
  readonly json: Uint8Array;
  /** The enrolment body, or `null` once finalized. */
  readonly body: EnrolmentBody | null;
  /** The bytes of `replacement` or `leaving`, a view as well. Never both are there. */
  readonly replacing: Uint8Array;
  readonly replacement: StoredReplacement | null;
  /** The list in `StoredLeaving`. The record holds the root key then. */
  readonly leaving: string | null;
}

function partsOf(parsed: Parsed): Uint8Array[] {
  return [parsed.root, parsed.held, parsed.device, parsed.json, parsed.replacing];
}

function jsonOf(value: EnrolmentBody | StoredReplacement | StoredLeaving): Uint8Array {
  return new TextEncoder().encode(JSON.stringify(value));
}

/**
 * The next version of a parsed record: the next revision, with the given
 * changes. `attempt` counts one more attempt, and with `rootPublic` the
 * record holds no root key any more, with `held` this stored form of it.
 * `replacement` stores a root key change, and `null` drops what is under way.
 * A change does not take the place of a list without the last opener, which may
 * be on its way: that throws `AccountRecordChangedError`. `leaving` stores such a list.
 */
export function reencode(
  parsed: Parsed,
  change: {
    readonly state?: AccountState;
    readonly attempt?: boolean;
    readonly rootPublic?: Uint8Array;
    readonly held?: Uint8Array;
    readonly device?: Uint8Array;
    readonly json?: Uint8Array;
    readonly replacement?: StoredReplacement | null;
    readonly leaving?: string;
  },
): Uint8Array {
  const { header } = parsed;
  const state = change.state ?? header.state;
  const revision = header.revision + 1;
  const attempts = header.attempts + (change.attempt === true ? 1 : 0);
  const held = change.held ?? (change.rootPublic === undefined ? parsed.held : new Uint8Array());
  const rootKey = held.length === 0 ? "phrase_only" : "held";
  const { replacement, leaving } = change;
  if (replacement && parsed.leaving !== null) throw new AccountRecordChangedError();
  const underWay = leaving === undefined ? replacement : { leaving };
  const replacing =
    underWay === undefined
      ? parsed.replacing
      : underWay === null
        ? new Uint8Array()
        : jsonOf(underWay);
  const later =
    laterWrites[state] - (rootKey === "held" ? 0 : 1) + (replacing.length === 0 ? 0 : 1);
  if (revision + later > maxCounter || attempts > maxCounter) {
    throw new RangeError("the account record's counters are at their limit");
  }
  const next: Header = { ...header, state, revision, attempts, rootKey };
  return encode(next, [
    change.rootPublic ?? parsed.root,
    held,
    change.device ?? parsed.device,
    change.json ?? parsed.json,
    replacing,
  ]);
}

/** Whether `error` is named `name`, also if it comes from another realm. */
function isNamed(error: unknown, name: string): boolean {
  return (error as { name?: unknown } | null)?.name === name;
}

/**
 * The UTF-8 JSON of an enrolment body. Only invalid UTF-8 (a `TypeError`
 * from the decoder) and invalid JSON (a `SyntaxError` from the parser) make
 * the record damaged. Any other failure, such as a `RangeError`, passes
 * through. The names are compared because the decoder of Node can throw
 * errors of another realm.
 */
function parseJson(json: Uint8Array): unknown {
  let text: string;
  try {
    text = new TextDecoder("utf-8", { fatal: true }).decode(json);
  } catch (error: unknown) {
    if (isNamed(error, "TypeError")) throw new AccountRecordDamagedError();
    throw error;
  }
  try {
    return JSON.parse(text);
  } catch (error: unknown) {
    if (isNamed(error, "SyntaxError")) throw new AccountRecordDamagedError();
    throw error;
  }
}

function isReplacement(value: unknown): value is StoredReplacement {
  return (
    typeof value === "object" &&
    value !== null &&
    "change" in value &&
    typeof value.change === "string" &&
    "root_key_id" in value &&
    typeof value.root_key_id === "string" &&
    "signed_at" in value &&
    Number.isSafeInteger(value.signed_at) &&
    "backup" in value &&
    typeof value.backup === "object" &&
    value.backup !== null &&
    "statement" in value.backup &&
    typeof value.backup.statement === "string" &&
    "recipient" in value.backup &&
    typeof value.backup.recipient === "string" &&
    (!("openers" in value) || isSealed(value.openers)) &&
    (!("email" in value) || isAddress(value.email))
  );
}

function isLeaving(value: unknown): value is StoredLeaving {
  return (
    typeof value === "object" &&
    value !== null &&
    "leaving" in value &&
    typeof value.leaving === "string"
  );
}

function isAddress(value: unknown): boolean {
  return (
    typeof value === "object" &&
    value !== null &&
    "consent" in value &&
    typeof value.consent === "string" &&
    "salt" in value &&
    typeof value.salt === "string"
  );
}

function isSealed(value: unknown): boolean {
  return (
    typeof value === "object" &&
    value !== null &&
    "list" in value &&
    typeof value.list === "string" &&
    "root_key" in value &&
    typeof value.root_key === "string" &&
    "shares" in value &&
    Array.isArray(value.shares) &&
    value.shares.every((share: unknown) => typeof share === "string") &&
    (!("opened" in value) || typeof value.opened === "string")
  );
}

function infoOf(bytes: Uint8Array): AccountRecord {
  return parseRecord(bytes).info;
}

/**
 * Parses a record. Bytes that break the layout or fail the checksum throw
 * `AccountRecordDamagedError`. Any other failure passes through.
 */
function parseRecord(bytes: Uint8Array): Parsed {
  const damaged = () => new AccountRecordDamagedError();
  const length = bytes.length;
  if (length < headerLength + checksumLength) throw damaged();
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const checked = length - checksumLength;
  if (view.getUint32(checked) !== crc32(bytes.subarray(0, checked))) throw damaged();
  if (magic.some((b, i) => bytes[i] !== b) || bytes[4] !== formatVersion) throw damaged();
  const state = states[(bytes[5] ?? 0) - 1];
  const rootKey = places[(bytes[46] ?? 0) - 1];
  if (state === undefined || rootKey === undefined) throw damaged();
  if (state === "signed_out" && rootKey !== "held") throw damaged();
  const header: Header = {
    id: bytes.subarray(6, 22),
    revision: view.getUint32(22),
    attempts: view.getUint32(26),
    state,
    account: bytes.subarray(30, 46),
    rootKey,
  };
  const parts: Uint8Array[] = [];
  let at = headerLength;
  for (let i = 0; i < 5; i++) {
    if (at + 4 > checked) throw damaged();
    const partLength = view.getUint32(at);
    if (at + 4 + partLength > checked) throw damaged();
    parts.push(bytes.subarray(at + 4, at + 4 + partLength));
    at += 4 + partLength;
  }
  const [root, held, device, json, replacing] = parts;
  if (at !== checked || !root || !held || !device || !json || !replacing) throw damaged();
  if (root.length === 0 || (held.length === 0) !== (rootKey === "phrase_only")) throw damaged();
  if ((device.length === 0) !== (state === "signed_out")) throw damaged();
  const account = toHex(header.account);
  let body: EnrolmentBody | null = null;
  if (state === "finalized" || state === "signed_out") {
    if (json.length !== 0) throw damaged();
  } else {
    const value = parseJson(json);
    if (typeof value !== "object" || value === null) throw damaged();
    const fields = value as { account?: unknown; certificate?: unknown };
    if (typeof fields.certificate !== "string") throw damaged();
    if ("account" in fields && fields.account !== account) throw damaged();
    body = value as EnrolmentBody;
  }
  let replacement: StoredReplacement | null = null;
  let leaving: string | null = null;
  if (replacing.length !== 0) {
    if (state !== "finalized") throw damaged();
    const value = parseJson(replacing);
    if (isReplacement(value)) replacement = value;
    else if (rootKey === "held" && isLeaving(value)) leaving = value.leaving;
    else throw damaged();
  }
  const info: AccountRecord = Object.freeze({
    id: toHex(header.id),
    revision: header.revision,
    attempts: header.attempts,
    state,
    rootKey,
    account,
    replacing: replacement !== null,
  });
  return { info, header, root, held, device, json, body, replacing, replacement, leaving };
}
