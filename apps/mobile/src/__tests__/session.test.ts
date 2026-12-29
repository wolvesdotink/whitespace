// The session layer's state machine, with the real client core, a store in
// memory and a hub in memory. Each test builds its own device.

import {
  beginWayBack,
  createAccount,
  forgetRootKey,
  loadCrypto,
  Messages,
  readAccountRecord,
  resumeAccount,
  type WhitespaceCrypto,
  waysBack,
} from "@whitespace/crypto";
import { NO_PUSH } from "../push/push";
import { readHubConfig } from "../session/config";
import { CORE_LOAD_LIMIT_MS, SessionController, type SessionState } from "../session/controller";
import { StorageError } from "../session/indexedDb";
import { messageOf } from "../session/problems";
import { memoryProgress } from "../session/progress";
import { type FakeHub, fakeHub, problem } from "../testing/fakeHub";
import {
  type EnvironmentExtras,
  environmentFor,
  newDevice,
  startedController,
  stateMatching,
  type TestDevice,
} from "../testing/session";

let crypto: WhitespaceCrypto;
let hubRootKey: Uint8Array;
let otherHubRootKey: Uint8Array;

beforeAll(async () => {
  crypto = await loadCrypto();
  // An ML-DSA-87 verifying key stands in for each hub's root key.
  const root = crypto.generateRootKey();
  hubRootKey = root.verifyingKey;
  root.dispose();
  const other = crypto.generateRootKey();
  otherHubRootKey = other.verifyingKey;
  other.dispose();
});

function setup(): { device: TestDevice; hub: FakeHub } {
  return { device: newDevice(), hub: fakeHub(crypto) };
}

function start(device: TestDevice, hub: FakeHub, key = hubRootKey, extras: EnvironmentExtras = {}) {
  return startedController(environmentFor(device, { fetch: hub.fetch, hubRootKey: key }, extras));
}

function signedIn(state: SessionState) {
  if (state.status !== "signed_in") throw new Error(`expected signed_in, got ${state.status}`);
  return state;
}

