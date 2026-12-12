// Account creation and its account record against a fake transport. The hub
// tests run the same flow against the real hub, lost and replaced answers
// included.

import type { FetchFunction } from "@whitespace/api-client";
import {
  type AccountRecord,
  AccountRecordChangedError,
  AccountRecordDamagedError,
  AcknowledgementError,
  type CreateAccountResult,
  createAccount,
  discardPendingAccount,
  finalizeAccount,
  fromBase64,
  loadCrypto,
  loadRootKey,
  loadSession,
  MemorySecretStore,
  readAccountRecord,
  resumeAccount,
  type SecretStore,
  StoreOccupiedError,
  toHex,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { hexOf, loadFixture } from "./helpers.ts";

const f = loadFixture();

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

/** A promise and the function that settles it, to order concurrent calls. */
function gate(): { promise: Promise<void>; open: () => void } {
  let open = () => {};
  const promise = new Promise<void>((resolve) => {
    open = resolve;
  });
  return { promise, open };
}

interface Attempt {
  body: string;
  signature: string | null;
  account: string;
  deviceKeyId: string;
}

/** What the fake hub answers to one creation request. */
type Answer =
  /** An acknowledgement that names the account and both keys. */
  "ack" | Response | ((attempt: Attempt, ack: () => Response) => Response | Promise<Response>);

/**
 * A fake hub. Each reservation gets its own account id, the first one
 * `ac` repeated. Each creation request gets the next of `answers`.
 */
function fakeHub(answers: Answer[], options: { reservationGate?: Promise<void> } = {}) {
  const attempts: Attempt[] = [];
  const rootKeyIds = new Map<string, string>();
  const accounts = ["ac", "ad", "ae", "af"].map((byte) => byte.repeat(16));
  const fetch: FetchFunction = async (url, init) => {
    const path = new URL(String(url)).pathname;
    const text = init?.body instanceof Uint8Array ? new TextDecoder().decode(init.body) : "";
    if (path === "/identity/reservations") {
      await options.reservationGate;
      const account = accounts[rootKeyIds.size];
      if (account === undefined) throw new Error("too many reservations");
      const { root_key } = JSON.parse(text) as { root_key: string };
      // The key id of an ML-DSA-87 key, the same as the audience of a hub.
      rootKeyIds.set(account, toHex(crypto.hubAudience(fromBase64(root_key))));
      return json(201, { account, expires_at: f.now + 600 });
    }
    if (path === "/identity/accounts") {
      const signature = new Headers(init?.headers).get("Whitespace-Signature");
      const block = fromBase64(signature ?? "");
      const attempt: Attempt = {
        body: text,
        signature,
        account: (JSON.parse(text) as { account: string }).account,
        // Version, then the account, then the key id (identity section 10.5).
        deviceKeyId: toHex(block.subarray(17, 49)),
      };
      attempts.push(attempt);
      const ack = () =>
        json(201, {
          account: attempt.account,
          root_key_id: rootKeyIds.get(attempt.account),
          device_key_id: attempt.deviceKeyId,
          recorded_at: f.now,
        });
      const answer = answers.shift();
      if (answer === undefined) throw new Error("no answer left");
      if (answer === "ack") return ack();
      return typeof answer === "function" ? answer(attempt, ack) : answer;
    }
    throw new Error(`unexpected ${path}`);
  };
  return { fetch, attempts };
}

const lost: Answer = () => {
  throw new TypeError("connection reset");
};

function options(store: SecretStore, fetch: FetchFunction) {
  return { baseUrl: "https://hub.example", hubRootKey: f.hubRootKey, store, fetch };
}

function unknown(result: CreateAccountResult | null) {
  if (result === null || result.ok || result.step !== "account" || result.outcome !== "unknown") {
    throw new Error(`expected outcome unknown, got ${JSON.stringify(result)}`);
  }
  return result;
}

function acknowledged(result: CreateAccountResult | null) {
  if (result === null || !result.ok) throw new Error(`not created: ${JSON.stringify(result)}`);
  return result;
}

async function state(store: SecretStore): Promise<string | null> {
  return (await readAccountRecord(store))?.state ?? null;
}

describe("a matching acknowledgement", () => {
  test("moves the record to acknowledged and keeps the enrolment until finalized", async () => {
    const store = new MemorySecretStore();
    const hub = fakeHub(["ack", "ack"]);
    const created = acknowledged(await createAccount(crypto, options(store, hub.fetch)));
    expect(created.record).toMatchObject({ state: "acknowledged", revision: 1 });
    expect(created.record.account).toBe(created.session.accountText);
    expect(await readAccountRecord(store)).toEqual(created.record);
    // Not established yet: the keys are only in the record.
    expect(await loadSession(crypto, store, f.hubRootKey)).toBeNull();
    expect(await loadRootKey(crypto, store)).toBeNull();

    // The acknowledgement is unsigned, so the enrolment can still be sent.
    const resent = acknowledged(await resumeAccount(crypto, options(store, hub.fetch)));
    expect(resent.record).toEqual(created.record);
    expect(hub.attempts[1]?.body).toBe(hub.attempts[0]?.body);

    const finalized = await finalizeAccount(store, created.record);
    expect(finalized).toMatchObject({ id: created.record.id, state: "finalized", revision: 2 });
    expect(await resumeAccount(crypto, options(store, hub.fetch))).toBeNull();
    expect(hexOf((await loadRootKey(crypto, store))?.keyId ?? new Uint8Array())).toBe(
      hexOf(created.rootKey.keyId),
    );
    const session = await loadSession(crypto, store, f.hubRootKey);
    expect(hexOf(session?.deviceKeyId ?? new Uint8Array())).toBe(
      hexOf(created.session.deviceKeyId),
    );
    // Finalizing again returns the record as it is. A finalized record is
    // not discarded.
    expect(await finalizeAccount(store, created.record)).toEqual(finalized);
    expect(await discardPendingAccount(store, finalized as AccountRecord)).toBe(false);
    await expect(createAccount(crypto, options(store, hub.fetch))).rejects.toBeInstanceOf(
      StoreOccupiedError,
    );
  });

  test("finalizing needs the version that was read", async () => {
    const store = new MemorySecretStore();
    const hub = fakeHub([lost, "ack"]);
    const first = unknown(await createAccount(crypto, options(store, hub.fetch)));
    expect(first.record).toMatchObject({ state: "pending", revision: 0 });
    acknowledged(await resumeAccount(crypto, options(store, hub.fetch)));
    // The record moved on to revision 1, so the pending version is stale.
    expect(await finalizeAccount(store, first.record)).toBeNull();
    expect(await finalizeAccount(store, { ...first.record, id: "00".repeat(16) })).toBeNull();
    expect(await state(store)).toBe("acknowledged");
  });

  test("a pending record can be finalized when the app decides the account exists", async () => {
    const store = new MemorySecretStore();
    const hub = fakeHub([lost]);
    const first = unknown(await createAccount(crypto, options(store, hub.fetch)));
    expect(await finalizeAccount(store, first.record)).toMatchObject({ state: "finalized" });
    expect(await loadSession(crypto, store, f.hubRootKey)).not.toBeNull();
  });
});

describe("an answer that does not acknowledge this account", () => {
  test.each([
    ["null", () => json(201, null), "invalid_shape"],
    ["an empty object", () => json(200, {}), "invalid_shape"],
    [
      "uppercase ids",
      (_: Attempt, ack: () => Response) =>
        ack()
          .json()
          .then((body: { device_key_id: string }) =>
            json(201, { ...body, device_key_id: body.device_key_id.toUpperCase() }),
          ),
      "invalid_shape",
    ],
    [
      "another account",
      (_: Attempt, ack: () => Response) =>
        ack()
          .json()
          .then((body: object) => json(201, { ...body, account: "ad".repeat(16) })),
      "wrong_account",
    ],
    [
      "zero key ids",
      (a: Attempt) =>
        json(201, {
          account: a.account,
          root_key_id: "00".repeat(32),
          device_key_id: "00".repeat(32),
          recorded_at: f.now,
        }),
      "wrong_root_key",
    ],
    [
      "another device key",
      (_: Attempt, ack: () => Response) =>
        ack()
          .json()
          .then((body: object) => json(201, { ...body, device_key_id: "11".repeat(32) })),
      "wrong_device_key",
    ],
  ] as const)("such as %s keeps the record pending", async (_, answer, reason) => {
    const store = new MemorySecretStore();
    const hub = fakeHub([answer, "ack"]);
    const result = unknown(await createAccount(crypto, options(store, hub.fetch)));
    expect(result.error).toBeInstanceOf(AcknowledgementError);
    expect(result.error).toMatchObject({ kind: "acknowledgement", reason });
    expect(result.record).toMatchObject({ state: "pending", revision: 0 });
    expect(await state(store)).toBe("pending");
    // The same enrolment goes out again.
    acknowledged(await resumeAccount(crypto, options(store, hub.fetch)));
  });
});

describe("after the request may have left the device", () => {
  test.each([
    ["a lost answer", lost],
    ["a fetch that throws a non-network error", () => Promise.reject(new RangeError("bug"))],
    ["an unusable success body", new Response("not json", { status: 201 })],
    ["a server error", problem(503, "unavailable")],
    ["an unknown account", problem(404, "unknown_account")],
    ["a malformed request", problem(400, "malformed")],
    ["a bad signature", problem(401, "bad_signature")],
    ["an expired request", problem(401, "expired")],
    ["a replay", problem(409, "replayed")],
    ["an account that exists", problem(409, "account_exists")],
  ] as const)("%s keeps the record and reports the answer", async (_, answer) => {
    const store = new MemorySecretStore();
    const hub = fakeHub([answer as Answer, "ack"]);
    const result = unknown(await createAccount(crypto, options(store, hub.fetch)));
    expect(result.record).toMatchObject({ state: "pending" });
    expect(await readAccountRecord(store)).toEqual(result.record);
    const recovered = acknowledged(await resumeAccount(crypto, options(store, hub.fetch)));
    expect(recovered.record.id).toBe(result.record.id);
    expect(hub.attempts[1]?.body).toBe(hub.attempts[0]?.body);
    expect(hub.attempts[1]?.signature).not.toBe(hub.attempts[0]?.signature);
  });

  test("a refusal reports the hub's code and the app decides", async () => {
    const store = new MemorySecretStore();
    const hub = fakeHub([problem(404, "unknown_account"), problem(404, "unknown_account")]);
    const first = unknown(await createAccount(crypto, options(store, hub.fetch)));
    expect(first.error.kind === "problem" && first.error.is("unknown_account")).toBe(true);
    const second = unknown(await resumeAccount(crypto, options(store, hub.fetch)));
    expect(second.error.kind === "problem" && second.error.is("unknown_account")).toBe(true);
    expect(await state(store)).toBe("pending");
    // Only the app's explicit call removes the keys.
    expect(await discardPendingAccount(store, second.record)).toBe(true);
    expect(await readAccountRecord(store)).toBeNull();
  });

  test("a resume that cannot sign keeps the record", async () => {
    const store = new MemorySecretStore();
    const hub = fakeHub([lost]);
    const first = unknown(await createAccount(crypto, options(store, hub.fetch)));
    // An `http:` URL refuses to sign, so this copy is not sent. An earlier
    // copy was.
    const result = unknown(
      await resumeAccount(crypto, { ...options(store, hub.fetch), baseUrl: "http://hub.example" }),
    );
    expect(result.error.kind).toBe("signature");
    expect(await readAccountRecord(store)).toEqual(first.record);
  });
});

function notSent(result: CreateAccountResult | null) {
  if (result === null || result.ok || result.step !== "account" || result.outcome !== "not_sent") {
    throw new Error(`expected outcome not_sent, got ${JSON.stringify(result)}`);
  }
  return result;
}

describe("a first request that cannot be signed", () => {
  test("was not sent, and the record stays for the app to resume or discard", async () => {
    const store = new MemorySecretStore();
    const hub = fakeHub(["ack"]);
    // An `http:` URL refuses to sign.
    const result = notSent(
      await createAccount(crypto, { ...options(store, hub.fetch), baseUrl: "http://hub.example" }),
    );
    expect(result.error.kind).toBe("signature");
    expect(hub.attempts).toHaveLength(0);
    expect(await readAccountRecord(store)).toEqual(result.record);
    expect(result.record.state).toBe("pending");

    // The same keys still create the account.
    const resumed = acknowledged(await resumeAccount(crypto, options(store, hub.fetch)));
    expect(resumed.record.account).toBe(result.record.account);
    expect(hub.attempts).toHaveLength(1);
  });

  test("can be discarded by the app", async () => {
    const store = new MemorySecretStore();
    const hub = fakeHub([]);
    const result = notSent(
      await createAccount(crypto, { ...options(store, hub.fetch), baseUrl: "http://hub.example" }),
    );
    expect(await discardPendingAccount(store, result.record)).toBe(true);
    expect(await readAccountRecord(store)).toBeNull();
  });

  test("keeps the record that a resume has sent in the meantime", async () => {
    // The create claims the record and then waits inside the store. A
    // resume reads the record and sends it. Only then does the create go
    // on and fail to sign. The hub creates the account from the resume's
    // copy, so the record must still hold the keys.
    const inner = new MemorySecretStore();
    const claimed = gate();
    const release = gate();
    const store: SecretStore = {
      get: (name) => inner.get(name),
      set: (name, value) => inner.set(name, value),
      delete: (name) => inner.delete(name),
      replace: async (name, expected, next) => {
        const done = await inner.replace(name, expected, next);
        if (expected === null && next !== null) {
          claimed.open();
          await release.promise;
        }
        return done;
      },
    };
    const sent = gate();
    const answered = gate();
    const hub = fakeHub([
      async (_, ack) => {
        sent.open();
        await answered.promise;
        return ack();
      },
    ]);

    const creating = createAccount(crypto, {
      ...options(store, hub.fetch),
      baseUrl: "http://hub.example",
    });
    await claimed.promise;
    const resuming = resumeAccount(crypto, options(inner, hub.fetch));
    await sent.promise;

    release.open();
    const created = notSent(await creating);
    expect(await state(inner)).toBe("pending");

    answered.open();
    const resumed = acknowledged(await resuming);
    expect(resumed.record.id).toBe(created.record.id);
    expect(resumed.record.state).toBe("acknowledged");
    expect(hub.attempts).toHaveLength(1);
  });
});

describe("discarding", () => {
  test("needs the version that was read", async () => {
    const store = new MemorySecretStore();
    const hub = fakeHub([lost, "ack"]);
    const first = unknown(await createAccount(crypto, options(store, hub.fetch)));
    const now = acknowledged(await resumeAccount(crypto, options(store, hub.fetch)));
    expect(await discardPendingAccount(store, first.record)).toBe(false);
    expect(await discardPendingAccount(store, { ...now.record, id: "00".repeat(16) })).toBe(false);
    expect(await state(store)).toBe("acknowledged");
    expect(await discardPendingAccount(store, now.record)).toBe(true);
    expect(await discardPendingAccount(store, now.record)).toBe(false);
  });

  test("during a create that is waiting for the hub fails that create loudly", async () => {
    for (const answer of ["ack", problem(503, "unavailable")] as const) {
      const store = new MemorySecretStore();
      const sent = gate();
      const answered = gate();
      const hub = fakeHub([
        async (_, ack) => {
          sent.open();
          await answered.promise;
          return answer === "ack" ? ack() : answer;
        },
      ]);
      const creating = createAccount(crypto, options(store, hub.fetch));
      await sent.promise;
      const record = await readAccountRecord(store);
      if (record === null) throw new Error("no record");
      expect(await discardPendingAccount(store, record)).toBe(true);
      answered.open();
      await expect(creating).rejects.toBeInstanceOf(AccountRecordChangedError);
      expect(await readAccountRecord(store)).toBeNull();
    }
  });
});

describe("concurrent calls on one store", () => {
  test("two creates: one claims the record, the other sends nothing", async () => {
    const store = new MemorySecretStore();
    const reserve = gate();
    const hub = fakeHub(["ack", "ack"], { reservationGate: reserve.promise });
    const a = createAccount(crypto, options(store, hub.fetch));
    const b = createAccount(crypto, options(store, hub.fetch));
    // Both passed the first check before either reserved.
    reserve.open();
    const results = await Promise.allSettled([a, b]);
    const won = results.filter((r) => r.status === "fulfilled");
    const lostClaim = results.filter((r) => r.status === "rejected");
    expect(won).toHaveLength(1);
    expect(lostClaim).toHaveLength(1);
    expect((lostClaim[0] as PromiseRejectedResult).reason).toBeInstanceOf(StoreOccupiedError);
    expect(hub.attempts).toHaveLength(1);
    const winner = acknowledged((won[0] as PromiseFulfilledResult<CreateAccountResult>).value);
    expect(hub.attempts[0]?.account).toBe(winner.record.account);
    expect(await readAccountRecord(store)).toEqual(winner.record);
  });

  test("two resumes that both get an acknowledgement both succeed", async () => {
    const store = new MemorySecretStore();
    const both = gate();
    let sent = 0;
    const waitForBoth: Answer = async (_, ack) => {
      sent += 1;
      if (sent === 2) both.open();
      await both.promise;
      return ack();
    };
    const hub = fakeHub([lost, waitForBoth, waitForBoth]);
    const first = unknown(await createAccount(crypto, options(store, hub.fetch)));
    const [x, y] = await Promise.all([
      resumeAccount(crypto, options(store, hub.fetch)),
      resumeAccount(crypto, options(store, hub.fetch)),
    ]);
    const expected = { id: first.record.id, state: "acknowledged", revision: 1 };
    expect(acknowledged(x).record).toMatchObject(expected);
    expect(acknowledged(y).record).toMatchObject(expected);
    expect(await readAccountRecord(store)).toMatchObject(expected);
  });

  test("a finalize during a resume leaves the record finalized", async () => {
    const store = new MemorySecretStore();
    const sent = gate();
    const answered = gate();
    const hub = fakeHub([
      lost,
      async (_, ack) => {
        sent.open();
        await answered.promise;
        return ack();
      },
    ]);
    const first = unknown(await createAccount(crypto, options(store, hub.fetch)));
    const resuming = resumeAccount(crypto, options(store, hub.fetch));
    await sent.promise;
    expect(await finalizeAccount(store, first.record)).toMatchObject({ state: "finalized" });
    answered.open();
    expect(acknowledged(await resuming).record).toMatchObject({ state: "finalized" });
    expect(await state(store)).toBe("finalized");
  });
});

/** A memory store whose chosen operation rejects, before or after it writes. */
function failingStore(
  failOn: (call: { op: "replace"; expected: boolean; next: boolean }) => boolean,
  wrote: boolean,
): { store: SecretStore; inner: MemorySecretStore; failures: () => number } {
  const inner = new MemorySecretStore();
  let failures = 0;
  const store: SecretStore = {
    get: (name) => inner.get(name),
    set: (name, value) => inner.set(name, value),
    delete: (name) => inner.delete(name),
    replace: async (name, expected, next) => {
      if (failOn({ op: "replace", expected: expected !== null, next: next !== null })) {
        failures += 1;
        if (wrote) await inner.replace(name, expected, next);
        throw new Error("storage failed");
      }
      return inner.replace(name, expected, next);
    },
  };
  return { store, inner, failures: () => failures };
}

describe("a store that rejects", () => {
  test.each([false, true])("the claim (wrote first: %s): nothing was sent", async (wrote) => {
    const once = { done: false };
    const { store, inner } = failingStore((c) => {
      if (once.done || c.expected || !c.next) return false;
      once.done = true;
      return true;
    }, wrote);
    const hub = fakeHub(["ack"]);
    await expect(createAccount(crypto, options(store, hub.fetch))).rejects.toThrow(
      "storage failed",
    );
    expect(hub.attempts).toHaveLength(0);
    if (wrote) {
      // The record is there, so the keys stay recoverable.
      expect(await state(inner)).toBe("pending");
      acknowledged(await resumeAccount(crypto, options(inner, hub.fetch)));
    } else {
      expect(await readAccountRecord(inner)).toBeNull();
    }
  });

  test.each([false, true])(
    "the move to acknowledged (wrote first: %s): the record keeps the keys",
    async (wrote) => {
      const once = { done: false };
      const { store, inner } = failingStore((c) => {
        if (once.done || !c.expected || !c.next) return false;
        once.done = true;
        return true;
      }, wrote);
      const hub = fakeHub(["ack", "ack"]);
      await expect(createAccount(crypto, options(store, hub.fetch))).rejects.toThrow(
        "storage failed",
      );
      expect(await state(inner)).toBe(wrote ? "acknowledged" : "pending");
      const resumed = acknowledged(await resumeAccount(crypto, options(store, hub.fetch)));
      expect(resumed.record.state).toBe("acknowledged");
    },
  );

  test("a request that was not sent asks the store for no deletion", async () => {
    const { store, inner, failures } = failingStore((c) => c.expected && !c.next, false);
    const hub = fakeHub(["ack"]);
    notSent(
      await createAccount(crypto, { ...options(store, hub.fetch), baseUrl: "http://hub.example" }),
    );
    expect(failures()).toBe(0);
    expect(await state(inner)).toBe("pending");
    acknowledged(await resumeAccount(crypto, options(inner, hub.fetch)));
  });

  test("finalizing and discarding: the record stays as it was", async () => {
    const { store, inner, failures } = failingStore((c) => c.expected, false);
    const hub = fakeHub([lost]);
    // The creation's own writes do not match the rule: the claim expects
    // nothing, and a lost answer writes nothing.
    const first = unknown(await createAccount(crypto, options(store, hub.fetch)));
    await expect(finalizeAccount(store, first.record)).rejects.toThrow("storage failed");
    await expect(discardPendingAccount(store, first.record)).rejects.toThrow("storage failed");
    expect(failures()).toBe(2);
    expect(await readAccountRecord(inner)).toEqual(first.record);
  });
});

describe("a damaged record", () => {
  async function storedRecord(): Promise<Uint8Array> {
    const store = new MemorySecretStore();
    await createAccount(crypto, options(store, fakeHub([lost]).fetch));
    const bytes = await store.get("account");
    if (bytes === null) throw new Error("no record");
    return bytes;
  }

  function damage(bytes: Uint8Array, at: number, value: number): Uint8Array {
    const copy = bytes.slice();
    copy[at] = value;
    return copy;
  }

  /** The offset of the enrolment body: after the header and two parts. */
  function bodyOffset(bytes: Uint8Array): number {
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    let at = 42;
    for (let i = 0; i < 2; i++) at += 4 + view.getUint32(at);
    return at + 4;
  }

  test("fails resumeAccount and readAccountRecord with one fixed error", async () => {
    const good = await storedRecord();
    const body = bodyOffset(good);
    const cases: [string, Uint8Array][] = [
      ["another magic", damage(good, 0, 0)],
      ["another format version", damage(good, 4, 2)],
      ["an unknown state", damage(good, 5, 9)],
      ["a truncated record", good.subarray(0, good.length - 1)],
      ["trailing bytes", new Uint8Array([...good, 0])],
      ["a header only", good.subarray(0, 42)],
      ["a body that is not JSON", damage(good, body, 0x7b + 1)],
      ["a body that is not UTF-8", damage(good, body, 0xff)],
      ["another account in the header", damage(good, 26, (good[26] ?? 0) ^ 1)],
    ];
    for (const [label, bytes] of cases) {
      const store = new MemorySecretStore();
      await store.set("account", bytes);
      const outcome = await resumeAccount(crypto, options(store, fakeHub([]).fetch)).then(
        () => "resolved",
        (error: unknown) => error,
      );
      expect([label, outcome]).toEqual([label, new AccountRecordDamagedError()]);
      expect(outcome).toBeInstanceOf(AccountRecordDamagedError);
      expect((outcome as Error).message).toBe("the account record is damaged");
      await expect(readAccountRecord(store)).rejects.toBeInstanceOf(AccountRecordDamagedError);
      // Nothing deletes it.
      expect(await store.get("account")).not.toBeNull();
    }
  });

  test("a stored key that does not load fails with the same error", async () => {
    const good = await storedRecord();
    // The root key's stored form starts after the header and its length.
    const root = 42 + 4;
    const cases: [string, Uint8Array][] = [
      ["a root key with another magic", damage(good, root, 0)],
      ["a root key stored as a session", damage(good, root + 5, 2)],
    ];
    for (const [label, bytes] of cases) {
      const store = new MemorySecretStore();
      await store.set("account", bytes);
      const outcome = await resumeAccount(crypto, options(store, fakeHub([]).fetch)).then(
        () => "resolved",
        (error: unknown) => error,
      );
      expect([label, outcome]).toEqual([label, new AccountRecordDamagedError()]);
      expect(outcome).toBeInstanceOf(AccountRecordDamagedError);
      // The header still reads.
      expect(await readAccountRecord(store)).toMatchObject({ state: "pending" });
    }
  });
});

test("resuming with another hub's key fails and keeps the record", async () => {
  const store = new MemorySecretStore();
  const hub = fakeHub([lost]);
  const first = unknown(await createAccount(crypto, options(store, hub.fetch)));
  const otherHub = crypto.generateRootKey().verifyingKey;
  await expect(
    resumeAccount(crypto, { ...options(store, hub.fetch), hubRootKey: otherHub }),
  ).rejects.toMatchObject({ code: "wrong_hub" });
  expect(await readAccountRecord(store)).toEqual(first.record);
});

test("resumeAccount returns null without a record", async () => {
  expect(await resumeAccount(crypto, options(new MemorySecretStore(), fakeHub([]).fetch))).toBe(
    null,
  );
});

test("a failed reservation stores nothing", async () => {
  const store = new MemorySecretStore();
  const fetch: FetchFunction = async () => problem(400, "malformed");
  const result = await createAccount(crypto, options(store, fetch));
  expect(result).toMatchObject({ ok: false, step: "reservation" });
  expect(await store.get("account")).toBeNull();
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
    expect(await store.get("account")).toBeNull();
  } finally {
    spy.mockRestore();
  }
});
