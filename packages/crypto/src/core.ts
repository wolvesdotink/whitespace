// The typed API over the WebAssembly module of crates/ws-ffi.
//
// Each class here holds the module's object in a private field and gives
// out only bytes, strings, numbers and plain objects. Records the module
// returns (signed statements, posts, verified posts) are copied into frozen
// plain objects and the module's object is freed at once. Only the keys
// and the viewer state stay in WebAssembly memory, until `dispose()` or
// until the garbage collector frees them.

import type { components, SignatureInput, Signer } from "@whitespace/api-client";
import { toHex } from "./bytes.ts";
import { CryptoError, call, type ErrorCode, errorCodes } from "./errors.ts";
import type * as wasm from "./generated/ws_ffi.js";

type Schemas = components["schemas"];
export type ReservationBody = Schemas["ReservationRequest"];
export type NewAccountBody = Schemas["NewAccount"];
export type NewCertificateBody = Schemas["NewCertificate"];
export type NewPostBody = Schemas["NewPost"];
export type NewRevocationBody = Schemas["NewRevocation"];
export type NewSignOutBody = Schemas["NewSignOut"];
export type NewAccountDeletionBody = Schemas["NewAccountDeletion"];
export type NewExportBody = Schemas["NewExport"];

/** The module's exports that this file uses. */
export type Module = typeof wasm;

declare const unixSecondsBrand: unique symbol;

/**
 * Whole seconds since the Unix epoch. A plain number does not fit where this
 * type is asked for: make one with `unixSeconds` or `unixSecondsFromMillis`,
 * so a reading of `Date.now()` in milliseconds cannot pass for seconds.
 */
export type UnixSeconds = number & { readonly [unixSecondsBrand]: true };

/**
 * The latest time the TypeScript cryptographic API and WebAssembly adapter
 * accept is 9999-12-31T23:59:59Z. Every reading
 * of `Date.now()` since 1978 is above it, so milliseconds given as seconds
 * fail instead of being signed.
 */
export const maxUnixSeconds = 253_402_300_799;

/**
 * Checks that `value` is whole seconds from 0 to `maxUnixSeconds` and marks
 * it as such. Values outside that range and values that are not numbers fail with `invalid_input`.
 */
export function unixSeconds(value: number): UnixSeconds {
  if (
    typeof value !== "number" ||
    !Number.isInteger(value) ||
    value < 0 ||
    value > maxUnixSeconds
  ) {
    throw new CryptoError("invalid_input");
  }
  return value as UnixSeconds;
}

/** Milliseconds since the Unix epoch, such as `Date.now()`, rounded down to seconds. */
export function unixSecondsFromMillis(millis: number): UnixSeconds {
  if (!Number.isFinite(millis)) throw new CryptoError("invalid_input");
  return unixSeconds(Math.floor(millis / 1000));
}

/**
 * Reads a clock in whole seconds since the Unix epoch. The functions that
 * sign take the time as an argument, so a caller that corrects its device
 * clock against the hub's `Date` header (identity protocol section 13)
 * passes the corrected time.
 */
export type Clock = () => UnixSeconds;

/** The device clock, rounded down to whole seconds. */
export const systemClock: Clock = () => unixSecondsFromMillis(Date.now());

/**
 * Checks that `text` is well-formed UTF-16 before it goes to the module. The
 * glue encodes strings with `TextEncoder`, which would turn a lone surrogate
 * into U+FFFD, so the module would sign another text than the caller gave.
 */
function wellFormed(text: string): string {
  if (typeof text !== "string") throw new CryptoError("invalid_input");
  for (let i = 0; i < text.length; i++) {
    const unit = text.charCodeAt(i);
    if (unit >= 0xd800 && unit <= 0xdbff) {
      const next = text.charCodeAt(i + 1);
      if (!(next >= 0xdc00 && next <= 0xdfff)) throw new CryptoError("invalid_input");
      i++;
    } else if (unit >= 0xdc00 && unit <= 0xdfff) {
      throw new CryptoError("invalid_input");
    }
  }
  return text;
}

/**
 * A plain copy of `value` in the JavaScript heap. A plain copy avoids
 * caller-supplied conversions in the generated glue.
 */
function plainCopy(value: Uint8Array): Uint8Array {
  if (!(value instanceof Uint8Array)) throw new CryptoError("invalid_input");
  return new Uint8Array(value);
}

