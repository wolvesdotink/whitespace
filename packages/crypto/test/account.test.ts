// Account creation and its pending record against a fake transport. The hub
// tests run the same flow against the real hub, a lost answer included.

import type { FetchFunction } from "@whitespace/api-client";
import {
  createAccount,
  discardPendingAccount,
  fromBase64,
  hasPendingAccount,
  loadCrypto,
  loadRootKey,
  loadSession,
  MemorySecretStore,
  resumeAccount,
  type SecretStore,
  type StoreName,
  StoreOccupiedError,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { hexOf, loadFixture } from "./helpers.ts";

const f = loadFixture();
const account = "ac".repeat(16);

let crypto: WhitespaceCrypto;
beforeAll(async () => {
  crypto = await loadCrypto();
});

function json(status: number, body: unknown, type = "application/json"): Response {
  return new Response(JSON.stringify(body), { status, headers: { "Content-Type": type } });
}

function problem(status: number, code: string): Response {
  return json(
    status,
    { type: "about:blank", title: code, status, code },
    "application/problem+json",
  );
}

interface Attempt {
  body: string;
  signature: string | null;
}

/**
 * A fake hub: it reserves `account` and answers each creation request with
 * the next of `answers`, a response or a function that throws.
 */
function fakeHub(answers: (Response | (() => never))[]): {
  fetch: FetchFunction;
  attempts: Attempt[];
} {
  const attempts: Attempt[] = [];
  const fetch: FetchFunction = async (url, init) => {
    const path = new URL(String(url)).pathname;
    if (path === "/identity/reservations") {
      return json(201, { account, expires_at: f.now + 600 });
    }
    if (path === "/identity/accounts") {
      const body = init?.body;
      attempts.push({
        body: body instanceof Uint8Array ? new TextDecoder().decode(body) : "",
        signature: new Headers(init?.headers).get("Whitespace-Signature"),
      });
      const answer = answers.shift();
      if (answer === undefined) throw new Error("no answer left");
      return typeof answer === "function" ? answer() : answer;
    }
    throw new Error(`unexpected ${path}`);
  };
  return { fetch, attempts };
}

function created(status: 200 | 201): Response {
  return json(status, {
    account,
    root_key_id: "00".repeat(32),
    device_key_id: "00".repeat(32),
    recorded_at: f.now,
  });
}

function options(store: SecretStore, fetch: FetchFunction) {
  return { baseUrl: "https://hub.example", hubRootKey: f.hubRootKey, store, fetch };
}

async function names(store: SecretStore): Promise<StoreName[]> {
  const all: StoreName[] = ["root-key", "session", "viewer-state", "pending-account"];
  const held: StoreName[] = [];
  for (const name of all) if ((await store.get(name)) !== null) held.push(name);
  return held;
}

test("success stores the keys and deletes the pending record", async () => {
  const store = new MemorySecretStore();
  const hub = fakeHub([created(201)]);
  const result = await createAccount(crypto, options(store, hub.fetch));
  if (!result.ok) throw new Error("not created");
  expect(await names(store)).toEqual(["root-key", "session"]);
  expect(hexOf((await loadRootKey(crypto, store))?.keyId ?? new Uint8Array())).toBe(
    hexOf(result.rootKey.keyId),
  );
  expect((await loadSession(crypto, store, f.hubRootKey))?.accountText).toBe(account);
});

test("a failure before the request is sent drops the keys and stores nothing", async () => {
  const inner = new MemorySecretStore();
  const failing: SecretStore = {
    get: (name) => inner.get(name),
    delete: (name) => inner.delete(name),
    set: async () => {
      throw new Error("storage full");
    },
  };
  const hub = fakeHub([created(201)]);
  await expect(createAccount(crypto, options(failing, hub.fetch))).rejects.toThrow("storage full");
  // The pending record could not be stored, so the request was not sent.
  expect(hub.attempts).toHaveLength(0);
  expect(await names(inner)).toEqual([]);
});

test("a lost answer keeps the pending record, and resuming sends the same enrolment", async () => {
  const store = new MemorySecretStore();
  const hub = fakeHub([
    () => {
      throw new TypeError("connection reset");
    },
    created(200),
  ]);
  const first = await createAccount(crypto, options(store, hub.fetch));
  expect(first).toMatchObject({ ok: false, step: "account", outcome: "unknown" });
  if (!first.ok) expect(first.error.kind).toBe("network");
  expect(await names(store)).toEqual(["pending-account"]);
  expect(await hasPendingAccount(store)).toBe(true);
  // A new account cannot start over the pending one.
  await expect(createAccount(crypto, options(store, hub.fetch))).rejects.toBeInstanceOf(
    StoreOccupiedError,
  );

  const resumed = await resumeAccount(crypto, options(store, hub.fetch));
  if (resumed === null || !resumed.ok) throw new Error("not resumed");
  expect(resumed.session.accountText).toBe(account);
  expect(await names(store)).toEqual(["root-key", "session"]);
  expect(await resumeAccount(crypto, options(store, hub.fetch))).toBeNull();

  // The same body, so the same certificate, under a new signature.
  const [a, b] = hub.attempts;
  expect(b?.body).toBe(a?.body);
  expect(b?.signature).not.toBe(a?.signature);
  const certificate = JSON.parse(a?.body ?? "{}") as { account: string; certificate: string };
  expect(certificate.account).toBe(account);
  expect(fromBase64(certificate.certificate).length).toBeGreaterThan(0);
});

test.each([
  ["a server error", () => problem(503, "unavailable")],
  ["an unusable success body", () => new Response("not json", { status: 201 })],
  ["a request that expired on the way", () => problem(401, "expired")],
  ["a replay of a copy that got there first", () => problem(409, "replayed")],
])("the outcome of %s is unknown and the keys stay", async (_, answer) => {
  const store = new MemorySecretStore();
  const hub = fakeHub([answer()]);
  const result = await createAccount(crypto, options(store, hub.fetch));
  expect(result).toMatchObject({ ok: false, step: "account", outcome: "unknown" });
  expect(await names(store)).toEqual(["pending-account"]);
});

test("a definite refusal drops the keys and the pending record", async () => {
  const store = new MemorySecretStore();
  const hub = fakeHub([problem(401, "bad_signature")]);
  const result = await createAccount(crypto, options(store, hub.fetch));
  expect(result).toMatchObject({ ok: false, step: "account", outcome: "not_created" });
  if (!result.ok && result.step === "account") {
    expect(result.error.kind === "problem" && result.error.is("bad_signature")).toBe(true);
  }
  expect(await names(store)).toEqual([]);
});

test("on a resume, only a refusal that shows no account exists drops the record", async () => {
  const store = new MemorySecretStore();
  const hub = fakeHub([
    () => {
      throw new TypeError("connection reset");
    },
    // Could answer this copy while the first one created the account.
    problem(401, "bad_signature"),
    // No open reservation and no account: nothing exists.
    problem(404, "unknown_account"),
  ]);
  await createAccount(crypto, options(store, hub.fetch));
  const second = await resumeAccount(crypto, options(store, hub.fetch));
  expect(second).toMatchObject({ ok: false, outcome: "unknown" });
  expect(await names(store)).toEqual(["pending-account"]);
  const third = await resumeAccount(crypto, options(store, hub.fetch));
  expect(third).toMatchObject({ ok: false, outcome: "not_created" });
  expect(await names(store)).toEqual([]);
});

test("a fetch that throws a non-network error keeps the record", async () => {
  const store = new MemorySecretStore();
  const hub = fakeHub([
    () => {
      throw new RangeError("transport bug");
    },
  ]);
  const result = await createAccount(crypto, options(store, hub.fetch));
  // The client reports any rejection of fetch as a network failure: the
  // request may have gone out.
  expect(result).toMatchObject({ ok: false, step: "account", outcome: "unknown" });
  expect(await names(store)).toEqual(["pending-account"]);
  await discardPendingAccount(store);
  expect(await names(store)).toEqual([]);
});

test("a failed reservation stores nothing", async () => {
  const store = new MemorySecretStore();
  const fetch: FetchFunction = async () => problem(400, "malformed");
  const result = await createAccount(crypto, options(store, fetch));
  expect(result).toMatchObject({ ok: false, step: "reservation" });
  expect(await names(store)).toEqual([]);
});

test("a thrown reservation releases the root key", async () => {
  const store = new MemorySecretStore();
  const disposed: string[] = [];
  const generate = crypto.generateRootKey.bind(crypto);
  const spy = jest.spyOn(crypto, "generateRootKey").mockImplementation(() => {
    const key = generate();
    const dispose = key.dispose.bind(key);
    key.dispose = () => {
      disposed.push("root");
      dispose();
    };
    return key;
  });
  try {
    const fetch: FetchFunction = async () => json(201, { not: "a reservation" });
    // The answer has no account, so reading it throws.
    await expect(createAccount(crypto, options(store, fetch))).rejects.toThrow();
    expect(disposed).toEqual(["root"]);
    expect(await names(store)).toEqual([]);
  } finally {
    spy.mockRestore();
  }
});

test("resuming with another hub's key fails and keeps the record", async () => {
  const store = new MemorySecretStore();
  const hub = fakeHub([problem(503, "unavailable")]);
  await createAccount(crypto, options(store, hub.fetch));
  const otherHub = crypto.generateRootKey().verifyingKey;
  await expect(
    resumeAccount(crypto, { ...options(store, hub.fetch), hubRootKey: otherHub }),
  ).rejects.toMatchObject({ code: "wrong_hub" });
  expect(await names(store)).toEqual(["pending-account"]);
});
