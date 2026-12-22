// What the phone builds keep on the device: files of crates/ws-native, sealed
// under a key that the Keychain or the Android Keystore protects and left out
// of backups.

// Installs the player that opens the native library, so it comes first.
import "@ubjs/react-native";
import { readFile, writeFile } from "./generated/native/index";
import { type SecretStore, sameBytes } from "./store.ts";

/** Small texts under a name, with the methods of the browser's `Storage`. */
export type DeviceValues = Pick<Storage, "getItem" | "setItem" | "removeItem">;

/** The Swift and Kotlin code that holds the storage keys (apps/mobile/modules/vault). */
export interface Vault {
  /** Hands the storage keys to the native library, and makes them on the first start. */
  unlock(): void;
  /**
   * Deletes the key that sealed the root key from the Keychain or Keystore,
   * and makes a new one. No copy of a root key sealed before opens again; the
   * device key and the files stay. Write the account record without its root
   * key first: a record that still holds it would read as damaged. Repeating
   * the call is safe, also without a root key.
   */
  forgetRootKey(): void;
}

/**
 * The device's store. The vault unlocks before the first access, and again
 * after a failure, such as on a locked phone. The app has one JavaScript realm and one process, and each file call
 * is synchronous, so nothing comes between the read and the write of
 * `replace`.
 */
export function deviceStore(vault: Vault): {
  readonly secrets: SecretStore;
  readonly values: DeviceValues;
} {
  let unlocked = false;
  const open = () => {
    if (!unlocked) vault.unlock();
    unlocked = true;
  };
  const read = (name: string): Uint8Array | null => {
    open();
    return readFile(name) ?? null;
  };
  const write = (name: string, value: Uint8Array | null) => {
    open();
    writeFile(name, value ?? undefined);
  };
  return {
    secrets: {
      get: async (name) => read(name),
      set: async (name, value) => write(name, value),
      delete: async (name) => write(name, null),
      replace: async (name, expected, next) => {
        const current = read(name);
        const same =
          current === null || expected === null
            ? current === expected
            : sameBytes(current, expected);
        current?.fill(0);
        if (same) write(name, next);
        return same;
      },
    },
    values: {
      getItem: (name) => {
        const bytes = read(name);
        return bytes === null ? null : new TextDecoder().decode(bytes);
      },
      setItem: (name, value) => write(name, new TextEncoder().encode(value)),
      removeItem: (name) => write(name, null),
    },
  };
}
