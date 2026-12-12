// Create an account, then update the profile, against the real hub: its
// routes, its registry and its signature verifier. Every key, body and
// signature comes from this package and the typed client.

import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  createAccount,
  fromBase64,
  loadCrypto,
  loadSession,
  MemorySecretStore,
  resumeAccount,
  saveSession,
  systemClock,
  toHex,
  unixSeconds,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { startHub, type TestHub } from "./hub.ts";

let hub: TestHub | undefined;
let crypto: WhitespaceCrypto;

beforeAll(async () => {
  // `hub` is set as soon as the hub runs, so `afterAll` stops it even if
  // loading the module fails.
  const starting = startHub().then((started) => {
    hub = started;
    return started;
  });
  [, crypto] = await Promise.all([starting, loadCrypto()]);
});

function running(): TestHub {
  if (hub === undefined) throw new Error("the hub did not start");
  return hub;
}

function newAccount(fetch?: FetchFunction) {
  return createAccount(crypto, {
    baseUrl: running().url,
    hubRootKey: running().rootKey,
    store: new MemorySecretStore(),
    allowCleartextSigning: true,
    ...(fetch === undefined ? {} : { fetch }),
  });
}

afterAll(async () => {
  await hub?.stop();
});

function connect(signer?: Parameters<typeof createApiClient>[0]["signer"], fetch?: FetchFunction) {
  return createApiClient({
    baseUrl: running().url,
    allowCleartextSigning: true,
    ...(signer === undefined ? {} : { signer }),
    ...(fetch === undefined ? {} : { fetch }),
  });
}

test("create an account, then update my profile", async () => {
  const created = await newAccount();
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
  const { client, session, rootKey } = created;
  expect(toHex(session.audience)).toBe(toHex(crypto.hubAudience(running().rootKey)));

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
  const created = await newAccount();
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
  const restored = await loadSession(crypto, store, running().rootKey);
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
  const created = await newAccount();
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
  const late = connect(created.session.signer(() => unixSeconds(systemClock() - 3600)));
  const result = await late.get("/profiles/me");
  expect(!result.ok && result.error.kind === "problem" && result.error.is("expired")).toBe(true);
});

test("the hub refuses a session made for another hub", async () => {
  const otherHub = crypto.generateRootKey().verifyingKey;
  const store = new MemorySecretStore();
  const created = await createAccount(crypto, {
    baseUrl: running().url,
    hubRootKey: otherHub,
    store,
    allowCleartextSigning: true,
  });
  expect(created).toMatchObject({ ok: false, step: "account", outcome: "not_created" });
  if (!created.ok) {
    expect(created.error.kind === "problem" && created.error.is("bad_signature")).toBe(true);
  }
  // The hub refused the only copy, so nothing exists and nothing is kept.
  expect(await store.get("pending-account")).toBeNull();
});

test("an account whose creation answer was lost is recovered by resuming", async () => {
  const store = new MemorySecretStore();
  // The creation request reaches the hub, and its answer is lost.
  const lost: number[] = [];
  const losing: FetchFunction = async (url, init) => {
    const response = await fetch(url, init);
    if (new URL(String(url)).pathname === "/identity/accounts") {
      lost.push(response.status);
      throw new TypeError("connection reset");
    }
    return response;
  };
  const settings = {
    baseUrl: running().url,
    hubRootKey: running().rootKey,
    store,
    allowCleartextSigning: true,
  };
  const first = await createAccount(crypto, { ...settings, fetch: losing });
  expect(first).toMatchObject({ ok: false, step: "account", outcome: "unknown" });
  // The hub created the account.
  expect(lost).toEqual([201]);
  expect(await store.get("pending-account")).not.toBeNull();

  // The hub accepts the same certificate again under a new signature.
  const resumed = await resumeAccount(crypto, settings);
  if (resumed === null || !resumed.ok) throw new Error("not resumed");
  expect(await store.get("pending-account")).toBeNull();
  const keys = await resumed.client.get("/identity/accounts/{account}/keys", {
    path: { account: resumed.session.accountText },
  });
  if (!keys.ok) throw new Error(keys.error.message);
  expect(toHex(fromBase64(keys.data.root_key))).toBe(toHex(resumed.rootKey.verifyingKey));
  expect(keys.data.devices.map((d) => d.key_id)).toEqual([toHex(resumed.session.deviceKeyId)]);
  // The restored session from the store signs for the account too.
  const stored = await loadSession(crypto, store, running().rootKey);
  if (stored === null) throw new Error("no session stored");
  const again = await connect(stored.signer()).get("/identity/accounts/{account}/keys", {
    path: { account: stored.accountText },
  });
  expect(again.ok).toBe(true);
});

