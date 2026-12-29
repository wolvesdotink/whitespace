// Passkeys that open an account, against the real hub: the way from a new
// account to one that a passkey opens, signing in with it, and what a device
// does when the hub or the passkey is not the right one.

import { ApiProblem, type FetchFunction } from "@whitespace/api-client";
import {
  blockDevice,
  createAccount,
  deleteViewerState,
  endPasskeyRequest,
  finalizeAccount,
  loadCrypto,
  loadRootKey,
  loadSession,
  MemorySecretStore,
  newKeyFile,
  type OpenersChange,
  openKeyFile,
  openRootKeyFrom,
  prepareReplacement,
  provePasskey,
  type RootKey,
  readAccountRecord,
  readOpeners,
  replaceRootKey,
  requestPasskey,
  resumeReplacement,
  type SecretStore,
  StoreOccupiedError,
  sendOpeners,
  signInWithPasskey,
  signInWithPhrase,
  signOpeners,
  signPasskey,
  systemClock,
  toHex,
  unixSeconds,
  type WhitespaceCrypto,
} from "../src/index.ts";
import type { OpenedPasskey } from "../src/passkey.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";
import { type MemoryPasskeys, memoryPasskeys } from "./passkeys.ts";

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

/** A new account whose device holds the root key. */
async function newAccount() {
  const store = new MemorySecretStore();
  const created = await createAccount(crypto, settings(store));
  if (!created.ok) throw new Error(created.step);
  await finalizeAccount(crypto, store, hub.rootKey, created.record);
  return { store, account: created.session.account, passkeys: memoryPasskeys() };
}

type NewAccount = Awaited<ReturnType<typeof newAccount>>;

/** The list with a new passkey of `passkeys`, which nobody sent yet. */
async function signed({ store, account, passkeys }: NewAccount, replaces: string[] = []) {
  const read = await readOpeners(crypto, settings(store));
  if (!read.ok) throw new Error(read.step);
  const made = await passkeys.create({ account, name: "alice", existing: [] });
  if (!made.ok || made.secret === null) throw new Error("no passkey");
  const passkey = { id: made.id, account, secret: made.secret };
  const result = await signPasskey(crypto, {
    ...settings(store),
    passkey,
    name: "one",
    before: read.list,
    replaces,
  });
  if (!result.ok) throw new Error(result.step);
  // The caller's copy is gone with the call.
  expect(made.secret).toEqual(new Uint8Array(32));
  return result.list;
}

/** An account whose passkey the hub knows. The device still holds the root key. */
async function withPasskey() {
  const made = await newAccount();
  const list = await signed(made);
  expect(await sendOpeners(crypto, { ...settings(made.store), list })).toEqual({ ok: true });
  return { ...made, list };
}

async function used(passkeys: MemoryPasskeys): Promise<OpenedPasskey> {
  const opened = await passkeys.open();
  if (!opened.ok) throw new Error(opened.reason);
  return opened;
}

const holdsRootKey = async (store: SecretStore) =>
  (await readAccountRecord(store))?.rootKey === "held";

const done = { ok: true };

const lost = () => Promise.reject(new TypeError("cut"));

/** The hub, with `change` made to the JSON it answers to requests whose path ends with `path`. */
const answering =
  (
    path: string,
    change: (body: Record<string, unknown>) => Record<string, unknown>,
  ): FetchFunction =>
  async (url, init) => {
    const response = await fetch(url, init);
    if (!new URL(url).pathname.endsWith(path)) return response;
    const body = change((await response.json()) as Record<string, unknown>);
    return Response.json(body, { status: response.status });
  };

test("a passkey takes the place of the root key on the device and signs another one in", async () => {
  const made = await newAccount();
  const { store, account, passkeys } = made;
  expect(await readOpeners(crypto, settings(store))).toEqual({
    ...{ ok: true, openers: [], list: null, requests: [] },
    ...{ holdsRootKey: true, earlierBackups: null },
  });

  // The answer is lost, and the same list goes again.
  const list = await signed(made);
  const cut: FetchFunction = async (url, init) => {
    await fetch(url, init);
    return lost();
  };
  expect(await sendOpeners(crypto, { ...settings(store, cut), list })).toMatchObject({
    ok: false,
    step: "read",
  });
  expect(await sendOpeners(crypto, { ...settings(store), list })).toEqual({ ok: true });
  expect(await readOpeners(crypto, settings(store))).toMatchObject({
    ok: true,
    openers: [{ name: "one", opened: false }],
  });
  expect(await holdsRootKey(store)).toBe(true);

  const other = new MemorySecretStore();
  const signedIn = await signInWithPasskey(crypto, {
    ...settings(other),
    passkey: await used(passkeys),
  });
  if (!signedIn.ok) throw new Error(signedIn.step);
  expect(toHex(signedIn.session.account)).toBe(toHex(account));
  expect(await holdsRootKey(other)).toBe(false);
  await finalizeAccount(crypto, other, hub.rootKey, signedIn.record);
  expect(await loadSession(crypto, other, hub.rootKey)).not.toBeNull();
  // A device that holds an account takes in no other, and keeps nothing of the passkey.
  const again = await used(passkeys);
  const occupied = signInWithPasskey(crypto, { ...settings(other), passkey: again });
  await expect(occupied).rejects.toThrow(StoreOccupiedError);
  expect(again.secret).toEqual(new Uint8Array(32));
  // The device that signed in told the hub, and this one learns no more than that from it.
  expect(await readOpeners(crypto, settings(store))).toMatchObject({ openers: [{ opened: true }] });
  expect(await holdsRootKey(store)).toBe(true);

  const passkey = await used(passkeys);
  const proven = await provePasskey(crypto, { ...settings(store), passkey });
  expect(proven).toMatchObject({ ok: true, record: { rootKey: "phrase_only" } });
  expect(await holdsRootKey(store)).toBe(false);
  expect(passkey.secret).toEqual(new Uint8Array(32));
  expect(await loadRootKey(crypto, store)).toBeNull();
});

