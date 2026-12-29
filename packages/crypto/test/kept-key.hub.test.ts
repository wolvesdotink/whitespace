// The root key that a device keeps as the only copy, against the real hub:
// signing in again with it, and taking it back before the last opener goes.
// Every end of the app and of the network leaves something that opens the
// account.

import { ApiProblem, type FetchFunction } from "@whitespace/api-client";
import {
  type AccountRecord,
  AccountRecordChangedError,
  createAccount,
  discardPendingAccount,
  finalizeAccount,
  forgetRootKey,
  loadCrypto,
  loadRootKey,
  loadSession,
  MemorySecretStore,
  markSignedOut,
  openRootKeyFrom,
  prepareReplacement,
  provePasskey,
  type RootKey,
  readAccountRecord,
  readOpeners,
  removeLastOpener,
  replaceRootKey,
  resumeAccount,
  resumeLastOpener,
  type SecretStore,
  sendOpeners,
  signInAgain,
  signInWithPasskey,
  signPasskey,
  systemClock,
  toHex,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";
import { memoryPasskeys } from "./passkeys.ts";

let hub: TestHub;
let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
  hub = await startHub();
});

afterAll(() => stopAllHubs());

const settings = (store: SecretStore, fetch?: FetchFunction) => ({
  baseUrl: hub.url,
  hubRootKey: hub.rootKey,
  store,
  allowCleartextSigning: true,
  ...(fetch !== undefined && { fetch }),
});

const lost = () => Promise.reject(new TypeError("cut"));

/** Sends the requests to `path` with `instead`, and all others as they are. */
const at =
  (path: string, instead: FetchFunction): FetchFunction =>
  (url, init) =>
    (new URL(url).pathname.endsWith(path) ? instead : fetch)(url, init);

/** Answers with a problem that nobody signed, in place of the hub. */
const answers =
  (status: number, code: string): FetchFunction =>
  async () =>
    Response.json(
      { type: "about:blank", title: code, status, code },
      { status, headers: { "Content-Type": "application/problem+json" } },
    );

const reached: FetchFunction = async (url, init) => {
  await fetch(url, init);
  return lost();
};

/** The stored record, which has to be there. */
async function stored(store: SecretStore): Promise<AccountRecord> {
  const record = await readAccountRecord(store);
  if (record === null) throw new Error("no record");
  return record;
}

/** A store of which every version of the record has to hold `rootKey`. */
function keeping(rootKey: RootKey): MemorySecretStore {
  const seed = rootKey.exportForDeviceStorage().subarray(6);
  const store = new MemorySecretStore();
  const replace = store.replace.bind(store);
  store.replace = async (name, expected, next) => {
    if (name === "account" && (next === null || !Buffer.from(next).includes(Buffer.from(seed)))) {
      throw new Error("the root key was away");
    }
    return replace(name, expected, next);
  };
  return store;
}

async function copyInto<S extends SecretStore>(from: SecretStore, to: S): Promise<S> {
  const bytes = await from.get("account");
  if (bytes !== null) await to.set("account", bytes);
  return to;
}

