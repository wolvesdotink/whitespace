import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  deleteViewerState,
  loadCrypto,
  loadViewerState,
  MemorySecretStore,
  type SecretStore,
  saveViewerState,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { hexOf, loadFixture } from "./helpers.ts";

const f = loadFixture();

let crypto: WhitespaceCrypto;
beforeAll(async () => {
  crypto = await loadCrypto();
});

test.each([
  ["a Uint8Array", (bytes: number[]) => new Uint8Array(bytes)],
  // `Buffer.slice` returns a view of the same memory, not a copy.
  ["a Node Buffer", (bytes: number[]) => Buffer.from(bytes)],
])("the memory store keeps copies of %s", async (_, make) => {
  const store = new MemorySecretStore();
  const value = make([1, 2, 3]);
  await store.set("account", value);
  value.fill(9);
  const read = await store.get("account");
  expect([...(read ?? [])]).toEqual([1, 2, 3]);
  read?.fill(0);
  expect([...((await store.get("account")) ?? [])]).toEqual([1, 2, 3]);
  await store.delete("account");
  expect(await store.get("account")).toBeNull();
  expect(JSON.stringify(store)).toBe('{"type":"MemorySecretStore"}');
});

test("a set that fails to copy keeps the old value", async () => {
  const store = new MemorySecretStore();
  await store.set("account", new Uint8Array([1, 2, 3]));
  const broken = new Proxy(new Uint8Array([4, 5, 6]), {
    get(target, key, receiver) {
      if (key === "length") throw new Error("no length");
      return Reflect.get(target, key, receiver) as unknown;
    },
  });
  await expect(store.set("account", broken)).rejects.toThrow();
  expect([...((await store.get("account")) ?? [])]).toEqual([1, 2, 3]);
});

test("replace changes a value only when it is the one expected", async () => {
  const store = new MemorySecretStore();
  const a = new Uint8Array([1, 2, 3]);
  const b = new Uint8Array([4, 5, 6]);
  // Create only if absent.
  expect(await store.replace("account", null, a)).toBe(true);
  expect(await store.replace("account", null, b)).toBe(false);
  // Replace only the value read, compared byte for byte.
  expect(await store.replace("account", new Uint8Array([1, 2, 4]), b)).toBe(false);
  expect(await store.replace("account", new Uint8Array([1, 2]), b)).toBe(false);
  expect(await store.replace("account", new Uint8Array([1, 2, 3]), b)).toBe(true);
  expect([...((await store.get("account")) ?? [])]).toEqual([4, 5, 6]);
  // The store kept a copy, so wiping the argument changes nothing.
  b.fill(0);
  expect([...((await store.get("account")) ?? [])]).toEqual([4, 5, 6]);
  // Remove only the value read.
  expect(await store.replace("account", a, null)).toBe(false);
  expect(await store.replace("account", new Uint8Array([4, 5, 6]), null)).toBe(true);
  expect(await store.get("account")).toBeNull();
  expect(await store.replace("account", new Uint8Array([4, 5, 6]), null)).toBe(false);
});

test("of two replaces that expect the same value, one succeeds", async () => {
  const store = new MemorySecretStore();
  const results = await Promise.all([
    store.replace("account", null, new Uint8Array([1])),
    store.replace("account", null, new Uint8Array([2])),
  ]);
  expect(results.filter(Boolean)).toHaveLength(1);
});

test("a replace that fails to copy changes nothing", async () => {
  const store = new MemorySecretStore();
  await store.set("account", new Uint8Array([1, 2, 3]));
  const broken = new Proxy(new Uint8Array([4, 5, 6]), {
    get(target, key, receiver) {
      if (key === "length") throw new Error("no length");
      return Reflect.get(target, key, receiver) as unknown;
    },
  });
  await expect(store.replace("account", new Uint8Array([1, 2, 3]), broken)).rejects.toThrow();
  expect([...((await store.get("account")) ?? [])]).toEqual([1, 2, 3]);
});

test("the viewer state round trips through a store", async () => {
  const store = new MemorySecretStore();
  expect(await loadViewerState(crypto, store, f.hubRootKey, () => f.now)).toBeNull();
  const state = crypto.createViewerState(f.hubRootKey, () => f.now);
  for (const certificate of f.hubKeyCertificates) state.addHubKeyCertificate(certificate);
  await saveViewerState(store, state);
  const restored = await loadViewerState(crypto, store, f.hubRootKey, () => f.now);
  expect(restored?.clockFloor).toBe(f.now);
  expect(hexOf(restored?.exportForDeviceStorage() ?? new Uint8Array())).toBe(
    hexOf(state.exportForDeviceStorage()),
  );
});

test("a state from before an update loads, and a page from before it cannot replace what is saved then", async () => {
  // Written by the last version that stored a state without root key changes.
  const old = new Uint8Array(readFileSync(join(__dirname, "fixtures", "viewer-state-v1.bin")));
  const store = new MemorySecretStore();
  const load = () => loadViewerState(crypto, store, f.hubRootKey, () => f.now);
  await store.set("viewer-state", old);
  const state = await load();
  if (state === null) throw new Error("the state did not load");
  expect(state.pinnedRootKey(f.account)).toEqual(f.accountRootKey);
  expect(state.knowsRevocation(f.account, f.revoked.deviceKeyId)).toBe(true);
  await saveViewerState(store, state);
  expect(await store.get("viewer-state")).toBeNull();

  // The page from before the update saves under the name it knows.
  const empty = crypto.createViewerState(f.hubRootKey, () => f.now);
  await store.set("viewer-state", empty.exportForDeviceStorage());
  expect((await load())?.knowsRevocation(f.account, f.revoked.deviceKeyId)).toBe(true);
  await deleteViewerState(store);
  expect(await load()).toBeNull();
});

test("saving wipes the exported bytes after the store copies them", async () => {
  const kept: Uint8Array[] = [];
  const store = new MemorySecretStore();
  const spy: SecretStore = {
    get: (name) => store.get(name),
    delete: (name) => store.delete(name),
    replace: (name, expected, next) => store.replace(name, expected, next),
    set: async (name, value) => {
      kept.push(value);
      await store.set(name, value);
    },
  };
  await saveViewerState(
    spy,
    crypto.createViewerState(f.hubRootKey, () => f.now),
  );
  expect(kept).toHaveLength(1);
  expect(kept[0]?.every((b) => b === 0)).toBe(true);
  expect((await store.get("viewer-state-2"))?.some((b) => b !== 0)).toBe(true);
});
