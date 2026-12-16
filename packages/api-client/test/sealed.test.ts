// The sealed account export: the framing check, and the client's reading of
// the export operation. The bytes inside frames are made up: the client never
// verifies or decrypts them.

import { createApiClient, SealedExportFramer } from "../src/index";
import { account, baseUrl, fakeFetch } from "./helpers";

const sealedType = "application/vnd.whitespace.sealed-export";

function u32(n: number): number[] {
  return [(n >>> 24) & 0xff, (n >>> 16) & 0xff, (n >>> 8) & 0xff, n & 0xff];
}

function filled(len: number, seed: number): number[] {
  return Array.from({ length: len }, (_, i) => (i * 31 + seed) & 0xff);
}

/** A framed sealed export with `chunks` chunks, the last one marked last unless `markLast` is false. */
function sealed(chunks: number[], markLast = true): Uint8Array {
  const bytes: number[] = [0x77, 0x73, 0x78, 0x62, 1];
  bytes.push(...u32(120), ...filled(120, 1));
  bytes.push(2);
  bytes.push(...u32(64), ...filled(64, 2));
  bytes.push(...u32(80), ...filled(80, 3));
  chunks.forEach((len, i) => {
    const last = markLast && i === chunks.length - 1 ? 1 : 0;
    bytes.push(last, ...u32(len), ...filled(len, i));
  });
  return new Uint8Array(bytes);
}

function framed(bytes: Uint8Array, piece: number) {
  const framer = new SealedExportFramer();
  for (let at = 0; at < bytes.length; at += piece) {
    const problem = framer.push(bytes.subarray(at, at + piece));
    if (problem !== undefined) return { problem, framer };
  }
  return { problem: framer.finish(), framer };
}

describe("the framing of a sealed export", () => {
  test.each([1, 2, 7, 4096, 1 << 20])("a complete export in pieces of %i bytes", (piece) => {
    const bytes = sealed([40, 100, 65_576, 41]);
    const { problem, framer } = framed(bytes, piece);
    expect(problem).toBeUndefined();
    expect(framer.chunks).toBe(4);
    expect(framer.length).toBe(bytes.length);
  });

  test("a large export of many chunks", () => {
    const sizes = Array.from({ length: 300 }, () => 65_576);
    const bytes = sealed(sizes);
    expect(bytes.length).toBeGreaterThan(19_000_000);
    const { problem, framer } = framed(bytes, 65_000);
    expect(problem).toBeUndefined();
    expect(framer.chunks).toBe(300);
  });

  test("an export without the chunk marked last is incomplete", () => {
    expect(framed(sealed([40, 50], false), 13).problem).toBe("incomplete");
  });

  test("an export cut inside a frame is incomplete", () => {
    const bytes = sealed([40, 500]);
    for (const cut of [0, 3, 5, 9, 130, bytes.length - 1, bytes.length - 300]) {
      expect(framed(bytes.subarray(0, cut), 64).problem).toBe("incomplete");
    }
  });

  test("bytes after the chunk marked last are refused", () => {
    const bytes = sealed([40]);
    const longer = new Uint8Array([...bytes, 0]);
    expect(framed(longer, 5).problem).toBe("trailing_bytes");
  });

  test.each([
    ["another magic", (b: Uint8Array) => b.set([0x78], 0)],
    ["another version", (b: Uint8Array) => b.set([2], 4)],
    ["an empty header", (b: Uint8Array) => b.set(u32(0), 5)],
    ["a header over the limit", (b: Uint8Array) => b.set(u32(16_385), 5)],
    ["too many certificates", (b: Uint8Array) => b.set([9], 129)],
  ])("a preamble with %s is malformed", (_, change) => {
    const bytes = sealed([40]);
    change(bytes);
    expect(framed(bytes, 3).problem).toBe("malformed");
  });

  test.each([
    ["a last flag other than 0 or 1", 2, 40],
    ["a chunk shorter than the seal", 0, 39],
    ["a chunk over the limit", 0, 65_577],
  ])("a chunk with %s is malformed", (_, flag, len) => {
    const start = sealed([]);
    const bytes = new Uint8Array([...start, flag, ...u32(len), ...filled(Math.min(len, 100), 0)]);
    expect(framed(bytes, 11).problem).toBe("malformed");
  });

  test("a problem stays", () => {
    const framer = new SealedExportFramer();
    expect(framer.push(new Uint8Array([1, 2, 3, 4, 5]))).toBe("malformed");
    expect(framer.push(sealed([40]))).toBe("malformed");
    expect(framer.finish()).toBe("malformed");
  });
});