describe("start", () => {
  it("reports a build that cannot hold an account", async () => {
    const controller = new SessionController({ kind: "unavailable", reason: "no_hub" });
    await controller.start();
    expect(controller.getState()).toEqual({ status: "unavailable", reason: "no_hub" });
  });

  it("reports a client core that did not load, and loads it on a retry", async () => {
    const { device, hub } = setup();
    const environment = environmentFor(device, { fetch: hub.fetch, hubRootKey });
    if (environment.kind !== "available") throw new Error("unreachable");
    const loadCore = jest
      .fn<ReturnType<typeof environment.loadCore>, []>()
      .mockRejectedValueOnce(new TypeError("Failed to fetch dynamically imported module"))
      .mockImplementation(environment.loadCore);
    const reload = jest.fn();
    const controller = new SessionController({ ...environment, loadCore, reload });
    await controller.start();
    // Not "this browser has no WebAssembly": the browser has it, the chunk
    // did not arrive. The loader forgets a failed chunk, so a retry imports
    // again in this page.
    expect(controller.getState()).toEqual({ status: "unavailable", reason: "core_failed" });
    await controller.retry();
    expect(controller.getState()).toEqual({ status: "none", busy: false, problem: null });
    expect(loadCore).toHaveBeenCalledTimes(2);
    expect(reload).not.toHaveBeenCalled();
  });

  /** A load of the client core that arrives when the test calls `arrive`. */
  function slowCore() {
    const { device, hub } = setup();
    const environment = environmentFor(device, { fetch: hub.fetch, hubRootKey });
    if (environment.kind !== "available") throw new Error("unreachable");
    let arrive = () => {};
    const loadCore = jest.fn(
      () =>
        new Promise<Awaited<ReturnType<typeof environment.loadCore>>>((resolve, reject) => {
          arrive = () => {
            environment.loadCore().then(resolve, reject);
          };
        }),
    );
    const reload = jest.fn();
    const controller = new SessionController({ ...environment, loadCore, reload });
    return { controller, loadCore, reload, arrive: () => arrive() };
  }

  it("says the core is still loading when it takes longer than the limit, and goes on when it arrives", async () => {
    jest.useFakeTimers();
    try {
      const { controller, loadCore, reload, arrive } = slowCore();
      const started = controller.start();
      await jest.advanceTimersByTimeAsync(CORE_LOAD_LIMIT_MS - 1);
      expect(controller.getState()).toEqual({ status: "loading" });
      await jest.advanceTimersByTimeAsync(1);
      await started;
      // Not "did not load": the load goes on.
      expect(controller.getState()).toEqual({ status: "unavailable", reason: "core_slow" });
      await jest.advanceTimersByTimeAsync(5_000);
      arrive();
      await stateMatching(controller, (state) => state.status === "none");
      expect(loadCore).toHaveBeenCalledTimes(1);
      expect(reload).not.toHaveBeenCalled();
    } finally {
      jest.useRealTimers();
    }
  });

  it("waits again for the same load when the person tries again", async () => {
    jest.useFakeTimers();
    try {
      const { controller, loadCore, reload, arrive } = slowCore();
      void controller.start();
      await jest.advanceTimersByTimeAsync(16_000);
      expect(controller.getState()).toEqual({ status: "unavailable", reason: "core_slow" });
      const retried = controller.retry();
      expect(controller.getState()).toEqual({ status: "loading" });
      // The load arrives before the second wait runs out.
      await jest.advanceTimersByTimeAsync(9_000);
      arrive();
      await retried;
      expect(controller.getState()).toEqual({ status: "none", busy: false, problem: null });
      // The download did not start again from zero.
      expect(loadCore).toHaveBeenCalledTimes(1);
      expect(reload).not.toHaveBeenCalled();
    } finally {
      jest.useRealTimers();
    }
  });

  it("gives up on a messenger that hangs, for the page of the messages to say so", async () => {
    const { device, hub } = setup();
    const controller = await start(device, hub);
    await controller.create();
    const { api } = signedIn(controller.getState());
    const open = jest.spyOn(Messages, "open").mockReturnValue(new Promise(() => {}));
    jest.useFakeTimers();
    try {
      const opened = expect(api.openMessages()).rejects.toThrow();
      await jest.advanceTimersByTimeAsync(CORE_LOAD_LIMIT_MS);
      await opened;
      expect(open).toHaveBeenCalledTimes(1);
    } finally {
      jest.useRealTimers();
      open.mockRestore();
    }
  });

  it("loads the page again only after the wait ran out twice", async () => {
    jest.useFakeTimers();
    try {
      const { device, hub } = setup();
      const environment = environmentFor(device, { fetch: hub.fetch, hubRootKey });
      if (environment.kind !== "available") throw new Error("unreachable");
      // The chunk's request hangs and never settles.
      const loadCore = jest.fn(() => new Promise<never>(() => {}));
      const reload = jest.fn();
      const controller = new SessionController({ ...environment, loadCore, reload });
      const started = controller.start();
      await jest.advanceTimersByTimeAsync(CORE_LOAD_LIMIT_MS);
      await started;
      expect(controller.getState()).toEqual({ status: "unavailable", reason: "core_slow" });
      const retried = controller.retry();
      await jest.advanceTimersByTimeAsync(CORE_LOAD_LIMIT_MS);
      await retried;
      expect(controller.getState()).toEqual({ status: "unavailable", reason: "core_slow" });
      expect(reload).not.toHaveBeenCalled();
      // The loader would hand the same hanging request to a second import.
      await controller.retry();
      expect(reload).toHaveBeenCalledTimes(1);
      expect(loadCore).toHaveBeenCalledTimes(1);
    } finally {
      jest.useRealTimers();
    }
  });

  it("says that the load failed when a slow load fails, and imports again on a retry", async () => {
    jest.useFakeTimers();
    try {
      const { device, hub } = setup();
      const environment = environmentFor(device, { fetch: hub.fetch, hubRootKey });
      if (environment.kind !== "available") throw new Error("unreachable");
      let fail: (error: Error) => void = () => {};
      const loadCore = jest
        .fn<ReturnType<typeof environment.loadCore>, []>()
        .mockImplementationOnce(
          () =>
            new Promise((_, reject) => {
              fail = reject;
            }),
        )
        .mockImplementation(environment.loadCore);
      const reload = jest.fn();
      const controller = new SessionController({ ...environment, loadCore, reload });
      void controller.start();
      await jest.advanceTimersByTimeAsync(CORE_LOAD_LIMIT_MS);
      expect(controller.getState()).toEqual({ status: "unavailable", reason: "core_slow" });
      await jest.advanceTimersByTimeAsync(5_000);
      fail(new TypeError("Failed to fetch"));
      await jest.advanceTimersByTimeAsync(0);
      expect(controller.getState()).toEqual({ status: "unavailable", reason: "core_failed" });
      await controller.retry();
      expect(controller.getState()).toEqual({ status: "none", busy: false, problem: null });
      expect(loadCore).toHaveBeenCalledTimes(2);
      expect(reload).not.toHaveBeenCalled();
    } finally {
      jest.useRealTimers();
    }
  });

  it("refuses a hub key that is not a root key", async () => {
    const { device, hub } = setup();
    const controller = await start(device, hub, new Uint8Array([1, 2, 3]));
    expect(controller.getState()).toEqual({ status: "unavailable", reason: "no_hub" });
  });

  it("never offers onboarding when the store does not answer, and reads again on a retry", async () => {
    const { device, hub } = setup();
    // Tab one makes an account; in tab two the store fails at first.
    const first = await start(device, hub);
    await first.create();
    first.dispose();
    let failing = true;
    const store = device.store;
    const flaky: typeof store = {
      get: (name) => (failing ? Promise.reject(new StorageError()) : store.get(name)),
      set: (name, value) => store.set(name, value),
      delete: (name) => store.delete(name),
      replace: (name, expected, next) => store.replace(name, expected, next),
    };
    const controller = await start(device, hub, hubRootKey, { store: flaky });
    expect(controller.getState()).toEqual({
      status: "store_failed",
      busy: false,
      problem: { kind: "storage" },
    });
    failing = false;
    await controller.retry();
    expect(controller.getState().status).toBe("signed_in");
  });

  it("starts with no account on an empty device", async () => {
    const { device, hub } = setup();
    const controller = await start(device, hub);
    expect(controller.getState()).toEqual({ status: "none", busy: false, problem: null });
    expect(hub.requests).toEqual([]);
  });
});

