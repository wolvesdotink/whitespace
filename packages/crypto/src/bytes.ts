// Byte helpers with no dependencies, for Node, browsers and Hermes.

export function toHex(bytes: Uint8Array): string {
  let text = "";
  for (const byte of bytes) text += byte.toString(16).padStart(2, "0");
  return text;
}

/** Lowercase or uppercase hex to bytes. Throws a `TypeError` on anything else. */
export function fromHex(text: string): Uint8Array<ArrayBuffer> {
  if (text.length % 2 !== 0 || /[^0-9a-fA-F]/.test(text)) {
    throw new TypeError("not hex");
  }
  // The low four bits of a digit are its value, and of a letter in either case
  // its place from 1 on. A whole WebAssembly module comes this way.
  const digit = (code: number) => (code & 15) + (code > 57 ? 9 : 0);
  const bytes = new Uint8Array(text.length / 2);
  for (let i = 0; i < bytes.length; i++) {
    bytes[i] = (digit(text.charCodeAt(2 * i)) << 4) | digit(text.charCodeAt(2 * i + 1));
  }
  return bytes;
}

/** Base64 or base64url, with or without padding, to bytes. */
export function fromBase64(text: string): Uint8Array<ArrayBuffer> {
  const standard = text.replace(/-/g, "+").replace(/_/g, "/");
  const binary = atob(standard.padEnd(Math.ceil(standard.length / 4) * 4, "="));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

/** `fromBase64` for a text that anybody can have sent, or `null` for one that is none. */
export function readBase64(text: string): Uint8Array<ArrayBuffer> | null {
  try {
    return fromBase64(text);
  } catch {
    return null;
  }
}

/** Bytes to base64url without padding, the form the hub uses. */
export function toBase64Url(bytes: Uint8Array): string {
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/**
 * The account an envelope of `structureType` names first in its payload,
 * as a post and a comment do, read without any check, to know whose root
 * key to pin: the envelope header (storage protocol section 6.2) is 42
 * bytes, then the payload's version byte, then the account. `null` for
 * bytes that are not such an envelope.
 */
export function claimedAccount(envelope: Uint8Array, structureType: number): string | null {
  const magic = [0x77, 0x73, 0x73, 0x70];
  if (
    envelope.length < 59 ||
    magic.some((byte, i) => envelope[i] !== byte) ||
    envelope[5] !== structureType
  ) {
    return null;
  }
  return toHex(envelope.subarray(43, 59));
}

/**
 * Whether `envelope` (base64url) names the key `device` (its key id in hex) as
 * its signer: bytes 6 to 37 of the header (storage protocol section 6.2), read
 * without any check. It holds only for an envelope whose signature verified.
 */
export function namesSigner(envelope: string, device: string): boolean {
  try {
    return toHex(fromBase64(envelope).subarray(6, 38)) === device;
  } catch {
    // Not base64url: nobody signed it.
    return false;
  }
}
