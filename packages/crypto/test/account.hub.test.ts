// Create an account, then update the profile, against the real hub: its
// routes, its registry and its signature verifier. Every key, body and
// signature comes from this package and the typed client.

import { join } from "node:path";
import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  type CreateAccountResult,
  createAccount,
  discardPendingAccount,
  finalizeAccount,
  fromBase64,
  loadCrypto,
  loadRootKey,
  loadRootPublicKey,
  loadSession,
  MemorySecretStore,
  markSignedOut,
  pinServedRootKey,
  readAccountRecord,
  resumeAccount,
  type SecretStore,
  type Session,
  signInWithPhrase,
  systemClock,
  toHex,
  unixSeconds,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { contains } from "./helpers.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";

let hub: TestHub | undefined;
let crypto: WhitespaceCrypto;

beforeAll(async () => {
  // The module loads before the hub starts, so a failure to load it leaves
  // no hub behind. `startHub` stops the child itself if it fails to start.
  crypto = await loadCrypto();
  hub = await startHub();
});

function running(): TestHub {
  if (hub === undefined) throw new Error("the hub did not start");
  return hub;
}

function settings(store: SecretStore, fetch?: FetchFunction) {
  return {
    baseUrl: running().url,
    hubRootKey: running().rootKey,
    store,
    allowCleartextSigning: true,
    ...(fetch === undefined ? {} : { fetch }),
  };
}

function newAccount(store: SecretStore = new MemorySecretStore()) {
  return createAccount(crypto, settings(store));
}

/**
 * A transport that sends the creation request to the hub and then hands the
 * client `replace(status)` in place of the hub's answer, as a network
 * attacker can. Other requests pass unchanged.
 */
function replacingCreation(statuses: number[], replace: (status: number) => Response) {
  const transport: FetchFunction = async (url, init) => {
    const response = await fetch(url, init);
    if (new URL(String(url)).pathname !== "/identity/accounts") return response;
    statuses.push(response.status);
    await response.arrayBuffer();
    return replace(response.status);
  };
  return transport;
}

function problem(status: number, code: string): Response {
  return new Response(JSON.stringify({ type: "about:blank", title: code, status, code }), {
    status,
    headers: { "Content-Type": "application/problem+json" },
  });
}

/** Checks that the hub lists the root key in `store` and the one device key of `created`. */
async function expectListed(
  created: Extract<CreateAccountResult, { ok: true }>,
  store: SecretStore,
) {
  const keys = await created.client.get("/identity/accounts/{account}/keys", {
    path: { account: created.session.accountText },
  });
  if (!keys.ok) throw new Error(keys.error.message);
  const viewer = crypto.createViewerState(running().rootKey, systemClock);
  const hubKeys = await created.client.get("/directory/hub-keys");
  if (!hubKeys.ok) throw new Error(hubKeys.error.message);
  for (const certificate of hubKeys.data.certificates) {
    viewer.addHubKeyCertificate(fromBase64(certificate));
  }
  const rootKey = await created.client.get("/directory/accounts/{account}/root-key", {
    path: { account: created.session.accountText },
  });
  if (!rootKey.ok) throw new Error(rootKey.error.message);
  pinServedRootKey(viewer, created.session.account, rootKey.data);
  const pinned = viewer.pinnedRootKey(created.session.account);
  expect(pinned).toEqual(await loadRootPublicKey(crypto, store));
  expect(keys.data.devices.map((d) => d.key_id)).toEqual([toHex(created.session.deviceKeyId)]);
}

afterAll(async () => {
  // Also stops a hub whose startup has not finished.
  await stopAllHubs();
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
  const store = new MemorySecretStore();
  const created = await newAccount(store);
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
  expect(created.record).toMatchObject({ state: "acknowledged" });
  const { client, session } = created;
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
  await expectListed(created, store);
});