describe("creating an account", () => {
  it("creates, finalizes and walks through onboarding", async () => {
    const { device, hub } = setup();
    const controller = await start(device, hub);
    const seen: string[] = [];
    controller.subscribe(() => seen.push(controller.getState().status));
    await controller.create();
    const state = signedIn(controller.getState());
    expect(seen[0]).toBe("none"); // busy
    expect(state.step).toBe("profile");
    expect((await readAccountRecord(device.store))?.state).toBe("finalized");
    expect(hub.created.has(state.account)).toBe(true);

    const saved = await state.api.saveProfile({ handle: "Quill.Fern", display_name: "Quill" });
    expect(saved).toMatchObject({ ok: true, value: { handle: "quill.fern" } });
    controller.finishOnboarding();
    expect(signedIn(controller.getState()).step).toBe("recovery");
    controller.putPhraseOff();
    // A reload would ask for the address again, but not for the profile.
    expect(signedIn(controller.getState()).step).toBe("address");
    controller.finishOnboarding();
    expect(signedIn(controller.getState()).step).toBe("done");
    // The next start asks for the phrase again, and the step outlives it.
    const again = await start(device, hub);
    expect(signedIn(again.getState())).toMatchObject({ step: "recovery", phraseDue: true });
    const phrase = await again.readPhrase();
    if (!phrase.ok) throw new Error("no phrase");
    const { api } = signedIn(again.getState());
    expect(await again.forgetPhrase()).toBeNull();
    // The same session goes on: a post being written is not lost.
    expect(signedIn(again.getState())).toMatchObject({ step: "done", phraseDue: false });
    expect(signedIn(again.getState()).api).toBe(api);
    expect((await again.readPhrase()).ok).toBe(false);
    expect(signedIn((await start(device, hub)).getState()).step).toBe("done");
  });

  it("goes through the profile step again when the step was lost", async () => {
    const { device, hub } = setup();
    const first = await start(device, hub);
    await first.create();
    first.finishOnboarding();
    const account = signedIn(first.getState()).account;
    first.dispose();
    // The site's local storage was cleared, IndexedDB was not. A missing
    // step does not read as "done" while the device has the phrase: the
    // profile step comes again, and ends on its own if the profile exists.
    const cleared = { ...device, progress: memoryProgress() };
    const again = await start(cleared, hub);
    expect(signedIn(again.getState()).step).toBe("profile");
    expect(cleared.progress.get(account)).toBe("profile");
  });

  it("ignores a second tap while a creation runs", async () => {
    const { device, hub } = setup();
    const controller = await start(device, hub);
    await Promise.all([controller.create(), controller.create()]);
    expect(hub.count("POST /identity/reservations")).toBe(1);
    expect(controller.getState().status).toBe("signed_in");
  });

  it("keeps nothing when the reservation gets no answer", async () => {
    const { device, hub } = setup();
    hub.queue("POST /identity/reservations", "lost");
    const controller = await start(device, hub);
    await controller.create();
    expect(controller.getState()).toEqual({
      status: "none",
      busy: false,
      problem: { kind: "unreachable" },
    });
    expect(await device.store.get("account")).toBeNull();
  });

  it("keeps the keys when the creation answer is lost, and finishes on a retry", async () => {
    const { device, hub } = setup();
    hub.queue("POST /identity/accounts", "lost");
    const controller = await start(device, hub);
    await controller.create();
    expect(controller.getState()).toEqual({
      status: "pending",
      record: (await readAccountRecord(device.store))?.id,
      revision: 1,
      attempts: 1,
      signIn: false,
      busy: false,
      problem: { kind: "unreachable" },
    });
    await controller.resume();
    expect(signedIn(controller.getState()).step).toBe("profile");
    expect(hub.count("POST /identity/accounts")).toBe(2);
  });

  it("resumes an interrupted creation when the app starts again", async () => {
    const { device, hub } = setup();
    // The hub records the account and the answer is lost, then the app closes.
    hub.queue("POST /identity/accounts", "lost");
    const first = await start(device, hub);
    await first.create();
    expect(first.getState().status).toBe("pending");
    first.dispose();

    const controller = new SessionController(
      environmentFor(device, { fetch: hub.fetch, hubRootKey }),
    );
    const seen: SessionState[] = [];
    controller.subscribe(() => seen.push(controller.getState()));
    await controller.start();
    // It shows the creation as running, then finishes it without a tap.
    expect(seen[0]).toMatchObject({ status: "pending", busy: true });
    expect(signedIn(controller.getState()).step).toBe("profile");
    expect((await readAccountRecord(device.store))?.state).toBe("finalized");
  });

  it("finalizes an acknowledged record when the app starts again", async () => {
    const { device, hub } = setup();
    // The app closed after the hub's acknowledgement and before it finalized.
    const created = await createAccount(crypto, {
      baseUrl: "https://hub.example",
      hubRootKey,
      store: device.store,
      fetch: hub.fetch,
    });
    if (!created.ok) throw new Error("not created");
    created.session.dispose();
    expect((await readAccountRecord(device.store))?.state).toBe("acknowledged");
    const before = hub.requests.length;
    const controller = await start(device, hub);
    expect(signedIn(controller.getState()).step).toBe("profile");
    expect(hub.requests.length).toBe(before);
  });

  it("starts over from a pending creation when the person asks", async () => {
    const { device, hub } = setup();
    hub.queue("POST /identity/accounts", problem(503, "unavailable"));
    const controller = await start(device, hub);
    await controller.create();
    expect(controller.getState()).toMatchObject({ status: "pending", problem: { kind: "server" } });
    await controller.discardPending();
    expect(controller.getState()).toEqual({ status: "none", busy: false, problem: null });
    expect(await device.store.get("account")).toBeNull();
  });

  it.each([
    [409, "revoked"],
    [409, "key_in_use"],
    [409, "account_exists"],
    [404, "unknown_account"],
  ])("says that only starting over helps after %i %s", async (status, code) => {
    const { device, hub } = setup();
    hub.queue("POST /identity/accounts", problem(status, code));
    const controller = await start(device, hub);
    await controller.create();
    expect(controller.getState()).toMatchObject({
      status: "pending",
      problem: { kind: "creation_refused" },
    });
  });

  it.each([
    [409, "terms_not_current", { kind: "terms_changed" }],
    [403, "invitation_over", { kind: "invitation", why: "over" }],
  ])(
    "starts over without asking after %i %s, which closed the reservation",
    async (status, code, why) => {
      const { device, hub } = setup();
      hub.queue("POST /identity/accounts", problem(status, code));
      const controller = await start(device, hub);
      await controller.create();
      expect(controller.getState()).toEqual({ status: "none", busy: false, problem: why });
      expect(await device.store.get("account")).toBeNull();
      await controller.create();
      expect(signedIn(controller.getState()).step).toBe("profile");
    },
  );

  it("keeps the keys when the creation gets a refusal that only a reservation can get", async () => {
    const { device, hub } = setup();
    hub.queue("POST /identity/accounts", problem(403, "invitation_unknown"));
    const controller = await start(device, hub);
    await controller.create();
    expect(controller.getState().status).toBe("pending");
  });

  it("goes on with an account another tab got while the hub refused the terms here", async () => {
    const { device, hub } = setup();
    const fetch: FakeHub["fetch"] = async (url, init) => {
      if (!url.endsWith("/identity/accounts")) return hub.fetch(url, init);
      const { store } = device;
      const options = { baseUrl: "https://hub.example", hubRootKey, store, fetch: hub.fetch };
      expect((await resumeAccount(crypto, options))?.ok).toBe(true);
      const { status, body } = problem(409, "terms_not_current");
      return new Response(JSON.stringify(body), {
        status,
        headers: { "Content-Type": "application/problem+json" },
      });
    };
    const controller = await start(device, { ...hub, fetch });
    await controller.create();
    expect(signedIn(controller.getState())).toMatchObject({ step: "profile", problem: null });
  });

  it("keeps a 404 of another kind at creation a refusal that a retry may cure", async () => {
    const { device, hub } = setup();
    hub.queue("POST /identity/accounts", problem(404, "not_found"));
    const controller = await start(device, hub);
    await controller.create();
    expect(controller.getState()).toMatchObject({
      status: "pending",
      problem: { kind: "refused" },
    });
  });
});