test("a passkey that opens no account signs nobody in, and says what the hub knows of it", async () => {
  const { account, store, passkeys } = await newAccount();
  const signIn = async (passkey: OpenedPasskey, fetch?: FetchFunction) => {
    const slot = new MemorySecretStore();
    const result = await signInWithPasskey(crypto, { ...settings(slot, fetch), passkey });
    expect(await readAccountRecord(slot)).toBeNull();
    return result;
  };
  // The list with it never reached the hub.
  await passkeys.create({ account, name: "alice", existing: [] });
  expect(await signIn(await used(passkeys))).toEqual({ ok: false, step: "closed" });
  expect(await signIn({ ...(await used(passkeys)), account: null })).toEqual({
    ok: false,
    step: "no_account",
  });
  const gone = new Uint8Array(16).fill(9);
  await passkeys.create({ account: gone, name: "alice", existing: [] });
  expect(await signIn(await used(passkeys))).toEqual({ ok: false, step: "no_account" });
  expect(await signIn(await used(passkeys), lost)).toMatchObject({ ok: false, step: "read" });

  // Of another account, on the device that is to forget its root key.
  const other = await withPasskey();
  const prove = async (passkey: OpenedPasskey) =>
    provePasskey(crypto, { ...settings(store), passkey });
  expect(await prove(await used(other.passkeys))).toEqual({ ok: false, step: "other_account" });
  expect(await prove(await used(passkeys))).toEqual({ ok: false, step: "other_account" });
  await passkeys.create({ account, name: "alice", existing: [] });
  expect(await prove(await used(passkeys))).toEqual({ ok: false, step: "closed" });
  expect(await holdsRootKey(store)).toBe(true);
});

test("a device takes nothing from a hub whose answers do not fit the passkey", async () => {
  const one = await withPasskey();
  const two = await withPasskey();
  const sent: string[] = [];
  const signIn = async (fetch: FetchFunction) => {
    const slot = new MemorySecretStore();
    const recording: FetchFunction = (url, init) => {
      sent.push(new URL(url).pathname.replace(/[0-9a-f]{32}/, "{account}"));
      return fetch(url, init);
    };
    const passkey = await used(one.passkeys);
    const result = await signInWithPasskey(crypto, { ...settings(slot, recording), passkey });
    expect(await readAccountRecord(slot)).toBeNull();
    return result;
  };
  const lies: [FetchFunction, string][] = [
    [
      answering("/opener-lookups", (body) => ({ ...body, share: two.list.shares[0] })),
      "bad_signature",
    ],
    [
      answering("/opener-lookups", (body) => ({ ...body, openers: two.list.openers })),
      "wrong_signer",
    ],
    [
      answering("/opener-lookups", (body) => ({ ...body, account: toHex(two.account) })),
      "wrong_account",
    ],
    [answering("/root-key", (body) => ({ ...body, statement: "no base64" })), "malformed"],
    [answering("/hub-keys", (body) => ({ ...body, certificates: [] })), "wrong_signer"],
  ];
  for (const [fetch, code] of lies) {
    expect(await signIn(fetch)).toEqual({ ok: false, step: "unverified", code });
  }
  // It sent the hash, read the directory and enrolled nothing.
  expect(new Set(sent)).toEqual(
    new Set([
      "/identity/opener-lookups",
      "/directory/hub-keys",
      "/directory/accounts/{account}/root-key",
    ]),
  );
});

test("the root key stays until the hub confirms the list that the passkey was checked against", async () => {
  const { store, passkeys, list } = await withPasskey();
  const prove = async (fetch: FetchFunction) =>
    provePasskey(crypto, { ...settings(store, fetch), passkey: await used(passkeys) });
  const second = await withPasskey();
  for (const openers of [null, second.list.openers]) {
    const lying = answering("/identity/openers", () => ({ openers, notes: [] }));
    expect(await prove(lying)).toMatchObject({ ok: false, step: "unverified" });
  }
  const cutAt =
    (path: string): FetchFunction =>
    (url, init) =>
      url.endsWith(path) ? lost() : fetch(url, init);
  for (const path of [
    "/opener-lookups",
    "/hub-keys",
    "/root-key",
    "/identity/openers",
    "/opened",
  ]) {
    expect(await prove(cutAt(path))).toMatchObject({ ok: false, step: "read" });
  }
  expect(await holdsRootKey(store)).toBe(true);
  expect(await readOpeners(crypto, settings(store))).toMatchObject({ ok: true });
  expect(list.shares).toHaveLength(1);
  expect(await prove(fetch)).toMatchObject({ ok: true });
});

test("a passkey opens nothing where the hub still hands out the root key from before", async () => {
  const { store, passkeys } = await withPasskey();
  const before = new Map<string, string>();
  const keeping: FetchFunction = async (url, init) => {
    const answer = await fetch(url, init);
    before.set(new URL(url).pathname, await answer.clone().text());
    return answer;
  };
  const opening = async (hub: FetchFunction) => {
    const opened = await openRootKeyFrom(crypto, settings(store, hub), await used(passkeys));
    if (opened.ok) opened.rootKey.dispose();
    return opened;
  };
  const opened = await opening(keeping);
  if (!opened.ok || opened.opener === null) throw new Error("the passkey opened nothing");
  const from = await used(passkeys);
  const change = { from, newPhrase: null, keep: [], keepOpeners: [opened.opener] };
  expect(await replaceRootKey(crypto, { ...settings(store), ...change })).toMatchObject(done);
  const late: FetchFunction = async (url, init) => {
    const kept = before.get(new URL(url).pathname);
    return kept === undefined ? fetch(url, init) : Response.json(JSON.parse(kept));
  };
  expect(await opening(late)).toEqual({ ok: false, step: "unverified", code: "root_key_changed" });
  expect(await opening(fetch)).toMatchObject(done);
});