test("publish a post, keep the session across a restart and sign out", async () => {
  const store = new MemorySecretStore();
  const created = await newAccount(store);
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);

  const post = created.session.signPost(
    { blocks: [{ kind: "text", text: "Hello from the crypto package." }], language: "en" },
    { createdAt: systemClock() },
  );
  const published = await created.client.put("/posts/{post_id}", {
    path: { post_id: post.postIdText },
    body: post.body,
  });
  if (!published.ok) throw new Error(published.error.message);
  expect(published.data.post_id).toBe(post.postIdText);
  const fetched = await connect().get("/posts/{post_id}", { path: { post_id: post.postIdText } });
  if (!fetched.ok) throw new Error(fetched.error.message);
  expect(toHex(fromBase64(fetched.data.post))).toBe(toHex(post.envelope));

  // Once the app finalizes the record, the session survives a restore and
  // signs for the same hub.
  const finalized = await finalizeAccount(crypto, store, running().rootKey, created.record);
  expect(finalized).toMatchObject({ state: "finalized" });
  if (finalized === null) throw new Error("not finalized");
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
  // The app removes the device key from the record. The root key stays,
  // because nobody confirmed the phrase.
  expect(await markSignedOut(store, finalized)).toMatchObject({ state: "signed_out" });
  expect(await loadSession(crypto, store, running().rootKey)).toBeNull();
  expect(await loadRootKey(crypto, store)).not.toBeNull();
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
  expect(created).toMatchObject({ ok: false, step: "account", outcome: "unknown" });
  if (created.ok || created.step !== "account" || created.outcome !== "unknown") return;
  expect(created.error.kind === "problem" && created.error.is("bad_signature")).toBe(true);
  // An unsigned refusal does not remove the keys. The app does, on purpose.
  expect(await readAccountRecord(store)).toEqual(created.record);
  expect(await discardPendingAccount(store, created.record)).toBe(true);
  expect(await readAccountRecord(store)).toBeNull();
});

