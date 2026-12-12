// Create an account, then update the profile, against the real hub: its
// routes, its registry and its signature verifier. Every key, body and
// signature comes from this package and the typed client.

import { createApiClient } from "@whitespace/api-client";
import {
  createAccount,
  fromBase64,
  loadCrypto,
  loadSession,
  MemorySecretStore,
  saveSession,
  systemClock,
  toHex,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { startHub, type TestHub } from "./hub.ts";

let hub: TestHub;
let crypto: WhitespaceCrypto;

beforeAll(async () => {
  [hub, crypto] = await Promise.all([startHub(), loadCrypto()]);
});

afterAll(async () => {
  await hub?.stop();
});

function connect(signer?: Parameters<typeof createApiClient>[0]["signer"]) {
  return createApiClient({
    baseUrl: hub.url,
    allowCleartextSigning: true,
    ...(signer === undefined ? {} : { signer }),
  });
}

test("create an account, then update my profile", async () => {
  const created = await createAccount(crypto, {
    baseUrl: hub.url,
    hubRootKey: hub.rootKey,
    allowCleartextSigning: true,
  });
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
  const { client, session, rootKey } = created;
  expect(toHex(session.audience)).toBe(toHex(crypto.hubAudience(hub.rootKey)));

  const profile = await client.put("/profiles/me", {
    body: { handle: "crypto.e2e", display_name: "Crypto e2e" },
  });
  if (!profile.ok) throw new Error(profile.error.message);
  expect(profile.status).toBe(201);
  expect(profile.data).toMatchObject({
    account: session.accountText,
    handle: "crypto.e2e",
    display_name: "Crypto e2e",
  });

  const read = await client.get("/profiles/me");
  expect(read.ok && read.data.display_name).toBe("Crypto e2e");

  // The hub lists the root key and the device key it certified.
  const keys = await client.get("/identity/accounts/{account}/keys", {
    path: { account: session.accountText },
  });
  if (!keys.ok) throw new Error(keys.error.message);
  expect(toHex(fromBase64(keys.data.root_key))).toBe(toHex(rootKey.verifyingKey));
  expect(keys.data.devices.map((d) => d.key_id)).toEqual([toHex(session.deviceKeyId)]);
});

test("publish a post, keep the session across a restart and sign out", async () => {
  const created = await createAccount(crypto, {
    baseUrl: hub.url,
    hubRootKey: hub.rootKey,
    allowCleartextSigning: true,
  });
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);

  const post = created.session.signTextPost("Hello from the crypto package.", {
    language: "en",
    createdAt: systemClock(),
  });
  const published = await created.client.put("/posts/{post_id}", {
    path: { post_id: post.postIdText },
    body: post.body,
  });
  if (!published.ok) throw new Error(published.error.message);
  expect(published.data.post_id).toBe(post.postIdText);
  const fetched = await connect().get("/posts/{post_id}", { path: { post_id: post.postIdText } });
  if (!fetched.ok) throw new Error(fetched.error.message);
  expect(toHex(fromBase64(fetched.data.post))).toBe(toHex(post.envelope));

  // The session survives a store and restore, and signs for the same hub.
  const store = new MemorySecretStore();
  await saveSession(store, created.session);
  const restored = await loadSession(crypto, store, hub.rootKey);
  if (restored === null) throw new Error("no session");
  const following = await connect(restored.signer()).get("/social/following", {
    query: { limit: 5 },
  });
  expect(following.ok).toBe(true);

  // Sign out. The route is unsigned: the statement is the proof.
  const signOut = restored.signOut(systemClock());
  const receipt = await connect().post("/identity/accounts/{account}/sign-outs", {
    path: { account: restored.accountText },
    body: signOut.body,
  });
  expect(receipt.ok && receipt.status).toBe(201);
  // The other copy of the session still holds the key, and the hub refuses it.
  const refused = await created.client.get("/social/following", { query: { limit: 5 } });
  expect(!refused.ok && refused.error.kind === "problem" && refused.error.is("wrong_signer")).toBe(
    true,
  );
});

test("the hub refuses a signature from a clock an hour behind", async () => {
  const created = await createAccount(crypto, {
    baseUrl: hub.url,
    hubRootKey: hub.rootKey,
    allowCleartextSigning: true,
  });
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
  const late = connect(created.session.signer(() => systemClock() - 3600));
  const result = await late.get("/profiles/me");
  expect(!result.ok && result.error.kind === "problem" && result.error.is("expired")).toBe(true);
});

test("the hub refuses a session made for another hub", async () => {
  const otherHub = crypto.generateRootKey().verifyingKey;
  const created = await createAccount(crypto, {
    baseUrl: hub.url,
    hubRootKey: otherHub,
    allowCleartextSigning: true,
  });
  expect(created.ok).toBe(false);
  if (!created.ok) {
    expect(created.step).toBe("account");
    expect(created.error.kind === "problem" && created.error.is("bad_signature")).toBe(true);
  }
});