/** A transport that changes the request after it was signed. */
function tampering(
  change: (
    url: URL,
    body: Uint8Array<ArrayBuffer> | undefined,
  ) => Uint8Array<ArrayBuffer> | undefined,
) {
  const transport: FetchFunction = async (url, init) => {
    const target = new URL(String(url));
    const sent = init.body;
    const changed = change(target, sent instanceof Uint8Array ? new Uint8Array(sent) : undefined);
    const response = await fetch(target, changed === undefined ? init : { ...init, body: changed });
    // A new response without the changed URL, which the client would take
    // for a followed redirect.
    return new Response(response.body, { status: response.status, headers: response.headers });
  };
  return transport;
}

test("the hub verifies signatures over percent-encoded queries, empty and JSON bodies", async () => {
  const [a, b] = await Promise.all([newAccount(), newAccount()]);
  if (!a.ok || !b.ok) throw new Error("not created");

  // A query that needs percent-encoding. The hub reads the cursor only
  // after the signature passed, so `invalid_cursor` shows that it did.
  const cursor = "a b/c?d=e&f+g%h\u00e9";
  const listed = await a.client.get("/social/following", { query: { limit: 5, cursor } });
  expect(!listed.ok && listed.error.kind === "problem" && listed.error.is("invalid_cursor")).toBe(
    true,
  );

  // An empty body.
  const followed = await a.client.put("/social/following/{account}", {
    path: { account: b.session.accountText },
  });
  if (!followed.ok) throw new Error(followed.error.message);

  // A JSON body.
  const profile = await a.client.put("/profiles/me", {
    body: { handle: "crypto.signed", display_name: "Sign\u00e9d" },
  });
  if (!profile.ok) throw new Error(profile.error.message);

  // One transmitted field changed after signing fails the signature.
  const changedQuery = connect(
    a.session.signer(),
    tampering((url) => {
      url.searchParams.set("cursor", `${cursor}x`);
      return undefined;
    }),
  );
  const q = await changedQuery.get("/social/following", { query: { limit: 5, cursor } });
  expect(!q.ok && q.error.kind === "problem" && q.error.is("bad_signature")).toBe(true);

  const changedBody = connect(
    a.session.signer(),
    tampering((_, body) => {
      if (body === undefined) throw new Error("no body");
      const text = new TextDecoder().decode(body).replace("crypto.signed", "crypto.signee");
      return new TextEncoder().encode(text);
    }),
  );
  const p = await changedBody.put("/profiles/me", {
    body: { handle: "crypto.signed", display_name: "Sign\u00e9d" },
  });
  expect(!p.ok && p.error.kind === "problem" && p.error.is("bad_signature")).toBe(true);

  const changedPath = connect(
    a.session.signer(),
    tampering((url) => {
      url.pathname = `/social/following/${a.session.accountText}`;
      return undefined;
    }),
  );
  const f = await changedPath.put("/social/following/{account}", {
    path: { account: b.session.accountText },
  });
  expect(!f.ok && f.error.kind === "problem" && f.error.is("bad_signature")).toBe(true);
});
