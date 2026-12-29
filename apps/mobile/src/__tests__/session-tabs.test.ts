// Two tabs of one browser: two controllers on one store. Each action must act
// on the record its tab showed, or on none, whatever the other tab did. The
// first tests run without a channel between the tabs, as if every message
// were lost; the last ones check that the channel brings each tab up to date.

import type { FetchFunction } from "@whitespace/api-client";
import { loadCrypto, readAccountRecord, type WhitespaceCrypto } from "@whitespace/crypto";
import { SessionController, type SessionState } from "../session/controller";
import { StoryArchive } from "../state/storyArchive";
import { type FakeHub, fakeHub } from "../testing/fakeHub";
import { flush } from "../testing/manualClock";
import {
  type EnvironmentExtras,
  environmentFor,
  memoryChannels,
  newDevice,
  startedController,
  stateMatching,
  type TestDevice,
} from "../testing/session";

let crypto: WhitespaceCrypto;
let hubRootKey: Uint8Array;

beforeAll(async () => {
  crypto = await loadCrypto();
  const root = crypto.generateRootKey();
  hubRootKey = root.verifyingKey;
  root.dispose();
});

const controllers: SessionController[] = [];

afterEach(() => {
  for (const controller of controllers.splice(0)) controller.dispose();
});

async function tab(
  device: TestDevice,
  hub: FakeHub,
  extras: EnvironmentExtras = {},
  fetch: FetchFunction = hub.fetch,
) {
  const controller = await startedController(environmentFor(device, { fetch, hubRootKey }, extras));
  controllers.push(controller);
  return controller;
}

function status(controller: SessionController): SessionState["status"] {
  return controller.getState().status;
}

function accountOf(controller: SessionController): string {
  const state = controller.getState();
  if (state.status !== "signed_in" && state.status !== "signed_out") {
    throw new Error(`expected an account, got ${state.status}`);
  }
  return state.account;
}

/**
 * A creation stopped before anything was sent: the store refused the write
 * of the attempt, so the record stays pending with no attempts.
 */
async function unsentCreation(device: TestDevice, hub: FakeHub, extras: EnvironmentExtras = {}) {
  let refuse = true;
  const store = device.store;
  const refusing: typeof store = {
    get: (name) => store.get(name),
    set: (name, value) => store.set(name, value),
    delete: (name) => store.delete(name),
    replace: async (name, expected, next) => {
      if (refuse && expected !== null) {
        refuse = false;
        const error = new Error("refused");
        error.name = "StorageError";
        throw error;
      }
      return store.replace(name, expected, next);
    },
  };
  const a = await tab(device, hub, { ...extras, store: refusing });
  await a.create();
  expect(a.getState()).toMatchObject({ status: "pending", attempts: 0 });
  return a;
}

/**
 * The hub's transport, with the creation requests held until the test lets
 * them through. `arrived` resolves once one is held, after the client core
 * wrote its attempt.
 */
function holdCreations(hub: FakeHub) {
  let release = () => {};
  const released = new Promise<void>((resolve) => {
    release = resolve;
  });
  let arrived = () => {};
  const held = new Promise<void>((resolve) => {
    arrived = resolve;
  });
  const fetch: FetchFunction = async (input, init) => {
    if (new URL(input).pathname === "/identity/accounts") {
      arrived();
      await released;
    }
    return hub.fetch(input, init);
  };
  return { fetch, held, release };
}

/** Tab `a` signs its account out, removes it and creates another one. */
async function replaceAccount(a: SessionController): Promise<string> {
  if (status(a) === "signed_in") await a.signOut();
  expect(status(a)).toBe("signed_out");
  await a.removeSignedOut();
  expect(status(a)).toBe("none");
  await a.create();
  return accountOf(a);
}

