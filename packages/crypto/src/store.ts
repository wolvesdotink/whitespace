// Where the device keeps its keys and its viewer state.

import type { Clock, RootKey, Session, ViewerState, WhitespaceCrypto } from "./core.ts";

/**
 * The names this package stores under. `pending-account` holds the keys and
 * the enrolment body of an account creation whose outcome is not known yet
 * (see `createAccount`).
 */
export type StoreName = "root-key" | "session" | "viewer-state" | "pending-account";

/**
 * Storage for secret bytes on this device. The app implements it over the
 * platform's key storage: the iOS Keychain, Android's Keystore-backed
 * storage, or on the web whatever the app decides (see the README for what
 * each one protects).
 *
 * `get` returns a copy the caller may wipe, and `set` keeps a copy, so the
 * caller can wipe what it passed in.
 */
export interface SecretStore {
  get(name: StoreName): Promise<Uint8Array | null>;
  set(name: StoreName, value: Uint8Array): Promise<void>;
  delete(name: StoreName): Promise<void>;
}

/**
 * A `SecretStore` in JavaScript memory, for tests and for sessions that
 * should end with the page. It protects nothing: any script in the realm
 * can reach what it holds, and the bytes are gone when the realm ends.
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
    this.#values.get(name)?.fill(0);
    this.#values.set(name, copy);
  }

  async delete(name: StoreName): Promise<void> {
    this.#values.get(name)?.fill(0);
    this.#values.delete(name);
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

export function saveRootKey(store: SecretStore, key: RootKey): Promise<void> {
  return put(store, "root-key", key.exportForDeviceStorage());
}

export function loadRootKey(crypto: WhitespaceCrypto, store: SecretStore): Promise<RootKey | null> {
  return take(store, "root-key", (bytes) => crypto.restoreRootKey(bytes));
}

export function saveSession(store: SecretStore, session: Session): Promise<void> {
  return put(store, "session", session.exportForDeviceStorage());
}

/** Loads the session. Fails with `wrong_hub` if it belongs to another hub. */
export function loadSession(
  crypto: WhitespaceCrypto,
  store: SecretStore,
  hubRootKey: Uint8Array,
): Promise<Session | null> {
  return take(store, "session", (bytes) => crypto.restoreSession(bytes, hubRootKey));
}

export function saveViewerState(store: SecretStore, state: ViewerState): Promise<void> {
  return put(store, "viewer-state", state.exportForDeviceStorage());
}

/** Loads the viewer state. It reads `clock`, the device's system clock. */
export function loadViewerState(
  crypto: WhitespaceCrypto,
  store: SecretStore,
  hubRootKey: Uint8Array,
  clock?: Clock,
): Promise<ViewerState | null> {
  return take(store, "viewer-state", (bytes) =>
    crypto.restoreViewerState(hubRootKey, bytes, clock),
  );
}
