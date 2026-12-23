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
  CryptoError,
  createAccount,
  discardDamagedAccountRecord,
  discardPendingAccount,
  finalizeAccount,
  forgetRootKey,
  fromBase64,
  loadCrypto,
  loadRootKey,
  loadRootPublicKey,
  loadSession,
  MemorySecretStore,
  markSignedOut,
  openRootKey,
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
    // The claim is revision 0, the attempt 1, the acknowledgement 2.
    expect(created.record).toMatchObject({ state: "acknowledged", revision: 2, attempts: 1 });
    expect(created.record.account).toBe(created.session.accountText);
    expect(await readAccountRecord(store)).toEqual(created.record);
    // Not established yet: the session is only in the record.
    expect(await loadSession(crypto, store, f.hubRootKey)).toBeNull();
    const rootKey = await loadRootPublicKey(crypto, store);

    // The acknowledgement is unsigned, so the enrolment can still be sent.
    const resent = acknowledged(await resumeAccount(crypto, options(store, hub.fetch)));
    expect(resent.record).toEqual({ ...created.record, revision: 3, attempts: 2 });
    expect(await readAccountRecord(store)).toEqual(resent.record);
    expect(hub.attempts[1]?.body).toBe(hub.attempts[0]?.body);

    // The version from before the resume is stale.
    expect(await finalizeAccount(crypto, store, f.hubRootKey, created.record)).toBeNull();
    const finalized = await finalizeAccount(crypto, store, f.hubRootKey, resent.record);
    expect(finalized).toMatchObject({ id: created.record.id, state: "finalized", revision: 4 });
    expect(await resumeAccount(crypto, options(store, hub.fetch))).toBeNull();
    expect((await loadRootKey(crypto, store))?.verifyingKey).toEqual(rootKey);
    const session = await loadSession(crypto, store, f.hubRootKey);
    expect(hexOf(session?.deviceKeyId ?? new Uint8Array())).toBe(
      hexOf(created.session.deviceKeyId),
    );
    // Finalizing again returns the record as it is. A finalized record is
    // not discarded.
    expect(await finalizeAccount(crypto, store, f.hubRootKey, created.record)).toEqual(finalized);
    expect(await discardPendingAccount(store, finalized as AccountRecord)).toBe(false);
    await expect(createAccount(crypto, options(store, hub.fetch))).rejects.toBeInstanceOf(
      StoreOccupiedError,
    );
  });

  test("finalizing needs the version that was read", async () => {
    const store = new MemorySecretStore();
    const hub = fakeHub([lost, "ack"]);
    const first = unknown(await createAccount(crypto, options(store, hub.fetch)));
    expect(first.record).toMatchObject({ state: "pending", revision: 1, attempts: 1 });
    acknowledged(await resumeAccount(crypto, options(store, hub.fetch)));
    // The record moved on, so the pending version is stale.
    expect(await finalizeAccount(crypto, store, f.hubRootKey, first.record)).toBeNull();
    expect(
      await finalizeAccount(crypto, store, f.hubRootKey, { ...first.record, id: "00".repeat(16) }),
    ).toBeNull();
    expect(await state(store)).toBe("acknowledged");
  });

  test("a pending record can be finalized when the app decides the account exists", async () => {
    const store = new MemorySecretStore();
    const hub = fakeHub([lost]);
    const first = unknown(await createAccount(crypto, options(store, hub.fetch)));
    expect(await finalizeAccount(crypto, store, f.hubRootKey, first.record)).toMatchObject({
      state: "finalized",
    });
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
    ...(
      [
        ["a negative time", -1],
        ["a time past the safe integer range", 2 ** 53],
        ["a fractional time", 1.5],
        ["a time as a string", "1700000000"],
      ] as const
    ).map(
      ([label, recorded_at]) =>
        [
          label,
          (_: Attempt, ack: () => Response) =>
            ack()
              .json()
              .then((body: object) => json(201, { ...body, recorded_at })),
          "invalid_shape",
        ] as const,
    ),
  ] as const)("such as %s keeps the record pending", async (_, answer, reason) => {
    const store = new MemorySecretStore();
    const hub = fakeHub([answer, "ack"]);
    const result = unknown(await createAccount(crypto, options(store, hub.fetch)));
    expect(result.error).toBeInstanceOf(AcknowledgementError);
    expect(result.error).toMatchObject({ kind: "acknowledgement", reason });
    expect(result.record).toMatchObject({ state: "pending", revision: 1, attempts: 1 });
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
    expect(result.record).toMatchObject({ state: "pending", revision: 0, attempts: 0 });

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
    // The result shows the resume's attempt.
    expect(created.record).toMatchObject({ revision: 1, attempts: 1 });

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
      // The attempt is in the record, so the app knows a request may be out.
      expect(record.attempts).toBe(1);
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
    // Lost: revision 1. Each resume records its attempt: 2 and 3. The
    // first acknowledgement writes 4, and the second returns it.
    const expected = { id: first.record.id, state: "acknowledged", revision: 4, attempts: 3 };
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
    unknown(await createAccount(crypto, options(store, hub.fetch)));
    const resuming = resumeAccount(crypto, options(store, hub.fetch));
    await sent.promise;
    const current = await readAccountRecord(store);
    if (current === null) throw new Error("no record");
    const finalized = await finalizeAccount(crypto, store, f.hubRootKey, current);
    expect(finalized).toMatchObject({ state: "finalized" });
    answered.open();
    expect(acknowledged(await resuming).record).toEqual(finalized);
    expect(await state(store)).toBe("finalized");
  });
});

/** A store over `inner` whose chosen calls wait at a gate after they ran. */
function pausingStore(
  inner: SecretStore,
  pauseAfter: (call: { op: "get" | "replace"; expected: boolean; next: boolean }) => boolean,
) {
  const paused = gate();
  const release = gate();
  const store: SecretStore = {
    get: async (name) => {
      const value = await inner.get(name);
      if (pauseAfter({ op: "get", expected: false, next: false })) {
        paused.open();
        await release.promise;
      }
      return value;
    },
    set: (name, value) => inner.set(name, value),
    delete: (name) => inner.delete(name),
    replace: async (name, expected, next) => {
      const done = await inner.replace(name, expected, next);
      if (pauseAfter({ op: "replace", expected: expected !== null, next: next !== null })) {
        paused.open();
        await release.promise;
      }
      return done;
    },
  };
  return { store, paused: paused.promise, release: release.open };
}