describe("signing in again", () => {
  /** A device that made an account, holds its only key and signed out. */
  async function signedOut() {
    const made = new MemorySecretStore();
    const created = await createAccount(crypto, settings(made));
    if (!created.ok) throw new Error(created.step);
    await finalizeAccount(crypto, made, hub.rootKey, created.record);
    const rootKey = await loadRootKey(crypto, made);
    if (rootKey === null) throw new Error("no root key");
    // The hub still knows this device, which stands for another one of the account.
    const other = await copyInto(made, new MemorySecretStore());
    const before = await markSignedOut(made, await stored(made));
    if (before === null || before === "removed") throw new Error("the root key is gone");
    const store = await copyInto(made, keeping(rootKey));
    const { session } = created;
    /** The devices of the account, by the word of the hub. */
    const devices = async () => {
      const path = { account: session.accountText };
      const keys = await created.client.get("/identity/accounts/{account}/keys", { path });
      if (!keys.ok) throw new Error(keys.error.message);
      return keys.data.devices.map(({ key_id }) => key_id);
    };
    return { store, other, before, rootKey, session, client: created.client, devices };
  }

  type SignedOut = Awaited<ReturnType<typeof signedOut>>;

  /** The record is `signed_out` and gives its root key. */
  async function expectSignedOut({ store, rootKey }: SignedOut) {
    expect(await stored(store)).toMatchObject({ state: "signed_out", rootKey: "held" });
    expect(toHex((await loadRootKey(crypto, store))?.keyId ?? new Uint8Array())).toBe(
      toHex(rootKey.keyId),
    );
  }

  /** The person removes the root key, which nothing else does. */
  async function removes({ store }: SignedOut) {
    const plain = await copyInto(store, new MemorySecretStore());
    expect(await forgetRootKey(crypto, plain, await stored(plain))).toBe("removed");
    expect(await plain.get("account")).toBeNull();
  }

  /** Signs in again, but the hub never hears of the device. */
  async function unsent(device: SignedOut): Promise<AccountRecord> {
    const cut = settings(device.store, at("/certificates", lost));
    const result = await signInAgain(crypto, cut);
    expect(result).toMatchObject({ step: "account", outcome: "unknown" });
    return stored(device.store);
  }

  test.each([
    ["before anything was sent", null],
    ["before the request arrived", lost],
    ["after the hub took it", reached],
  ] as const)("goes on as the same device when the app ends %s", async (_, end) => {
    const device = await signedOut();
    const { store, session, devices } = device;
    const bodies: string[] = [];
    const recorded =
      (then: FetchFunction): FetchFunction =>
      (url, init) => {
        bodies.push(new TextDecoder().decode(init.body as Uint8Array<ArrayBuffer>));
        return then(url, init);
      };
    if (end === null) {
      // The store fails at the write that would let the request go.
      const { replace } = store;
      let writes = 0;
      store.replace = (...given) => (++writes === 2 ? lost() : replace(...given));
      await expect(signInAgain(crypto, settings(store))).rejects.toThrow("cut");
      store.replace = replace;
      expect(await stored(store)).toMatchObject({ state: "pending", attempts: 0 });
    } else {
      const cut = settings(store, at("/certificates", recorded(end)));
      expect(await signInAgain(crypto, cut)).toMatchObject({ outcome: "unknown" });
      expect(await stored(store)).toMatchObject({ state: "pending", attempts: 1 });
    }
    expect(await stored(store)).toMatchObject({ rootKey: "held" });

    const resumed = await resumeAccount(
      crypto,
      settings(store, at("/certificates", recorded(fetch))),
    );
    if (!resumed?.ok) throw new Error("not signed in");
    expect(new Set(bodies).size).toBe(1);
    expect((await devices()).sort()).toEqual(
      [session.deviceKeyId, resumed.session.deviceKeyId].map(toHex).sort(),
    );
    expect(await finalizeAccount(crypto, store, hub.rootKey, resumed.record)).toMatchObject({
      ...{ state: "finalized", rootKey: "held" },
    });
    expect(await loadSession(crypto, store, hub.rootKey)).not.toBeNull();
  });

  test("ends signed out with the root key if the account was deleted", async () => {
    const device = await signedOut();
    const { store, rootKey, session, client } = device;
    await unsent(device);
    const deletion = rootKey.deleteAccount(session.account, hub.rootKey, systemClock());
    const path = { account: session.accountText };
    const body = deletion.body;
    expect(
      await client.post("/identity/accounts/{account}/deletion", { path, body }),
    ).toMatchObject({ ok: true });
    expect(await resumeAccount(crypto, settings(store))).toMatchObject({ step: "deleted" });
    await expectSignedOut(device);
    // The hub that knows nothing of the account changes nothing here either.
    expect(await signInAgain(crypto, settings(store))).toMatchObject({ step: "lookup" });
    await expectSignedOut(device);
    await removes(device);
  });

  test("ends signed out with the root key if a new one took its place", async () => {
    const device = await signedOut();
    const { store, rootKey, other } = device;
    await unsent(device);

    // A refusal that nobody signed is no reason while the hub states this root key.
    const forged = at("/certificates", answers(403, "wrong_signer"));
    const lied = await resumeAccount(crypto, settings(store, forged));
    expect(lied).toMatchObject({ outcome: "unknown", record: { state: "pending" } });

    const newPhrase = crypto.generateRootKey().phrase();
    const change = { from: rootKey.phrase(), newPhrase, keep: [], keepOpeners: [] };
    expect(await replaceRootKey(crypto, { ...settings(other), ...change })).toMatchObject({
      ok: true,
    });
    const ended = await resumeAccount(crypto, settings(store));
    const why = { step: "replaced", at: expect.any(Number) };
    expect(ended).toMatchObject({ outcome: "ended", record: { state: "signed_out" }, why });
    expect(ended && "error" in ended && ended.error).toBeInstanceOf(ApiProblem);
    await expectSignedOut(device);
    expect(await signInAgain(crypto, settings(store))).toMatchObject(why);
    await expectSignedOut(device);
  });

  test("ends signed out with the root key when the person gives up", async () => {
    const device = await signedOut();
    const pending = await unsent(device);
    expect(await forgetRootKey(crypto, device.store, pending)).toBeNull();
    expect(await discardPendingAccount(device.store, pending)).toBe(true);
    await expectSignedOut(device);
    // And from there it starts anew.
    expect(await signInAgain(crypto, settings(device.store))).toMatchObject({ ok: true });
  });

  test("goes on in one of two tabs, and the other one ends nothing", async () => {
    const device = await signedOut();
    const { store, before, devices } = device;
    const both = await Promise.allSettled([
      signInAgain(crypto, settings(store)),
      signInAgain(crypto, settings(store)),
    ]);
    expect(both.map(({ status }) => status).sort()).toEqual(["fulfilled", "rejected"]);
    expect(both).toContainEqual({
      status: "rejected",
      reason: expect.any(AccountRecordChangedError),
    });
    expect(await devices()).toHaveLength(2);
    // The tab that still shows the signed-out device asks to remove its root key.
    expect(await forgetRootKey(crypto, store, before)).toBeNull();
    expect(await signInAgain(crypto, settings(store))).toEqual({
      ok: false,
      step: "not_signed_out",
    });
    expect(await stored(store)).toMatchObject({ state: "acknowledged", rootKey: "held" });
  });

  test("ends signed out when another tab gives up before the answer", async () => {
    const device = await signedOut();
    const { store } = device;
    const givenUp: FetchFunction = async (url, init) => {
      const answer = await fetch(url, init);
      expect(await discardPendingAccount(store, await stored(store))).toBe(true);
      return answer;
    };
    await expect(
      signInAgain(crypto, settings(store, at("/certificates", givenUp))),
    ).rejects.toThrow(AccountRecordChangedError);
    await expectSignedOut(device);
  });
});