test.each([
  [
    "lost",
    (): Response => {
      throw new TypeError("connection reset");
    },
  ],
  ["replaced with a 404 unknown_account", () => problem(404, "unknown_account")],
  ["replaced with a 400 problem", () => problem(400, "malformed")],
  [
    "replaced with an acknowledgement of nothing",
    () => new Response("null", { status: 201, headers: { "Content-Type": "application/json" } }),
  ],
])("an account whose creation answer was %s is recovered by resuming", async (_, replace) => {
  const store = new MemorySecretStore();
  const statuses: number[] = [];
  const first = await createAccount(crypto, settings(store, replacingCreation(statuses, replace)));
  expect(first).toMatchObject({ ok: false, step: "account", outcome: "unknown" });
  // The hub created the account, and the client never saw that answer.
  expect(statuses).toEqual([201]);
  expect(await readAccountRecord(store)).toMatchObject({ state: "pending" });

  // The hub accepts the same certificate again under a new signature.
  const resumed = await resumeAccount(crypto, settings(store));
  if (resumed === null || !resumed.ok) throw new Error("not resumed");
  expect(resumed.record).toMatchObject({ state: "acknowledged" });
  await expectListed(resumed, store);

  // The app finalizes, and the stored session signs for the account.
  const finalized = await finalizeAccount(crypto, store, running().rootKey, resumed.record);
  expect(finalized).toMatchObject({ state: "finalized" });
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

test("a hub with terms takes the text it answered with, also when the first answer is lost", async () => {
  const texts = join(__dirname, "../../../apps/mobile/e2e/support/legal-texts");
  const { url: baseUrl, rootKey: hubRootKey } = await startHub({
    env: { WS_API_LEGAL_TEXTS_DIR: texts },
  });
  const shown = await createApiClient({ baseUrl }).get("/legal/{document}/{language}", {
    path: { document: "terms", language: "de" },
  });
  if (!shown.ok) throw new Error(shown.error.message);
  const create = (text: typeof shown.data, store: SecretStore, send?: FetchFunction) =>
    createAccount(crypto, {
      ...settings(store, send),
      baseUrl,
      hubRootKey,
      terms: { text, minimumAge: 16 },
    });

  const other = { ...shown.data, applies_from: "2027-01-02" };
  const refused = await create(other, new MemorySecretStore());
  if (refused.ok || refused.error.kind !== "problem") throw new Error("not refused");
  expect(refused.error.is("terms_not_current")).toBe(true);

  const store = new MemorySecretStore();
  const lost = await create(shown.data, store, async (url, init) => {
    const response = await fetch(url, init);
    if (new URL(String(url)).pathname !== "/identity/accounts") return response;
    expect(response.status).toBe(201);
    throw new TypeError("connection reset");
  });
  expect(lost).toMatchObject({ ok: false, step: "account", outcome: "unknown" });
  const again = await resumeAccount(crypto, { ...settings(store), baseUrl, hubRootKey });
  expect(again?.ok).toBe(true);
});

/** An account without a profile: the phrase alone has to find it. */
async function accountWithPhrase() {
  const store = new MemorySecretStore();
  const created = await newAccount(store);
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
  const rootKey = await loadRootKey(crypto, store);
  if (rootKey === null) throw new Error("no root key");
  return { created, rootKey, phrase: rootKey.phrase() };
}

async function deviceKeyIds(session: Session) {
  const keys = await connect(session.signer()).get("/identity/accounts/{account}/keys", {
    path: { account: session.accountText },
  });
  if (!keys.ok) throw new Error(keys.error.message);
  return keys.data.devices.map((device) => device.key_id).sort();
}

/** A transport that keeps what it sent: the method and address, then the body. */
function recording(sent: string[], hub: FetchFunction = fetch): FetchFunction {
  return (url, init) => {
    const body = init.body instanceof Uint8Array ? new TextDecoder().decode(init.body) : "";
    sent.push(`${init.method} ${url} ${body}`);
    return hub(url, init);
  };
}

/**
 * A transport that sends the enrolment of a new device only if `reachesHub`,
 * and then gives `answer`, or a lost connection, in place of the hub's answer.
 */
function losingEnrolment(reachesHub: boolean, answer?: () => Response): FetchFunction {
  return async (url, init) => {
    const enrols = String(url).endsWith("/certificates");
    if (!enrols || reachesHub) {
      const response = await fetch(url, init);
      if (!enrols) return response;
      expect(response.status).toBe(201);
    }
    if (answer !== undefined) return answer();
    throw new TypeError("connection reset");
  };
}

test("a second device signs in with the phrase, keeps no root key, and signs in again", async () => {
  const { created: first, rootKey, phrase } = await accountWithPhrase();
  const store = new MemorySecretStore();
  const sent: string[] = [];
  const second = await signInWithPhrase(crypto, {
    ...settings(store, recording(sent)),
    phrase,
  });
  if (!second.ok) throw new Error(second.step);
  expect(second.record).toMatchObject({ state: "acknowledged", account: first.record.account });
  const signedIn = await finalizeAccount(crypto, store, running().rootKey, second.record);
  if (signedIn === null) throw new Error("not finalized");

  // Both devices sign, each with its own key.
  const session = await loadSession(crypto, store, running().rootKey);
  if (session === null) throw new Error("no session");
  const both = [first.session.deviceKeyId, session.deviceKeyId].map(toHex).sort();
  expect(await deviceKeyIds(first.session)).toEqual(both);
  expect(await deviceKeyIds(session)).toEqual(both);

  // The seed is not in the record, and neither it nor the phrase was in any request.
  const seed = rootKey.exportForDeviceStorage().subarray(6);
  const stored = (await store.get("account")) ?? seed;
  expect(Buffer.from(stored).includes(Buffer.from(seed))).toBe(false);
  expect(signedIn.rootKey).toBe("phrase_only");
  expect(sent.length).toBeGreaterThan(0);
  expect(contains(sent.join("\n"), seed)).toBe(false);
  expect(sent.join("\n")).not.toContain(phrase.split(" ").slice(0, 2).join(" "));

  // Signed out, the device holds nothing that stands in the way.
  expect(await markSignedOut(store, signedIn)).toBe("removed");
  const again = await signInWithPhrase(crypto, { ...settings(store), phrase });
  expect(again.ok && again.record.account).toBe(first.record.account);
});

test.each([
  ["never reached the hub", losingEnrolment(false)],
  ["lost its answer", losingEnrolment(true)],
  [
    "was answered for another device",
    losingEnrolment(true, () =>
      Response.json({ key_id: "00".repeat(32), certificate: "", recorded_at: 1 }, { status: 201 }),
    ),
  ],
])("a sign-in whose enrolment %s ends as one new device", async (_, transport) => {
  const { created: first, phrase } = await accountWithPhrase();
  const store = new MemorySecretStore();
  const cut = await signInWithPhrase(crypto, {
    ...settings(store, transport),
    phrase,
  });
  expect(cut).toMatchObject({ ok: false, step: "account", outcome: "unknown" });
  expect(await readAccountRecord(store)).toMatchObject({
    state: "pending",
    attempts: 1,
    rootKey: "phrase_only",
  });

  const resumed = await resumeAccount(crypto, settings(store));
  if (resumed === null || !resumed.ok) throw new Error("not resumed");
  expect(resumed.record).toMatchObject({ state: "acknowledged" });
  expect(await deviceKeyIds(first.session)).toEqual(
    [first.session.deviceKeyId, resumed.session.deviceKeyId].map(toHex).sort(),
  );
});

test("a sign-in that cannot be right enrols nothing and stores nothing", async () => {
  const { created: first, phrase } = await accountWithPhrase();
  const { created: stranger } = await accountWithPhrase();
  const other = crypto.generateRootKey();
  const right = { phrase, hubRootKey: running().rootKey, hub: fetch };
  const lying: FetchFunction = (url, init) =>
    String(url).endsWith("/account-lookups")
      ? Promise.resolve(Response.json({ account: stranger.record.account }))
      : fetch(url, init);
  const cases = [
    [
      { ...right, phrase: `${phrase} abandon` },
      { step: "phrase", fault: { kind: "wrong_count" } },
    ],
    [{ ...right, phrase: other.phrase() }, { step: "no_account" }],
    // A hub that names another account cannot make the device enrol there.
    [
      { ...right, hub: lying },
      { step: "unverified", code: "root_key_changed" },
    ],
    [
      { ...right, hubRootKey: other.verifyingKey },
      { step: "unverified", code: "wrong_signer" },
    ],
  ] as const;
  for (const [{ hub, ...given }, expected] of cases) {
    const store = new MemorySecretStore();
    const sent: string[] = [];
    const result = await signInWithPhrase(crypto, {
      ...settings(store, recording(sent, hub)),
      ...given,
    });
    expect(result).toEqual({ ok: false, ...expected });
    expect(sent.filter((request) => request.includes("/certificates"))).toEqual([]);
    expect(sent.length > 0).toBe(expected.step !== "phrase");
    expect(await readAccountRecord(store)).toBeNull();
  }
  expect(await deviceKeyIds(first.session)).toHaveLength(1);
});

test("a sign-in to an account deleted in the meantime says so and leaves no record", async () => {
  const { created: first, rootKey, phrase } = await accountWithPhrase();
  const store = new MemorySecretStore();
  const options = { ...settings(store, losingEnrolment(false)), phrase };
  expect(await signInWithPhrase(crypto, options)).toMatchObject({ outcome: "unknown" });

  const { account, accountText } = first.session;
  const deletion = rootKey.deleteAccount(account, running().rootKey, systemClock());
  const deleted = await first.client.post("/identity/accounts/{account}/deletion", {
    path: { account: accountText },
    body: deletion.body,
  });
  if (!deleted.ok) throw new Error(deleted.error.message);

  // Another tab writes the record at the moment this one removes it.
  let raced = false;
  const busy: SecretStore = {
    get: (name) => store.get(name),
    set: (name, value) => store.set(name, value),
    delete: (name) => store.delete(name),
    replace: async (name, expected, next) => {
      if (next === null && !raced) {
        raced = true;
        return false;
      }
      return store.replace(name, expected, next);
    },
  };
  expect(await resumeAccount(crypto, settings(busy))).toMatchObject({ step: "deleted" });
  expect(raced).toBe(true);
  expect(await readAccountRecord(store)).toBeNull();
  // From then on the hub answers as for words that nobody has.
  expect(await signInWithPhrase(crypto, options)).toEqual({ ok: false, step: "no_account" });
});