describe("two tabs that do not hear each other", () => {
  it("does not delete another account's root key from a stale signed-out screen", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    const a = await tab(device, hub);
    await a.create();
    await a.signOut();
    const x = accountOf(a);
    const b = await tab(device, hub);
    expect(b.getState()).toMatchObject({ status: "signed_out", account: x });

    // Tab A removes X and creates Y. Tab B still shows "You signed out" for X.
    await a.removeSignedOut();
    await a.create();
    const y = accountOf(a);
    expect(y).not.toBe(x);

    await b.removeSignedOut();
    // Y's record, with its root key, is still there, and B now shows it.
    expect(await readAccountRecord(device.store)).toMatchObject({ account: y, state: "finalized" });
    expect(b.getState()).toMatchObject({ status: "signed_in", account: y });
  });

  it("does not mark another account signed out with a stale session", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    const a = await tab(device, hub);
    await a.create();
    const x = accountOf(a);
    const b = await tab(device, hub);
    expect(b.getState()).toMatchObject({ status: "signed_in", account: x });

    const y = await replaceAccount(a);
    const signOuts = hub.count("POST /identity/accounts/{account}/sign-outs");

    // Tab B still holds X's session in memory and taps sign out.
    await b.signOut();
    // It sent nothing, and Y keeps its device key.
    expect(hub.count("POST /identity/accounts/{account}/sign-outs")).toBe(signOuts);
    expect(await readAccountRecord(device.store)).toMatchObject({ account: y, state: "finalized" });
    expect(b.getState()).toMatchObject({ status: "signed_in", account: y });
  });

  it("keeps the onboarding step of an account another tab made while a sign-out waited", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    // Tab A's sign-out of X waits for the hub's answer.
    let release = () => {};
    const released = new Promise<void>((resolve) => {
      release = resolve;
    });
    let arrived = () => {};
    const held = new Promise<void>((resolve) => {
      arrived = resolve;
    });
    const slow: FetchFunction = async (input, init) => {
      if (new URL(input).pathname.endsWith("/sign-outs")) {
        arrived();
        await released;
      }
      return hub.fetch(input, init);
    };
    const a = await tab(device, hub, {}, slow);
    await a.create();
    a.finishOnboarding();
    a.putPhraseOff();
    a.finishOnboarding();
    const x = accountOf(a);
    const b = await tab(device, hub);
    const aSignedOut = a.signOut();
    await held;

    // In tab B the person signs X out, removes it and creates Y, which
    // stands at the profile step.
    const y = await replaceAccount(b);
    expect(device.progress.get(y)).toBe("profile");

    // Then the hub's answer for X reaches tab A.
    release();
    await aSignedOut;
    expect(device.progress.get(y)).toBe("profile");
    expect(a.getState()).toMatchObject({ status: "signed_in", account: y, step: "profile" });
    expect(await readAccountRecord(device.store)).toMatchObject({ account: y, state: "finalized" });
    expect(x).not.toBe(y);
  });

  it("does not write an old account's viewer state into the new account's slot", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    const a = await tab(device, hub);
    await a.create();
    const xState = a.getState();
    if (xState.status !== "signed_in") throw new Error("expected signed_in");
    const b = await tab(device, hub);
    const y = await replaceAccount(b);
    const yState = b.getState();
    if (yState.status !== "signed_in") throw new Error("expected signed_in");
    expect(await yState.api.readPosts(null)).toMatchObject({ ok: true });
    const before = await device.store.get("viewer-state-2");
    expect(before).not.toBeNull();

    // Tab A still shows X and reads X's posts.
    expect(await xState.api.readPosts(null)).toMatchObject({ ok: false });
    expect(await device.store.get("viewer-state-2")).toEqual(before);
    // A found the record changed and reads it again.
    await stateMatching(a, (state) => state.status === "signed_in" && state.account === y);
  });

  it("keeps the viewer state of an account another tab made, when a stale tab creates", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    const a = await tab(device, hub);
    const b = await tab(device, hub);
    expect(status(a)).toBe("none");
    await b.create();
    const yState = b.getState();
    if (yState.status !== "signed_in") throw new Error("expected signed_in");
    await yState.api.readPosts(null);
    const before = await device.store.get("viewer-state-2");
    expect(before).not.toBeNull();

    // Tab A still shows the welcome screen, and the person taps Create.
    await a.create();
    expect(a.getState()).toMatchObject({ status: "signed_in", account: yState.account });
    expect(await device.store.get("viewer-state-2")).toEqual(before);
  });

  it("does not discard a creation the person did not see", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    // A's creation, B's resume at start and B's own creation all lose their answer.
    hub.queue("POST /identity/accounts", "lost", "lost", "lost");
    const a = await tab(device, hub);
    await a.create();
    const first = a.getState();
    expect(first.status).toBe("pending");

    // Tab B starts over and begins another creation, whose answer is lost too.
    const b = await tab(device, hub);
    expect(b.getState()).toMatchObject({ status: "pending" });
    await b.discardPending();
    await b.create();
    const second = await readAccountRecord(device.store);
    expect(second?.state).toBe("pending");
    expect(second?.id).not.toBe((first as { record: string }).record);

    // Tab A still shows the first creation and starts over.
    await a.discardPending();
    expect((await readAccountRecord(device.store))?.id).toBe(second?.id);
    expect(a.getState()).toMatchObject({ status: "pending", record: second?.id });
  });

  it("does not start over on a creation another tab is sending right now", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    // Tab A shows a creation with no attempts: "Nothing was sent yet".
    const a = await unsentCreation(device, hub);

    // Tab B opens. Its start resumes the creation: it writes attempt 1 and
    // sends, and the answer has not come back yet.
    const holding = holdCreations(hub);
    const b = new SessionController(environmentFor(device, { fetch: holding.fetch, hubRootKey }));
    controllers.push(b);
    const bStarted = b.start();
    await holding.held;
    expect(await readAccountRecord(device.store)).toMatchObject({ state: "pending", attempts: 1 });

    // In tab A the person confirms "Start over". The record is no longer
    // the version the screen described, so nothing is deleted, and A now
    // shows that a request may have reached the hub.
    await a.discardPending();
    expect(await readAccountRecord(device.store)).toMatchObject({ state: "pending", attempts: 1 });
    expect(a.getState()).toMatchObject({ status: "pending", attempts: 1 });

    // B's request creates the account, whose keys are still here.
    holding.release();
    await bStarted;
    expect(b.getState()).toMatchObject({ status: "signed_in" });
    expect(await readAccountRecord(device.store)).toMatchObject({ state: "finalized" });
  });

  it("finishes one creation once when both tabs resume it at the same time", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    hub.queue("POST /identity/accounts", "lost");
    const first = await tab(device, hub);
    await first.create();
    expect(status(first)).toBe("pending");
    first.dispose();

    // Two tabs open at once, and each resumes the stored creation at start.
    const [a, b] = await Promise.all([tab(device, hub), tab(device, hub)]);
    const record = await readAccountRecord(device.store);
    expect(record?.state).toBe("finalized");
    // A tab that lost the race with the other's write shows the creation as
    // it found it; its next read shows the account.
    for (const controller of [a, b]) {
      if (status(controller) !== "signed_in") await controller.resume();
      expect(controller.getState()).toMatchObject({
        status: "signed_in",
        account: record?.account,
        record: record?.id,
      });
    }
  });
});