test("a passkey opens the root key for one act on a device that has none", async () => {
  const one = await withPasskey();
  const store = new MemorySecretStore();
  const passkey = await used(one.passkeys);
  const signedIn = await signInWithPasskey(crypto, { ...settings(store), passkey });
  if (!signedIn.ok) throw new Error(signedIn.step);
  await finalizeAccount(crypto, store, hub.rootKey, signedIn.record);
  expect(await readOpeners(crypto, settings(store))).toMatchObject({
    openers: [{ name: "one", opened: true }],
  });

  const from = await used(one.passkeys);
  const opened = await openRootKeyFrom(crypto, settings(store), from);
  if (!opened.ok) throw new Error(opened.step);
  expect(from.secret).toEqual(new Uint8Array(32));
  const { rootKey } = opened;
  // This device is new, so the first one is paused.
  const first = await loadSession(crypto, one.store, hub.rootKey);
  const device = toHex(first?.deviceKeyId ?? new Uint8Array());
  const blocked = await blockDevice(crypto, { ...settings(store), rootKey, device });
  expect(blocked).toEqual({ ok: true, dueAt: expect.any(Number) });
  const byWords = await openRootKeyFrom(crypto, settings(store), rootKey.phrase());
  expect(byWords.ok && toHex(byWords.rootKey.keyId)).toBe(toHex(rootKey.keyId));
  expect(await holdsRootKey(store)).toBe(false);

  const other = await used((await withPasskey()).passkeys);
  expect(await openRootKeyFrom(crypto, settings(store), other)).toEqual({
    ok: false,
    step: "other_account",
  });
  const nobody = settings(new MemorySecretStore());
  const unasked = await used(one.passkeys);
  expect(await openRootKeyFrom(crypto, nobody, unasked)).toEqual({
    ok: false,
    step: "not_signed_in",
  });
  expect(unasked.secret).toEqual(new Uint8Array(32));
});

describe("a new root key", () => {
  /** An account on a device without its root key, with the passkeys of two password managers. */
  async function withTwo() {
    const one = await withPasskey();
    const other = { ...one, passkeys: memoryPasskeys() };
    const list = await signed(other);
    expect(await sendOpeners(crypto, { ...settings(one.store), list })).toEqual({ ok: true });
    const words = (await loadRootKey(crypto, one.store))?.phrase() ?? "";
    const proven = { ...settings(one.store), passkey: await used(one.passkeys) };
    expect(await provePasskey(crypto, proven)).toMatchObject({ ok: true });
    // The list is in the order of the ids, and not of who came first.
    const idOf = async (by: MemoryPasskeys) => {
      const opener = crypto.opener((await used(by)).secret);
      const id = toHex(opener.id);
      opener.dispose();
      return id;
    };
    const [first, second] = [await idOf(one.passkeys), await idOf(other.passkeys)];
    return { ...one, first, second, lost: other.passkeys, words };
  }

  /** How a sign-in on a new device ends, by a passkey or by words. */
  async function signsIn(by: MemoryPasskeys | string) {
    const options = settings(new MemorySecretStore());
    const result =
      typeof by === "string"
        ? await signInWithPhrase(crypto, { ...options, phrase: by })
        : await signInWithPasskey(crypto, { ...options, passkey: await used(by) });
    return result.ok ? "signed in" : result.step;
  }

  test("goes to the passkeys that stay, and shuts out the others and the old words", async () => {
    const { store, passkeys, lost: stolen, first, second, words } = await withTwo();
    const ready = await prepareReplacement(crypto, settings(store));
    expect(ready.ok && ready.openers.map(({ id }) => toHex(id))).toEqual([first, second].sort());
    const options = { ...settings(store), newPhrase: null, keep: [] };
    // The one that is touched has to stay: nothing else shows that somebody gets in.
    const ending = { ...options, from: await used(passkeys), keepOpeners: [second] };
    expect(await replaceRootKey(crypto, ending)).toEqual({ ok: false, step: "opener_ends" });
    const unknown = { ...options, from: await used(passkeys), keepOpeners: [first, "ab"] };
    expect(await replaceRootKey(crypto, unknown)).toEqual({ ok: false, step: "list_mismatch" });
    expect(await signsIn(stolen)).toBe("signed in");

    const from = await used(passkeys);
    expect(await replaceRootKey(crypto, { ...options, from, keepOpeners: [first] })).toEqual({
      ...{ ok: true, at: expect.any(Number), only_openers: true },
      backups: { behind: 0, unverified: 0 },
    });
    expect(from.secret).toEqual(new Uint8Array(32));
    expect(await readOpeners(crypto, settings(store))).toMatchObject({
      openers: [{ name: "one", opened: true }],
    });
    expect(await signsIn(passkeys)).toBe("signed in");
    expect(await signsIn(stolen)).toBe("closed");
    expect(await signsIn(words)).toBe("replaced");
    expect(await openRootKeyFrom(crypto, settings(store), await used(passkeys))).toMatchObject({
      ok: true,
    });
  });

  test("is the same one when a change that did not get through is signed again", async () => {
    const { store, passkeys, lost: other, first, second } = await withTwo();
    const bodies: string[] = [];
    const cut: FetchFunction = (url, init) => {
      if (!url.endsWith("/root-key-changes")) return fetch(url, init);
      bodies.push(String(init.body));
      return lost();
    };
    const options = { newPhrase: null, keep: [], keepOpeners: [first, second] };
    const from = await used(passkeys);
    const waits = await replaceRootKey(crypto, { ...settings(store, cut), ...options, from });
    expect(waits).toMatchObject({ step: "waiting", only_openers: true });
    // Nobody but the passkeys can open the new root key by now, and either of them can.
    const again = { ...options, keepOpeners: [second], from: await used(other) };
    expect(await replaceRootKey(crypto, { ...settings(store), ...again })).toMatchObject({
      ok: true,
      only_openers: true,
    });
    expect(bodies).toHaveLength(1);
    expect(await signsIn(other)).toBe("signed in");
    expect(await signsIn(passkeys)).toBe("closed");
  });

  test("is not signed again by a passkey that the change which waits did not keep", async () => {
    const { store, passkeys, lost: other, first, second } = await withTwo();
    const cut: FetchFunction = (url, init) =>
      url.endsWith("/root-key-changes") ? lost() : fetch(url, init);
    const options = { newPhrase: null, keep: [], keepOpeners: [first] };
    const from = await used(passkeys);
    const waits = await replaceRootKey(crypto, { ...settings(store, cut), ...options, from });
    expect(waits).toMatchObject({ step: "waiting" });
    // It opens the account all the same, so it is not `closed`.
    const again = { ...options, keepOpeners: [first, second], from: await used(other) };
    expect(await replaceRootKey(crypto, { ...settings(store), ...again })).toEqual({
      ok: false,
      step: "not_chosen",
    });
  });

  test("can have new words and take the passkeys along", async () => {
    const { store, passkeys, lost: ended, first, words } = await withTwo();
    const newPhrase = crypto.generateRootKey().phrase();
    const options = { ...settings(store), from: words, newPhrase, keep: [], keepOpeners: [first] };
    expect(await replaceRootKey(crypto, options)).toMatchObject({ ok: true, only_openers: false });
    expect(await signsIn(newPhrase)).toBe("signed in");
    expect(await signsIn(passkeys)).toBe("signed in");
    expect(await signsIn(ended)).toBe("closed");

    // Whoever has no words opens the old key with a passkey, also with one that goes.
    const last = crypto.generateRootKey().phrase();
    const alone = { newPhrase: last, from: await used(passkeys), keepOpeners: [] };
    expect(await replaceRootKey(crypto, { ...options, ...alone })).toMatchObject({ ok: true });
    expect(await signsIn(last)).toBe("signed in");
    expect(await signsIn(passkeys)).toBe("closed");
  });
});

