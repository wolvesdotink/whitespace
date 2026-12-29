// A key file: an opener whose 32 bytes a person keeps in a small file of
// text (identity protocol section 21.9). It is read byte by byte, since a
// string that held the secret could not be wiped.

import { toHex } from "./bytes.ts";
import type { WhitespaceCrypto } from "./core.ts";

/** What comes before the key, with the version of the format. */
const MARK = new TextEncoder().encode("whitespace-key-1:");
const COLON = 0x3a;
const LINE_END = 0x0a;
const RETURN = 0x0d;
/** What some editors put before the first line of a text. */
const BYTE_ORDER_MARK = [0xef, 0xbb, 0xbf];
const SECRET_BYTES = 32;
/** How many bytes of the opener's id follow the secret: a damaged secret gives another id. */
const CHECK_BYTES = 8;

/** A key file is smaller. A reader takes no larger one into memory. */
export const KEY_FILE_MAX_BYTES = 4096;

/** What tells a key file from the others, on the disk and on the list of openers. It says nothing of the account. */
type KeyFileName = {
  /** The id of its opener in hex. */
  readonly opener: string;
  /** The name of the file, which the list of openers takes too: it holds the first digits of `opener`. */
  readonly name: string;
};

export type NewKeyFile = KeyFileName & {
  /** The file. Wipe it once the person has it. */
  readonly bytes: Uint8Array;
};

export type OpenedKeyFile = KeyFileName & {
  /** A key file does not say whose it is. */
  readonly account: null;
  readonly secret: Uint8Array;
};

/**
 * Makes a key file with a new secret, of which only the file has a copy. To
 * put it on the list of openers, read the file that the person saved.
 * `notice` stands above the key, for whoever opens the file by chance.
 */
export function newKeyFile(crypto: WhitespaceCrypto, notice: string): NewKeyFile {
  const secret = globalThis.crypto.getRandomValues(new Uint8Array(SECRET_BYTES));
  try {
    const id = openerIdOf(crypto, secret);
    const text = new TextEncoder().encode(`${notice}\n\n`);
    const secretAt = text.length + MARK.length;
    const checkAt = secretAt + 2 * SECRET_BYTES + 1;
    const bytes = new Uint8Array(checkAt + 2 * CHECK_BYTES + 1);
    bytes.set(text);
    bytes.set(MARK, text.length);
    writeDigits(bytes, secretAt, secret);
    bytes[checkAt - 1] = COLON;
    writeDigits(bytes, checkAt, id.subarray(0, CHECK_BYTES));
    bytes[bytes.length - 1] = LINE_END;
    return { ...namesOf(id), bytes };
  } finally {
    secret.fill(0);
  }
}

/**
 * The key in `bytes`, or `null` if there is none that this version reads, or
 * it is damaged. The caller wipes both.
 */
export function openKeyFile(crypto: WhitespaceCrypto, bytes: Uint8Array): OpenedKeyFile | null {
  if (bytes.length > KEY_FILE_MAX_BYTES) return null;
  const start = bytes.findIndex((_, at) => beginsLine(bytes, at) && holds(bytes, at, MARK));
  if (start < 0) return null;
  const secretAt = start + MARK.length;
  const checkAt = secretAt + 2 * SECRET_BYTES + 1;
  if (bytes[checkAt - 1] !== COLON) return null;
  if (!endsLine(bytes[checkAt + 2 * CHECK_BYTES])) return null;
  const check = bytesOf(bytes, checkAt, CHECK_BYTES);
  if (check === null) return null;
  const secret = bytesOf(bytes, secretAt, SECRET_BYTES);
  if (secret === null) return null;
  const id = openerIdOf(crypto, secret);
  if (check.some((byte, i) => byte !== id[i])) {
    secret.fill(0);
    return null;
  }
  return { ...namesOf(id), account: null, secret };
}

const holds = (text: Uint8Array, at: number, part: ArrayLike<number>): boolean =>
  Array.from(part).every((byte, i) => text[at + i] === byte);

const endsLine = (byte: number | undefined): boolean =>
  byte === undefined || byte === LINE_END || byte === RETURN;

const beginsLine = (text: Uint8Array, at: number): boolean =>
  endsLine(text[at - 1]) || (at === BYTE_ORDER_MARK.length && holds(text, 0, BYTE_ORDER_MARK));

function openerIdOf(crypto: WhitespaceCrypto, secret: Uint8Array): Uint8Array {
  const opener = crypto.opener(secret);
  try {
    return opener.id;
  } finally {
    opener.dispose();
  }
}

function namesOf(id: Uint8Array): KeyFileName {
  const opener = toHex(id);
  return { opener, name: `whitespace-key-${opener.slice(0, 4)}.txt` };
}

/** Writes `bytes` into `text` from `start` on, as lowercase hex digits in ASCII. */
function writeDigits(text: Uint8Array, start: number, bytes: Uint8Array): void {
  for (const [i, byte] of bytes.entries()) {
    for (const [j, value] of [byte >> 4, byte & 15].entries()) {
      text[start + 2 * i + j] = value < 10 ? 0x30 + value : 0x57 + value;
    }
  }
}

/** The `count` bytes whose lowercase hex digits begin at `start`, or `null` if other text stands there. */
function bytesOf(text: Uint8Array, start: number, count: number): Uint8Array | null {
  const bytes = new Uint8Array(count);
  for (let i = 0; i < 2 * count; i++) {
    const digit = text[start + i] ?? 0;
    const value =
      digit >= 0x30 && digit <= 0x39
        ? digit - 0x30
        : digit >= 0x61 && digit <= 0x66
          ? digit - 0x57
          : null;
    if (value === null) {
      bytes.fill(0);
      return null;
    }
    bytes[i >> 1] = ((bytes[i >> 1] ?? 0) << 4) | value;
  }
  return bytes;
}