describe("two tabs on one channel", () => {
  it("brings the other tab along through sign-out, removal and a new account", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    const channels = memoryChannels();
    const a = await tab(device, hub, { channel: channels.open() });
    await a.create();
    const x = accountOf(a);
    const b = await tab(device, hub, { channel: channels.open() });
    expect(b.getState()).toMatchObject({ status: "signed_in", account: x });

    await a.signOut();
    await stateMatching(b, (state) => state.status === "signed_out");
    await a.removeSignedOut();
    await stateMatching(b, (state) => state.status === "none");
    await a.create();
    const y = accountOf(a);
    const state = await stateMatching(b, (s) => s.status === "signed_in");
    expect(state).toMatchObject({ account: y });
  });

  it("erases the opened stories a tab wrote after another tab's sign-out, once it hears of it", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    const channels = memoryChannels();
    const a = await tab(device, hub, { channel: channels.open() });
    await a.create();
    const b = await tab(device, hub, { channel: channels.open() });
    const state = a.getState();
    if (state.status !== "signed_in") throw new Error(`expected a session, got ${state.status}`);

    await b.signOut();
    // The channel delivers on a later turn: this tab still takes a write.
    expect(state.api.openedStorage().write(new Set(["s1"]))).toBe(true);
    await stateMatching(a, (s) => s.status === "signed_out");
    expect(device.opened.of(state.account).read().size).toBe(0);
  });

  /** Something that one side gives and the other waits for. */
  function signal() {
    let give = () => {};
    const given = new Promise<void>((resolve) => {
      give = resolve;
    });
    return { give, given };
  }

  it("erases what the device held for organisations and the kept stories with the sign-out", async () => {
    const device = newDevice();
    const { store } = device;
    const erased = signal();
    const heard: typeof store = {
      get: (name) => store.get(name),
      set: (name, value) => store.set(name, value),
      delete: async (name) => {
        await store.delete(name);
        if (name === "organisation-keys") erased.give();
      },
      replace: (name, expected, next) => store.replace(name, expected, next),
    };
    const a = await tab({ ...device, store: heard }, fakeHub(crypto));
    await a.create();
    await store.set("organisation-keys", new Uint8Array([1]));
    const kept = device.archive;
    const archive = new StoryArchive(accountOf(a), kept);
    await archive.turn(true);
    await a.signOut();
    // The sign-out does not wait for it.
    await erased.given;
    expect(await store.get("organisation-keys")).toBeNull();
    await flush();
    expect(await kept.get("story-archive")).toBeNull();
  });

  it("writes no story of an ended session", async () => {
    const device = newDevice();
    const a = await tab(device, fakeHub(crypto));
    await a.create();
    const state = a.getState();
    if (state.status !== "signed_in") throw new Error(`expected a session, got ${state.status}`);
    const archive = new StoryArchive(state.account, state.api.archiveStore());
    expect(await archive.turn(true)).toMatchObject({ ok: true });
    await a.signOut();
    expect(await archive.turn(true)).toMatchObject({ ok: false });
    expect(await device.archive.get("story-archive")).toBeNull();
  });

  it("erases what a call for an organisation writes after the sign-out", async () => {
    const device = newDevice();
    const [asked, ended] = [signal(), signal()];
    const { store } = device;
    const slow: typeof store = {
      get: (name) => store.get(name),
      set: (name, value) => store.set(name, value),
      delete: (name) => store.delete(name),
      replace: async (name, expected, next) => {
        if (name === "organisation-keys") {
          asked.give();
          await ended.given;
        }
        return store.replace(name, expected, next);
      },
    };
    const a = await tab({ ...device, store: slow }, fakeHub(crypto));
    await a.create();
    const state = a.getState();
    if (state.status !== "signed_in") throw new Error(`expected a session, got ${state.status}`);
    const confirming = state.api.voice.confirm("a".repeat(32), "b".repeat(32), "1", "voice");
    await asked.given;
    await a.signOut();
    ended.give();
    expect(await confirming).toMatchObject({ ok: false });
    expect(await store.get("organisation-keys")).toBeNull();
  });

  it("leaves the conversations of a new account alone in a tab that hears late of the sign-out", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    const channels = memoryChannels();
    const a = await tab(device, hub, { channel: channels.open() });
    await a.create();
    // Another tab's message leads to two reads, and the state comes from the
    // second: that one gets its answer late.
    let release: (() => void) | undefined;
    let reads = 0;
    const { store } = device;
    const slow: typeof store = {
      get: async (name) => {
        const value = await store.get(name);
        if (reads > 0 && --reads === 0) {
          await new Promise<void>((resolve) => {
            release = resolve;
          });
        }
        return value;
      },
      set: (name, value) => store.set(name, value),
      delete: (name) => store.delete(name),
      replace: (name, expected, next) => store.replace(name, expected, next),
    };
    const b = await tab(device, hub, { channel: channels.open(), store: slow });
    const seen: string[] = [];
    b.subscribe(() => seen.push(status(b)));
    reads = 2;
    await a.signOut();
    while (release === undefined) await new Promise((resolve) => setImmediate(resolve));
    const y = await replaceAccount(a);
    const row = new Uint8Array([1]);
    await device.messages.write("y", null, new Map([["head", row]]));
    release();
    await stateMatching(b, (state) => state.status === "signed_in" && state.account === y);
    expect(seen).toContain("signed_out");
    expect(await device.messages.read("y", ["head"])).toEqual([row]);
  });

  it("tells the other tab as soon as a resume sent its creation", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    const channels = memoryChannels();
    const a = await unsentCreation(device, hub, { channel: channels.open() });

    const holding = holdCreations(hub);
    const b = new SessionController(
      environmentFor(device, { fetch: holding.fetch, hubRootKey }, { channel: channels.open() }),
    );
    controllers.push(b);
    const bStarted = b.start();
    // While B's request is still out, A already shows that it was sent.
    await holding.held;
    await stateMatching(a, (state) => state.status === "pending" && state.attempts === 1);

    holding.release();
    await bStarted;
    await stateMatching(a, (state) => state.status === "signed_in");
  });

  describe("a tap while the tab reads the record after a message", () => {
    /** A tab whose reads of the record wait while `hold` is set. */
    async function slowTab(
      device: TestDevice,
      hub: FakeHub,
      channel: EnvironmentExtras["channel"],
    ) {
      const gate = { hold: false, release: () => {}, arrived: () => {} };
      const store = device.store;
      const slowStore: typeof store = {
        get: async (name) => {
          if (gate.hold && name === "account") {
            gate.hold = false;
            await new Promise<void>((resolve) => {
              gate.release = resolve;
              gate.arrived();
            });
          }
          return store.get(name);
        },
        set: (name, value) => store.set(name, value),
        delete: (name) => store.delete(name),
        replace: (name, expected, next) => store.replace(name, expected, next),
      };
      const controller = await tab(device, hub, { ...(channel && { channel }), store: slowStore });
      /** Holds the next read and resolves once it started. */
      const holdNextRead = () =>
        new Promise<void>((resolve) => {
          gate.hold = true;
          gate.arrived = resolve;
        });
      return { controller, holdNextRead, release: () => gate.release() };
    }

    it("runs the tap once the read found the record unchanged", async () => {
      const device = newDevice();
      const hub = fakeHub(crypto);
      const channels = memoryChannels();
      const other = channels.open();
      const b = await slowTab(device, hub, channels.open());
      await b.controller.create();
      const signOuts = hub.count("POST /identity/accounts/{account}/sign-outs");

      // Another tab says it wrote the record; B starts to read it.
      const reading = b.holdNextRead();
      other.post();
      await reading;
      // The person taps sign out while B reads.
      const tapped = b.controller.signOut();
      b.release();
      await tapped;
      expect(hub.count("POST /identity/accounts/{account}/sign-outs")).toBe(signOuts + 1);
      expect(status(b.controller)).toBe("signed_out");
    });

    it("drops the tap if the read changed what the screen shows", async () => {
      const device = newDevice();
      const hub = fakeHub(crypto);
      const channels = memoryChannels();
      const aChannel = channels.open();
      const a = await tab(device, hub, { channel: aChannel });
      await a.create();
      const b = await slowTab(device, hub, channels.open());
      expect(status(b.controller)).toBe("signed_in");

      // Tab A signs the account out. B starts to read the record, and the
      // person taps sign out in B, on a screen that is about to change.
      const reading = b.holdNextRead();
      await a.signOut();
      await reading;
      const tapped = b.controller.signOut();
      b.release();
      await tapped;
      // B sent nothing: the account was already signed out, and B shows that.
      expect(hub.count("POST /identity/accounts/{account}/sign-outs")).toBe(1);
      expect(status(b.controller)).toBe("signed_out");
    });
  });

  it("keeps a tab's state and session when the record it shows did not change", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    const channels = memoryChannels();
    const a = await tab(device, hub, { channel: channels.open() });
    await a.create();
    // B reads through its own view of the store, so the test sees when B
    // has read the record after A's message.
    let reads = 0;
    let onRead = () => {};
    const store = device.store;
    const bStore: typeof store = {
      get: async (name) => {
        const value = await store.get(name);
        reads += 1;
        onRead();
        return value;
      },
      set: (name, value) => store.set(name, value),
      delete: (name) => store.delete(name),
      replace: (name, expected, next) => store.replace(name, expected, next),
    };
    const b = await tab(device, hub, { channel: channels.open(), store: bStore });
    const before = b.getState();
    const readsAtStart = reads;
    const heard = new Promise<void>((resolve) => {
      onRead = () => {
        if (reads > readsAtStart) resolve();
      };
    });
    // A's sign-out gets no answer, so A stays signed in, and still tells B.
    hub.queue("POST /identity/accounts/{account}/sign-outs", "lost");
    await a.signOut();
    expect(a.getState()).toMatchObject({ status: "signed_in", problem: { kind: "unreachable" } });
    await heard;
    await stateMatching(b, () => true);
    expect(b.getState()).toBe(before);
  });
});