describe("a new root key with an opener of its own", () => {
  /** A key file that no account knows. Each call reads the file again. */
  function keyFile() {
    const { bytes } = newKeyFile(crypto, "Keep this file.");
    return () => {
      const read = openKeyFile(crypto, bytes);
      if (read === null) throw new Error("no key in the file");
      return read;
    };
  }
  type KeyFile = ReturnType<typeof keyFile>;

  /** The file as what comes with the change of `account`. */
  const adding = (file: KeyFile, account: Uint8Array) => {
    const { secret, name } = file();
    return { passkey: { id: null, account, secret }, name };
  };

  async function signsIn(passkey: OpenedPasskey | ReturnType<KeyFile>) {
    const store = new MemorySecretStore();
    const result = await signInWithPasskey(crypto, { ...settings(store), passkey });
    if (!result.ok) return result.step;
    await finalizeAccount(crypto, store, hub.rootKey, result.record);
    return store;
  }

  async function held(store: SecretStore) {
    const rootKey = await loadRootKey(crypto, store);
    if (rootKey === null) throw new Error("the device holds no root key");
    return rootKey;
  }

  /** Blocks the device of `store` from the new one of `by`, which only pauses it. */
  async function pauses(by: SecretStore, rootKey: RootKey, store: SecretStore) {
    const session = await loadSession(crypto, store, hub.rootKey);
    const device = toHex(session?.deviceKeyId ?? new Uint8Array());
    expect(await blockDevice(crypto, { ...settings(by), rootKey, device })).toMatchObject({
      dueAt: expect.any(Number),
    });
    rootKey.dispose();
  }

  const alone = { newPhrase: null, keep: [], keepOpeners: [] };
  const paused = (answer: { ok: boolean; step?: string; error?: unknown }) =>
    answer.error instanceof ApiProblem && answer.error.is("device_paused");
  const onChange =
    (instead: FetchFunction): FetchFunction =>
    (url, init) =>
      (url.endsWith("/root-key-changes") ? instead : fetch)(url, init);

  test("wins the account back on a paused device whose only passkey somebody took", async () => {
    const { store, account, passkeys } = await withPasskey();
    const proven = { ...settings(store), passkey: await used(passkeys) };
    expect(await provePasskey(crypto, proven)).toMatchObject(done);
    const thief = await signsIn(await used(passkeys));
    if (typeof thief === "string") throw new Error(thief);
    const taken = await openRootKeyFrom(crypto, settings(thief), await used(passkeys));
    if (!taken.ok) throw new Error(taken.step);
    await pauses(thief, taken.rootKey, store);

    const file = keyFile();
    // A list of its own the hub does not take from a paused device.
    const read = await readOpeners(crypto, settings(store));
    const mine = await openRootKeyFrom(crypto, settings(store), await used(passkeys));
    if (!read.ok || !mine.ok) throw new Error("a paused device reads its openers");
    const added = await signOpeners(crypto, {
      ...settings(store),
      ...{ rootKey: mine.rootKey, openedBy: mine.opener, before: read.list, remove: [] },
      add: adding(file, account),
    });
    mine.rootKey.dispose();
    if (!added.ok) throw new Error(added.step);
    const refused = await sendOpeners(crypto, { ...settings(store), list: added.list });
    expect(paused(refused)).toBe(true);

    const [from, add] = [await used(passkeys), adding(file, account)];
    expect(await replaceRootKey(crypto, { ...settings(store), ...alone, from, add })).toMatchObject(
      { ok: true, only_openers: true },
    );
    expect([from.secret, add.passkey.secret]).toEqual([new Uint8Array(32), new Uint8Array(32)]);
    expect(await readOpeners(crypto, settings(store))).toMatchObject({
      openers: [{ name: file().name, opened: true }],
    });
    expect(await signsIn(await used(passkeys))).toBe("closed");
    expect(await signsIn(file())).toBeInstanceOf(MemorySecretStore);
    expect(await readOpeners(crypto, settings(thief))).toMatchObject({ ok: false });
  });

  test("takes the place of the one that a paused device holds itself", async () => {
    const { store, account } = await newAccount();
    // Somebody copied the root key out of the device.
    const thief = new MemorySecretStore();
    const copied = (await held(store)).phrase();
    const signedIn = await signInWithPhrase(crypto, { ...settings(thief), phrase: copied });
    if (!signedIn.ok) throw new Error(signedIn.step);
    await finalizeAccount(crypto, thief, hub.rootKey, signedIn.record);
    await pauses(thief, await held(store), store);

    const change = { ...settings(store), ...alone };
    const none = { ...change, from: await held(store) };
    expect(await replaceRootKey(crypto, none)).toEqual({ ok: false, step: "opener_ends" });
    const other = { ...change, from: await held((await newAccount()).store) };
    const file = keyFile();
    expect(await replaceRootKey(crypto, { ...other, add: adding(file, account) })).toEqual({
      ...{ ok: false, step: "other_root_key", which: "old" },
    });
    expect(await holdsRootKey(store)).toBe(true);

    const from = await held(store);
    const result = await replaceRootKey(crypto, { ...change, from, add: adding(file, account) });
    expect(result).toMatchObject({ ok: true, only_openers: true });
    expect(() => from.phrase()).toThrow();
    expect(await holdsRootKey(store)).toBe(false);
    expect(await signsIn(file())).toBeInstanceOf(MemorySecretStore);
  });

  test("does nothing before its opener opened it", async () => {
    const { store, account } = await newAccount();
    const passkeys = memoryPasskeys();
    const made = await passkeys.create({ account, name: "alice", existing: [] });
    if (!made.ok || made.secret === null) throw new Error("no passkey");
    let sent = 0;
    const counting = onChange((url, init) => {
      sent += 1;
      return fetch(url, init);
    });
    const change = { ...settings(store, counting), ...alone };
    const { id, secret } = made;
    const untried = { passkey: { id, account, secret }, name: "one" };
    const tooEarly = { ...change, from: await held(store), add: untried };
    await expect(replaceRootKey(crypto, tooEarly)).rejects.toThrow();
    // The app ends right before the change is stored.
    const full: SecretStore = {
      get: (name) => store.get(name),
      set: (name, value) => store.set(name, value),
      delete: (name) => store.delete(name),
      replace: async (name, before, after) => {
        if (name === "account") throw new Error("full");
        return store.replace(name, before, after);
      },
    };
    const { id: usedId, secret: usedSecret } = await used(passkeys);
    const tried = { passkey: { id: usedId, account, secret: usedSecret }, name: "one" };
    const cut = { ...change, store: full, from: await held(store), add: tried };
    await expect(replaceRootKey(crypto, cut)).rejects.toThrow("full");

    expect(sent).toBe(0);
    expect(await readAccountRecord(store)).toMatchObject({ rootKey: "held", replacing: false });
    expect(await signsIn(await used(passkeys))).toBe("closed");
  });

  test.each(["request", "answer"])("goes on at the next start after a lost %s", async (what) => {
    const { store, account } = await newAccount();
    const file = keyFile();
    const cut = onChange(async (url, init) => {
      if (what === "answer") expect((await fetch(url, init)).status).toBe(201);
      return lost();
    });
    // Nor does the directory answer any more.
    let isCut = false;
    const offline: FetchFunction = (url, init) => {
      isCut ||= url.endsWith("/root-key-changes");
      return isCut && !url.endsWith("/root-key-changes") ? lost() : cut(url, init);
    };
    const change = { ...settings(store, offline), ...alone, from: await held(store) };
    const waits = await replaceRootKey(crypto, { ...change, add: adding(file, account) });
    expect(waits).toMatchObject({ step: "waiting", only_openers: true });
    // The old one still lies on the device, and the new one nowhere but sealed.
    expect(await readAccountRecord(store)).toMatchObject({ rootKey: "held", replacing: true });
    expect(await signsIn(file())).toEqual(
      what === "answer" ? expect.any(MemorySecretStore) : "no_account",
    );

    expect(await resumeReplacement(crypto, settings(store))).toMatchObject({
      ...{ ok: true, only_openers: true },
    });
    expect(await holdsRootKey(store)).toBe(false);
    expect(await readOpeners(crypto, settings(store))).toMatchObject({
      openers: [{ opened: true }],
    });
    expect(await signsIn(file())).toBeInstanceOf(MemorySecretStore);
  });

  test("leaves the old one in place once the hub can no longer take it", async () => {
    const { store, account } = await newAccount();
    const file = keyFile();
    // The clock is right until the last read before the change is signed.
    let behind = 0;
    let isCut = false;
    const late: FetchFunction = (url, init) => {
      if (url.includes("/key-standings/")) behind = 86_710;
      isCut ||= url.endsWith("/root-key-changes");
      return isCut ? lost() : fetch(url, init);
    };
    const clock = () => unixSeconds(systemClock() - behind);
    const change = { ...settings(store, late), ...alone, clock, from: await held(store) };
    const waits = await replaceRootKey(crypto, { ...change, add: adding(file, account) });
    expect(waits).toMatchObject({ step: "waiting" });
    expect(await resumeReplacement(crypto, settings(store))).toMatchObject({ step: "expired" });
    expect(await readAccountRecord(store)).toMatchObject({ rootKey: "held", replacing: false });
    expect(await signsIn(file())).toBe("no_account");
  });

  test("does not take an opener for new that the account has", async () => {
    const { store, account, passkeys } = await withPasskey();
    const { id, secret } = await used(passkeys);
    const known = { passkey: { id, account, secret }, name: "again" };
    const change = { ...settings(store), ...alone, from: await held(store), add: known };
    expect(await replaceRootKey(crypto, change)).toEqual({ ok: false, step: "opener_known" });
    expect(await readAccountRecord(store)).toMatchObject({ rootKey: "held", replacing: false });
  });

  test("is signed again with its opener after a refusal, and with no other alone", async () => {
    const { store, account } = await newAccount();
    const [file, second] = [keyFile(), keyFile()];
    const refusing = onChange(async () => Response.json({ code: "revoked" }, { status: 409 }));
    const change = async (add: KeyFile, fetch?: FetchFunction) =>
      replaceRootKey(crypto, {
        ...{ ...settings(store, fetch), ...alone },
        ...{ from: await held(store), add: adding(add, account) },
      });
    expect(await change(file, refusing)).toMatchObject({ step: "waiting" });
    expect(await change(second)).toEqual({ ok: false, step: "not_chosen" });
    expect(await change(file)).toMatchObject({ ok: true });
    expect(await signsIn(second())).toBe("no_account");
    expect(await signsIn(file())).toBeInstanceOf(MemorySecretStore);
  });

  async function onlyId(store: SecretStore): Promise<string> {
    const read = await readOpeners(crypto, settings(store));
    if (!read.ok || read.openers[0] === undefined) throw new Error("no opener on the list");
    return toHex(read.openers[0].id);
  }

  /** A hub that says no to a change, and takes it right before the next one after all. */
  function late(): FetchFunction {
    let first: (() => Promise<Response>) | null = null;
    return onChange(async (url, init) => {
      if (first === null) {
        first = () => fetch(url, init);
        return Response.json({ code: "revoked" }, { status: 409 });
      }
      expect((await first()).status).toBe(201);
      return fetch(url, init);
    });
  }

  test("brings no other opener after a refusal, or that one might open nothing", async () => {
    const { store, account, passkeys } = await withPasskey();
    const id = await onlyId(store);
    const options = { ...settings(store, late()), ...alone };
    const kept = { ...options, keepOpeners: [id] };
    expect(await replaceRootKey(crypto, { ...kept, from: await used(passkeys) })).toMatchObject({
      step: "waiting",
    });
    const file = keyFile();
    const another = { ...options, from: await used(passkeys), add: adding(file, account) };
    expect(await replaceRootKey(crypto, another)).toEqual({ ok: false, step: "not_chosen" });
    expect(await replaceRootKey(crypto, { ...kept, from: await used(passkeys) })).toMatchObject({
      ok: true,
    });
    expect(await signsIn(await used(passkeys))).toBeInstanceOf(MemorySecretStore);
  });

  test("does not leave out the opener that the refused change brought", async () => {
    const { store, account, passkeys } = await withPasskey();
    const id = await onlyId(store);
    const refusing = onChange(async () => Response.json({ code: "revoked" }, { status: 409 }));
    const kept = { ...settings(store), ...alone, keepOpeners: [id] };
    const file = keyFile();
    const both = async () => ({
      ...{ ...kept, from: await used(passkeys), add: adding(file, account) },
    });
    const refused = await replaceRootKey(crypto, {
      ...(await both()),
      ...settings(store, refusing),
    });
    expect(refused).toMatchObject({ step: "waiting" });
    expect(await replaceRootKey(crypto, { ...kept, from: await used(passkeys) })).toEqual({
      ...{ ok: false, step: "opener_left_out" },
    });
    expect(await replaceRootKey(crypto, await both())).toMatchObject({ ok: true });
    for (const opener of [await used(passkeys), file()]) {
      expect(await signsIn(opener)).toBeInstanceOf(MemorySecretStore);
    }
  });
});

