// The signer against the typed client with a fake transport. The hub tests
// verify the same signatures with the hub's own verifier.

import {
  createApiClient,
  type FetchFunction,
  type SignatureInput,
  type Signer,
} from "@whitespace/api-client";
import { fromBase64, loadCrypto, unixSeconds, type WhitespaceCrypto } from "../src/index.ts";
import { hexOf, loadFixture } from "./helpers.ts";

const fixture = loadFixture();

let crypto: WhitespaceCrypto;
beforeAll(async () => {
  crypto = await loadCrypto();
});

interface Sent {
  url: string;
  method: string;
  header: string | null;
  body: string | null;
  bytes: Uint8Array;
}

function recorder(): { fetch: FetchFunction; sent: Sent[] } {
  const sent: Sent[] = [];
  const fetch: FetchFunction = async (url, init) => {
    const headers = new Headers(init?.headers);
    const body = init?.body;
    sent.push({
      url: String(url),
      method: init?.method ?? "GET",
      header: headers.get("Whitespace-Signature"),
      body: body instanceof Uint8Array ? new TextDecoder().decode(body) : null,
      bytes: body instanceof Uint8Array ? new Uint8Array(body) : new Uint8Array(),
    });
    return new Response(JSON.stringify({ items: [], next_cursor: null }), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  };
  return { fetch, sent };
}

/** The fields of a `Whitespace-Signature` block (identity protocol section 10.5). */
function fields(header: string) {
  const block = fromBase64(header);
  const view = new DataView(block.buffer, block.byteOffset, block.byteLength);
  return {
    length: block.length,
    version: block[0],
    account: hexOf(block.subarray(1, 17)),
    keyId: hexOf(block.subarray(17, 49)),
    time: Number(view.getBigUint64(49)),
    nonce: hexOf(block.subarray(57, 73)),
    tag: block[73],
  };
}

test("the signer signs what the client sends, at the clock's time", async () => {
  const session = crypto.generateSession(fixture.account, fixture.hubRootKey);
  let time = unixSeconds(1_800_000_123);
  const { fetch, sent } = recorder();
  const client = createApiClient({
    baseUrl: "https://hub.example",
    signer: session.signer(() => time),
    fetch,
  });

  await client.get("/social/following", { query: { limit: 5 } });
  time = unixSeconds(time + 7);
  await client.get("/social/following", { query: { limit: 5 } });

  expect(sent).toHaveLength(2);
  const [first, second] = sent.map((s) => fields(s.header ?? ""));
  expect(first).toMatchObject({
    length: 3383,
    version: 1,
    account: session.accountText,
    keyId: hexOf(session.deviceKeyId),
    time: 1_800_000_123,
    tag: 0x32,
  });
  expect(second?.time).toBe(1_800_000_130);
  // Every request draws a new nonce.
  expect(second?.nonce).not.toBe(first?.nonce);
});

/**
 * A signer that records what it was asked to sign. The hub tests verify the
 * same signatures over the same kinds of request with the hub's verifier.
 */
function recordingSigner(sign: Signer): { signer: Signer; inputs: SignatureInput[] } {
  const inputs: SignatureInput[] = [];
  return {
    inputs,
    signer: async (input) => {
      inputs.push({ ...input, body: input.body.slice() });
      return sign(input);
    },
  };
}

test.each([
  ["a query that needs percent-encoding", "get"],
  ["an empty body", "put-empty"],
  ["a JSON body", "put"],
] as const)("the signer signs the bytes the client sends: %s", async (_, kind) => {
  const session = crypto.generateSession(fixture.account, fixture.hubRootKey);
  const time = unixSeconds(1_800_000_123);
  const { fetch, sent } = recorder();
  const { signer, inputs } = recordingSigner(session.signer(() => time));
  const client = createApiClient({ baseUrl: "https://hub.example", signer, fetch });

  if (kind === "get") {
    await client.get("/social/following", {
      query: { limit: 5, cursor: "a b/c?d=e&f+g%h\u00e9" },
    });
  } else if (kind === "put-empty") {
    await client.put("/social/following/{account}", { path: { account: "ab".repeat(16) } });
  } else {
    await client.put("/profiles/me", {
      body: { handle: "someone", display_name: "Some \u00f6ne" },
    });
  }

  expect(sent).toHaveLength(1);
  expect(inputs).toHaveLength(1);
  const [wire] = sent;
  const [input] = inputs;
  if (wire === undefined || input === undefined) throw new Error("nothing sent");
  // What was signed is what went on the wire: method, path, raw query, body.
  const url = new URL(wire.url);
  expect(input.method).toBe(wire.method);
  expect(input.path).toBe(url.pathname);
  expect(input.rawQuery).toBe(url.search.replace(/^\?/, ""));
  expect(hexOf(input.body)).toBe(hexOf(wire.bytes));
  expect(input.body.length === 0).toBe(kind !== "put");
  if (kind === "get") {
    expect(input.rawQuery).toContain("%");
    expect(url.searchParams.get("cursor")).toBe("a b/c?d=e&f+g%h\u00e9");
  }
  // The header is a signature over that input at the clock's time.
  expect(fields(wire.header ?? "")).toMatchObject({
    time: 1_800_000_123,
    account: session.accountText,
  });
});

test("the default clock is the device clock in seconds", async () => {
  const session = crypto.generateSession(fixture.account, fixture.hubRootKey);
  const { fetch, sent } = recorder();
  const client = createApiClient({
    baseUrl: "https://hub.example",
    signer: session.signer(),
    fetch,
  });
  // check-allow(test-clock): the default signer reads the system clock, which is what this test claims.
  const before = Math.floor(Date.now() / 1000);
  await client.get("/social/following", { query: { limit: 5 } });
  // check-allow(test-clock): the default signer again.
  const after = Math.floor(Date.now() / 1000);
  const time = fields(sent[0]?.header ?? "").time;
  expect(time).toBeGreaterThanOrEqual(before);
  expect(time).toBeLessThanOrEqual(after);
});

test("a signed-out session makes the client refuse to send", async () => {
  const session = crypto.generateSession(fixture.account, fixture.hubRootKey);
  const { fetch, sent } = recorder();
  const client = createApiClient({
    baseUrl: "https://hub.example",
    signer: session.signer(),
    fetch,
  });
  session.signOut(fixture.now);
  const result = await client.get("/social/following", { query: { limit: 5 } });
  expect(result.ok).toBe(false);
  if (!result.ok) {
    expect(result.error.kind).toBe("signature");
    expect(result.error.message).not.toContain("signed_out");
  }
  expect(sent).toHaveLength(0);
});
