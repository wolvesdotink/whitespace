// Passkeys that open an account, against the real hub: the way from a new
// account to one that a passkey opens, signing in with it, and what a device
// does when the hub or the passkey is not the right one.

import { ApiProblem, type FetchFunction } from "@whitespace/api-client";
import {
  blockDevice,
  createAccount,
  finalizeAccount,
  loadCrypto,
  loadRootKey,
  loadSession,
  MemorySecretStore,
  openRootKeyFrom,
  provePasskey,
  readAccountRecord,
  readOpeners,
  type SecretStore,
  StoreOccupiedError,
  sendOpeners,
  signInWithPasskey,
  signPasskey,
  toHex,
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
    ...{ ok: true, openers: [], list: null },
    holdsRootKey: true,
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

  // This device holds a newer root key than the one that the hub still hands out.
  const newer = jest
    .spyOn(crypto, "restoreRootKey")
    .mockImplementation(() => crypto.generateRootKey());
  expect(await prove(fetch)).toMatchObject({ step: "unverified", code: "root_key_changed" });
  newer.mockRestore();
  expect(await holdsRootKey(store)).toBe(true);
  expect(await prove(fetch)).toMatchObject({ ok: true });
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
    const options = { ...settings(store, older), newest: now.list };
    expect(await readOpeners(crypto, options)).toEqual({
      ...{ ok: false, step: "unverified", code: "broken_chain" },
    });
  }
  expect(await readOpeners(crypto, { ...settings(store), newest: now.list })).toEqual(now);
});