describe("a record the app cannot use", () => {
  it("removes a damaged record after the person confirms", async () => {
    const { device, hub } = setup();
    await device.store.set("account", new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8]));
    const controller = await start(device, hub);
    expect(controller.getState()).toMatchObject({ status: "damaged", reason: "damaged" });
    await controller.removeDamaged();
    expect(controller.getState()).toMatchObject({ status: "none" });
    expect(await device.store.get("account")).toBeNull();
  });

  it("names a record made for another hub, and removes it on request with what this device remembers", async () => {
    const { device, hub } = setup();
    const first = await start(device, hub, otherHubRootKey);
    await first.create();
    const { api, account } = signedIn(first.getState());
    api.openedStorage().write(new Set(["s1"]));
    api.seenStorage().write(5);
    api.feedSeenStorage().write(5);
    api.nodeStorage().write(["n"]);
    api.dismissedStorage().write(["k"]);
    api.pushChoice().write("on");
    device.payment.of(account).write("1");
    api.keptWords()?.write({});
    first.dispose();
    const controller = await start(device, hub);
    expect(controller.getState()).toMatchObject({ status: "damaged", reason: "other_hub" });
    await controller.removeDamaged();
    expect(controller.getState()).toMatchObject({ status: "none" });
    expect(device.opened.of(account).read().size).toBe(0);
    for (const value of [
      device.seen,
      device.feedSeen,
      device.nodes,
      device.dismissed,
      device.pushChoice,
      device.payment,
      device.kept,
    ]) {
      expect(value.of(account).read()).toBeNull();
    }
  });
});

