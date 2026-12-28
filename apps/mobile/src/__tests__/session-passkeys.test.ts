// An account that gets a passkey, and a sign-in with one: what each press
// leaves on this device and at the hub, also if it fails or the app ends in
// between. The hub in memory opens nothing, so the crypto package's own proof
// and sign-in are played here; packages/crypto/test/openers.hub.test.ts runs
// them against the real hub.

import * as core from "@whitespace/crypto";
import { type MemoryPasskeys, memoryPasskeys } from "@whitespace/crypto/test-passkeys";
import type { SessionController, SessionState } from "../session/controller";
import type { PasskeySetup } from "../session/passkeySetup";
import { type FakeHub, fakeHub, problem } from "../testing/fakeHub";
import { environmentFor, newDevice, startedController, type TestDevice } from "../testing/session";

let crypto: core.WhitespaceCrypto;
let hubRootKey: Uint8Array;

beforeAll(async () => {
  crypto = await core.loadCrypto();
  const root = crypto.generateRootKey();
  hubRootKey = root.verifyingKey;
  root.dispose();
});

type Proof = Awaited<ReturnType<typeof core.provePasskey>>;

/** One browser with its password manager, on a hub. `proof` answers in place of a passkey that opens the account. */
type Place = {
  readonly device: TestDevice;
  readonly hub: FakeHub;
  readonly passkeys: MemoryPasskeys;
  readonly sheets: jest.SpyInstance[];
  proof: Exclude<Proof, { ok: true }> | null;
};

const places: SessionController[] = [];
afterEach(() => {
  for (const controller of places.splice(0)) controller.dispose();
});

async function start(place: Place, extras: Partial<typeof core> = {}): Promise<SessionController> {
  const { device, hub, passkeys } = place;
  const provePasskey: typeof core.provePasskey = async (_, { store, passkey }) => {
    passkey.secret.fill(0);
    if (place.proof !== null) return place.proof;
    const record = await core.readAccountRecord(store);
    if (record === null) throw new Error("no record");
    const kept = await core.forgetRootKey(crypto, store, record);
    if (kept === null || kept === "removed") throw new Error("no record");
    return { ok: true, record: kept };
  };
  const loadCore = async () => ({ ...core, provePasskey, ...extras });
  const controller = await startedController(
    environmentFor(device, { fetch: hub.fetch, hubRootKey }, { passkeys, loadCore }),
  );
  places.push(controller);
  return controller;
}

function signedIn(controller: SessionController): Extract<SessionState, { status: "signed_in" }> {
  const state = controller.getState();
  if (state.status !== "signed_in") throw new Error(state.status);
  return state;
}

/** What the page of the passkey shows once it is open, or fails the test. */
async function opened(controller: SessionController) {
  const setup = controller.passkeySetup();
  if (setup === null) throw new Error("no passkeys here");
  const read = await setup.read();
  if (!read.ok) throw new Error(read.problem.kind);
  return { setup, at: read.value };
}

const newPlace = (): Place => {
  const passkeys = memoryPasskeys();
  const sheets = [jest.spyOn(passkeys, "create"), jest.spyOn(passkeys, "open")];
  const hub = fakeHub(crypto);
  jest.spyOn(hub, "fetch");
  return { device: newDevice(), hub, passkeys, sheets, proof: null };
};

/** An account with a handle, whose next step is the way back into it. */
async function named() {
  const place = newPlace();
  const controller = await start(place);
  await controller.create();
  const { api, account } = signedIn(controller);
  expect(await api.saveProfile({ handle: "quill", display_name: "Quill" })).toMatchObject({
    ok: true,
  });
  controller.finishOnboarding();
  expect(signedIn(controller).step).toBe("recovery");
  return { place, controller, account, ...(await opened(controller)) };
}

const list = ({ place, account }: { place: Place; account: string }) =>
  place.hub.openers.get(account);
const sheets = (place: Place) => place.sheets.map((sheet) => sheet.mock.calls.length);
/** The bodies of the lists that went to the hub. */
const sent = ({ hub }: Place) =>
  jest
    .mocked(hub.fetch)
    .mock.calls.filter(([url, { method }]) => method === "PUT" && url.endsWith("/identity/openers"))
    .map(([, { body }]) => body);
const holdsKey = async ({ device }: Place) =>
  (await core.readAccountRecord(device.store))?.rootKey === "held";

/** As the page does with what a press answers. */
async function press(
  controller: SessionController,
  setup: PasskeySetup,
  step: "save" | "use" | "send" | "check",
) {
  const next = await setup.press(step);
  if (next.step === "saved" || next.step === "kept") controller.passkeyDone(next.step);
  return next;
}