test("a passkey adds another one and takes it off again, on a device without the root key", async () => {
  const { store, account, passkeys } = await withPasskey();
  const proven = await provePasskey(crypto, { ...settings(store), passkey: await used(passkeys) });
  expect(proven).toMatchObject({ ok: true });
  const change = async (
    on: SecretStore,
    by: MemoryPasskeys,
    { add = null, remove = [] }: Partial<Pick<OpenersChange, "add" | "remove">>,
  ) => {
    const read = await readOpeners(crypto, settings(on));
    const opened = await openRootKeyFrom(crypto, settings(on), await used(by));
    if (!read.ok || !opened.ok) throw new Error("no root key");
    const { rootKey, opener: openedBy } = opened;
    const next = { rootKey, openedBy, before: read.list, add, remove };
    const made = await signOpeners(crypto, { ...settings(on), ...next });
    rootKey.dispose();
    if (!made.ok) throw new Error(made.step);
    return sendOpeners(crypto, { ...settings(on), list: made.list });
  };
  const other = memoryPasskeys();
  const made = await other.create({ account, name: "alice", existing: [] });
  if (!made.ok || made.secret === null) throw new Error("no passkey");
  const add = { passkey: { id: made.id, account, secret: made.secret }, name: "two" };
  expect(await change(store, passkeys, { add })).toEqual(done);
  expect(made.secret).toEqual(new Uint8Array(32));

  const read = await readOpeners(crypto, settings(store));
  if (!read.ok) throw new Error(read.step);
  const [first, second] = ["one", "two"].map((name) => read.openers.find((o) => o.name === name));
  const { deviceKeyId } = (await loadSession(crypto, store, hub.rootKey)) ?? {};
  if (first === undefined || second === undefined || deviceKeyId === undefined) {
    throw new Error("not both are on the list");
  }
  expect(second).toMatchObject({
    ...{ opened: false, takenBy: toHex(deviceKeyId) },
    takenOn: expect.any(Number),
  });

  // The new one signs in, and a device that did so a moment ago removes none.
  const laptop = new MemorySecretStore();
  const options = { ...settings(laptop), passkey: await used(other) };
  const signedIn = await signInWithPasskey(crypto, options);
  if (!signedIn.ok) throw new Error(signedIn.step);
  await finalizeAccount(crypto, laptop, hub.rootKey, signedIn.record);
  const refused = await change(laptop, other, { remove: [toHex(first.id)] });
  const error = !refused.ok && refused.step === "read" ? refused.error : null;
  expect(error instanceof ApiProblem && error.is("device_too_new")).toBe(true);

  const itself = change(store, passkeys, { remove: [toHex(first.id)] });
  await expect(itself).rejects.toThrow("opener_ends");
  expect(await change(store, passkeys, { remove: [toHex(second.id)] })).toEqual(done);
  expect(await readOpeners(crypto, settings(laptop))).toMatchObject({
    openers: [{ name: "one", opened: true }],
  });
  const gone = { ...settings(laptop), passkey: await used(other) };
  expect(await openRootKeyFrom(crypto, settings(laptop), gone.passkey)).toEqual({
    ...{ ok: false, step: "closed" },
  });
});

