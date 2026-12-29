// The key that seals the root key on a phone. It comes out of the Keychain or
// the Keystore for each sealing and each opening, and is gone after it, so
// this is called right before the library uses it.

let hand = (): void => {
  throw new Error("no vault hands over the key of the root key");
};

/** Says who hands the key to the native library (`deviceStore`). */
export function handedBy(vault: () => void): void {
  hand = vault;
}

/** Has the key handed over for the next `sealRootKey` or `openRootKey`. */
export function handRootStorageKey(): void {
  hand();
}