describe("permission to send", () => {
  test("a discard after the claim and before the attempt stops the create's request", async () => {
    const inner = new MemorySecretStore();
    let once = false;
    const { store, paused, release } = pausingStore(inner, (c) => {
      if (once || c.op !== "replace" || c.expected || !c.next) return false;
      once = true;
      return true;
    });
    const hub = fakeHub(["ack"]);
    const creating = createAccount(crypto, options(store, hub.fetch));
    await paused;
    const record = await readAccountRecord(inner);
    expect(record).toMatchObject({ state: "pending", revision: 0, attempts: 0 });
    if (record === null) throw new Error("no record");
    expect(await discardPendingAccount(inner, record)).toBe(true);
    release();
    await expect(creating).rejects.toBeInstanceOf(AccountRecordChangedError);
    expect(hub.attempts).toHaveLength(0);
    expect(await readAccountRecord(inner)).toBeNull();
  });

  test("a discard after a resume read the record stops the resume's request", async () => {
    const inner = new MemorySecretStore();
    const hub = fakeHub([lost, "ack"]);
    unknown(await createAccount(crypto, options(inner, hub.fetch)));
    let once = false;
    const { store, paused, release } = pausingStore(inner, (c) => {
      if (once || c.op !== "get") return false;
      once = true;
      return true;
    });
    const resuming = resumeAccount(crypto, options(store, hub.fetch));
    await paused;
    const record = await readAccountRecord(inner);
    if (record === null) throw new Error("no record");
    expect(await discardPendingAccount(inner, record)).toBe(true);
    release();
    await expect(resuming).rejects.toBeInstanceOf(AccountRecordChangedError);
    expect(hub.attempts).toHaveLength(1);
    expect(await readAccountRecord(inner)).toBeNull();
  });

  test("a record with no attempts was never sent, and discarding it is safe", async () => {
    const store = new MemorySecretStore();
    const hub = fakeHub([]);
    const result = notSent(
      await createAccount(crypto, { ...options(store, hub.fetch), baseUrl: "http://hub.example" }),
    );
    expect(result.record.attempts).toBe(0);
    expect(await discardPendingAccount(store, result.record)).toBe(true);
    expect(hub.attempts).toHaveLength(0);
  });
});

describe("a resume of an acknowledged record", () => {
  async function acknowledgedThenResuming() {
    const store = new MemorySecretStore();
    const sent = gate();
    const answered = gate();
    const hub = fakeHub([
      "ack",
      async (_, ack) => {
        sent.open();
        await answered.promise;
        return ack();
      },
    ]);
    acknowledged(await createAccount(crypto, options(store, hub.fetch)));
    const resuming = resumeAccount(crypto, options(store, hub.fetch));
    await sent.promise;
    const current = await readAccountRecord(store);
    if (current === null) throw new Error("no record");
    return { store, resuming, current, answer: answered.open };
  }

  test("fails if the app discarded the record while the request was out", async () => {
    const { store, resuming, current, answer } = await acknowledgedThenResuming();
    expect(current).toMatchObject({ state: "acknowledged", attempts: 2 });
    expect(await discardPendingAccount(store, current)).toBe(true);
    answer();
    await expect(resuming).rejects.toBeInstanceOf(AccountRecordChangedError);
    expect(await readAccountRecord(store)).toBeNull();
  });

  test("returns the finalized record if the app finalized it while the request was out", async () => {
    const { store, resuming, current, answer } = await acknowledgedThenResuming();
    const finalized = await finalizeAccount(crypto, store, f.hubRootKey, current);
    expect(finalized).toMatchObject({ state: "finalized", revision: current.revision + 1 });
    answer();
    expect(acknowledged(await resuming).record).toEqual(finalized);
  });
});

test("a failure result carries the current version of the record", async () => {
  const store = new MemorySecretStore();
  const sent = gate();
  const answered = gate();
  const hub = fakeHub([
    async () => {
      sent.open();
      await answered.promise;
      return problem(503, "unavailable");
    },
    "ack",
  ]);
  const creating = createAccount(crypto, options(store, hub.fetch));
  await sent.promise;
  // A resume records its attempt and its acknowledgement meanwhile.
  const resumed = acknowledged(await resumeAccount(crypto, options(store, hub.fetch)));
  answered.open();
  const result = unknown(await creating);
  expect(result.record).toEqual(resumed.record);
  expect(result.record).toMatchObject({ state: "acknowledged", revision: 3, attempts: 2 });
  expect(await discardPendingAccount(store, result.record)).toBe(true);
});

describe("signing out", () => {
  test("removes the device key and keeps the root key", async () => {
    const store = new MemorySecretStore();
    const hub = fakeHub(["ack"]);
    const created = acknowledged(await createAccount(crypto, options(store, hub.fetch)));
    // Only a finalized record can be marked.
    expect(await markSignedOut(store, created.record)).toBeNull();
    const finalized = await finalizeAccount(crypto, store, f.hubRootKey, created.record);
    if (finalized === null) throw new Error("not finalized");
    expect(await markSignedOut(store, { ...finalized, id: "00".repeat(16) })).toBeNull();

    const signedOut = await markSignedOut(store, finalized);
    expect(signedOut).toMatchObject({ state: "signed_out", revision: finalized.revision + 1 });
    expect(await markSignedOut(store, finalized)).toEqual(signedOut);
    expect(await readAccountRecord(store)).toEqual(signedOut);

    expect(await loadSession(crypto, store, f.hubRootKey)).toBeNull();
    // The root key can be the only copy, so it stays until it is confirmed.
    expect(await loadRootKey(crypto, store)).not.toBeNull();
    expect(await resumeAccount(crypto, options(store, hub.fetch))).toBeNull();
    expect(await finalizeAccount(crypto, store, f.hubRootKey, finalized)).toBeNull();
    expect(await discardPendingAccount(store, signedOut as AccountRecord)).toBe(false);
    // The stored bytes no longer hold the device seed.
    const bytes = await store.get("account");
    const device = created.session.exportForDeviceStorage();
    expect(bytes !== null && containsBytes(bytes, device.subarray(device.length - 32))).toBe(false);
    expect(await forgetRootKey(crypto, store, finalized)).toBe("removed");
    expect(await store.get("account")).toBeNull();
  });
});