describe("a device without a passkey at hand", () => {
  /** An account, and a second device of it that asks for a passkey of its own. */
  async function asking() {
    const first = await withPasskey();
    const laptop = new MemorySecretStore();
    const options = { ...settings(laptop), passkey: await used(first.passkeys) };
    const signedIn = await signInWithPasskey(crypto, options);
    if (!signedIn.ok) throw new Error(signedIn.step);
    await finalizeAccount(crypto, laptop, hub.rootKey, signedIn.record);
    const own = memoryPasskeys();
    const { account } = first;
    const made = await own.create({ account, name: "alice", existing: [] });
    if (!made.ok || made.secret === null) throw new Error("no passkey");
    const passkey = { id: made.id, account, secret: made.secret };
    expect(await requestPasskey(crypto, { ...settings(laptop), passkey, name: "two" })).toEqual(
      done,
    );
    expect(made.secret).toEqual(new Uint8Array(32));
    return { ...first, laptop, own, signedIn, device: toHex(signedIn.session.deviceKeyId) };
  }

  const requests = async (store: SecretStore, fetch?: FetchFunction) => {
    const read = await readOpeners(crypto, settings(store, fetch));
    if (!read.ok) throw new Error(read.step);
    return read.requests;
  };

  /** Agrees on the device of `store`, which still holds the root key. */
  async function agree(store: SecretStore, fetch?: FetchFunction) {
    const read = await readOpeners(crypto, settings(store));
    const rootKey = await loadRootKey(crypto, store);
    const add = read.ok ? read.requests[0] : undefined;
    if (!read.ok || rootKey === null || add === undefined) throw new Error("nobody asks");
    const change = { rootKey, openedBy: null, before: read.list, add, remove: [] };
    const signed = await signOpeners(crypto, { ...settings(store, fetch), ...change });
    rootKey.dispose();
    return signed;
  }

  test("asks another one, and its passkey opens the account after the yes", async () => {
    const { store, laptop, own, device } = await asking();
    const asked = [{ device, opener: { name: "two" }, recordedAt: expect.any(Number) }];
    expect(await requests(store)).toMatchObject(asked);
    expect(await requests(laptop)).toMatchObject(asked);
    const open = async () => openRootKeyFrom(crypto, settings(laptop), await used(own));
    expect(await open()).toEqual({ ok: false, step: "closed" });

    const signed = await agree(store);
    if (!signed.ok) throw new Error(signed.step);
    expect(await sendOpeners(crypto, { ...settings(store), list: signed.list })).toEqual(done);
    expect(await requests(store)).toEqual([]);
    expect(await open()).toMatchObject(done);
    const read = await readOpeners(crypto, settings(laptop));
    // The list stands in the order of random ids.
    const listed = read.ok ? read.openers.map(({ name }) => name).sort() : [];
    expect(listed).toEqual(["one", "two"]);
    expect(read.ok && read.openers.find(({ name }) => name === "two")).toMatchObject({
      opened: true,
    });
  });

  test("gets a no, and while it is new it ends no request but its own", async () => {
    const { store, laptop, account, passkeys, device } = await asking();
    const end = (on: SecretStore, device: string) =>
      endPasskeyRequest(crypto, { ...settings(on), device });
    const ask = async (on: SecretStore) => {
      const made = await passkeys.create({ account, name: "alice", existing: [] });
      if (!made.ok || made.secret === null) throw new Error("no passkey");
      const passkey = { id: made.id, account, secret: made.secret };
      expect(await requestPasskey(crypto, { ...settings(on), passkey, name: "three" })).toEqual(
        done,
      );
    };
    expect(await end(store, device)).toEqual(done);
    expect(await requests(laptop)).toEqual([]);

    await ask(store);
    const [asked] = await requests(laptop);
    if (asked === undefined) throw new Error("nobody asks");
    const refused = await end(laptop, asked.device);
    const error = !refused.ok && refused.step === "read" ? refused.error : null;
    expect(error instanceof ApiProblem && error.is("device_too_new")).toBe(true);
    await ask(laptop);
    expect(await requests(store)).toHaveLength(2);
    expect(await end(laptop, device)).toEqual(done);
    expect(await requests(store)).toEqual([asked]);
  });

  test("is not taken for another one, and its request ends when it signs out", async () => {
    const { store, account, signedIn } = await asking();
    const { deviceKeyId } = (await loadSession(crypto, store, hub.rootKey)) ?? {};
    if (deviceKeyId === undefined) throw new Error("not signed in");
    const underOther = answering("/identity/openers", (body) => ({
      ...body,
      requests: (body["requests"] as object[]).map((one) => ({
        ...one,
        device: toHex(deviceKeyId),
      })),
    }));
    expect(await requests(store, underOther)).toEqual([]);

    // The person reads the question while the other device signs out.
    const leaves: FetchFunction = async (url, init) => {
      if (url.includes("/key-standings/")) {
        const { body } = signedIn.session.signOut(systemClock());
        const path = { account: toHex(account) };
        await signedIn.client.post("/identity/accounts/{account}/sign-outs", { path, body });
      }
      return fetch(url, init);
    };
    // What the hub said while it still acted, which holds for a day by its own words.
    const before = new Map<string, string>();
    const keeps: FetchFunction = async (url, init) => {
      const answer = await fetch(url, init);
      before.set(url, await answer.clone().text());
      return answer;
    };
    expect(await requests(store, keeps)).toHaveLength(1);
    const again: FetchFunction = async (url, init) => {
      const kept = before.get(url);
      return kept === undefined
        ? fetch(url, init)
        : new Response(kept, { headers: { "content-type": "application/json" } });
    };
    expect(await requests(store, again)).toHaveLength(1);
    expect(await agree(store, leaves)).toMatchObject({ ok: false, step: "unverified" });
    // This device saw the end, so the hub cannot take it back.
    expect(await requests(store, again)).toEqual([]);
  });
});