/** A response whose body arrives in the given pieces, then fails if `fail` is set. */
function streamed(pieces: Uint8Array[], fail = false): Response {
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const piece of pieces) controller.enqueue(piece);
      if (fail) controller.error(new Error("connection reset"));
      else controller.close();
    },
  });
  return new Response(body, { status: 200, headers: { "Content-Type": sealedType } });
}

function split(bytes: Uint8Array, piece: number): Uint8Array[] {
  const pieces: Uint8Array[] = [];
  for (let at = 0; at < bytes.length; at += piece) pieces.push(bytes.slice(at, at + piece));
  return pieces;
}

const path = "/identity/accounts/{account}/export" as const;
const recipient_key = "a2V5";

describe("the export through the client", () => {
  test("asks for a sealed export and returns it only once complete", async () => {
    const bytes = sealed([40, 300]);
    const { fetch, sent } = fakeFetch(() => streamed(split(bytes, 17)));
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await client.post(path, { path: { account }, body: { recipient_key } });

    expect(result.ok).toBe(true);
    if (!result.ok || result.status !== 200) throw new Error("expected a success");
    expect(result.data).toEqual({ kind: "sealed_export", bytes, length: bytes.length, chunks: 2 });
    expect(sent[0]?.init.headers).toMatchObject({
      Accept: `${sealedType}, application/problem+json`,
    });
  });

  test("an export that stops before its last chunk is a failure", async () => {
    const bytes = sealed([40, 300], false);
    const { fetch } = fakeFetch(() => streamed(split(bytes, 100)));
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await client.post(path, { path: { account }, body: { recipient_key } });

    expect(result.ok).toBe(false);
    if (result.ok) throw new Error("expected a failure");
    expect(result.error).toMatchObject({ kind: "response", reason: "incomplete_export" });
  });

  test("an export cut inside a frame is a failure", async () => {
    const bytes = sealed([40, 300]);
    const { fetch } = fakeFetch(() => streamed([bytes.slice(0, bytes.length - 10)]));
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await client.post(path, { path: { account }, body: { recipient_key } });

    expect(result.ok ? undefined : result.error).toMatchObject({ reason: "incomplete_export" });
  });

  test("a body that fails mid-stream is a network failure", async () => {
    const bytes = sealed([40, 300]);
    const { fetch } = fakeFetch(() => streamed([bytes.slice(0, 200)], true));
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await client.post(path, { path: { account }, body: { recipient_key } });

    expect(result.ok ? undefined : result.error).toMatchObject({ kind: "network" });
  });

  test("malformed framing and another content type are refused", async () => {
    const client = (response: Response) =>
      createApiClient({ baseUrl, fetch: fakeFetch(() => response).fetch, signer: () => "c2ln" });
    const malformed = await client(streamed([new Uint8Array([0, 1, 2, 3, 4, 5])])).post(path, {
      path: { account },
      body: { recipient_key },
    });
    expect(malformed.ok ? undefined : malformed.error).toMatchObject({
      reason: "malformed_export",
    });
    const text = new Response("{}", { status: 200, headers: { "Content-Type": "text/plain" } });
    const other = await client(text).post(path, { path: { account }, body: { recipient_key } });
    expect(other.ok ? undefined : other.error).toMatchObject({
      reason: "unexpected_content_type",
    });
  });

  test("onSealedBytes receives a large export as it arrives and keeps nothing", async () => {
    const bytes = sealed(Array.from({ length: 40 }, () => 65_576));
    const { fetch } = fakeFetch(() => streamed(split(bytes, 50_000)));
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });
    const received: Uint8Array[] = [];

    const result = await client.post(path, {
      path: { account },
      body: { recipient_key },
      onSealedBytes: (piece) => received.push(piece),
    });

    expect(result.ok).toBe(true);
    if (!result.ok || result.status !== 200) throw new Error("expected a success");
    expect(result.data).toEqual({
      kind: "sealed_export",
      bytes: undefined,
      length: bytes.length,
      chunks: 40,
    });
    expect(received.reduce((n, piece) => n + piece.length, 0)).toBe(bytes.length);
  });

  test("onSealedBytes that throws ends the call with a failure", async () => {
    const { fetch } = fakeFetch(() => streamed([sealed([40])]));
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await client.post(path, {
      path: { account },
      body: { recipient_key },
      onSealedBytes: () => {
        throw new Error("disk full");
      },
    });

    expect(result.ok ? undefined : result.error).toMatchObject({
      reason: "export_callback_failed",
    });
  });
});
