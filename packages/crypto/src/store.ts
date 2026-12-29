// Where the device keeps its keys and its viewer state.

import type { Clock, ViewerState, WhitespaceCrypto } from "./core.ts";

/**
 * The names this package stores under.
 *
 * - `account` holds the account record: the root key, the session until
 *   `markSignedOut`, a state and an attempt count. It holds the enrolment
 *   body too until account creation has been finalized locally, then a signed
 *   change that waits for its answer (`phrase.ts`, `removeLastOpener`), and it is
 *   gone once the record has been discarded. Only the account helpers
 *   write it (see `createAccount`).
 * - `viewer-state-2` holds the stored `ViewerState`, whose form has the
 *   version 2.
 * - `viewer-state` holds one of version 1, until the first save after an
 *   update. A page of the app from before the update replaces a state it
 *   cannot read, so a new version of the form gets a new name.
 * - `organisation-keys` holds the keys of organisations, sealed to the device
 *   key of the session, and the public root key of each organisation that the
 *   person follows or belongs to (`OrganisationKeys`).
 * - `openers` holds the newest list of the account's openers that the device
 *   has seen, after the account id. It holds no secret.
 * - `recovery-consent` holds the newest statement of the account's root key
 *   about its email address that the device has seen, after the account id. It
 *   holds neither the address nor the salt of its hash.
 * - `way-back` holds the device key of each way back by mail that this device
 *   began, with the account, its handle and the times. It belongs to no account
 *   of this device, so a sign-in and a sign-out leave it (see `beginWayBack`).
 *   From before the last step goes out until its answer it also holds the new
 *   root key with what that signed (see `finishWayBack`).
 * - Names that begin with `story-archive` are the app's, for the stories the
 *   person keeps on the device. This package reads and writes none of them.
 */
export type StoreName =
  | "account"
  | "viewer-state"
  | "viewer-state-2"
  | "organisation-keys"
  | "openers"
  | "recovery-consent"
  | "way-back"
  | `story-archive${string}`;

/**
 * Storage for secret bytes on this device. The app implements it over the
 * platform's key storage: the iOS Keychain, Android's Keystore-backed
 * storage, or on the web whatever the app decides (see the README for what
 * each one protects).
 *
 * An implementation must guarantee:
 *
 * - Atomicity. Each call acts on one name in one step. A reader sees the
 *   value before a change or the value after it, never part of one. Each
 *   `replace` compares against the value present at its own atomic write
 *   point. This must hold for every caller that shares the storage, such
 *   as two tabs or two processes, not only within one JavaScript realm.
 * - Durability. A persistent implementation must retain a completed change
 *   across restart and return it on a later read unless another operation
 *   has changed the value.
 * - Failure. A call that rejects has either changed nothing or made its
 *   whole change. It never leaves part of a value. The caller cannot tell
 *   which, so it reads the value again before it relies on either.
 * - Copies. `get` returns a new array the caller may wipe. The store must
 *   finish using caller-owned buffers before the operation settles,
 *   including on rejection.
 */
export interface SecretStore {
  /** The value under `name`, or `null` if there is none. */
  get(name: StoreName): Promise<Uint8Array | null>;
  /** Stores `value` under `name`, whatever was there. */
  set(name: StoreName, value: Uint8Array): Promise<void>;
  /** Removes the value under `name`, if there is one. */
  delete(name: StoreName): Promise<void>;
  /**
   * If the value under `name` is byte for byte `expected`, or there is no
   * value and `expected` is `null`, replaces it with `next` (removes it if
   * `next` is `null`) and resolves `true`. Otherwise changes nothing and
   * resolves `false`. `replace(name, null, value)` creates a value only if
   * none exists.
   */
  replace(name: StoreName, expected: Uint8Array | null, next: Uint8Array | null): Promise<boolean>;
  /**
   * Only a store that seals a root key under a key of its own has this: it
   * makes every copy of a root key it ever stored unreadable, for good. Like
   * `replace` it acts in one step and only if the value under `account` is
   * still `expected`, which the caller knows to hold no root key. It does
   * nothing if no record was written since it last succeeded, so a caller
   * repeats it freely. Resolves `false`, with nothing done, only if the value
   * is no longer `expected`.
   */
  forgetRootKey?(expected: Uint8Array | null): Promise<boolean>;
}