test("no list of an account takes in a passkey that was made for another one", async () => {
  const { store, passkeys } = await newAccount();
  const account = new Uint8Array(16).fill(9);
  const made = await passkeys.create({ account, name: "alice", existing: [] });
  if (!made.ok || made.secret === null) throw new Error("no passkey");
  const passkey = { id: made.id, account, secret: made.secret };
  const options = { ...settings(store), passkey, name: "one", before: null, replaces: [] };
  expect(await signPasskey(crypto, options)).toEqual({ ok: false, step: "not_signed_in" });
});

test("a passkey made again takes the place of the one that does not open", async () => {
  const made = await withPasskey();
  const { store } = made;
  const read = await readOpeners(crypto, settings(store));
  if (!read.ok) throw new Error(read.step);
  const replaces = read.openers.map(({ id }) => toHex(id));
  const list = await signed(made, replaces);
  // A list that was signed for the same place is another one.
  const late = await signed(made, []);
  expect(await sendOpeners(crypto, { ...settings(store), list })).toEqual({ ok: true });
  const refused = await sendOpeners(crypto, { ...settings(store), list: late });
  const error = !refused.ok && refused.step === "read" ? refused.error : null;
  expect(error instanceof ApiProblem && error.is("broken_chain")).toBe(true);
  const now = await readOpeners(crypto, settings(store));
  if (!now.ok) throw new Error(now.step);
  expect(now.openers).toHaveLength(1);
  expect(now).not.toEqual(read);
  // A hub that goes back to an older list, or to none, is wrong.
  for (const openers of [read.list, null]) {
    const older: FetchFunction = async () => Response.json({ openers, notes: [] });
    expect(await readOpeners(crypto, settings(store, older))).toEqual({
      ...{ ok: false, step: "unverified", code: "broken_chain" },
    });
  }
  expect(await readOpeners(crypto, settings(store))).toEqual(now);
});

