import { decodeBase64 } from "../session/config";

/** What a connect code names. Nothing here is verified: the hub checks the signature. */
export type ConnectCode = {
  /** The code alone, as the hub takes it. */
  readonly text: string;
  /** The key id of the computer's identity key, 64 hex digits. */
  readonly provider: string;
  /** The key id of the hub root key it was made for, 64 hex digits. */
  readonly hub: string;
  readonly account: string;
  readonly address: string;
};

/** How every code starts, in base64url: the envelope's magic, version 1, a connection statement. */
const START = "d3NzcAEG";
const HEADER = 42;
/** The signature and the verifying key after the payload, each with its tag byte. */
const SIGNATURE_AND_KEY = 3310 + 1953;

const hex = (bytes: Uint8Array) =>
  Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");

/** How many characters of base64url without padding hold `bytes` bytes. */
const characters = (bytes: number) => Math.ceil((bytes * 4) / 3);

/**
 * Finds the code in what a person copied from the terminal, and reads what
 * it names, for them to see before it goes to the hub: storage protocol,
 * section 6.7, in the envelope of section 6.2. A terminal shows the command,
 * the code and a sentence of `ws-node` together. `null` without a whole code
 * of version 1.
 */
export function readConnectCode(pasted: string): ConnectCode | null {
  const packed = pasted.replace(/\s/g, "");
  const from = packed.slice(Math.max(packed.indexOf(START), 0));
  const header = decodeBase64(from.slice(0, characters(HEADER)));
  if (!from.startsWith(START) || header?.length !== HEADER) return null;
  const length = new DataView(header.buffer).getUint32(38);
  const size = HEADER + length + SIGNATURE_AND_KEY;
  const text = from.slice(0, characters(size));
  const bytes = decodeBase64(text);
  if (bytes?.length !== size) return null;
  const payload = bytes.subarray(HEADER, HEADER + length);
  const address = String.fromCharCode(...payload.subarray(50, 50 + (payload[49] ?? 0)));
  if (
    payload[0] !== 1 ||
    // The time and an empty extension list still follow the address.
    length < 50 + address.length + 9 ||
    !/^https?:\/\/[\x21-\x7e]+$/.test(address)
  ) {
    return null;
  }
  return {
    text,
    provider: hex(bytes.subarray(6, 38)),
    hub: hex(payload.subarray(1, 33)),
    account: hex(payload.subarray(33, 49)),
    address,
  };
}

/** The start of a key id in groups of four, enough to compare by eye. */
export const shortKey = (id: string) => (id.slice(0, 16).match(/.{4}/g) ?? []).join(" ");