it("keeps the root key until the next start has seen the passkey open the account", async () => {
  const one = await named();
  const { place, controller, setup } = one;
  expect(one.at).toEqual({ step: "save", problem: null });
  expect(place.hub.count("PUT /identity/openers")).toBe(0);

  expect(await press(controller, setup, "save")).toEqual({ step: "saved", problem: null });
  expect(place.passkeys.create).toHaveBeenCalledWith(
    expect.objectContaining({ name: "quill", existing: [] }),
  );
  expect(sheets(place)).toEqual([1, 0]);
  expect(list(one)).toBeDefined();
  expect(signedIn(controller)).toMatchObject({ step: "done", phraseDue: true, passkeySaved: true });
  expect(await holdsKey(place)).toBe(true);

  const next = await start(place);
  expect(signedIn(next).step).toBe("recovery");
  const again = await opened(next);
  expect(again.at).toEqual({ step: "check", problem: null });
  expect(signedIn(next).passkeySaved).toBe(true);
  expect(await press(next, again.setup, "check")).toEqual({ step: "kept", problem: null });
  expect(signedIn(next)).toMatchObject({ step: "done", phraseDue: false });
  expect(signedIn(next).passkeySaved).toBeUndefined();
  expect(await holdsKey(place)).toBe(false);
  // Nothing asks any more, and nothing here can make another one.
  expect(next.passkeySetup()).toBeNull();
  expect(signedIn(await start(place)).step).toBe("done");
});

it("needs no check later where the provider gives the secret only as the passkey is used", async () => {
  const one = await named();
  one.place.passkeys.secretAtCreation = false;
  expect(await press(one.controller, one.setup, "save")).toEqual({ step: "kept", problem: null });
  expect(sheets(one.place)).toEqual([1, 1]);
  expect(list(one)).toBeDefined();
  expect(await holdsKey(one.place)).toBe(false);
});

it("goes on with the passkey it made when the second sheet was closed", async () => {
  const one = await named();
  const { passkeys } = one.place;
  passkeys.secretAtCreation = false;
  one.place.sheets[1]?.mockResolvedValueOnce({ ok: false, reason: "dismissed" });
  const closed = { step: "use", problem: { kind: "passkey", why: "dismissed" } };
  expect(await press(one.controller, one.setup, "save")).toEqual(closed);
  expect(list(one)).toBeUndefined();
  // The page can close and open again in between.
  expect((await opened(one.controller)).at).toEqual({ step: "use", problem: null });
  expect((await press(one.controller, one.setup, "use")).step).toBe("kept");
  expect(sheets(one.place)).toEqual([1, 2]);
});

it.each([
  ["closes the sheet", { refuses: "dismissed" }, "dismissed"],
  ["has a device without passkeys", { refuses: "unsupported" }, "unsupported"],
  ["has a password manager without the secret", { hasPrf: false }, "no_secret"],
] as const)("leaves the words open to somebody who %s", async (_, manager, why) => {
  const one = await named();
  Object.assign(one.place.passkeys, manager);
  expect(await press(one.controller, one.setup, "save")).toEqual({
    step: "save",
    problem: { kind: "passkey", why },
  });
  expect(list(one)).toBeUndefined();
  expect((await one.controller.readPhrase()).ok).toBe(true);
});

it("sends the same list again after a lost answer, without another touch", async () => {
  const one = await named();
  const { place, controller, setup } = one;
  place.hub.queue("PUT /identity/openers", "lost");
  const failed = await press(controller, setup, "save");
  expect(failed).toEqual({ step: "send", problem: { kind: "unreachable" } });
  expect(await holdsKey(place)).toBe(true);
  // A page that opens again stands at the same place.
  expect((await opened(controller)).at?.step).toBe("send");
  expect((await press(controller, setup, "send")).step).toBe("saved");
  const [first, second] = sent(place);
  expect(first).toBeInstanceOf(Uint8Array);
  expect(second).toEqual(first);
  expect(sheets(place)).toEqual([1, 0]);
});

it("makes the passkey again after a start that found none at the hub, over the one nobody knows", async () => {
  const one = await named();
  one.place.hub.queue("PUT /identity/openers", problem(503, "unavailable"));
  await press(one.controller, one.setup, "save");
  const next = await start(one.place);
  const { setup, at } = await opened(next);
  expect(at?.step).toBe("save");
  expect((await press(next, setup, "save")).step).toBe("saved");
  expect(one.place.passkeys.create).toHaveBeenLastCalledWith(
    expect.objectContaining({ existing: [] }),
  );
});