test("an answer that another tab overtook is asked for again, and not taken for a lie", async () => {
  const made = await withPasskey();
  const { store } = made;
  const list = await signed(made);
  await deleteViewerState(store);
  let asked = 0;
  const slow: FetchFunction = async (url, init) => {
    const answer = await fetch(url, init);
    asked += 1;
    if (asked === 1) expect(await sendOpeners(crypto, { ...settings(store), list })).toEqual(done);
    return answer;
  };
  const read = await readOpeners(crypto, settings(store, slow));
  expect(read.ok && read.list === list.openers).toBe(true);
  expect(asked).toBe(2);
});

test("a tab that still has the old root key does not put its list in the place of a newer one", async () => {
  const made = await withPasskey();
  const { store, passkeys } = made;
  const read = await readOpeners(crypto, settings(store));
  if (!read.ok) throw new Error(read.step);
  const [first] = read.openers.map(({ id }) => toHex(id));
  const list = await signed({ ...made, passkeys: memoryPasskeys() });
  let newer: Uint8Array | null = null;
  // Another tab makes a new root key right after the hub took the list of this one.
  const overtaken: FetchFunction = async (url, init) => {
    const answer = await fetch(url, init);
    const from = await used(passkeys);
    const change = { from, newPhrase: null, keep: [], keepOpeners: [first ?? ""] };
    expect(await replaceRootKey(crypto, { ...settings(store), ...change })).toMatchObject(done);
    expect(await readOpeners(crypto, settings(store))).toMatchObject(done);
    newer = await store.get("openers");
    return answer;
  };
  expect(await sendOpeners(crypto, { ...settings(store, overtaken), list })).toEqual(done);
  expect(newer).not.toBeNull();
  expect(await store.get("openers")).toEqual(newer);
});

test("a device that forgot the account takes the list as it is, also of another account", async () => {
  const one = await withPasskey();
  const other = await withPasskey();
  const seen = await one.store.get("openers");
  if (seen === null) throw new Error("no list was kept");
  await other.store.set("openers", seen);
  expect(await readOpeners(crypto, settings(other.store))).toMatchObject({
    list: other.list.openers,
  });
  await deleteViewerState(one.store);
  expect(await one.store.get("openers")).toBeNull();
});
