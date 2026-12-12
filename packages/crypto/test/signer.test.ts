// The signer against the typed client with a fake transport. The hub tests
// verify the same signatures with the hub's own verifier.

import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import { fromBase64, loadCrypto, type WhitespaceCrypto } from "../src/index.ts";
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
  let time = 1_800_000_123;
  const { fetch, sent } = recorder();
  const client = createApiClient({
    baseUrl: "https://hub.example",
    signer: session.signer(() => time),
    fetch,
  });

  await client.get("/social/following", { query: { limit: 5 } });
  time += 7;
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

test("the default clock is the device clock in seconds", async () => {
  const session = crypto.generateSession(fixture.account, fixture.hubRootKey);
  const { fetch, sent } = recorder();
  const client = createApiClient({
    baseUrl: "https://hub.example",
    signer: session.signer(),
    fetch,
  });
  const before = Math.floor(Date.now() / 1000);
  await client.get("/social/following", { query: { limit: 5 } });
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