/** Runs `use` with a plain copy of the secret `stored` and wipes the copy. */
function withSecret<T>(stored: Uint8Array, use: (copy: Uint8Array) => T): T {
  const copy = plainCopy(stored);
  try {
    return use(copy);
  } finally {
    copy.fill(0);
  }
}

const inspect = Symbol.for("nodejs.util.inspect.custom");

// Only this module can make the classes below, so every instance holds an
// object of the loaded module.
const token = Symbol("ws-ffi");

function check(given: symbol): void {
  if (given !== token) throw new TypeError("use loadCrypto() to make this object");
}

function parse<T>(json: string, keys: readonly (keyof T & string)[]): T {
  const value: unknown = JSON.parse(json);
  if (typeof value !== "object" || value === null) throw new TypeError("not an object");
  for (const key of keys) {
    if (typeof (value as Record<string, unknown>)[key] !== "string") {
      throw new TypeError(`missing ${key}`);
    }
  }
  return Object.freeze(value as T);
}

/** An envelope and the JSON body of the route that takes it. */
export interface SignedStatement<B> {
  readonly envelope: Uint8Array;
  readonly body: B;
}

/** A signed post and the body of `PUT /posts/{post_id}`. */
export interface SignedPost {
  readonly envelope: Uint8Array;
  /** 33 bytes. */
  readonly postId: Uint8Array;
  /** 66 lowercase hex digits, the `{post_id}` of the route. */
  readonly postIdText: string;
  readonly body: NewPostBody;
}

/** One block of a verified post. */
export interface PostBlock {
  readonly kind: "text" | "image" | "unsupported";
  readonly typeCode: number;
  readonly text: string | null;
  /** The content id of an image's original, hex. */
  readonly imageOriginal: string | null;
  readonly aspectRatio: number | null;
  readonly altText: string | null;
}

/** A post that passed the checks of posts protocol section 11. */
export interface VerifiedPost {
  readonly postId: Uint8Array;
  readonly postIdText: string;
  readonly account: Uint8Array;
  readonly accountText: string;
  readonly signerKeyId: Uint8Array;
  /** What the creator's device says. */
  readonly createdAt: UnixSeconds;
  /** When the hub first received the post. */
  readonly receivedAt: UnixSeconds;
  /** When the hub published the post. */
  readonly publishedAt: UnixSeconds;
  readonly language: string | null;
  readonly paidPartnership: boolean;
  readonly blocks: readonly PostBlock[];
}

/** What `ViewerState.verifyPost` checks. */
export interface PostToVerify {
  /** The publication record, as `GET /posts/{post_id}` returns it, decoded. */
  readonly record: Uint8Array;
  /** The post envelope, decoded. */
  readonly post: Uint8Array;
  /** The media manifest, for a post with images. */
  readonly manifest?: Uint8Array;
  /** Key standing answers for the signing device key. */
  readonly standings: readonly Uint8Array[];
  /** The post id the viewer asked for, if it asked for one. */
  readonly requestedPost?: Uint8Array;
  /** The account the viewer asked for, if it asked for one. */
  readonly requestedAccount?: Uint8Array;
}

function statement<B>(
  made: wasm.SignedStatement,
  keys: readonly (keyof B & string)[],
): SignedStatement<B> {
  try {
    return Object.freeze({ envelope: made.envelope, body: parse<B>(made.body, keys) });
  } finally {
    made.free();
  }
}

function signedPost(made: wasm.SignedPost): SignedPost {
  try {
    return Object.freeze({
      envelope: made.envelope,
      postId: made.postId,
      postIdText: made.postIdText,
      body: parse<NewPostBody>(made.body, ["post"]),
    });
  } finally {
    made.free();
  }
}

function blockKind(kind: string): PostBlock["kind"] {
  return kind === "text" || kind === "image" ? kind : "unsupported";
}

function verifiedPost(made: wasm.VerifiedPost): VerifiedPost {
  try {
    const blocks = made.blocks.map((block) => {
      try {
        return Object.freeze({
          kind: blockKind(block.kind),
          typeCode: block.typeCode,
          text: block.text ?? null,
          imageOriginal: block.imageOriginal ?? null,
          aspectRatio: block.aspectRatio ?? null,
          altText: block.altText ?? null,
        });
      } finally {
        block.free();
      }
    });
    return Object.freeze({
      postId: made.postId,
      postIdText: made.postIdText,
      account: made.account,
      accountText: made.accountText,
      signerKeyId: made.signerKeyId,
      // The module refuses times past `maxUnixSeconds`, and this checks
      // again before the brand is given.
      createdAt: unixSeconds(made.createdAt),
      receivedAt: unixSeconds(made.receivedAt),
      publishedAt: unixSeconds(made.publishedAt),
      language: made.language ?? null,
      paidPartnership: made.paidPartnership,
      blocks: Object.freeze(blocks),
    });
  } finally {
    made.free();
  }
}