describe("a passkey that does not open the account", () => {
  const closed = { ok: false, step: "closed" } as const;

  /** An account whose passkey the hub knows, at the next start. */
  async function later() {
    const one = await named();
    await press(one.controller, one.setup, "save");
    one.place.proof = closed;
    const controller = await start(one.place);
    return { ...one, before: list(one), controller, ...(await opened(controller)) };
  }

  it("keeps the root key, and lets another one take its place alone", async () => {
    const one = await later();
    const { place, controller, setup } = one;
    expect(await press(controller, setup, "check")).toEqual({
      step: "check",
      problem: { kind: "passkey", why: "not_opening" },
    });
    expect(await holdsKey(place)).toBe(true);
    expect(signedIn(controller).passkeySaved).toBeUndefined();
    // The provider takes this one for its own, although the hub has the other on its list.
    expect((await press(controller, setup, "save")).step).toBe("saved");
    expect(place.passkeys.create).toHaveBeenLastCalledWith(
      expect.objectContaining({ existing: [] }),
    );
    const next = await start(place);
    const read = await core.readOpeners(crypto, settings(place));
    expect(read).toMatchObject({ ok: true, openers: [{ name: expect.any(String) }] });
    expect(list(one)).not.toBe(one.before);
    expect((await opened(next)).at?.step).toBe("check");
  });

  it("makes no second one while the first may still work", async () => {
    const { place, controller, setup } = await later();
    expect(await press(controller, setup, "save")).toEqual({
      step: "check",
      problem: { kind: "passkey", why: "already_there" },
    });
    expect(place.hub.count("PUT /identity/openers")).toBe(1);
  });

  it("keeps the root key too when what the hub answers does not hold", async () => {
    const { place, controller, setup } = await later();
    place.proof = { ok: false, step: "unverified", code: "broken_chain" };
    expect(await press(controller, setup, "check")).toEqual({
      step: "check",
      problem: { kind: "passkey", why: "not_fitting" },
    });
    expect(await holdsKey(place)).toBe(true);
  });

  // The hub took the list a moment ago, so its "there is none" is wrong, and
  // a new passkey would overwrite the one that works.
  it("offers none in its place in the session that stored it", async () => {
    const one = await named();
    const { place, controller, setup } = one;
    await press(controller, setup, "save");
    place.proof = closed;
    const refused = { kind: "passkey", why: "not_fitting" };
    expect(await press(controller, setup, "check")).toEqual({ step: "check", problem: refused });
    place.hub.openers.delete(one.account);
    expect(await setup.read()).toEqual({ ok: false, problem: refused });
    expect(sheets(place)[0]).toBe(1);
    expect(await holdsKey(place)).toBe(true);
  });
});

it("reads the list again when another device changed it first", async () => {
  const one = await named();
  const other = await start(one.place);
  const theirs = await opened(other);
  await press(other, theirs.setup, "save");
  one.place.hub.queue("PUT /identity/openers", problem(409, "broken_chain"));
  expect(await press(one.controller, one.setup, "save")).toEqual({ step: "check", problem: null });
});

function settings({ device, hub }: Place) {
  const { store } = device;
  return { baseUrl: "https://hub.example", hubRootKey, store, fetch: hub.fetch };
}

describe("signing in", () => {
  const none = (state: SessionState) => (state.status === "none" ? state : null);

  it.each([
    ["the person closes the sheet", null, "dismissed"],
    ["nobody has the account", { ok: false, step: "no_account" }, "no_account"],
    ["the passkey opens it no more", { ok: false, step: "closed" }, "closed"],
    [
      "the hub's answer does not hold",
      { ok: false, step: "unverified", code: "broken_chain" },
      "unverified",
    ],
  ] as const)("says why nobody is signed in when %s, and holds nothing", async (_, result, why) => {
    const place = newPlace();
    if (result === null) place.passkeys.refuses = "dismissed";
    else await place.passkeys.create({ account: new Uint8Array(16), name: "quill", existing: [] });
    const signInWithPasskey = jest.fn(async () => result ?? Promise.reject(new Error("not asked")));
    const controller = await start(place, { signInWithPasskey });
    const seen: SessionState[] = [];
    controller.subscribe(() => seen.push(controller.getState()));
    await controller.signInWithPasskey();
    expect(seen[0]).toMatchObject({ status: "none", busy: true });
    expect(none(controller.getState())).toEqual({
      status: "none",
      busy: false,
      problem: null,
      passkey: { problem: { kind: "passkey", why } },
    });
    expect(await place.device.store.get("account")).toBeNull();
    // The next try starts without the old answer.
    seen.length = 0;
    await controller.signInWithPasskey();
    expect(none(seen[0] ?? controller.getState())?.passkey).toEqual({ problem: null });
  });
});