describe("forgetting the root key", () => {
  test("leaves the public half, and signing out then leaves nothing", async () => {
    const store = new MemorySecretStore();
    const hub = fakeHub(["ack", "ack"]);
    const { record } = acknowledged(await createAccount(crypto, options(store, hub.fetch)));
    const root = await loadRootKey(crypto, store);
    if (root === null) throw new Error("no root key");

    const forgotten = await forgetRootKey(crypto, store, record);
    expect(forgotten).toEqual({ ...record, revision: 3, rootKey: "phrase_only" });
    expect(await forgetRootKey(crypto, store, record)).toEqual(forgotten);
    expect(await loadRootKey(crypto, store)).toBeNull();
    expect(await loadRootPublicKey(crypto, store)).toEqual(root.verifyingKey);
    const seed = root.exportForDeviceStorage().subarray(6);
    expect(containsBytes((await store.get("account")) ?? seed, seed)).toBe(false);

    // The certificate is in the record, so the enrolment can still be sent.
    const resent = acknowledged(await resumeAccount(crypto, options(store, hub.fetch)));
    expect(hub.attempts[1]?.body).toBe(hub.attempts[0]?.body);
    const finalized = await finalizeAccount(crypto, store, f.hubRootKey, resent.record);
    if (finalized === null) throw new Error("not finalized");
    expect(await loadSession(crypto, store, f.hubRootKey)).not.toBeNull();
    expect(await markSignedOut(store, finalized)).toBe("removed");
    expect(await store.get("account")).toBeNull();
  });

  test("has the store forget after the record, and again at a start that finds it undone", async () => {
    const inner = new MemorySecretStore();
    const asked: (string | undefined)[] = [];
    let crash = true;
    const store: SecretStore = {
      get: (name) => inner.get(name),
      set: (name, value) => inner.set(name, value),
      delete: (name) => inner.delete(name),
      replace: (name, expected, next) => inner.replace(name, expected, next),
      forgetRootKey: async (expected) => {
        // What the slot holds now, read past this store.
        expect(expected).toEqual(await inner.get("account"));
        asked.push((await readAccountRecord(inner))?.rootKey);
        if (crash) throw new Error("the app ended");
        return true;
      },
    };
    const { record } = acknowledged(
      await createAccount(crypto, options(inner, fakeHub(["ack"]).fetch)),
    );
    await readAccountRecord(store);
    expect(asked).toEqual([]);
    await expect(forgetRootKey(crypto, store, record)).rejects.toThrow("the app ended");
    crash = false;
    expect(await readAccountRecord(store)).toMatchObject({ rootKey: "phrase_only" });
    expect(asked).toEqual(["phrase_only", "phrase_only"]);
  });

  test("has the store forget again after another write, and before a new account", async () => {
    let due = true;
    let created: AccountRecord | undefined;
    class Store extends MemorySecretStore {
      async forgetRootKey(expected: Uint8Array | null): Promise<boolean> {
        // Another call finalizes the record between the read and this one.

        if (created) await finalizeAccount(crypto, this, f.hubRootKey, { ...created, revision: 3 });
        const same =
          hexOf((await this.get("account")) ?? f.account) === hexOf(expected ?? f.account);
        if (same) due = false;
        return same;
      }
    }
    const store = new Store();
    const { record } = acknowledged(
      await createAccount(crypto, options(store, fakeHub(["ack"]).fetch)),
    );
    expect(due).toBe(false);
    [created, due] = [record, true];
    expect(await forgetRootKey(crypto, store, record)).toMatchObject({ rootKey: "phrase_only" });
    expect(due).toBe(false);
  });

  test("does nothing to a creation the hub has not acknowledged", async () => {
    const { store, bytes } = await lostRecord();
    const record = await readAccountRecord(store);
    if (record === null) throw new Error("no record");
    expect(await forgetRootKey(crypto, store, record)).toBeNull();
    expect(await store.get("account")).toEqual(bytes);
  });

  test("goes on after another tab's write, and leaves another account alone", async () => {
    const inner = new MemorySecretStore();
    const { record } = acknowledged(
      await createAccount(crypto, options(inner, fakeHub(["ack"]).fetch)),
    );
    const store: SecretStore = {
      get: (name) => inner.get(name),
      set: (name, value) => inner.set(name, value),
      delete: (name) => inner.delete(name),
      replace: async (name, expected, next) => {
        await finalizeAccount(crypto, inner, f.hubRootKey, record);
        return inner.replace(name, expected, next);
      },
    };
    expect(await forgetRootKey(crypto, store, record)).toMatchObject({
      state: "finalized",
      rootKey: "phrase_only",
    });
    // A tab that read the record before still signs this account out.
    expect(await markSignedOut(inner, record)).toBe("removed");

    const other = await lostRecord(["ack"]);
    acknowledged(await resumeAccount(crypto, options(other.store, other.hub.fetch)));
    expect(await forgetRootKey(crypto, other.store, record)).toBeNull();
    expect(await loadRootKey(crypto, other.store)).not.toBeNull();
  });

  test("the phrase opens the root key of the signed-in account and of no other", async () => {
    const store = new MemorySecretStore();
    const { record } = acknowledged(
      await createAccount(crypto, options(store, fakeHub(["ack"]).fetch)),
    );
    const phrase = (await loadRootKey(crypto, store))?.phrase() ?? "";
    const open = (text: string) => openRootKey(crypto, store, text);
    expect(await open(phrase)).toEqual({ ok: false, step: "not_signed_in" });
    await finalizeAccount(crypto, store, f.hubRootKey, record);
    await forgetRootKey(crypto, store, record);

    const opened = await open(phrase);
    expect(opened.ok && opened.rootKey.phrase()).toBe(phrase);
    expect(await open(crypto.generateRootKey().phrase())).toEqual({
      ok: false,
      step: "other_root_key",
    });
    expect(await open("abandon")).toMatchObject({ step: "phrase", fault: { kind: "wrong_count" } });
    // Opening it stores nothing.
    expect(await loadRootKey(crypto, store)).toBeNull();
  });

  test("a public half that does not load makes the record damaged", async () => {
    const store = new MemorySecretStore();
    const { record } = acknowledged(
      await createAccount(crypto, options(store, fakeHub(["ack"]).fetch)),
    );
    await forgetRootKey(crypto, store, record);
    const bytes = await store.get("account");
    if (bytes === null) throw new Error("no record");
    const [root, ...rest] = partsOf(bytes);
    await store.set("account", withParts(bytes, [root?.subarray(1) ?? bytes, ...rest]));
    await expect(loadRootPublicKey(crypto, store)).rejects.toBeInstanceOf(
      AccountRecordDamagedError,
    );
  });
});