/**
 * An account root key. It reserves the account, certifies device keys and
 * revokes them. Its secret stays in WebAssembly memory: the only way out is
 * `exportForDeviceStorage`.
 */
export class RootKey {
  #key: wasm.RootKey;

  /** @internal */
  constructor(given: symbol, key: wasm.RootKey) {
    check(given);
    this.#key = key;
  }

  /** The encoded ML-DSA-87 verifying key. */
  get verifyingKey(): Uint8Array {
    return call(() => this.#key.verifyingKey());
  }

  /** The key id, 32 bytes. */
  get keyId(): Uint8Array {
    return call(() => this.#key.keyId());
  }

  /**
   * The secret key in its stored form, for the device's key storage. This is
   * the one call that gives out secret bytes. Wipe the array with `fill(0)`
   * once it is stored.
   */
  exportForDeviceStorage(): Uint8Array {
    return call(() => this.#key.exportForDeviceStorage());
  }

  /** The body of `POST /identity/reservations`. */
  reservationBody(): ReservationBody {
    return parse<ReservationBody>(
      call(() => this.#key.reservationBody()),
      ["root_key"],
    );
  }

  /** Certifies `deviceKey` (from `Session.deviceKey`) for `account`. */
  certifyDevice(account: Uint8Array, deviceKey: Uint8Array, issuedAt: UnixSeconds): Uint8Array {
    const time = unixSeconds(issuedAt);
    return call(() => this.#key.certifyDevice(account, deviceKey, time));
  }

  /** Revokes a device key. The result is the body of `POST .../revocations`. */
  revokeDevice(
    account: Uint8Array,
    deviceKeyId: Uint8Array,
    signedAt: UnixSeconds,
  ): SignedStatement<NewRevocationBody> {
    const time = unixSeconds(signedAt);
    const made = call(() => this.#key.revokeDevice(account, deviceKeyId, time));
    return statement<NewRevocationBody>(made, ["revocation"]);
  }

  /**
   * Asks the hub whose root key is `hubRootKey` to delete `account`. The
   * result is the body of `POST /identity/accounts/{account}/deletion`. The
   * hub takes it only within 300 seconds of `signedAt`, so sign anew for
   * each attempt.
   */
  deleteAccount(
    account: Uint8Array,
    hubRootKey: Uint8Array,
    signedAt: UnixSeconds,
  ): SignedStatement<NewAccountDeletionBody> {
    const time = unixSeconds(signedAt);
    const made = call(() => this.#key.deleteAccount(account, hubRootKey, time));
    return statement<NewAccountDeletionBody>(made, ["deletion"]);
  }

  /** Disposal frees the underlying handle, after which operations that require it fail. */
  dispose(): void {
    this.#key.free();
  }

  toJSON(): { readonly type: "RootKey"; readonly keyId: string } {
    return { type: "RootKey", keyId: toHex(this.keyId) };
  }

  [inspect](): string {
    return `RootKey { keyId: ${toHex(this.keyId)} }`;
  }
}

/**
 * A locally generated device key fixed to one account and to the audience
 * derived from the configured hub root key. It signs requests, posts and its
 * own sign-out, and builds enrolment bodies from verified certificates.
 */
export class Session {
  #session: wasm.Session;

  /** @internal */
  constructor(given: symbol, session: wasm.Session) {
    check(given);
    this.#session = session;
  }

  /** The account id, 16 bytes. */
  get account(): Uint8Array {
    return call(() => this.#session.account());
  }

  /** The account id, 32 lowercase hex digits. */
  get accountText(): string {
    return call(() => this.#session.accountText());
  }

  /** The audience of signed requests: the key id of the hub root key. */
  get audience(): Uint8Array {
    return call(() => this.#session.audience());
  }

  /** The encoded ML-DSA-65 device verifying key, for `RootKey.certifyDevice`. */
  get deviceKey(): Uint8Array {
    return call(() => this.#session.deviceKey());
  }

  get deviceKeyId(): Uint8Array {
    return call(() => this.#session.deviceKeyId());
  }

  /** True after a successful `signOut`: this handle's device key is gone. */
  get isSignedOut(): boolean {
    return call(() => this.#session.isSignedOut());
  }

  /**
   * The secret device key in its stored form, with the account and the hub.
   * Wipe the array with `fill(0)` once it is stored.
   */
  exportForDeviceStorage(): Uint8Array {
    return call(() => this.#session.exportForDeviceStorage());
  }

  /** The value of the `Whitespace-Signature` header for one request. */
  signRequest(input: SignatureInput, deviceTime: UnixSeconds): string {
    const method = wellFormed(input.method);
    const path = wellFormed(input.path);
    const rawQuery = wellFormed(input.rawQuery);
    const time = unixSeconds(deviceTime);
    return call(() => this.#session.signRequest(method, path, rawQuery, input.body, time));
  }

  /**
   * A signer for `createApiClient`. The signer reads `clock` once each time
   * it is invoked. The session must stay alive as long as the client uses
   * it.
   */
  signer(clock: Clock = systemClock): Signer {
    return (input) => this.signRequest(input, clock());
  }

  /**
   * The body of `POST /identity/accounts`, for the first device. It checks
   * the certificate first: signed by `rootKey`, for this account and this
   * device key.
   */
  createAccountBody(
    certificate: Uint8Array,
    rootKey: Uint8Array,
    deviceTime: UnixSeconds,
  ): NewAccountBody {
    return parse<NewAccountBody>(
      call(() => this.#session.createAccountBody(certificate, rootKey, unixSeconds(deviceTime))),
      ["account", "certificate"],
    );
  }

  /** The body of `POST /identity/accounts/{account}/certificates`. */
  addDeviceBody(
    certificate: Uint8Array,
    rootKey: Uint8Array,
    deviceTime: UnixSeconds,
  ): NewCertificateBody {
    return parse<NewCertificateBody>(
      call(() => this.#session.addDeviceBody(certificate, rootKey, unixSeconds(deviceTime))),
      ["certificate"],
    );
  }

  /**
   * Signs a post of one text block. The helper applies the text
   * construction and publish rules before signing and returns the
   * applicable validation error. A text or language with a lone surrogate
   * fails with `invalid_input`.
   */
  signTextPost(text: string, options: { language?: string; createdAt: UnixSeconds }): SignedPost {
    const checked = wellFormed(text);
    const language = options.language === undefined ? undefined : wellFormed(options.language);
    const createdAt = unixSeconds(options.createdAt);
    return signedPost(call(() => this.#session.signTextPost(checked, language, createdAt)));
  }

  /**
   * Signs the sign-out statement. The result is the body of
   * `POST /identity/accounts/{account}/sign-outs`.
   *
   * `Session.signOut` signs the statement and immediately drops this
   * handle's device key. After the hub accepts the statement,
   * `markSignedOut` can remove the stored device key from a finalized
   * record while retaining the root key. Other in-memory handles require
   * their own disposal.
   */
  signOut(deviceTime: UnixSeconds): SignedStatement<NewSignOutBody> {
    const time = unixSeconds(deviceTime);
    const made = call(() => this.#session.signOut(time));
    return statement<NewSignOutBody>(made, ["sign_out"]);
  }

  /** Disposal frees the underlying handle, after which operations that require it fail. */
  dispose(): void {
    this.#session.free();
  }

  toJSON(): { readonly type: "Session"; readonly account: string; readonly deviceKeyId: string } {
    return { type: "Session", account: this.accountText, deviceKeyId: toHex(this.deviceKeyId) };
  }

  [inspect](): string {
    return `Session { account: ${this.accountText}, deviceKeyId: ${toHex(this.deviceKeyId)} }`;
  }
}

/**
 * What one viewer knows of the key directory of one hub: hub keys, pinned
 * root keys, revocations and a time floor. Store it with
 * `exportForDeviceStorage` and restore it only from storage this device
 * trusts (directory protocol section 10.4).
 *
 * The viewer reads its configured clock once per time-dependent operation.
 * Restore reads it once to load the stored state, and reading `clockFloor`
 * or exporting the state leaves the floor unchanged. No method takes a
 * time, so a call cannot pass another clock by mistake. The state uses the
 * greater of each reading and its floor, so a clock set back cannot make an
 * old answer look fresh.
 */
export class ViewerState {
  #state: wasm.ViewerState;
  #clock: Clock;

  /** @internal */
  constructor(given: symbol, state: wasm.ViewerState, clock: Clock) {
    check(given);
    this.#state = state;
    this.#clock = clock;
  }

  #now(): UnixSeconds {
    return unixSeconds(this.#clock());
  }

  exportForDeviceStorage(): Uint8Array {
    return call(() => this.#state.exportForDeviceStorage());
  }

  /** The directory time floor. A restored state's floor fits `UnixSeconds`. */
  get clockFloor(): UnixSeconds {
    return unixSeconds(call(() => this.#state.clockFloor()));
  }

  addHubKeyCertificate(envelope: Uint8Array): void {
    const now = this.#now();
    call(() => this.#state.addHubKeyCertificate(envelope, now));
  }

  /** Pins the root key of `account` from a root key statement. */
  pinRootKey(account: Uint8Array, envelope: Uint8Array): void {
    const now = this.#now();
    call(() => this.#state.pinRootKey(account, envelope, now));
  }

  /** Pins the viewer's own root key, which it knows first hand. */
  pinOwnRootKey(account: Uint8Array, rootKey: Uint8Array): void {
    call(() => this.#state.pinOwnRootKey(account, rootKey));
  }

  pinnedRootKey(account: Uint8Array): Uint8Array | null {
    return call(() => this.#state.pinnedRootKey(account)) ?? null;
  }

  /** Checks a key standing answer and keeps any revocation it carries. */
  verifyStanding(envelope: Uint8Array): void {
    const now = this.#now();
    call(() => this.#state.verifyStanding(envelope, now));
  }

  knowsRevocation(account: Uint8Array, deviceKeyId: Uint8Array): boolean {
    return call(() => this.#state.knowsRevocation(account, deviceKeyId));
  }

  /** Verifies a published post (posts protocol section 11). */
  verifyPost(input: PostToVerify): VerifiedPost {
    const now = this.#now();
    const made = call(() =>
      this.#state.verifyPost(
        input.record,
        input.post,
        input.manifest,
        [...input.standings],
        input.requestedPost,
        input.requestedAccount,
        now,
      ),
    );
    return verifiedPost(made);
  }

  /** Disposal frees the underlying handle, after which operations that require it fail. */
  dispose(): void {
    this.#state.free();
  }

  toJSON(): { readonly type: "ViewerState"; readonly clockFloor: UnixSeconds } {
    return { type: "ViewerState", clockFloor: this.clockFloor };
  }
}

/**
 * The key pair of one account export (identity protocol section 10.9). Its
 * public half goes into the request body; its private half stays in
 * WebAssembly memory and opens the hub's answer once.
 */
export class ExportRequest {
  #request: wasm.ExportRequest;

  /** @internal */
  constructor(given: symbol, request: wasm.ExportRequest) {
    check(given);
    this.#request = request;
  }

  /** The body of `POST /identity/accounts/{account}/export`. */
  body(): NewExportBody {
    return parse<NewExportBody>(
      call(() => this.#request.body()),
      ["recipient_key"],
    );
  }

  /**
   * Opens the hub's whole answer and returns the bundle. `signature` is the
   * `Whitespace-Signature` header of the request that sent `body()`, and
   * `verificationTime` the device clock when the answer began to arrive.
   * The first call drops the private key, so a second one fails with
   * `invalid_input` whatever the first did. The bundle's own end line and
   * record count are the caller's to check. The client core wipes its own
   * copies of the answer and the bundle before it frees them, also when
   * the opening fails; `sealed` and the returned bundle are the caller's
   * to wipe.
   */
  open(signature: string, sealed: Uint8Array, verificationTime: UnixSeconds): Uint8Array {
    const header = wellFormed(signature);
    const time = unixSeconds(verificationTime);
    return call(() => this.#request.open(header, sealed, time));
  }

  /** Disposal frees the key pair, after which `open` fails. */
  dispose(): void {
    this.#request.free();
  }

  toJSON(): { readonly type: "ExportRequest" } {
    return { type: "ExportRequest" };
  }

  [inspect](): string {
    return "ExportRequest {}";
  }
}

/** The loaded client core. Get it from `loadCrypto()`. */
export class WhitespaceCrypto {
  #module: Module;

  /** @internal */
  constructor(given: symbol, module: Module) {
    check(given);
    this.#module = module;
  }

  /** Generates a root key from the platform's secure random source. */
  generateRootKey(): RootKey {
    return new RootKey(
      token,
      call(() => this.#module.RootKey.generate()),
    );
  }

  /** Loads a root key from `RootKey.exportForDeviceStorage`. The array is not changed. */
  restoreRootKey(stored: Uint8Array): RootKey {
    // The module wipes the copy it gets, and this wipes the plain copy.
    return new RootKey(
      token,
      withSecret(stored, (copy) => call(() => this.#module.RootKey.restore(copy))),
    );
  }

  /**
   * Generates a device key for `account` on the hub whose encoded ML-DSA-87
   * root key is `hubRootKey`.
   */
  generateSession(account: Uint8Array, hubRootKey: Uint8Array): Session {
    return new Session(
      token,
      call(() => this.#module.Session.generate(account, hubRootKey)),
    );
  }

  /**
   * Loads a session from `Session.exportForDeviceStorage`. Fails with
   * `wrong_hub` if it was made for another hub. The array is not changed.
   */
  restoreSession(stored: Uint8Array, hubRootKey: Uint8Array): Session {
    // The module takes the public hub key first, so the secret is the last
    // argument the glue copies in.
    const hub = plainCopy(hubRootKey);
    return new Session(
      token,
      withSecret(stored, (copy) => call(() => this.#module.Session.restore(hub, copy))),
    );
  }

  /**
   * An empty viewer state for the hub `hubRootKey`. `clock` defaults to
   * `systemClock`. The viewer reads its configured clock once per
   * time-dependent operation. Restore reads it once to load the stored
   * state, and reading `clockFloor` or exporting the state leaves the floor
   * unchanged.
   */
  createViewerState(hubRootKey: Uint8Array, clock: Clock = systemClock): ViewerState {
    return new ViewerState(
      token,
      call(() => new this.#module.ViewerState(hubRootKey)),
      clock,
    );
  }

  /**
   * Loads a viewer state from `ViewerState.exportForDeviceStorage`. Only pass
   * bytes from storage this device trusts. `clock` defaults to
   * `systemClock`. The viewer reads its configured clock once per
   * time-dependent operation. Restore reads it once to load the stored
   * state, and reading `clockFloor` or exporting the state leaves the floor
   * unchanged. A stored floor past `maxUnixSeconds` fails with
   * `invalid_input`.
   */
  restoreViewerState(
    hubRootKey: Uint8Array,
    stored: Uint8Array,
    clock: Clock = systemClock,
  ): ViewerState {
    const now = unixSeconds(clock());
    return new ViewerState(
      token,
      call(() => this.#module.ViewerState.restore(hubRootKey, stored, now)),
      clock,
    );
  }

  /**
   * A new key pair for one export of `account` from the hub whose root key
   * is `hubRootKey`. Make one for every export request.
   */
  createExportRequest(account: Uint8Array, hubRootKey: Uint8Array): ExportRequest {
    return new ExportRequest(
      token,
      call(() => this.#module.ExportRequest.generate(account, hubRootKey)),
    );
  }

  /** The content id of `data`, 33 bytes. */
  contentId(data: Uint8Array): Uint8Array {
    return call(() => this.#module.contentId(data));
  }

  /** The content id of `data`, 66 lowercase hex digits. */
  contentIdText(data: Uint8Array): string {
    return call(() => this.#module.contentIdText(data));
  }

  /** The post id of a post envelope, 66 lowercase hex digits. */
  postIdText(envelope: Uint8Array): string {
    return call(() => this.#module.postIdText(envelope));
  }

  /** The audience of the hub whose root key is `hubRootKey`. */
  hubAudience(hubRootKey: Uint8Array): Uint8Array {
    return call(() => this.#module.hubAudience(hubRootKey));
  }

  /** The error codes the module knows, to check against `errorCodes`. */
  moduleErrorCodes(): readonly string[] {
    return this.#module.errorCodes();
  }
}

/** @internal Makes the one `WhitespaceCrypto` of a loaded module. */
export function wrapModule(module: Module): WhitespaceCrypto {
  const codes = module.errorCodes();
  const same =
    codes.length === errorCodes.length &&
    codes.every((code, i) => code === (errorCodes[i] satisfies ErrorCode | undefined));
  if (!same) throw new Error("the WebAssembly module does not match this package");
  return new WhitespaceCrypto(token, module);
}
