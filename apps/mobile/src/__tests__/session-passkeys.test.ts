// An account that gets a passkey, and a sign-in with one: what each press
// leaves on this device and at the hub, also if it fails or the app ends in
// between. The hub in memory opens nothing, so the crypto package's own proof
// and sign-in are played here; packages/crypto/test/openers.hub.test.ts runs
// them against the real hub.

import { waitFor } from "@testing-library/react-native";
import * as core from "@whitespace/crypto";
import { type MemoryPasskeys, memoryPasskeys } from "@whitespace/crypto/test-passkeys";
import type { PasskeyChange } from "../passkeys/passkeys";
import type { SessionController, SessionState } from "../session/controller";
import type { OneTab } from "../session/environment-types";
import type { PasskeySetup } from "../session/passkeySetup";
import { type FakeHub, fakeHub, problem } from "../testing/fakeHub";
import {
  type EnvironmentExtras,
  environmentFor,
  newDevice,
  startedController,
  type TestDevice,
} from "../testing/session";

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
  /** Its tabs, of which one at a time is at the passkey. */
  readonly oneTab: OneTab;
  proof: Exclude<Proof, { ok: true }> | null;
  /** How it saves and chooses files. */
  readonly files?: EnvironmentExtras;
};

const places: SessionController[] = [];
afterEach(() => {
  for (const controller of places.splice(0)) controller.dispose();
});

