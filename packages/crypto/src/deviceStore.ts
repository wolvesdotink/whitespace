// What the phone builds keep on the device: files of crates/ws-native, sealed
// under a key that the Keychain or the Android Keystore protects and left out
// of backups.

// Installs the player that opens the native library, so it comes first.
import "@ubjs/react-native";
import {
  eraseRows,
  lock,
  readFile,
  readRow,
  rowNames,
  writeFile,
  writeRows,
} from "./generated/native/index";
import { MESSAGE, type MessageStore } from "./messageStore.ts";
import { handedBy } from "./rootStorageKey.ts";
import { type SecretStore, sameBytes } from "./store.ts";
import { holdsRootKey } from "./wayBackStore.ts";

/** Small texts under a name, with the methods of the browser's `Storage`. */
export type DeviceValues = Pick<Storage, "getItem" | "setItem" | "removeItem">;

/** The Swift and Kotlin code that holds the storage keys (apps/mobile/modules/vault). */
export interface Vault {
  /** Hands the storage key of all but the root key to the native library, and makes it on the first start. */
  unlock(): void;
  /**
   * Hands over the key that seals the root key, for one use of the library,
   * and makes it if there is none. It is nowhere in memory before and after.
   */
  handRootKey(): void;
  /**
   * Deletes the key that sealed the root key from the Keychain or Keystore,
   * and unlocks. No copy of a root key sealed before opens again; the
   * device key and the files stay. Write the account record without its root
   * key first: a record that still holds it would read as damaged. Repeating
   * the call is safe, also without a root key.
   */
  forgetRootKey(): void;
}

/**
 * This file is there while the vault may have sealed a root key since its
 * last `forgetRootKey`: from before each write of the account record, or of a
 * way back with a new root key, on. It says when to call the vault again, which can
 * take long to make a key.
 */
const ROOT_KEY_MARK = "root-key-sealed";

/**
 * The device's store. The vault unlocks before the first access, and again
 * after a failure, such as on a locked iPhone. The app has one JavaScript realm and one process, and each file call
 * is synchronous, so nothing comes between the read and the write of
 * `replace`.
 */
export function deviceStore(vault: Vault): {
  readonly secrets: SecretStore;
  readonly values: DeviceValues;
  readonly messages: MessageStore;
} {
  let unlocked = false;
  const open = () => {
    if (!unlocked) vault.unlock();
    unlocked = true;
  };
  handedBy(() => {
    open();
    vault.handRootKey();
  });
  const read = (name: string): Uint8Array | null => {
    open();
    return readFile(name) ?? null;
  };
  const write = (name: string, value: Uint8Array | null) => {
    open();
    const isRootKey = name === "account" || (name === "way-back" && holdsRootKey(value));
    if (isRootKey && value !== null && readFile(ROOT_KEY_MARK) === undefined) {
      writeFile(ROOT_KEY_MARK, new Uint8Array());
    }
    writeFile(name, value ?? undefined);
  };
  const isStill = (name: string, expected: Uint8Array | null): boolean => {
    const current = read(name);
    const same =
      current === null || expected === null ? current === expected : sameBytes(current, expected);
    current?.fill(0);
    return same;
  };
  return {
    secrets: {
      get: async (name) => read(name),
      set: async (name, value) => write(name, value),
      delete: async (name) => write(name, null),
      replace: async (name, expected, next) => {
        const same = isStill(name, expected);
        if (same) write(name, next);
        return same;
      },
      forgetRootKey: async (expected) => {
        if (!isStill("account", expected)) return false;
        if (read(ROOT_KEY_MARK) === null) return true;
        // The hub may know no other root key of an account than the one that
        // waits here for its answer. The mark stays until that one is gone.
        const waysBack = read("way-back");
        const isDue = !holdsRootKey(waysBack);
        waysBack?.fill(0);
        if (!isDue) return true;
        // The vault can fail after it deleted the key. The library must not
        // seal another root key under it then, so it gets its keys anew.
        unlocked = false;
        lock();
        vault.forgetRootKey();
        unlocked = true;
        write(ROOT_KEY_MARK, null);
        return true;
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
    messages: {
      load: async (device) => {
        open();
        const names = rowNames(device).filter((name) => name < MESSAGE);
        const rows = names.map(
          (name) => [name, readRow(device, name) ?? new Uint8Array()] as const,
        );
        return new Map(rows);
      },
      read: async (device, names) => {
        open();
        return names.map((name) => readRow(device, name) ?? null);
      },
      write: async (device, expected, changes) => {
        open();
        const values = [...changes.values()].map((value) => value ?? undefined);
        return writeRows(device, expected ?? undefined, [...changes.keys()], values);
      },
      erase: async () => {
        open();
        eraseRows();
      },
    },
  };
}
