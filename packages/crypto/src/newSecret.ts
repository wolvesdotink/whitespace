// Which secrets came with the creation of a passkey. A provider can compute
// another one when the passkey is used, so an opener made of such a secret
// proves nothing of the next time and opens nothing (`Opener.openShare`).

const made = new WeakSet<Uint8Array>();

/** Marks what `Passkeys.create` gave. */
export function markNew(secret: Uint8Array): Uint8Array {
  made.add(secret);
  return secret;
}

export const isNew = (secret: Uint8Array): boolean => made.has(secret);