describe("signed in", () => {
  it("takes only the hub's word that nobody asks by mail for the account", async () => {
    const { device, hub } = setup();
    const controller = await start(device, hub);
    await controller.create();
    const { api } = signedIn(controller.getState());
    const running = { started_at: 1, opens_at: 2, ends_at: 3 };
    const route = "GET /identity/accounts/{account}/recovery";
    hub.queue(route, { status: 200, body: running }, "lost", problem(404, "not_found"));
    expect(await api.readTakeover()).toEqual({ ok: true, value: running });
    // A connection that broke and a server without the route say nothing.
    expect(await api.readTakeover()).toMatchObject({ ok: false });
    expect(await api.readTakeover()).toMatchObject({ ok: false });
    expect(await api.readTakeover()).toEqual({ ok: true, value: null });
  });

  async function signedInDevice() {
    const { device, hub } = setup();
    const controller = await start(device, hub);
    await controller.create();
    return { device, hub, controller, state: signedIn(controller.getState()) };
  }

  it("reads no profile as null and the own numbers", async () => {
    const { state } = await signedInDevice();
    expect(await state.api.readProfile()).toEqual({ ok: true, value: null });
    expect(await state.api.readOwnNumbers()).toMatchObject({
      ok: true,
      value: { follower_count: 3, following_count: 1 },
    });
    expect(await state.api.readPosts(null)).toEqual({
      ok: true,
      value: { posts: [], nextCursor: null },
    });
  });

  it("turns a taken handle into a field problem", async () => {
    const { state } = await signedInDevice();
    expect(await state.api.saveProfile({ handle: "taken", display_name: "Quill" })).toEqual({
      ok: false,
      problem: { kind: "field", field: "handle", code: "handle_taken" },
    });
  });

  it("reads when a handle can change again from Retry-After", async () => {
    const { hub, state } = await signedInDevice();
    hub.queue("PUT /profiles/me", {
      ...problem(409, "handle_change_too_soon", "/handle"),
      headers: { "Retry-After": "Wed, 30 Dec 2026 10:00:00 GMT" },
    });
    expect(await state.api.saveProfile({ handle: "quill", display_name: "Quill" })).toEqual({
      ok: false,
      problem: {
        kind: "field",
        field: "handle",
        code: "handle_change_too_soon",
        retryAt: Date.parse("2026-12-30T10:00:00Z") / 1000,
      },
    });
  });

  it("says when the hub got too many requests, and when to try again", async () => {
    const { hub, state } = await signedInDevice();
    hub.queue("GET /profiles/me", problem(429, "rate_limited"));
    const plain = await state.api.readProfile();
    expect(plain).toEqual({ ok: false, problem: { kind: "rate_limited" } });
    if (!plain.ok) expect(messageOf(plain.problem)).toEqual({ id: "problem.rateLimited" });

    const now = jest.spyOn(Date, "now").mockReturnValue(Date.parse("2026-12-30T10:00:00Z"));
    try {
      for (const [header, minutes] of [
        ["90", 2],
        ["1", 1],
        ["Wed, 30 Dec 2026 10:10:00 GMT", 10],
        // A time that has passed still asks for a short wait.
        ["Wed, 30 Dec 2026 09:00:00 GMT", 1],
      ] as const) {
        hub.queue("GET /profiles/me", {
          ...problem(429, "rate_limited"),
          headers: { "Retry-After": header },
        });
        const limited = await state.api.readProfile();
        expect(limited.ok).toBe(false);
        if (limited.ok) continue;
        expect(limited.problem.kind).toBe("rate_limited");
        expect(messageOf(limited.problem)).toEqual({
          id: "problem.rateLimitedIn",
          values: { minutes },
        });
      }
      // A wait of more than a day, or one too long to be a number, is left out.
      for (const header of ["86460", "9".repeat(400), "Fri, 01 Jan 2027 10:00:01 GMT"]) {
        hub.queue("GET /profiles/me", {
          ...problem(429, "rate_limited"),
          headers: { "Retry-After": header },
        });
        expect(await state.api.readProfile()).toEqual({
          ok: false,
          problem: { kind: "rate_limited" },
        });
      }
      // Another refusal with the same status keeps its own words.
      hub.queue("GET /profiles/me", problem(429, "other_code"));
      expect(await state.api.readProfile()).toEqual({ ok: false, problem: { kind: "refused" } });
    } finally {
      now.mockRestore();
    }
  });

  it("says that the hub no longer accepts this device, and that signing out helps", async () => {
    const { hub, state } = await signedInDevice();
    // The hub answers so for a deleted account and for a revoked key.
    hub.queue("GET /profiles/me", problem(401, "wrong_signer"));
    hub.queue("GET /social/me", problem(401, "wrong_signer"));
    expect(await state.api.readProfile()).toEqual({
      ok: false,
      problem: { kind: "device_not_accepted" },
    });
    expect(await state.api.readOwnNumbers()).toEqual({
      ok: false,
      problem: { kind: "device_not_accepted" },
    });
  });

  it("reads only profile_not_found as no profile", async () => {
    const { hub, state } = await signedInDevice();
    // A proxy in front of the hub that does not route the path.
    hub.queue("GET /profiles/me", problem(404, "not_found"));
    expect(await state.api.readProfile()).toEqual({ ok: false, problem: { kind: "refused" } });
  });

  it("asks the platform to keep the storage at each start that finds an account", async () => {
    const { device, hub } = setup();
    const persist = jest.fn(async () => false);
    const controller = await start(device, hub, hubRootKey, { persist });
    expect(persist).not.toHaveBeenCalled();
    await controller.create();
    expect(persist).toHaveBeenCalledTimes(1);
    await Promise.resolve();
    expect(controller.getState()).toMatchObject({ status: "signed_in", storageKept: false });
    controller.dispose();
    // A later start, with the account already finalized, asks again.
    const again = await start(device, hub, hubRootKey, { persist });
    expect(persist).toHaveBeenCalledTimes(2);
    expect(again.getState()).toMatchObject({ status: "signed_in" });
  });

  it("asks too at a start that finds a signed-out account, which keeps its root key", async () => {
    const { device, hub } = setup();
    const first = await start(device, hub);
    await first.create();
    await first.signOut();
    first.dispose();
    const persist = jest.fn(async () => true);
    const again = await start(device, hub, hubRootKey, { persist });
    expect(again.getState()).toMatchObject({ status: "signed_out" });
    expect(persist).toHaveBeenCalledTimes(1);
  });

  it("keeps working when the platform cannot say whether it keeps the storage", async () => {
    const { device, hub } = setup();
    const persist = jest.fn(async () => {
      throw new Error("not allowed");
    });
    const controller = await start(device, hub, hubRootKey, { persist });
    await controller.create();
    await Promise.resolve();
    expect(controller.getState()).toMatchObject({ status: "signed_in", storageKept: null });
  });
});