function containsBytes(haystack: Uint8Array, needle: Uint8Array): boolean {
  outer: for (let i = 0; i + needle.length <= haystack.length; i++) {
    for (let j = 0; j < needle.length; j++) if (haystack[i + j] !== needle[j]) continue outer;
    return true;
  }
  return false;
}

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

/** Fails the `n`th update (a replace that expects a value and writes one), counting from 0. */
function nthUpdate(n: number) {
  let seen = 0;
  return (c: { expected: boolean; next: boolean }) => c.expected && c.next && seen++ === n;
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
    "recording the attempt (wrote first: %s): nothing was sent",
    async (wrote) => {
      const { store, inner } = failingStore(nthUpdate(0), wrote);
      const hub = fakeHub(["ack"]);
      await expect(createAccount(crypto, options(store, hub.fetch))).rejects.toThrow(
        "storage failed",
      );
      expect(hub.attempts).toHaveLength(0);
      expect(await readAccountRecord(inner)).toMatchObject({
        state: "pending",
        attempts: wrote ? 1 : 0,
      });
    },
  );

  test.each([false, true])(
    "the move to acknowledged (wrote first: %s): the record keeps the keys",
    async (wrote) => {
      const { store, inner } = failingStore(nthUpdate(1), wrote);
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
    let armed = false;
    const { store, inner, failures } = failingStore((c) => armed && c.expected, false);
    const hub = fakeHub([lost]);
    const first = unknown(await createAccount(crypto, options(store, hub.fetch)));
    armed = true;
    await expect(finalizeAccount(crypto, store, f.hubRootKey, first.record)).rejects.toThrow(
      "storage failed",
    );
    await expect(discardPendingAccount(store, first.record)).rejects.toThrow("storage failed");
    expect(failures()).toBe(2);
    expect(await readAccountRecord(inner)).toEqual(first.record);
  });
});

// The record layout of src/account.ts, rebuilt here so the tests can make
// records that pass the checksum and are wrong in one other way.
const headerLength = 47;

function crc32(bytes: Uint8Array): number {
  let c = 0xffffffff;
  for (const byte of bytes) {
    c ^= byte;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  }
  return (c ^ 0xffffffff) >>> 0;
}

/** `bytes` with a fresh checksum. */
function resealed(bytes: Uint8Array): Uint8Array {
  const copy = bytes.slice();
  const view = new DataView(copy.buffer);
  view.setUint32(copy.length - 4, crc32(copy.subarray(0, copy.length - 4)));
  return copy;
}

/** The parts of a record up to the enrolment body: views into `bytes`. */
function partsOf(bytes: Uint8Array): Uint8Array[] {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const parts: Uint8Array[] = [];
  let at = headerLength;
  for (let i = 0; i < 3; i++) {
    const length = view.getUint32(at);
    parts.push(bytes.subarray(at + 4, at + 4 + length));
    at += 4 + length;
  }
  return parts;
}

/** A sealed record with the header of `bytes`, the given parts and no root key change. */
function withParts(bytes: Uint8Array, given: readonly Uint8Array[]): Uint8Array {
  const parts = [...given, new Uint8Array()];
  const total = headerLength + parts.reduce((sum, part) => sum + 4 + part.length, 0) + 4;
  const out = new Uint8Array(total);
  const view = new DataView(out.buffer);
  out.set(bytes.subarray(0, headerLength), 0);
  let at = headerLength;
  for (const part of parts) {
    view.setUint32(at, part.length);
    out.set(part, at + 4);
    at += 4 + part.length;
  }
  return resealed(out);
}

