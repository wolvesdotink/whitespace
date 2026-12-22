// Replacing the recovery phrase and blocking a device, against the real hub.

import { ApiProblem, createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  blockDevice,
  createAccount,
  finalizeAccount,
  type ListedDevice,
  loadCrypto,
  loadRootKey,
  loadSession,
  MemorySecretStore,
  prepareReplacement,
  type SecretStore,
  signInWithPhrase,
  toHex,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";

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

/** A signed-in device's store, or the step at which its sign-in ended. */
async function signIn(handle: string, phrase: string): Promise<MemorySecretStore | string> {
  const store = new MemorySecretStore();
  const result = await signInWithPhrase(crypto, { ...settings(store), handle, phrase });
  if (!result.ok) return result.step;
  await finalizeAccount(crypto, store, hub.rootKey, result.record);
  return store;
}

let accounts = 0;

/** An account with the device that made it and two more, which are new. */
async function threeDevices() {
  const first = new MemorySecretStore();
  const created = await createAccount(crypto, settings(first));
  if (!created.ok) throw new Error(created.step);
  await finalizeAccount(crypto, first, hub.rootKey, created.record);
  const phrase = (await loadRootKey(crypto, first))?.phrase() ?? "";
  const handle = `phrase.replaced${++accounts}`;
  const body = { handle, display_name: "Someone" };
  expect(await created.client.put("/profiles/me", { body })).toMatchObject({ ok: true });
  const [tablet, laptop] = [await signIn(handle, phrase), await signIn(handle, phrase)];
  if (typeof tablet === "string" || typeof laptop === "string") throw new Error("not signed in");
  return { first, tablet, laptop, phrase, handle };
}

async function deviceId(store: SecretStore): Promise<string> {
  const session = await loadSession(crypto, store, hub.rootKey);
  return toHex(session?.deviceKeyId ?? new Uint8Array());
}

/** What the hub says to a signed read by the device: `ok` or the code. */
async function acts(store: SecretStore): Promise<string | null> {
  const session = await loadSession(crypto, store, hub.rootKey);
  if (session === null) return "signed out";
  const client = createApiClient({ ...settings(store), signer: session.signer() });
  const read = await client.get("/profiles/me");
  if (read.ok) return "ok";
  return read.error instanceof ApiProblem ? read.error.read().code : read.error.kind;
}

const lost = () => Promise.reject(new TypeError("cut"));

test("the list is read page by page, and a new device learns from when it can", async () => {
  const { first, tablet } = await threeDevices();
  // The first page ends after one device. The hub answers the next one.
  const short: FetchFunction = async (url, init) => {
    const response = await fetch(url, init);
    if (!url.endsWith("/keys")) return response;
    const [device] = ((await response.json()) as { devices: ListedDevice[] }).devices;
    return Response.json({ devices: [device], next_cursor: device?.key_id });
  };
  const paged = await prepareReplacement(crypto, settings(first, short));
  const whole = await prepareReplacement(crypto, settings(first));
  expect(paged).toEqual(whole);
  if (!whole.ok) throw new Error(whole.step);
  expect(whole.devices).toHaveLength(3);
  const id = await deviceId(tablet);
  const until = whole.devices.find((device) => device.key_id === id)?.new_until;
  expect(until).toEqual(expect.any(Number));
  expect(await prepareReplacement(crypto, settings(tablet))).toEqual({
    ok: false,
    step: "too_new",
    until,
  });
});

test("a device blocks another, at once or once it is no longer new", async () => {
  const { first, tablet, laptop, phrase } = await threeDevices();
  const block = async (from: SecretStore, to: SecretStore, fetch?: FetchFunction) =>
    blockDevice(crypto, { ...settings(from, fetch), phrase, device: await deviceId(to) });
  const cut: FetchFunction = async (url, init) => {
    await fetch(url, init);
    return lost();
  };
  expect(await block(first, laptop, cut)).toMatchObject({ ok: false, step: "revocation" });
  expect(await acts(laptop)).toBe("wrong_signer");
  expect(await block(first, laptop)).toEqual({ ok: true, endedAt: expect.any(Number) });
  expect(await block(tablet, first)).toEqual({ ok: true, dueAt: expect.any(Number) });
  expect(await acts(first)).toBe("device_paused");
  const other = { phrase: crypto.generateRootKey().phrase(), device: await deviceId(first) };
  expect(await blockDevice(crypto, { ...settings(tablet), ...other })).toMatchObject({
    step: "other_root_key",
  });
});