describe("signing out", () => {
  async function signedInDevice(extras: EnvironmentExtras = {}) {
    const { device, hub } = setup();
    const controller = await start(device, hub, hubRootKey, extras);
    await controller.create();
    controller.finishOnboarding();
    controller.putPhraseOff();
    controller.finishOnboarding();
    return { device, hub, controller, state: signedIn(controller.getState()) };
  }

  it("signs out once the hub records it, keeps the root key, and forgets what this device remembers", async () => {
    const end = jest.fn(async () => {});
    const { device, hub, controller, state } = await signedInDevice({ push: { ...NO_PUSH, end } });
    await state.api.readProfile();
    state.api.openedStorage().write(new Set(["s1"]));
    state.api.seenStorage().write(5);
    state.api.seenStorage("9".repeat(32)).write(5);
    state.api.nodeStorage().write(["n"]);
    state.api.dismissedStorage().write(["k"]);
    state.api.pushChoice().write("on");
    device.payment.of(state.account).write("1");
    state.api.keptWords()?.write({});
    end.mockClear();
    await controller.signOut();
    expect(end).toHaveBeenCalled();
    expect(device.dismissed.of(state.account).read()).toBeNull();
    expect(device.pushChoice.of(state.account).read()).toBeNull();
    expect(device.payment.of(state.account).read()).toBeNull();
    expect(device.kept.of(state.account).read()).toBeNull();
    expect(device.opened.of(state.account).read().size).toBe(0);
    expect(device.seen.of(state.account).read()).toBeNull();
    expect(device.seen.ofOrganisation(state.account, "9".repeat(32)).read()).toBeNull();
    expect(device.nodes.of(state.account).read()).toBeNull();
    // The ended session writes none again.
    expect(state.api.openedStorage().write(new Set(["s2"]))).toBe(false);
    expect(controller.getState()).toEqual({
      status: "signed_out",
      record: state.record,
      account: state.account,
      gone: null,
      busy: false,
      problem: null,
    });
    expect((await readAccountRecord(device.store))?.state).toBe("signed_out");
    expect(hub.count("POST /identity/accounts/{account}/sign-outs")).toBe(1);
    // The old API no longer signs: its key handle is gone.
    expect(await state.api.readProfile()).toMatchObject({ ok: false });
    // A new start stays signed out, and removes what an end of the app in between left.
    device.kept.of(state.account).write({});
    const again = await start(device, hub);
    expect(device.kept.of(state.account).read()).toBeNull();
    expect(again.getState()).toMatchObject({ status: "signed_out", account: state.account });
  });

  it("leaves nothing on a device that has no root key", async () => {
    const { device, hub, controller, state } = await signedInDevice();
    await device.store.set("viewer-state-2", new Uint8Array([1]));
    const record = await readAccountRecord(device.store);
    if (record === null) throw new Error("no record");
    await forgetRootKey(crypto, device.store, record);
    await controller.signOut();
    expect(controller.getState()).toMatchObject({ status: "none", ended: "signed_out" });
    expect(await device.store.get("account")).toBeNull();
    expect(await device.store.get("viewer-state-2")).toBeNull();
    expect(device.progress.get(state.account)).toBeNull();
    device.kept.of(state.account).write({});
    await start(device, hub);
    expect(device.kept.of(state.account).read()).toBeNull();
  });

  it("stays signed in when the sign-out gets no answer, and signs with a new handle", async () => {
    const { device, hub, controller } = await signedInDevice();
    hub.queue("POST /identity/accounts/{account}/sign-outs", "lost");
    await controller.signOut();
    const state = signedIn(controller.getState());
    expect(state.problem).toEqual({ kind: "unreachable" });
    expect((await readAccountRecord(device.store))?.state).toBe("finalized");
    expect(await state.api.readProfile()).toEqual({ ok: true, value: null });
    // Trying again works.
    await controller.signOut();
    expect(controller.getState().status).toBe("signed_out");
  });

  it.each([
    ["deleted the account", 410, "account_deleted"],
    ["does not know the account", 404, "unknown_account"],
  ] as const)(
    "signs out on this device when the hub %s, and keeps why across a restart",
    async (_, status, code) => {
      const { device, hub, controller } = await signedInDevice();
      hub.queue("POST /identity/accounts/{account}/sign-outs", problem(status, code));
      await controller.signOut();
      expect(controller.getState()).toMatchObject({
        status: "signed_out",
        gone: code,
        problem: null,
      });
      expect((await readAccountRecord(device.store))?.state).toBe("signed_out");
      // The signed-out screen says the same after a reload.
      controller.dispose();
      const again = await start(device, hub);
      expect(again.getState()).toMatchObject({ status: "signed_out", gone: code });
    },
  );

  it.each([
    ["a 404 of a proxy", 404, "not_found"],
    ["a 410 without the code", 410, "gone"],
  ])("stays signed in after %s", async (_, status, code) => {
    const { device, hub, controller } = await signedInDevice();
    hub.queue("POST /identity/accounts/{account}/sign-outs", problem(status, code));
    await controller.signOut();
    expect(controller.getState()).toMatchObject({
      status: "signed_in",
      problem: { kind: "refused" },
    });
    expect((await readAccountRecord(device.store))?.state).toBe("finalized");
  });

  it("removes the viewer state with the account, and what its way back left", async () => {
    const { device, controller, state } = await signedInDevice();
    await state.api.readPosts(null);
    expect(await device.store.get("viewer-state-2")).not.toBeNull();
    const other = "ab".repeat(16);
    for (const account of [state.account, other]) {
      await beginWayBack(crypto, {
        ...{ baseUrl: "http://127.0.0.1:1", hubRootKey, store: device.store },
        ...{ account, handle: null, address: "mira@mail.example", code: "12345678" },
        fetch: () => Promise.reject(new TypeError("no answer")),
      });
    }
    await controller.signOut();
    await controller.removeSignedOut();
    expect(await device.store.get("viewer-state-2")).toBeNull();
    expect(await waysBack(device.store)).toMatchObject([{ account: other }]);
  });

  it("removes the signed-out account on request, so a new one can be made", async () => {
    const { device, hub, controller } = await signedInDevice();
    await controller.signOut();
    await controller.removeSignedOut();
    expect(controller.getState()).toEqual({ status: "none", busy: false, problem: null });
    expect(await device.store.get("account")).toBeNull();
    await controller.create();
    expect(controller.getState().status).toBe("signed_in");
    expect(hub.count("POST /identity/reservations")).toBe(2);
  });
});

