// The outer framing of a sealed account export, section 10.9 of the identity
// protocol. This file checks only the framing: that the bytes are a preamble,
// a header envelope, its certificates and sealed chunks, and that the stream
// ends exactly after the chunk marked last. It does not verify the header or
// decrypt anything. The requesting device decrypts the sealed records with its
// decapsulation key, and the Rust function `open_sealed_export` of the
// ws-protocol crate is the reference.

const magic = [0x77, 0x73, 0x78, 0x62]; // "wsxb"
const version = 1;
const maxFramedEnvelope = 16_384;
const maxCertificates = 8;
const sealOverhead = 40; // A 24-byte nonce and a 16-byte tag.
const maxChunk = 65_536;

/** Why the bytes of a sealed export are not a complete export. */
export type SealedExportProblem =
  /** The bytes are not the framing of a sealed export. */
  | "malformed"
  /** The stream ended before the chunk marked last: the export failed, ran past its deadline, or the connection broke. */
  | "incomplete"
  /** Bytes follow the chunk marked last. */
  | "trailing_bytes";

/**
 * A sealed account export whose framing is complete: the stream ended exactly
 * after the chunk marked last.
 *
 * It is ciphertext, not a readable export. Its header is not verified and no
 * chunk is decrypted or authenticated. Before using any of it, the device
 * that made the request must open it with its decapsulation key and the hub
 * root key, as section 10.9 of the identity protocol says, for example with
 * `open_sealed_export` of the ws-protocol crate. Opening also checks that the
 * bundle inside ends with its end line and that the record count matches.
 */
export interface SealedExport {
  readonly kind: "sealed_export";
  /**
   * The bytes as received. `undefined` when the call passed `onSealedBytes`,
   * which received them instead.
   */
  readonly bytes: Uint8Array | undefined;
  /** How many bytes arrived. */
  readonly length: number;
  /** How many sealed chunks the framing holds, the last one included. */
  readonly chunks: number;
}

type Stage =
  | { readonly name: "preamble" }
  | { readonly name: "header" }
  | { readonly name: "certificates"; left: number }
  | { readonly name: "chunks" }
  | { readonly name: "done" };

/**
 * Checks the framing of a sealed export as its bytes arrive, in pieces of any
 * size. `push` fails as soon as the framing is wrong; `finish` fails unless
 * the stream ended exactly after the chunk marked last.
 *
 * It keeps at most one frame in memory.
 */
export class SealedExportFramer {
  private stage: Stage = { name: "preamble" };
  private buffer: Uint8Array = new Uint8Array(0);
  private chunkCount = 0;
  private total = 0;
  private problem: SealedExportProblem | undefined;

  /** Adds the next bytes. Returns a problem once the framing is wrong, and from then on. */
  push(bytes: Uint8Array): SealedExportProblem | undefined {
    if (this.problem !== undefined) return this.problem;
    this.total += bytes.length;
    const joined = new Uint8Array(this.buffer.length + bytes.length);
    joined.set(this.buffer, 0);
    joined.set(bytes, this.buffer.length);
    this.buffer = joined;
    this.problem = this.drain();
    return this.problem;
  }

  /** Ends the stream. Returns a problem unless the framing is complete. */
  finish(): SealedExportProblem | undefined {
    if (this.problem !== undefined) return this.problem;
    if (this.stage.name !== "done") this.problem = "incomplete";
    return this.problem;
  }

  /** How many sealed chunks have arrived complete. */
  get chunks(): number {
    return this.chunkCount;
  }

  /** How many bytes have arrived. */
  get length(): number {
    return this.total;
  }

  private drain(): SealedExportProblem | undefined {
    // Frames are consumed through a view, and what is left is copied once at
    // the end, so a large piece costs time in proportion to its length.
    let offset = 0;
    try {
      for (;;) {
        const used = this.step(this.buffer.subarray(offset));
        if (typeof used === "string") return used;
        if (used === null) return undefined;
        offset += used;
      }
    } finally {
      this.buffer = this.buffer.slice(offset);
    }
  }

  /**
   * Consumes one item at the start of the buffer. Returns the bytes it used,
   * which can be 0 for a change of stage, `null` to wait for more bytes, or a
   * problem.
   */
  private step(b: Uint8Array): number | null | SealedExportProblem {
    switch (this.stage.name) {
      case "preamble": {
        if (b.length < 5) return null;
        if (magic.some((byte, i) => b[i] !== byte) || b[4] !== version) return "malformed";
        this.stage = { name: "header" };
        return 5;
      }
      case "header": {
        const frame = framed(b);
        if (typeof frame === "string") return frame;
        if (frame === null || b.length <= frame) return null;
        const count = b[frame] ?? 0;
        if (count > maxCertificates) return "malformed";
        this.stage = { name: "certificates", left: count };
        return frame + 1;
      }
      case "certificates": {
        if (this.stage.left === 0) {
          this.stage = { name: "chunks" };
          return 0;
        }
        const frame = framed(b);
        if (typeof frame === "string" || frame === null) return frame;
        this.stage.left -= 1;
        return frame;
      }
      case "chunks": {
        if (b.length < 5) return null;
        const flag = b[0];
        if (flag !== 0 && flag !== 1) return "malformed";
        const len = readU32(b, 1);
        if (len < sealOverhead || len > maxChunk + sealOverhead) return "malformed";
        if (b.length < 5 + len) return null;
        this.chunkCount += 1;
        if (flag === 1) this.stage = { name: "done" };
        return 5 + len;
      }
      case "done":
        return b.length === 0 ? null : "trailing_bytes";
    }
  }
}

function readU32(b: Uint8Array, at: number): number {
  return (
    (((b[at] ?? 0) << 24) >>> 0) +
    ((b[at + 1] ?? 0) << 16) +
    ((b[at + 2] ?? 0) << 8) +
    (b[at + 3] ?? 0)
  );
}

/** The length of one length-prefixed envelope at the start of `b`, prefix included, or `null` to wait. */
function framed(b: Uint8Array): number | null | SealedExportProblem {
  if (b.length < 4) return null;
  const len = readU32(b, 0);
  if (len === 0 || len > maxFramedEnvelope) return "malformed";
  if (b.length < 4 + len) return null;
  return 4 + len;
}