describe("the last opener", () => {
  /** An account that one passkey opens, on a device without its root key. */
  async function withPasskey() {
    const store = new MemorySecretStore();
    const created = await createAccount(crypto, settings(store));
    if (!created.ok) throw new Error(created.step);
    await finalizeAccount(crypto, store, hub.rootKey, created.record);
    const phrase = (await loadRootKey(crypto, store))?.phrase() ?? "";
    const { account } = created.session;
    const passkeys = memoryPasskeys();
    const made = await passkeys.create({ account, name: "alice", existing: [] });
    if (!made.ok || made.secret === null) throw new Error("no passkey");
    const passkey = { id: made.id, account, secret: made.secret };
    const add = { ...settings(store), passkey, name: "one", before: null, replaces: [] };
    const signed = await signPasskey(crypto, add);
    if (!signed.ok) throw new Error(signed.step);
    const sent = await sendOpeners(crypto, { ...settings(store), list: signed.list });
    expect(sent).toEqual({ ok: true });
    const used = async () => {
      const opened = await passkeys.open();
      if (!opened.ok) throw new Error(opened.reason);
      return opened;
    };
    const proves = async (hub?: FetchFunction) =>
      provePasskey(crypto, { ...settings(store, hub), passkey: await used() });
    expect(await proves()).toMatchObject({ ok: true, record: { rootKey: "phrase_only" } });

    /** What the passkey opens for `removeLastOpener`, on the device of `kept`. */
    const removal = async (kept: SecretStore, hub?: FetchFunction) => {
      const read = await readOpeners(crypto, settings(kept));
      const opened = await openRootKeyFrom(crypto, settings(kept), await used());
      if (!read.ok || !opened.ok || opened.opener === null || read.list === null) {
        throw new Error("the passkey opened nothing");
      }
      const { rootKey, opener } = opened;
      return { ...settings(kept, hub), rootKey, before: read.list, remove: [opener] };
    };
    /** Whether the passkey still signs in a device that knows nothing. */
    const opens = async () => {
      const options = settings(new MemorySecretStore());
      return (await signInWithPasskey(crypto, { ...options, passkey: await used() })).ok;
    };
    /** Whether the device holds a root key that opens. */
    const holds = async () => (await loadRootKey(crypto, store)) !== null;
    return { store, phrase, proves, removal, opens, holds };
  }

  test("goes once the device holds the root key again, and then signs in again with it", async () => {
    const { store, removal, opens, holds } = await withPasskey();
    expect(await holds()).toBe(false);
    const seen: boolean[] = [];
    const watching: FetchFunction = async (url, init) => {
      seen.push(await holds());
      return fetch(url, init);
    };
    const options = await removal(store, at("/identity/openers", watching));
    expect(await removeLastOpener(crypto, options)).toEqual({ ok: true });
    expect(seen).toEqual([true]);
    expect([await opens(), await holds()]).toEqual([false, true]);
    expect(await resumeLastOpener(crypto, settings(store))).toBeNull();
    expect(await readOpeners(crypto, settings(store))).toMatchObject({ ok: true, openers: [] });

    expect(await markSignedOut(store, await stored(store))).toMatchObject({ state: "signed_out" });
    expect(await signInAgain(crypto, settings(store))).toMatchObject({ ok: true });
  });

  test("stays on the list if the device cannot store the root key", async () => {
    const { store, removal, opens } = await withPasskey();
    const sent = jest.fn(fetch);
    const full = await copyInto(store, new MemorySecretStore());
    const options = await removal(full, at("/identity/openers", sent));
    full.replace = () => Promise.reject(new Error("the disk is full"));
    await expect(removeLastOpener(crypto, options)).rejects.toThrow("the disk is full");
    // The copy does not open, as on a phone that locked: no bytes of it stay in memory.
    let copy: Uint8Array = new Uint8Array([1]);
    jest.spyOn(crypto, "restoreRootKey").mockImplementationOnce((bytes) => {
      copy = new Uint8Array(bytes.buffer);
      throw new Error("locked");
    });
    await expect(removeLastOpener(crypto, { ...options, store })).rejects.toThrow("locked");
    expect(copy.length > 1 && copy.every((byte) => byte === 0)).toBe(true);
    const strange = { ...options, store, rootKey: crypto.generateRootKey() };
    expect(await removeLastOpener(crypto, strange)).toMatchObject({ step: "unverified" });
    expect(sent).not.toHaveBeenCalled();
    expect(await opens()).toBe(true);
  });

  test.each([
    ["before the list arrived", lost, true],
    ["after the hub took the list", reached, false],
  ] as const)("goes with the same list when the app ends %s", async (_, end, stays) => {
    const { store, removal, opens, holds, proves } = await withPasskey();
    const cut = await removal(store, at("/identity/openers", end));
    expect(await removeLastOpener(crypto, cut)).toMatchObject({ step: "read" });
    expect([await opens(), await holds()]).toEqual([stays, true]);
    // The list can still arrive, so nothing takes the root key from the device,
    // also not a passkey that opens the account at this moment.
    if (stays) await expect(proves()).rejects.toThrow(AccountRecordChangedError);
    expect(await forgetRootKey(crypto, store, await stored(store))).toBeNull();
    await expect(removeLastOpener(crypto, cut)).rejects.toThrow(AccountRecordChangedError);
    expect(await holds()).toBe(true);

    expect(await resumeLastOpener(crypto, settings(store))).toEqual({ ok: true });
    expect([await opens(), await holds()]).toEqual([false, true]);
    expect(await resumeLastOpener(crypto, settings(store))).toBeNull();
  });

  test("stays if the hub refuses the list, and takes the place of the root key again", async () => {
    const { store, removal, opens, holds, proves } = await withPasskey();
    const busy = await removal(store, at("/identity/openers", answers(429, "rate_limited")));
    expect(await removeLastOpener(crypto, busy)).toMatchObject({ step: "read" });
    const refusing = settings(store, at("/identity/openers", answers(409, "openers_missing")));
    expect(await resumeLastOpener(crypto, refusing)).toMatchObject({ step: "read" });
    expect(await resumeLastOpener(crypto, settings(store))).toBeNull();
    expect([await opens(), await holds()]).toEqual([true, true]);
    expect(await proves()).toMatchObject({ ok: true });
    expect(await holds()).toBe(false);
  });

  test("leaves the root key where one tab removes it while another one proves it", async () => {
    const { store, removal, opens, holds, proves } = await withPasskey();
    // The device of this account that holds its root key, as after a refusal.
    const refused = await removal(store, at("/identity/openers", lost));
    await removeLastOpener(crypto, refused);
    await resumeLastOpener(
      crypto,
      settings(store, at("/identity/openers", answers(409, "broken_chain"))),
    );
    const mine = await removal(store);
    // The hub has the proof of the other tab. Before that one deletes the key, this one goes on.
    const meanwhile: FetchFunction = async (url, init) => {
      const noted = await fetch(url, init);
      expect(await removeLastOpener(crypto, mine)).toEqual({ ok: true });
      return noted;
    };
    await expect(proves(at("/identity/openers/opened", meanwhile))).rejects.toThrow(
      AccountRecordChangedError,
    );
    expect([await opens(), await holds()]).toEqual([false, true]);
  });

  test("goes in one of two tabs that remove it at once", async () => {
    const { store, removal, opens, holds } = await withPasskey();
    const [one, two] = [await removal(store), await removal(store)];
    const both = await Promise.allSettled([
      removeLastOpener(crypto, one),
      removeLastOpener(crypto, two),
    ]);
    expect(both).toContainEqual({ status: "fulfilled", value: { ok: true } });
    expect(both).toContainEqual({
      status: "rejected",
      reason: expect.any(AccountRecordChangedError),
    });
    expect([await opens(), await holds()]).toEqual([false, true]);
  });

  test("stays when another tab learns of a new root key in the meantime", async () => {
    const { store, phrase, removal } = await withPasskey();
    const other = await copyInto(store, new MemorySecretStore());
    const options = await removal(store);
    const newPhrase = crypto.generateRootKey().phrase();
    const change = { from: phrase, newPhrase, keep: [], keepOpeners: [] };
    expect(await replaceRootKey(crypto, { ...settings(other), ...change })).toMatchObject({
      ok: true,
    });
    const get = store.get.bind(store);
    let reads = 0;
    store.get = async (name) => {
      // Between the signature and the write.
      if (name === "account" && ++reads === 2) {
        expect(await prepareReplacement(crypto, settings(store))).toMatchObject({
          step: "replaced_elsewhere",
        });
      }
      return get(name);
    };
    await expect(removeLastOpener(crypto, options)).rejects.toThrow(AccountRecordChangedError);
    expect(await stored(store)).toMatchObject({ state: "finalized", rootKey: "phrase_only" });
  });

  test("and a new root key do not go on at once", async () => {
    const { store, phrase, removal } = await withPasskey();
    const change = { from: phrase, newPhrase: crypto.generateRootKey().phrase(), keep: [] };
    const replaces = (kept: SecretStore, hub?: FetchFunction) =>
      replaceRootKey(crypto, { ...settings(kept, hub), ...change, keepOpeners: [] });

    // A change that waits comes first.
    const waiting = await copyInto(store, new MemorySecretStore());
    expect(await replaces(waiting, at("/root-key-changes", lost))).toMatchObject({
      step: "waiting",
    });
    expect(await removeLastOpener(crypto, await removal(waiting))).toEqual({
      ok: false,
      step: "replacing",
    });

    // So does a list that waits, until another device put a new root key in place.
    const other = await copyInto(store, new MemorySecretStore());
    const cut = await removal(store, at("/identity/openers", lost));
    await removeLastOpener(crypto, cut);
    await expect(replaces(store)).rejects.toThrow(AccountRecordChangedError);
    expect(await replaces(other)).toMatchObject({ ok: true });
    expect(await prepareReplacement(crypto, settings(store))).toMatchObject({
      step: "replaced_elsewhere",
    });
    expect(await stored(store)).toMatchObject({ rootKey: "phrase_only" });
    expect(await resumeLastOpener(crypto, settings(store))).toBeNull();
  });
});