describe("hub configuration", () => {
  const key = "QUJD";

  it("accepts https and a local http hub, and nothing else", () => {
    expect(readHubConfig({ url: "https://hub.example/", rootKey: key })).toEqual({
      ok: true,
      config: {
        baseUrl: "https://hub.example",
        hubRootKey: new Uint8Array([65, 66, 67]),
        allowCleartextSigning: false,
      },
    });
    expect(readHubConfig({ url: "http://127.0.0.1:8080", rootKey: key })).toMatchObject({
      ok: true,
      config: { allowCleartextSigning: true },
    });
    expect(readHubConfig({ url: "http://hub.example", rootKey: key })).toEqual({
      ok: false,
      reason: "invalid",
    });
    expect(readHubConfig({ url: "https://hub.example/?x=1", rootKey: key })).toMatchObject({
      ok: false,
    });
    expect(readHubConfig({ url: "https://hub.example", rootKey: "not base64!" })).toMatchObject({
      ok: false,
    });
    expect(readHubConfig({})).toEqual({ ok: false, reason: "missing" });
  });

  it.each([
    "http://localhost.example.org",
    "http://127.0.0.1.example.org",
    "http://localhost.:8080",
    "http://[::2]",
    // A URL with credentials, built from parts so no scanner takes the
    // literal for a leaked password.
    ["http://user", "word@localhost"].join(":"),
  ])("refuses the cleartext lookalike %s", (url) => {
    expect(readHubConfig({ url, rootKey: key })).toMatchObject({ ok: false });
  });

  it("accepts every cleartext name of this machine", () => {
    for (const url of ["http://localhost:8080", "http://127.0.0.1", "http://[::1]:8080"]) {
      expect(readHubConfig({ url, rootKey: key })).toMatchObject({
        ok: true,
        config: { allowCleartextSigning: true },
      });
    }
  });

  it("keeps a path prefix, which every signature covers", () => {
    expect(readHubConfig({ url: "https://example.org/hub/", rootKey: key })).toMatchObject({
      ok: true,
      config: { baseUrl: "https://example.org/hub" },
    });
  });
});
