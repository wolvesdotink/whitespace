import {
  loadCrypto,
  loadRootKey,
  loadSession,
  loadViewerState,
  MemorySecretStore,
  saveRootKey,
  saveSession,
  saveViewerState,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { hexOf, loadFixture } from "./helpers.ts";

const f = loadFixture();

let crypto: WhitespaceCrypto;
beforeAll(async () => {
  crypto = await loadCrypto();
});

test("the memory store keeps copies", async () => {
  const store = new MemorySecretStore();
  const value = new Uint8Array([1, 2, 3]);
  await store.set("session", value);
  value.fill(9);
  const read = await store.get("session");
  expect([...(read ?? [])]).toEqual([1, 2, 3]);
  read?.fill(0);
  expect([...((await store.get("session")) ?? [])]).toEqual([1, 2, 3]);
  await store.delete("session");
  expect(await store.get("session")).toBeNull();
  expect(JSON.stringify(store)).toBe('{"type":"MemorySecretStore"}');
});

test("keys and the viewer state round trip through a store", async () => {
  const store = new MemorySecretStore();
  expect(await loadSession(crypto, store, f.hubRootKey)).toBeNull();

  const root = crypto.generateRootKey();
  const session = crypto.generateSession(f.account, f.hubRootKey);
  const state = crypto.createViewerState(f.hubRootKey);
  for (const certificate of f.hubKeyCertificates) state.addHubKeyCertificate(certificate, f.now);
  await saveRootKey(store, root);
  await saveSession(store, session);
  await saveViewerState(store, state);

  expect(hexOf((await loadRootKey(crypto, store))?.keyId ?? new Uint8Array())).toBe(
    hexOf(root.keyId),
  );
  const loaded = await loadSession(crypto, store, f.hubRootKey);
  expect(hexOf(loaded?.deviceKeyId ?? new Uint8Array())).toBe(hexOf(session.deviceKeyId));
  const restored = await loadViewerState(crypto, store, f.hubRootKey, f.now);
  expect(restored?.clockFloor).toBe(f.now);
});

test("saving wipes the exported bytes after the store copies them", async () => {
  const kept: Uint8Array[] = [];
  const store = new MemorySecretStore();
  const spy = {
    get: (name: "session") => store.get(name),
    delete: (name: "session") => store.delete(name),
    set: async (name: "session", value: Uint8Array) => {
      kept.push(value);
      await store.set(name, value);
    },
  };
  await saveSession(spy, crypto.generateSession(f.account, f.hubRootKey));
  expect(kept).toHaveLength(1);
  expect(kept[0]?.every((b) => b === 0)).toBe(true);
  expect((await store.get("session"))?.some((b) => b !== 0)).toBe(true);
});