async function start(
  place: Place,
  extras: Partial<typeof core> = {},
  hasPasskeys = true,
): Promise<SessionController> {
  const { device, hub, oneTab, files } = place;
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
    environmentFor(
      device,
      { fetch: hub.fetch, hubRootKey },
      { ...files, ...(hasPasskeys && { passkeys: place.passkeys }), oneTab, loadCore },
    ),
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

/** As a browser's lock that nobody waits for. */
function oneTabOf(): OneTab {
  let isHeld = false;
  return async () => {
    if (isHeld) return null;
    isHeld = true;
    return () => {
      isHeld = false;
    };
  };
}

const newPlace = (): Place => {
  const passkeys = memoryPasskeys();
  const sheets = [jest.spyOn(passkeys, "create"), jest.spyOn(passkeys, "open")];
  const hub = fakeHub(crypto);
  jest.spyOn(hub, "fetch");
  return { device: newDevice(), hub, passkeys, sheets, oneTab: oneTabOf(), proof: null };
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

/** A step that nothing went wrong at yet. */
const fresh = (step: string) => ({ step, problem: null, another: false });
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
  if (next.step === "saved" || next.step === "kept") {
    controller.passkeyDone(next.step);
    setup.leave();
  }
  return next;
}

it("keeps the root key until the next start has seen the passkey open the account", async () => {
  const one = await named();
  const { place, controller, setup } = one;
  expect(one.at).toEqual(fresh("save"));
  expect(place.hub.count("PUT /identity/openers")).toBe(0);

  expect(await press(controller, setup, "save")).toEqual(fresh("saved"));
  expect(place.passkeys.create).toHaveBeenCalledWith(
    expect.objectContaining({ name: "quill", existing: [] }),
  );
  expect(sheets(place)).toEqual([1, 0]);
  expect(list(one)).toBeDefined();
  expect(signedIn(controller)).toMatchObject({
    ...{ step: "address", phraseDue: true, waySaved: "passkey" },
  });
  expect(await holdsKey(place)).toBe(true);
  // So no notice tells the person of the passkey that they made here.
  expect(signedIn(controller).api.knownPasskeys().read()).toMatchObject([
    { id: expect.stringMatching(/^[0-9a-f]{64}$/) },
  ]);

  // The question for an email address, which the person answers.
  controller.finishOnboarding();
  const next = await start(place);
  expect(signedIn(next).step).toBe("recovery");
  const again = await opened(next);
  expect(again.at).toEqual(fresh("check"));
  expect(signedIn(next).waySaved).toBe("passkey");
  expect(await press(next, again.setup, "check")).toEqual(fresh("kept"));
  expect(signedIn(next)).toMatchObject({ step: "done", phraseDue: false });
  expect(signedIn(next).waySaved).toBeUndefined();
  expect(await holdsKey(place)).toBe(false);
  // Nothing asks any more, and nothing here can make another one.
  expect(next.passkeySetup()).toBeNull();
  expect(signedIn(await start(place)).step).toBe("done");
});

it("needs no check later where the provider gives the secret only as the passkey is used", async () => {
  const one = await named();
  one.place.passkeys.secretAtCreation = false;
  expect(await press(one.controller, one.setup, "save")).toEqual(fresh("kept"));
  expect(sheets(one.place)).toEqual([1, 1]);
  expect(list(one)).toBeDefined();
  expect(await holdsKey(one.place)).toBe(false);
});

it("goes on with the passkey it made when the second sheet was closed", async () => {
  const one = await named();
  const { passkeys } = one.place;
  passkeys.secretAtCreation = false;
  one.place.sheets[1]?.mockResolvedValueOnce({ ok: false, reason: "dismissed" });
  const closed = {
    ...fresh("use"),
    ...{ problem: { kind: "passkey", why: "dismissed" }, another: true },
  };
  expect(await press(one.controller, one.setup, "save")).toEqual(closed);
  expect(list(one)).toBeUndefined();
  // The page can close and open again in between.
  expect((await opened(one.controller)).at).toEqual(fresh("use"));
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
    ...fresh("save"),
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
  expect(failed).toEqual({ ...fresh("send"), problem: { kind: "unreachable" } });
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
  one.setup.leave();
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
      ...fresh("check"),
      problem: { kind: "passkey", why: "not_opening" },
      another: true,
    });
    expect(await holdsKey(place)).toBe(true);
    expect(signedIn(controller).waySaved).toBeUndefined();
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

  it("still says that the hub knows a passkey when no other could be made for it", async () => {
    const { place, controller, setup } = await later();
    await press(controller, setup, "check");
    const failed = (step: string, why: string) => ({
      ...fresh(step),
      ...{ problem: { kind: "passkey", why }, another: true },
    });
    place.passkeys.refuses = "dismissed";
    expect(await press(controller, setup, "save")).toEqual(failed("check", "dismissed"));
    // One that was made and not used yet waits for its use, also after a third that was not made.
    place.passkeys.refuses = null;
    place.passkeys.secretAtCreation = false;
    place.sheets[1]?.mockResolvedValueOnce({ ok: false, reason: "dismissed" });
    expect(await press(controller, setup, "save")).toEqual(failed("use", "dismissed"));
    place.passkeys.refuses = "dismissed";
    expect(await press(controller, setup, "save")).toEqual(failed("use", "dismissed"));
    // One without a secret is none, so the page asks for the one at the hub again.
    place.sheets[1]?.mockResolvedValueOnce({ ok: false, reason: "no_secret" });
    expect(await press(controller, setup, "use")).toEqual(failed("check", "no_secret"));
  });

  it("asks for the one that another device put in its place, once the old one was not found", async () => {
    const one = await later();
    const { place, controller, setup } = one;
    const options = settings(place);
    const id = new Uint8Array(20).fill(7);
    place.sheets[1]?.mockImplementationOnce(async () => {
      const read = await core.readOpeners(crypto, options);
      if (!read.ok) throw new Error(read.step);
      const secret = new Uint8Array(32).fill(1);
      const signed = await core.signPasskey(crypto, {
        ...options,
        passkey: { id, account: core.fromHex(one.account), secret },
        name: "phone",
        before: read.list,
        replaces: read.openers.map((opener) => core.toHex(opener.id)),
      });
      if (!signed.ok) throw new Error(signed.step);
      expect(await core.sendOpeners(crypto, { ...options, list: signed.list })).toMatchObject({
        ok: true,
      });
      return { ok: false, reason: "dismissed" };
    });
    expect(await press(controller, setup, "check")).toEqual(fresh("check"));
    place.proof = null;
    place.sheets[1]?.mockResolvedValueOnce({ ok: false, reason: "dismissed" });
    await press(controller, setup, "check");
    expect(place.passkeys.open).toHaveBeenLastCalledWith([id]);
  });

  it("makes no second one while the first may still work", async () => {
    const { place, controller, setup } = await later();
    expect(await press(controller, setup, "save")).toEqual({
      ...fresh("check"),
      problem: { kind: "passkey", why: "already_there" },
    });
    expect(place.hub.count("PUT /identity/openers")).toBe(1);
    // Nor does it offer one while another tab is at the first.
    setup.leave();
    await place.oneTab();
    expect(await press(controller, setup, "check")).toEqual({
      ...fresh("check"),
      problem: { kind: "passkey", why: "other_tab" },
    });
  });

  it("keeps the root key too when what the hub answers does not hold", async () => {
    const { place, controller, setup } = await later();
    place.proof = { ok: false, step: "unverified", code: "broken_chain" };
    expect(await press(controller, setup, "check")).toEqual({
      ...fresh("check"),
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
    expect(await press(controller, setup, "check")).toEqual({
      ...fresh("check"),
      problem: refused,
    });
    place.hub.openers.delete(one.account);
    expect(await setup.read()).toEqual({ ok: false, problem: refused });
    expect(place.passkeys.open).toHaveBeenLastCalledWith([expect.any(Uint8Array)]);
    expect(sheets(place)[0]).toBe(1);
    expect(await holdsKey(place)).toBe(true);
  });
});

describe("a check that fails for a moment, right after the hub took the passkey", () => {
  /** The provider gives the secret as the passkey is used, so the check comes in the same press. */
  async function unproven(one: Awaited<ReturnType<typeof named>>) {
    const { place, controller, setup } = one;
    place.passkeys.secretAtCreation = false;
    place.proof = { ok: false, step: "unverified", code: "broken_chain" };
    expect(await press(controller, setup, "save")).toMatchObject({ step: "check", another: false });
    expect(await holdsKey(place)).toBe(true);
    const made = await core.readOpeners(crypto, settings(place));
    if (!made.ok) throw new Error(made.step);
    return made.openers.map(({ credentialId }) => credentialId);
  }

  it("asks for that passkey again, and never makes another over it", async () => {
    const one = await named();
    const { place, controller, setup } = one;
    const ids = await unproven(one);
    expect(ids).toHaveLength(1);
    place.passkeys.refuses = "dismissed";
    expect(await press(controller, setup, "check")).toEqual({
      ...fresh("check"),
      problem: { kind: "passkey", why: "dismissed" },
    });
    expect(place.passkeys.open).toHaveBeenLastCalledWith(ids);
    place.passkeys.refuses = null;
    expect((await press(controller, setup, "save")).step).toBe("check");
    expect(place.passkeys.create).toHaveBeenCalledTimes(1);
    place.proof = null;
    expect((await press(controller, setup, "check")).step).toBe("kept");
  });

  it("asks for the new one also where it took the place of one that did not open", async () => {
    const one = await named();
    await press(one.controller, one.setup, "save");
    one.place.proof = { ok: false, step: "closed" };
    const controller = await start(one.place);
    const again = { ...one, controller, ...(await opened(controller)) };
    await press(controller, again.setup, "check");
    const ids = await unproven(again);
    expect(ids).toHaveLength(1);
    one.place.proof = null;
    expect((await press(controller, again.setup, "check")).step).toBe("kept");
    expect(one.place.passkeys.open).toHaveBeenLastCalledWith(ids);
  });
});

describe("two tabs that both offer a passkey", () => {
  const away = { kind: "passkey", why: "other_tab" };

  /** The page of the first is open, and the second one is at the same step. */
  async function twoTabs() {
    const one = await named();
    const other = await start(one.place);
    const second = other.passkeySetup();
    if (second === null) throw new Error("no passkeys here");
    return { ...one, other, second };
  }

  it("are at it one after the other: the second finds the passkey that the first one made", async () => {
    const { place, controller, setup, other, second } = await twoTabs();
    expect(await second.read()).toEqual({ ok: false, problem: away });
    expect(await press(other, second, "save")).toEqual({ ...fresh("save"), problem: away });
    expect((await press(controller, setup, "save")).step).toBe("saved");
    expect((await opened(other)).at).toEqual(fresh("check"));
    expect(place.passkeys.create).toHaveBeenCalledTimes(1);
  });

  it("wait for a press that still runs on a page that closed, which may forget the root key", async () => {
    const { place, controller, setup, other, second } = await twoTabs();
    place.passkeys.secretAtCreation = false;
    let during: unknown;
    const { open } = place.passkeys;
    place.sheets[1]?.mockImplementationOnce(async (ids) => {
      setup.leave();
      during = await second.read();
      return open.call(place.passkeys, ids);
    });
    expect((await press(controller, setup, "save")).step).toBe("kept");
    expect(during).toEqual({ ok: false, problem: away });
    // With the root key gone from this browser, there is nothing left to set up.
    expect((await press(other, second, "save")).step).toBe("kept");
    expect(place.passkeys.create).toHaveBeenCalledTimes(1);
    expect(signedIn(other).phraseDue).toBe(false);
  });

  it("end at the passkey that is left when the second made one over the first before the hub had either", async () => {
    const { place, controller, setup, other, second } = await twoTabs();
    place.passkeys.secretAtCreation = false;
    place.sheets[1]?.mockResolvedValueOnce({ ok: false, reason: "dismissed" });
    expect((await press(controller, setup, "save")).step).toBe("use");
    setup.leave();
    expect((await opened(other)).at).toEqual(fresh("save"));
    place.proof = { ok: false, step: "closed" };
    expect((await press(other, second, "save")).step).toBe("check");
    second.leave();
    expect((await opened(controller)).at).toEqual(fresh("use"));
    expect(await press(controller, setup, "use")).toEqual(fresh("check"));
    expect((await opened(controller)).at).toEqual(fresh("check"));
    place.proof = null;
    expect((await press(controller, setup, "check")).step).toBe("kept");
  });

  it("make none over the passkey of the other in a setup that went on from an earlier step", async () => {
    const { place, controller, setup, other, second } = await twoTabs();
    place.passkeys.secretAtCreation = false;
    place.sheets[1]?.mockResolvedValueOnce({ ok: false, reason: "dismissed" });
    expect((await press(controller, setup, "save")).step).toBe("use");
    setup.leave();
    await opened(other);
    expect((await press(other, second, "save")).step).toBe("kept");
    expect((await opened(controller)).at).toEqual(fresh("use"));
    expect((await press(controller, setup, "save")).step).toBe("kept");
    expect(place.passkeys.create).toHaveBeenCalledTimes(2);
  });
});

it("opens the sheet before it asks the hub anything, also after a sheet that did not open", async () => {
  const one = await named();
  const { passkeys, hub } = one.place;
  passkeys.refuses = "dismissed";
  const before = jest.mocked(hub.fetch).mock.calls.length;
  await press(one.controller, one.setup, "save");
  await press(one.controller, one.setup, "save");
  expect(passkeys.create).toHaveBeenCalledTimes(2);
  expect(hub.fetch).toHaveBeenCalledTimes(before);
});

it("makes another in place of a passkey that is gone before the hub heard of it", async () => {
  const one = await named();
  const { passkeys } = one.place;
  passkeys.secretAtCreation = false;
  one.place.sheets[1]?.mockResolvedValueOnce({ ok: false, reason: "dismissed" });
  await press(one.controller, one.setup, "save");
  passkeys.loseAll();
  expect(await press(one.controller, one.setup, "use")).toMatchObject({
    step: "use",
    another: true,
  });
  expect((await press(one.controller, one.setup, "save")).step).toBe("kept");
});

describe("an act that needs the key to the account", () => {
  /** A device that has no root key any more, with the passkey of its account. */
  async function without(
    openRootKeyFrom: typeof core.openRootKeyFrom,
    files: EnvironmentExtras = {},
  ) {
    const one = await named();
    const root = await core.loadRootKey(crypto, one.place.device.store);
    await press(one.controller, one.setup, "save");
    const controller = await start({ ...one.place, files }, { openRootKeyFrom });
    await press(controller, (await opened(controller)).setup, "check");
    const { api } = signedIn(controller);
    const listed = await api.passkeys.read();
    if (!listed.ok) throw new Error(listed.problem.kind);
    const { passkeys } = listed.value;
    expect(passkeys).toMatchObject([{ id: expect.stringMatching(/^[0-9a-f]{64}$/) }]);
    const used = await api.passkeys.use(passkeys);
    if (!used.ok) throw new Error(used.problem.kind);
    expect(one.place.passkeys.open).toHaveBeenLastCalledWith([passkeys[0]?.credentialId]);
    return { ...one, controller, api, passkey: used.value, phrase: root?.phrase() ?? "" };
  }

  it.each([
    [{ ok: false, step: "closed" }, "closed"],
    [{ ok: false, step: "other_account" }, "other_account"],
    [{ ok: false, step: "unverified", code: "broken_chain" }, "not_done"],
  ] as const)("does nothing after %j, and wipes what opened it", async (answer, why) => {
    const { controller, api, passkey, place } = await without(async () => answer);
    const problem = { kind: "passkey", why };
    const secrets = [passkey, passkey, passkey].map(({ secret }) => secret.slice());
    const [blocks, adds, deletes] = secrets.map((secret) => ({ ...passkey, secret }));
    if (!blocks || !adds || !deletes) throw new Error("no passkey");
    expect(await api.blockDevice("a".repeat(64), blocks)).toEqual({ ok: false, problem });
    const change = { before: null, add: adds };
    expect(await api.passkeys.sign("", change)).toEqual({ ok: false, problem });
    await controller.deleteAccount(deletes);
    expect(secrets).toEqual(Array(3).fill(new Uint8Array(32)));
    expect(signedIn(controller)).toMatchObject({ busy: null, problem });
    expect(place.hub.count("POST /identity/accounts/{account}/deletion")).toBe(0);
  });

  it("puts another passkey on the list with the first one, and takes it off again", async () => {
    let words = "";
    let opener: string | null = null;
    const { api, place, phrase } = await without(async () => {
      const root = crypto.readPhrase(words);
      if (!root.ok) throw new Error("no key");
      return { ok: true, rootKey: root.rootKey, opener };
    });
    words = phrase;
    const list = async () => {
      const read = await api.passkeys.read();
      if (!read.ok) throw new Error(read.problem.kind);
      return read.value;
    };
    const change = async (what: Omit<PasskeyChange, "before">, before: string | null) => {
      const signed = await api.passkeys.sign("", { ...what, before });
      return signed.ok ? api.passkeys.send(signed.value) : signed;
    };
    const [first] = (await list()).passkeys;
    const another = memoryPasskeys();
    const account = new Uint8Array(16);
    const made = await another.create({ account, name: "quill", existing: [] });
    if (!made.ok || made.secret === null) throw new Error("no passkey");
    const { id, secret } = made;
    const seen = (await list()).list;
    expect(await change({ add: { id, secret } }, seen)).toEqual({ ok: true, value: null });
    const { passkeys, list: next } = await list();
    expect(passkeys.map(({ credentialId }) => credentialId)).toContainEqual(id);
    // Whoever looked at the older list has to look again.
    place.hub.queue("PUT /identity/openers", problem(409, "broken_chain"));
    expect(await change({ remove: first?.id ?? "" }, seen)).toEqual({
      ok: false,
      problem: { kind: "passkey", why: "list_changed" },
    });
    // The one that opened the key for the act stays, whatever a page asks for.
    opener = first?.id ?? null;
    expect(await change({ remove: first?.id ?? "" }, next)).toEqual({
      ok: false,
      problem: { kind: "passkey", why: "opener_ends" },
    });
    opener = passkeys.find(({ id }) => id !== first?.id)?.id ?? null;
    expect(await change({ remove: first?.id ?? "" }, next)).toEqual({ ok: true, value: null });
    expect((await list()).passkeys).toHaveLength(1);
  });

  it("makes a key file, puts what the person saved on the list, and says of it what fails", async () => {
    const root = { words: "", opens: true };
    const { stick, files } = stickOf();
    const { api, phrase } = await without(async () => {
      const read = crypto.readPhrase(root.words);
      if (!root.opens || !read.ok) return { ok: false, step: "closed" };
      return { ok: true, rootKey: read.rootKey, opener: null };
    }, files);
    root.words = phrase;
    const { keyFile } = api.passkeys;
    if (keyFile === undefined) throw new Error("no key files here");
    const saved = await keyFile.save("Keep it.");
    expect(new TextDecoder().decode(stick.file ?? undefined).startsWith("Keep it.\n\n")).toBe(true);
    // The person has it, and nothing else does.
    expect(stick.handed.every((byte) => byte === 0)).toBe(true);
    const chosen = await keyFile.open();
    if (!saved.ok || saved.value === null || !chosen.ok) throw new Error("no file");
    expect(chosen.value).toMatchObject(saved.value);

    const before = await api.passkeys.read();
    const list = before.ok ? before.value.list : null;
    const signed = await api.passkeys.sign("", { add: chosen.value, before: list });
    if (!signed.ok) throw new Error(signed.problem.kind);
    expect(chosen.value.secret).toEqual(new Uint8Array(32));
    expect(await api.passkeys.send(signed.value)).toEqual({ ok: true, value: null });
    const after = await api.passkeys.read();
    expect(
      after.ok && after.value.passkeys.find(({ id }) => id === saved.value?.opener),
    ).toMatchObject({ credentialId: null, name: saved.value.name });

    root.opens = false;
    const used = await keyFile.open();
    if (!used.ok) throw new Error(used.problem.kind);
    expect(await api.blockDevice("a".repeat(64), used.value)).toEqual({
      ok: false,
      problem: { kind: "key_file", why: "closed" },
    });
    expect(used.value.secret).toEqual(new Uint8Array(32));
    stick.file = new TextEncoder().encode("Another file.");
    expect(await keyFile.open()).toEqual({
      ok: false,
      problem: { kind: "key_file", why: "no_key" },
    });
  });

  it("deletes the account with the passkey", async () => {
    const root = { key: null as core.RootKey | null };
    const { controller, passkey } = await without(async () => {
      if (root.key === null) throw new Error("no key");
      return { ok: true, rootKey: root.key, opener: null };
    });
    root.key = crypto.generateRootKey();
    await controller.deleteAccount(passkey);
    expect(controller.getState()).toMatchObject({ status: "none", ended: "deletion_accepted" });
  });
});

it("reads the list again when another device changed it during the sheet", async () => {
  const one = await named();
  one.place.hub.queue("PUT /identity/openers", problem(409, "broken_chain"));
  expect(await press(one.controller, one.setup, "save")).toEqual(fresh("save"));
});

it("wipes the secret also when the device fails under it", async () => {
  const one = await named();
  const secrets: Uint8Array[] = [];
  one.place.passkeys.secretAtCreation = false;
  one.setup.leave();
  const controller = await start(one.place, {
    sendOpeners: () => Promise.reject(new Error("the store is gone")),
    signPasskey: (loaded, options) => {
      secrets.push(options.passkey.secret);
      return core.signPasskey(loaded, options);
    },
  });
  const { open } = one.place.passkeys;
  one.place.sheets[1]?.mockImplementationOnce(async (ids) => {
    const used = await open.call(one.place.passkeys, ids);
    if (used.ok) secrets.push(used.secret);
    return used;
  });
  const { setup } = await opened(controller);
  await expect(press(controller, setup, "save")).rejects.toThrow("the store is gone");
  expect(secrets).toEqual([new Uint8Array(32), new Uint8Array(32)]);
});

/** What the person saves and chooses again. `handed` is what the app gave for it. */
function stickOf() {
  const stick: { file: Uint8Array | null; handed: Uint8Array } = {
    file: null,
    handed: new Uint8Array([1]),
  };
  const files: EnvironmentExtras = {
    saveFile: async ({ bytes }) => {
      stick.handed = bytes;
      stick.file = bytes.slice();
    },
    pickSmallFile: async () => stick.file?.slice() ?? null,
  };
  return { stick, files };
}

/** An account past its sign-up that put its way back off, with a stick for a key file. */
async function settled(hasPasskeys = false) {
  const { stick, files } = stickOf();
  const place: Place = { ...newPlace(), files };
  const begin = (extras: Partial<typeof core> = {}) => start(place, extras, hasPasskeys);
  const controller = await begin();
  await controller.create();
  const { api } = signedIn(controller);
  // Nothing of the sign-up knows of a key file: without passkeys it shows the words, as ever.
  if (!hasPasskeys) expect(controller.passkeySetup()).toBeNull();
  await api.saveProfile({ handle: "quill", display_name: "Quill" });
  controller.finishOnboarding();
  if (!hasPasskeys) expect(controller.passkeySetup()).toBeNull();
  controller.putPhraseOff();
  controller.finishOnboarding();
  expect(signedIn(controller).step).toBe("done");
  const { keyFile } = api.passkeys;
  const choose = async () => {
    const chosen = await keyFile?.open();
    if (!chosen?.ok) throw new Error("no file");
    return chosen.value;
  };
  /** What the settings do up to the hub's answer to the list. */
  const list = async () => {
    expect(await keyFile?.save("Whoever has this file has the account.")).toMatchObject({
      ok: true,
    });
    const add = await choose();
    const signed = await api.passkeys.sign(null, { before: null, add });
    if (!signed.ok) throw new Error(signed.problem.kind);
    return api.passkeys.send(signed.value);
  };
  return { place, stick, begin, controller, api, choose, list };
}

describe("a key file as the first way in", () => {
  it("takes the key off this device once the file opened its copy, and not before", async () => {
    const { place, controller, api, choose, list } = await settled();
    expect(await list()).toEqual({ ok: true, value: null });
    expect(await holdsKey(place)).toBe(true);
    await api.passkeys.read();
    expect(signedIn(controller)).toMatchObject({ phraseDue: true, waySaved: "keyFile" });

    place.proof = { ok: false, step: "closed" };
    expect(await api.passkeys.prove(await choose())).toEqual({
      ok: false,
      problem: { kind: "key_file", why: "closed" },
    });
    expect(await holdsKey(place)).toBe(true);
    expect(signedIn(controller).phraseDue).toBe(true);

    place.proof = null;
    expect(await api.passkeys.prove(await choose())).toEqual({ ok: true, value: null });
    expect(await holdsKey(place)).toBe(false);
    expect(signedIn(controller).phraseDue).toBe(false);
    expect(signedIn(controller).waySaved).toBeUndefined();
  });

  it.each([
    ["without passkeys", false],
    ["with passkeys", true],
  ])("is asked for at the next start if it opened nothing yet, %s", async (_, hasPasskeys) => {
    const { place, stick, begin, list } = await settled(hasPasskeys);
    await list();
    const next = await begin();
    expect(signedIn(next).step).toBe("recovery");
    const { setup, at } = await opened(next);
    expect(at).toEqual(fresh("file"));
    const choose = async () => {
      const chosen = await next.keyFile()?.open();
      if (chosen === undefined) throw new Error("no files here");
      return chosen;
    };

    // A closed dialog, another file and one that opens nothing leave the key
    // here. Whoever has passkeys can take one instead.
    const { file } = stick;
    stick.file = null;
    const failed = (why: string) => ({
      ...{ step: "file", problem: { kind: "key_file", why }, another: hasPasskeys },
    });
    expect(await setup.file(await choose())).toEqual(failed("dismissed"));
    stick.file = new TextEncoder().encode("Another file.");
    expect(await setup.file(await choose())).toEqual(failed("no_key"));
    stick.file = file;
    place.proof = { ok: false, step: "closed" };
    expect(await setup.file(await choose())).toEqual(failed("closed"));
    expect(await holdsKey(place)).toBe(true);
    // No sheet asked for a passkey that is not there.
    expect(sheets(place)).toEqual([0, 0]);

    place.proof = null;
    expect(await setup.file(await choose())).toEqual(fresh("kept"));
    expect(await holdsKey(place)).toBe(false);
  });

  it("gives way to a passkey where the file is lost, and then the passkey is asked for", async () => {
    const { place, begin, list } = await settled(true);
    await list();
    const next = await begin();
    const { setup } = await opened(next);
    expect((await press(next, setup, "save")).step).toBe("saved");
    const read = await core.readOpeners(crypto, settings(place));
    expect(read.ok && read.openers).toHaveLength(2);
    expect((await opened(await begin())).at).toEqual(fresh("check"));
  });

  it("leaves the words where the list cannot be read and there are no passkeys", async () => {
    const { place, begin, list } = await settled();
    await list();
    const next = await begin();
    place.hub.queue("GET /identity/openers", "lost");
    expect(await next.passkeySetup()?.read()).toEqual({ ok: true, value: null });
    expect((await opened(next)).at).toEqual(fresh("file"));
  });

  it("is done where another tab saw it open the account", async () => {
    const { place, begin, controller, api, choose, list } = await settled();
    await list();
    const other = await begin();
    expect(await api.passkeys.prove(await choose())).toMatchObject({ ok: true });
    place.proof = { ok: false, step: "no_root_key" };
    expect(await signedIn(other).api.passkeys.prove(await choose())).toMatchObject({ ok: true });
    expect(signedIn(other).phraseDue).toBe(false);
    // The tab that was first has no key any more to sign another list with.
    const signed = await api.passkeys.sign(null, { before: null, add: await choose() });
    expect(signed.ok).toBe(false);
    expect(signedIn(controller).phraseDue).toBe(false);
  });

  it.each([
    ["without passkeys", false, null, "keyFile"],
    ["with passkeys", true, "passkey", "passkey"],
  ] as const)(
    "says only of what this device can check that it is saved, %s",
    async (_, has, alone, both) => {
      const { begin } = await settled(has);
      const rest = { name: "one", madeOn: 0, opened: false, takenOn: null, takenBy: null };
      const passkey = { ...rest, id: new Uint8Array([1]), credentialId: new Uint8Array([1]) };
      const file = { ...rest, id: new Uint8Array([2]), credentialId: null };
      let openers: core.OwnOpener[] = [];
      const controller = await begin({
        readOpeners: async (...on) => {
          const read = await core.readOpeners(...on);
          return read.ok ? { ...read, openers } : read;
        },
      });
      const said = () => signedIn(controller).waySaved ?? null;
      const { api } = signedIn(controller);
      for (const [listed, way] of [
        [[passkey], alone],
        [[passkey, file], both],
        [[file], "keyFile"],
        // Somebody took the file off, so the reminder has to come back.
        [[], null],
      ] as const) {
        openers = [...listed];
        await api.passkeys.read();
        expect(said()).toBe(way);
        await controller.passkeySetup()?.read();
        expect(said()).toBe(way);
        controller.passkeySetup()?.leave();
      }
    },
  );

  it("adds nothing with the key of this device once the list moved on, and never removes with it", async () => {
    const { place, begin, choose, list } = await settled();
    await list();
    const sign = async (controller: SessionController, before: string | null, remove?: string) => {
      const { passkeys } = signedIn(controller).api;
      await passkeys.keyFile?.save("Another one.");
      const change = remove === undefined ? { add: await choose() } : { remove };
      return passkeys.sign(null, { before, ...change });
    };
    const moved = { ok: false, problem: { kind: "passkey", why: "list_changed" } };
    const read = await core.readOpeners(crypto, settings(place));
    if (!read.ok) throw new Error(read.step);
    const [id] = read.openers.map((one) => core.toHex(one.id));
    const controller = await begin();
    expect(await sign(controller, null)).toEqual(moved);
    expect(await sign(controller, read.list)).toMatchObject({ ok: true });
    expect(await sign(controller, read.list, id)).toMatchObject({ ok: false });
    // The hub's word that one opened the account changes nothing of the signed list.
    const later = await begin({
      readOpeners: async (...on) => {
        const now = await core.readOpeners(...on);
        return now.ok
          ? { ...now, openers: now.openers.map((one) => ({ ...one, opened: true })) }
          : now;
      },
    });
    expect(await sign(later, read.list)).toEqual(moved);
  });

  it("follows the record where another tab changed it during the proof", async () => {
    const { place, begin, list, choose } = await settled();
    await list();
    const other = await begin({
      provePasskey: async () => {
        const record = await core.readAccountRecord(place.device.store);
        if (record !== null) await core.forgetRootKey(crypto, place.device.store, record);
        throw new core.AccountRecordChangedError();
      },
    });
    expect(await signedIn(other).api.passkeys.prove(await choose())).toEqual({
      ok: false,
      problem: { kind: "passkey", why: "other_tab" },
    });
    await waitFor(() => expect(signedIn(other).phraseDue).toBe(false));
  });
});

function settings({ device, hub }: Place) {
  const { store } = device;
  return { baseUrl: "https://hub.example", hubRootKey, store, fetch: hub.fetch };
}

describe("signing in", () => {
  const none = (state: SessionState) => (state.status === "none" ? state : null);

  it.each(["passkey", "key file"])(
    "hands the %s on once somebody is signed in, and wipes it after",
    async (used) => {
      const place = newPlace();
      await place.passkeys.create({ account: new Uint8Array(16), name: "quill", existing: [] });
      const handed: Uint8Array[] = [];
      const goOn = jest.fn(async ({ secret }: { readonly secret: Uint8Array }) => {
        expect(controller.getState().status).toBe("signed_in");
        handed.push(secret, secret.slice());
      });
      let isRefused = true;
      // As the crypto package does, it wipes the passkey that it was given.
      const signInWithPasskey: typeof core.signInWithPasskey = async (own, options) => {
        options.passkey.secret.fill(0);
        const made = isRefused ? null : await core.createAccount(own, options);
        return made?.ok ? made : { ok: false, step: "closed" };
      };
      const controller = await start(place, { signInWithPasskey });
      const file = { opener: "f0", name: "f0.txt", account: null } as const;
      const choose = async () =>
        ({ ok: true, value: { ...file, secret: new Uint8Array(32).fill(7) } }) as const;
      const signIn = () =>
        used === "passkey"
          ? controller.signInWithPasskey(goOn)
          : controller.signInWithKeyFile(choose, goOn);
      await signIn();
      expect(goOn).not.toHaveBeenCalled();
      isRefused = false;
      await signIn();
      const [secret, before] = handed;
      expect(before?.some((byte) => byte !== 0)).toBe(true);
      expect(secret).toEqual(new Uint8Array(32));
    },
  );

  it("tells nobody of a sheet that closed after they left the page", async () => {
    const place = newPlace();
    const controller = await start(place);
    place.sheets[1]?.mockImplementationOnce(async () => {
      controller.leavePasskey();
      return { ok: false, reason: "dismissed" };
    });
    await controller.signInWithPasskey();
    expect(controller.getState()).toEqual({ status: "none", busy: false, problem: null });
  });

  it("says of a key file why it signs nobody in, and nothing if none was chosen", async () => {
    const { files } = stickOf();
    const secrets: Uint8Array[] = [];
    const controller = await start(
      { ...newPlace(), files },
      {
        signInWithPasskey: async (_, { passkey }) => {
          secrets.push(passkey.secret);
          return { ok: false, step: "no_account" };
        },
      },
    );
    const keyFile = controller.keyFile();
    if (keyFile === undefined) throw new Error("no key files here");
    await controller.signInWithKeyFile(keyFile.open);
    expect(controller.getState()).toEqual({ status: "none", busy: false, problem: null });
    await keyFile.save("");
    await controller.signInWithKeyFile(keyFile.open);
    expect(none(controller.getState())?.passkey).toEqual({
      problem: { kind: "key_file", why: "no_account" },
    });
    expect(secrets).toEqual([new Uint8Array(32)]);
  });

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
    // The next try starts without the old answer, and so does a page that opens again.
    seen.length = 0;
    await controller.signInWithPasskey();
    expect(none(seen[0] ?? controller.getState())?.passkey).toEqual({ problem: null });
    controller.leavePasskey();
    expect(none(controller.getState())?.passkey).toBeUndefined();
  });
});