/** @internal */
export function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  let difference = 0;
  for (let i = 0; i < a.length; i++) difference |= (a[i] ?? 0) ^ (b[i] ?? 0);
  return difference === 0;
}

/**
 * A `SecretStore` in JavaScript memory, for tests and for sessions that
 * should end with the page. Each call completes in one step of the
 * JavaScript event loop, which makes it atomic within one realm. It
 * protects nothing: any script in the realm can reach what it holds, and
 * the bytes are gone when the realm ends.
 */
export class MemorySecretStore implements SecretStore {
  #values = new Map<StoreName, Uint8Array>();

  async get(name: StoreName): Promise<Uint8Array | null> {
    const value = this.#values.get(name);
    // `new Uint8Array(value)` copies. `slice` would not for a Node Buffer,
    // whose `slice` returns a view of the same memory.
    return value === undefined ? null : new Uint8Array(value);
  }

  async set(name: StoreName, value: Uint8Array): Promise<void> {
    // The copy comes first, so a copy that fails leaves the old value.
    const copy = new Uint8Array(value);
    this.#store(name, copy);
  }

  async delete(name: StoreName): Promise<void> {
    this.#store(name, null);
  }

  async replace(
    name: StoreName,
    expected: Uint8Array | null,
    next: Uint8Array | null,
  ): Promise<boolean> {
    // Both copies come first, so a copy that fails changes nothing.
    const want = expected === null ? null : new Uint8Array(expected);
    const copy = next === null ? null : new Uint8Array(next);
    const current = this.#values.get(name) ?? null;
    const matches = current === null || want === null ? current === want : sameBytes(current, want);
    want?.fill(0);
    if (!matches) {
      copy?.fill(0);
      return false;
    }
    this.#store(name, copy);
    return true;
  }

  #store(name: StoreName, value: Uint8Array | null): void {
    this.#values.get(name)?.fill(0);
    if (value === null) this.#values.delete(name);
    else this.#values.set(name, value);
  }

  toJSON(): { readonly type: "MemorySecretStore" } {
    return { type: "MemorySecretStore" };
  }
}

/** @internal Stores `bytes` and wipes them, also when storing fails. */
export async function put(store: SecretStore, name: StoreName, bytes: Uint8Array): Promise<void> {
  try {
    await store.set(name, bytes);
  } finally {
    bytes.fill(0);
  }
}

/** @internal Reads `name`, passes it to `load` and wipes the bytes read. */
export async function take<T>(
  store: SecretStore,
  name: StoreName,
  load: (bytes: Uint8Array) => T,
): Promise<T | null> {
  const bytes = await store.get(name);
  if (bytes === null) return null;
  try {
    return load(bytes);
  } finally {
    bytes.fill(0);
  }
}

/** Stores the viewer state and removes one that an earlier version stored. */
export async function saveViewerState(store: SecretStore, state: ViewerState): Promise<void> {
  await put(store, "viewer-state-2", state.exportForDeviceStorage());
  await store.delete("viewer-state");
}

/**
 * Removes what the device learned from hubs: the viewer state, also one that an
 * earlier version stored, and the newest list of openers and statement about
 * the email address.
 */
export async function deleteViewerState(store: SecretStore): Promise<void> {
  await store.delete("openers");
  await store.delete("recovery-consent");
  await store.delete("viewer-state");
  await store.delete("viewer-state-2");
}

/**
 * Loads the viewer state, or the one that an earlier version stored if this
 * version has not saved one yet. `clock` defaults to `systemClock`, and restore
 * reads it once to load the stored state.
 */
export async function loadViewerState(
  crypto: WhitespaceCrypto,
  store: SecretStore,
  hubRootKey: Uint8Array,
  clock?: Clock,
): Promise<ViewerState | null> {
  const load = (bytes: Uint8Array) => crypto.restoreViewerState(hubRootKey, bytes, clock);
  return (await take(store, "viewer-state-2", load)) ?? (await take(store, "viewer-state", load));
}
