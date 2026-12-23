import type { KeyValue } from "../stories/opened";

/** A value this device remembers for one account. */
export type AccountValue<T> = {
  /** The value; null when none is stored for the account or the storage fails. */
  readonly read: () => T | null;
  /** Replaces the value, and says whether the storage took it. */
  readonly write: (value: T) => boolean;
  /** Forgets the value. */
  readonly clear: () => void;
};

/** The same for whichever account is signed in: it holds the value of one account at most. */
export type DeviceValue<T> = {
  readonly of: (account: string) => AccountValue<T>;
  /** Forgets the value of `account`, or with `null` of any. That of another account stays. */
  readonly clear: (account: string | null) => void;
};

/**
 * The value in the browser's `storage` under `key`, beside its account: a
 * write for another account replaces it, and a read for another account
 * finds none. `parse` checks what the storage holds.
 */
export function storedValue<T>(
  storage: KeyValue | undefined,
  key: string,
  parse: (value: unknown) => T | null,
): DeviceValue<T> {
  const read = (account: string): T | null => {
    try {
      const entry: unknown = JSON.parse(storage?.getItem(key) ?? "null");
      if (typeof entry !== "object" || entry === null) return null;
      if (!("account" in entry && "value" in entry) || entry.account !== account) return null;
      return parse(entry.value);
    } catch {
      return null;
    }
  };
  const write = (account: string, value: T): boolean => {
    try {
      storage?.setItem(key, JSON.stringify({ account, value }));
      return storage !== undefined;
    } catch {
      return false;
    }
  };
  const device: DeviceValue<T> = {
    of: (account) => ({
      read: () => read(account),
      write: (value) => write(account, value),
      clear: () => device.clear(account),
    }),
    clear: (account) => {
      if (account !== null && read(account) === null) return;
      try {
        storage?.removeItem(key);
      } catch {
        // A storage that fails holds nothing this app can read back.
      }
    },
  };
  return device;
}