describe("a damaged record", () => {
  async function storedRecord(store = new MemorySecretStore()): Promise<Uint8Array> {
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

  async function outcomeOf(promise: Promise<unknown>): Promise<unknown> {
    return promise.then(
      () => "resolved",
      (error: unknown) => error,
    );
  }

  test("a structure or checksum fault fails every reader with one fixed error", async () => {
    const good = await storedRecord();
    const [root, , json] = partsOf(good);
    const rootAt = (root?.byteOffset ?? 0) - good.byteOffset;
    const bodyAt = (json?.byteOffset ?? 0) - good.byteOffset;
    // The seed is random, so the case flips a bit of the byte it finds. A
    // fixed value could equal that byte and leave the record intact.
    const seedAt = rootAt + (root?.length ?? 1) - 1;
    const cases: [string, Uint8Array][] = [
      ["a changed seed byte", damage(good, seedAt, (good[seedAt] ?? 0) ^ 1)],
      ["a changed attempt count", damage(good, 29, (good[29] ?? 0) ^ 1)],
      ["a changed checksum", damage(good, good.length - 1, (good[good.length - 1] ?? 0) ^ 1)],
      ["another magic", resealed(damage(good, 0, 0))],
      ["an earlier format version", resealed(damage(good, 4, 2))],
      ["an unknown place of the root key", resealed(damage(good, 46, 3))],
      ["an unknown state", resealed(damage(good, 5, 9))],
      ["a truncated record", resealed(good.subarray(0, good.length - 1))],
      [
        "trailing bytes",
        resealed(new Uint8Array([...good.subarray(0, good.length - 4), 0, 0, 0, 0, 0])),
      ],
      ["a header only", resealed(new Uint8Array([...good.subarray(0, headerLength), 0, 0, 0, 0]))],
      ["a body that is not JSON", resealed(damage(good, bodyAt, 0x7b + 1))],
      ["a body that is not UTF-8", resealed(damage(good, bodyAt, 0xff))],
      ["another account in the header", resealed(damage(good, 30, (good[30] ?? 0) ^ 1))],
      [
        "a pending record without a device key",
        withParts(good, [root ?? good, new Uint8Array(), json ?? good]),
      ],
    ];
    for (const [label, bytes] of cases) {
      const store = new MemorySecretStore();
      await store.set("account", bytes);
      const outcome = await outcomeOf(resumeAccount(crypto, options(store, fakeHub([]).fetch)));
      expect([label, outcome]).toEqual([label, new AccountRecordDamagedError()]);
      expect(outcome).toBeInstanceOf(AccountRecordDamagedError);
      expect((outcome as Error).message).toBe("the account record is damaged");
      await expect(readAccountRecord(store)).rejects.toBeInstanceOf(AccountRecordDamagedError);
      // Nothing deletes it on its own.
      expect(await store.get("account")).not.toBeNull();
    }
  });

  test("keys that do not load or do not match fail the helpers that restore them", async () => {
    const good = await storedRecord();
    const other = await storedRecord();
    const [root, device, json] = partsOf(good) as [Uint8Array, Uint8Array, Uint8Array];
    const [otherRoot, otherDevice, otherJson] = partsOf(other) as [
      Uint8Array,
      Uint8Array,
      Uint8Array,
    ];
    const body = JSON.parse(new TextDecoder().decode(json)) as {
      account: string;
      certificate: string;
    };
    const bodyWith = (certificate: string) =>
      new TextEncoder().encode(JSON.stringify({ account: body.account, certificate }));
    // A flip and no fixed value: in the sealed form of a phone each byte is
    // random, and may have that value already. A plain root key's 1 becomes 2.
    const flipped = (at: number, bits: number) => damage(root, at, (root[at] ?? 0) ^ bits);
    const cases: [string, Uint8Array][] = [
      ["a root key with another magic", withParts(good, [flipped(0, 1), device, json])],
      ["a root key stored as a session", withParts(good, [flipped(5, 3), device, json])],
      ["a session of another account", withParts(good, [root, otherDevice, json])],
      ["another root key", withParts(good, [otherRoot, device, json])],
      ["a broken certificate string", withParts(good, [root, device, bodyWith("!!")])],
      [
        "another record's certificate",
        withParts(good, [
          root,
          device,
          bodyWith(JSON.parse(new TextDecoder().decode(otherJson)).certificate),
        ]),
      ],
      [
        "a body with an extra field",
        withParts(good, [
          root,
          device,
          new TextEncoder().encode(JSON.stringify({ ...body, extra: 1 })),
        ]),
      ],
    ];
    for (const [label, bytes] of cases) {
      const store = new MemorySecretStore();
      await store.set("account", bytes);
      const hub = fakeHub(["ack"]);
      const outcome = await outcomeOf(resumeAccount(crypto, options(store, hub.fetch)));
      expect([label, outcome]).toEqual([label, new AccountRecordDamagedError()]);
      expect(hub.attempts).toHaveLength(0);
      // The structure still reads, and finalizing refuses it.
      const record = await readAccountRecord(store);
      expect(record).toMatchObject({ state: "pending" });
      if (record === null) throw new Error("no record");
      await expect(finalizeAccount(crypto, store, f.hubRootKey, record)).rejects.toBeInstanceOf(
        AccountRecordDamagedError,
      );
      expect(await readAccountRecord(store)).toEqual(record);
    }
  });

  test("the app can delete a damaged record by the bytes it read", async () => {
    const store = new MemorySecretStore();
    await store.set("account", new TextEncoder().encode("not a record"));
    // An unreadable record still occupies the slot.
    await expect(createAccount(crypto, options(store, fakeHub([]).fetch))).rejects.toBeInstanceOf(
      StoreOccupiedError,
    );
    await expect(readAccountRecord(store)).rejects.toBeInstanceOf(AccountRecordDamagedError);
    const snapshot = await store.get("account");
    if (snapshot === null) throw new Error("no bytes");
    // Bytes other than the stored ones delete nothing.
    expect(
      await discardDamagedAccountRecord(crypto, store, f.hubRootKey, new Uint8Array([1])),
    ).toBe(false);
    expect(await discardDamagedAccountRecord(crypto, store, f.hubRootKey, snapshot)).toBe(true);
    expect(await store.get("account")).toBeNull();
    acknowledged(await createAccount(crypto, options(store, fakeHub(["ack"]).fetch)));
  });

  test("a record that is intact is not deleted as damaged", async () => {
    const store = new MemorySecretStore();
    const good = await storedRecord(store);
    expect(await discardDamagedAccountRecord(crypto, store, f.hubRootKey, good)).toBe(false);
    const otherHub = crypto.generateRootKey().verifyingKey;
    await expect(discardDamagedAccountRecord(crypto, store, otherHub, good)).rejects.toMatchObject({
      code: "wrong_hub",
    });
    expect(await state(store)).toBe("pending");
  });
});

describe("an invalid hub key from the caller", () => {
  test.each([
    ["too short", new Uint8Array(3)],
    ["not bytes", "a key" as unknown as Uint8Array],
  ])("keeps its own error code (%s)", async (_, hubRootKey) => {
    const store = new MemorySecretStore();
    const first = unknown(await createAccount(crypto, options(store, fakeHub([lost]).fetch)));
    const calls: [string, Promise<unknown>][] = [
      [
        "create",
        createAccount(crypto, {
          ...options(new MemorySecretStore(), fakeHub([]).fetch),
          hubRootKey,
        }),
      ],
      ["resume", resumeAccount(crypto, { ...options(store, fakeHub([]).fetch), hubRootKey })],
      ["finalize", finalizeAccount(crypto, store, hubRootKey, first.record)],
      ["load", loadSession(crypto, store, hubRootKey)],
      ["discard damaged", discardDamagedAccountRecord(crypto, store, hubRootKey, new Uint8Array())],
    ];
    for (const [label, call] of calls) {
      const outcome = await call.then(
        () => "resolved",
        (error: unknown) => error,
      );
      expect([label, outcome instanceof CryptoError]).toEqual([label, true]);
    }
    expect(await readAccountRecord(store)).toEqual(first.record);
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

test("a failed session export still wipes the exported root key", async () => {
  const store = new MemorySecretStore();
  let exported: Uint8Array | undefined;
  const failure = new CryptoError("unexpected");
  const generateRoot = crypto.generateRootKey.bind(crypto);
  const generateSession = crypto.generateSession.bind(crypto);
  const rootSpy = jest.spyOn(crypto, "generateRootKey").mockImplementation(() => {
    const key = generateRoot();
    const exportRoot = key.exportForDeviceStorage.bind(key);
    key.exportForDeviceStorage = () => {
      exported = exportRoot();
      return exported;
    };
    return key;
  });
  const sessionSpy = jest.spyOn(crypto, "generateSession").mockImplementation((...args) => {
    const session = generateSession(...args);
    session.exportForDeviceStorage = () => {
      throw failure;
    };
    return session;
  });
  try {
    await expect(createAccount(crypto, options(store, fakeHub([]).fetch))).rejects.toBe(failure);
  } finally {
    rootSpy.mockRestore();
    sessionSpy.mockRestore();
  }
  if (exported === undefined) throw new Error("the root key was not exported");
  expect(exported.length).toBeGreaterThan(0);
  expect(exported.every((byte) => byte === 0)).toBe(true);
  expect(await store.get("account")).toBeNull();
});

/**
 * A stored pending record whose creation answer was lost, its store, and
 * the fake hub, which gives `later` to the next creation requests.
 */
async function lostRecord(later: Answer[] = []) {
  const store = new MemorySecretStore();
  const hub = fakeHub([lost, ...later]);
  unknown(await createAccount(crypto, options(store, hub.fetch)));
  const bytes = await store.get("account");
  if (bytes === null) throw new Error("no record");
  return { store, bytes, hub };
}

/**
 * `bytes` with every bit of byte `at` flipped, so it always differs. A fixed
 * value would not: the phones store keys sealed, and each byte is random.
 */
function flipped(bytes: Uint8Array, at: number): Uint8Array {
  const copy = bytes.slice();
  copy[at] = (copy[at] ?? 0) ^ 0xff;
  return copy;
}

/** The finalized bytes of the record in `bytes`, made in a store of their own. */
async function finalizedBytes(bytes: Uint8Array): Promise<Uint8Array> {
  const store = new MemorySecretStore();
  await store.set("account", bytes);
  const record = await readAccountRecord(store);
  if (record === null) throw new Error("no record");
  await finalizeAccount(crypto, store, f.hubRootKey, record);
  const finalized = await store.get("account");
  if (finalized === null) throw new Error("no record");
  return finalized;
}

describe("damaged-record removal", () => {
  test("compares against the bytes it checked, not the caller's array", async () => {
    const { store, bytes: good } = await lostRecord();
    const [root] = partsOf(good) as [Uint8Array];
    const seedAt = root.byteOffset - good.byteOffset + root.length - 1;
    const snapshot = flipped(good, seedAt);
    // A store that compares only after the caller has run on.
    const reached = gate();
    const compare = gate();
    const deferred: SecretStore = {
      get: (name) => store.get(name),
      set: (name, value) => store.set(name, value),
      delete: (name) => store.delete(name),
      replace: async (name, expected, next) => {
        reached.open();
        await compare.promise;
        return store.replace(name, expected, next);
      },
    };
    const call = discardDamagedAccountRecord(crypto, deferred, f.hubRootKey, snapshot);
    await reached.promise;
    // The caller turns its array into the intact stored bytes.
    snapshot.set(good);
    compare.open();
    expect(await call).toBe(false);
    expect(await store.get("account")).toEqual(good);
  });

  test.each([
    ["a root key restore that fails with unexpected", "root", new CryptoError("unexpected")],
    ["a session restore that fails with unexpected", "session", new CryptoError("unexpected")],
    ["a session restore that throws a RangeError", "session", new RangeError("out of memory")],
    ["a root key restore that fails with randomness", "root", new CryptoError("randomness")],
    ["a root key restore that fails with expired", "root", new CryptoError("expired")],
    [
      "a session restore that fails with not_yet_valid",
      "session",
      new CryptoError("not_yet_valid"),
    ],
  ] as const)("%s keeps an intact record", async (_, which, failure) => {
    const { store, bytes } = await lostRecord();
    const method = which === "root" ? "restoreRootKey" : "restoreSession";
    const spy = jest.spyOn(crypto, method).mockImplementation(() => {
      throw failure;
    });
    try {
      await expect(discardDamagedAccountRecord(crypto, store, f.hubRootKey, bytes)).rejects.toBe(
        failure,
      );
      await expect(resumeAccount(crypto, options(store, fakeHub([]).fetch))).rejects.toBe(failure);
    } finally {
      spy.mockRestore();
    }
    expect(await store.get("account")).toEqual(bytes);
  });

  test("a damage code from a key restore counts as damage", async () => {
    const { store, bytes } = await lostRecord();
    const spy = jest.spyOn(crypto, "restoreRootKey").mockImplementation(() => {
      throw new CryptoError("state_corrupt");
    });
    try {
      expect(await discardDamagedAccountRecord(crypto, store, f.hubRootKey, bytes)).toBe(true);
    } finally {
      spy.mockRestore();
    }
    expect(await store.get("account")).toBeNull();
  });

  /**
   * Restores sessions whose `createAccountBody` throws `failure`, as the
   * check of the stored certificate calls it.
   */
  function failingCertificateCheck(failure: Error) {
    const restore = crypto.restoreSession.bind(crypto);
    return jest.spyOn(crypto, "restoreSession").mockImplementation((...args) => {
      const session = restore(...args);
      session.createAccountBody = () => {
        throw failure;
      };
      return session;
    });
  }

  test("a stored certificate from after the latest time counts as damage", async () => {
    const { store, bytes } = await lostRecord();
    const spy = failingCertificateCheck(new CryptoError("not_yet_valid"));
    try {
      expect(await discardDamagedAccountRecord(crypto, store, f.hubRootKey, bytes)).toBe(true);
    } finally {
      spy.mockRestore();
    }
    expect(await store.get("account")).toBeNull();
  });

  test("an expired code from the certificate check keeps the record", async () => {
    const { store, bytes } = await lostRecord();
    const failure = new CryptoError("expired");
    const spy = failingCertificateCheck(failure);
    try {
      await expect(discardDamagedAccountRecord(crypto, store, f.hubRootKey, bytes)).rejects.toBe(
        failure,
      );
    } finally {
      spy.mockRestore();
    }
    expect(await store.get("account")).toEqual(bytes);
  });

  test.each([
    ["a TypeError from the parser", "parser", new TypeError("not from the decoder")],
    ["a SyntaxError from the decoder", "decoder", new SyntaxError("not from the parser")],
  ] as const)("%s keeps the record", async (_, where, failure) => {
    const { store, bytes } = await lostRecord();
    const spy =
      where === "parser"
        ? jest.spyOn(JSON, "parse").mockImplementationOnce(() => {
            throw failure;
          })
        : jest.spyOn(TextDecoder.prototype, "decode").mockImplementationOnce(() => {
            throw failure;
          });
    try {
      await expect(discardDamagedAccountRecord(crypto, store, f.hubRootKey, bytes)).rejects.toBe(
        failure,
      );
    } finally {
      spy.mockRestore();
    }
    expect(await store.get("account")).toEqual(bytes);
  });

  test("a failure while parsing the body that is not a damage check keeps the record", async () => {
    const { store, bytes } = await lostRecord();
    const failure = new RangeError("Maximum call stack size exceeded");
    const spy = jest.spyOn(JSON, "parse").mockImplementationOnce(() => {
      throw failure;
    });
    try {
      await expect(discardDamagedAccountRecord(crypto, store, f.hubRootKey, bytes)).rejects.toBe(
        failure,
      );
    } finally {
      spy.mockRestore();
    }
    expect(await store.get("account")).toEqual(bytes);
  });

  test.each([false, true])(
    "a store that rejects (wrote first: %s): a retry or a read shows the state",
    async (wrote) => {
      const { store, inner } = failingStore((c) => c.expected && !c.next, wrote);
      const damaged = new TextEncoder().encode("not a record");
      await inner.set("account", damaged);
      await expect(
        discardDamagedAccountRecord(crypto, store, f.hubRootKey, damaged),
      ).rejects.toThrow("storage failed");
      if (wrote) {
        expect(await inner.get("account")).toBeNull();
        expect(await discardDamagedAccountRecord(crypto, inner, f.hubRootKey, damaged)).toBe(false);
      } else {
        expect(await inner.get("account")).toEqual(damaged);
        expect(await discardDamagedAccountRecord(crypto, inner, f.hubRootKey, damaged)).toBe(true);
      }
      // A stale call leaves a replacement untouched.
      acknowledged(await createAccount(crypto, options(inner, fakeHub(["ack"]).fetch)));
      const replacement = await inner.get("account");
      expect(await discardDamagedAccountRecord(crypto, inner, f.hubRootKey, damaged)).toBe(false);
      expect(await inner.get("account")).toEqual(replacement);
    },
  );
});

describe("signing out against a store that rejects", () => {
  test.each([false, true])(
    "(wrote first: %s): a retry or a read shows the state",
    async (wrote) => {
      let armed = false;
      const { store, inner } = failingStore((c) => armed && c.expected && c.next, wrote);
      const created = acknowledged(
        await createAccount(crypto, options(store, fakeHub(["ack"]).fetch)),
      );
      const finalized = await finalizeAccount(crypto, store, f.hubRootKey, created.record);
      if (finalized === null) throw new Error("not finalized");
      armed = true;
      await expect(markSignedOut(store, finalized)).rejects.toThrow("storage failed");
      const current = await readAccountRecord(inner);
      expect(current?.state).toBe(wrote ? "signed_out" : "finalized");
      const retried = await markSignedOut(inner, finalized);
      expect(retried).toMatchObject({ state: "signed_out", revision: finalized.revision + 1 });
      if (wrote) expect(retried).toEqual(current);

      // A stale call leaves a replacement untouched.
      const other = await lostRecord();
      await inner.set("account", other.bytes);
      expect(await markSignedOut(inner, finalized)).toBeNull();
      expect(await inner.get("account")).toEqual(other.bytes);
    },
  );
});

describe("finalizing an already finalized record", () => {
  test("checks its keys on the fast path", async () => {
    const { bytes } = await lostRecord();
    const finalized = await finalizedBytes(bytes);
    const [root, device, json] = partsOf(finalized) as [Uint8Array, Uint8Array, Uint8Array];
    const store = new MemorySecretStore();
    await store.set("account", withParts(finalized, [flipped(root, 0), device, json]));
    const record = await readAccountRecord(store);
    if (record === null) throw new Error("no record");
    await expect(finalizeAccount(crypto, store, f.hubRootKey, record)).rejects.toBeInstanceOf(
      AccountRecordDamagedError,
    );
    await store.set("account", finalized);
    const otherHub = crypto.generateRootKey().verifyingKey;
    await expect(finalizeAccount(crypto, store, otherHub, record)).rejects.toMatchObject({
      code: "wrong_hub",
    });
    expect(await finalizeAccount(crypto, store, f.hubRootKey, record)).toEqual(record);
  });

  test("checks its keys after losing the write to another finalize", async () => {
    const { bytes } = await lostRecord();
    const finalized = await finalizedBytes(bytes);
    const [root, device, json] = partsOf(finalized) as [Uint8Array, Uint8Array, Uint8Array];
    const cases: [Uint8Array, Uint8Array, unknown][] = [
      [
        f.hubRootKey,
        withParts(finalized, [flipped(root, 0), device, json]),
        expect.any(AccountRecordDamagedError),
      ],
      [f.hubRootKey, finalized, null],
    ];
    for (const [hubRootKey, raced, expected] of cases) {
      const inner = new MemorySecretStore();
      await inner.set("account", bytes);
      const pending = await readAccountRecord(inner);
      if (pending === null) throw new Error("no record");
      // Another finalize writes first: the store holds `raced` when this
      // call's write compares.
      const store: SecretStore = {
        get: (name) => inner.get(name),
        set: (name, value) => inner.set(name, value),
        delete: (name) => inner.delete(name),
        replace: async (name, expectedBytes, next) => {
          await inner.set(name, raced);
          return inner.replace(name, expectedBytes, next);
        },
      };
      const outcome = await finalizeAccount(crypto, store, hubRootKey, pending).then(
        (value) => value,
        (error: unknown) => error,
      );
      if (expected === null) {
        expect(outcome).toMatchObject({ id: pending.id, state: "finalized" });
      } else {
        expect(outcome).toEqual(expected);
      }
    }
  });
});

/** Sets the revision in the header of `bytes` and reseals it. */
function withRevision(bytes: Uint8Array, revision: number): Uint8Array {
  const copy = bytes.slice();
  new DataView(copy.buffer).setUint32(22, revision);
  return resealed(copy);
}

describe("the revision limit", () => {
  const max = 0xffff_ffff;

  test("an attempt leaves room to acknowledge, finalize, and sign out or forget the root key", async () => {
    const { bytes, hub } = await lostRecord(["ack"]);
    const store = new MemorySecretStore();
    await store.set("account", withRevision(bytes, max - 4));
    const created = acknowledged(await resumeAccount(crypto, options(store, hub.fetch)));
    expect(created.record).toMatchObject({ state: "acknowledged", revision: max - 2 });
    // The other way to use the last one is to forget the root key.
    const other = new MemorySecretStore();
    await other.set("account", (await store.get("account")) ?? bytes);
    const forgotten = await forgetRootKey(crypto, other, created.record);
    if (forgotten === null || forgotten === "removed") throw new Error("not forgotten");
    expect(await finalizeAccount(crypto, other, f.hubRootKey, forgotten)).toMatchObject({
      revision: max,
    });
    const finalized = await finalizeAccount(crypto, store, f.hubRootKey, created.record);
    expect(finalized).toMatchObject({ state: "finalized", revision: max - 1 });
    if (finalized === null) throw new Error("not finalized");
    expect(await markSignedOut(store, finalized)).toMatchObject({
      state: "signed_out",
      revision: max,
    });
  });

  test("an attempt that would take that room fails before sending, and the rest still works", async () => {
    const { bytes, hub } = await lostRecord(["ack"]);
    const store = new MemorySecretStore();
    const limited = withRevision(bytes, max - 3);
    await store.set("account", limited);
    await expect(resumeAccount(crypto, options(store, hub.fetch))).rejects.toBeInstanceOf(
      RangeError,
    );
    // Only the first, lost request reached the hub.
    expect(hub.attempts).toHaveLength(1);
    expect(await store.get("account")).toEqual(limited);
    const record = await readAccountRecord(store);
    if (record === null) throw new Error("no record");
    const finalized = await finalizeAccount(crypto, store, f.hubRootKey, record);
    expect(finalized).toMatchObject({ state: "finalized", revision: max - 2 });
    if (finalized === null) throw new Error("not finalized");
    expect(await markSignedOut(store, finalized)).toMatchObject({ revision: max - 1 });
  });
});

describe("the write limit", () => {
  /**
   * A store whose first `losses` attempt writes lose their comparison
   * without changing anything, as if another sender wrote the same bytes.
   * Once all of them are lost, a read rejects.
   */
  function losingStore(losses: number) {
    const inner = new MemorySecretStore();
    let lost = 0;
    let updates = 0;
    const store: SecretStore = {
      get: async (name) => {
        if (lost === losses && losses === 32) throw new Error("read after the last write");
        return inner.get(name);
      },
      set: (name, value) => inner.set(name, value),
      delete: (name) => inner.delete(name),
      replace: async (name, expected, next) => {
        if (expected !== null && next !== null) {
          updates += 1;
          if (lost < losses) {
            lost += 1;
            return false;
          }
        }
        return inner.replace(name, expected, next);
      },
    };
    return { store, inner, updates: () => updates };
  }

  test("the 32nd write can still win", async () => {
    const { store, updates } = losingStore(31);
    const hub = fakeHub(["ack"]);
    const created = acknowledged(await createAccount(crypto, options(store, hub.fetch)));
    expect(hub.attempts).toHaveLength(1);
    // 32 attempt writes and one acknowledgement.
    expect(updates()).toBe(33);
    expect(created.record).toMatchObject({ attempts: 1, state: "acknowledged" });
  });

  test("after 32 lost writes nothing is sent, and a fresh call can succeed", async () => {
    const { store, inner, updates } = losingStore(32);
    const hub = fakeHub(["ack"]);
    await expect(createAccount(crypto, options(store, hub.fetch))).rejects.toBeInstanceOf(
      AccountRecordChangedError,
    );
    expect(updates()).toBe(32);
    expect(hub.attempts).toHaveLength(0);
    expect(await readAccountRecord(inner)).toMatchObject({ state: "pending", attempts: 0 });
    acknowledged(await resumeAccount(crypto, options(inner, hub.fetch)));
  });
});
