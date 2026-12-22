// Replacing the recovery phrase and blocking a device, against the real hub.

import { ApiProblem, createApiClient, type FetchFunction } from "@whitespace/api-client";
import { fromBase64 } from "../src/bytes.ts";
import {
  blockDevice,
  createAccount,
  finalizeAccount,
  type ListedDevice,
  loadCrypto,
  loadRootKey,
  loadSession,
  loadViewerState,
  MemorySecretStore,
  openRootKey,
  prepareReplacement,
  readAccountRecord,
  replacePhrase,
  resumeReplacement,
  type SecretStore,
  signInWithPhrase,
  systemClock,
  toHex,
  unixSeconds,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { listedAsEnded } from "../src/phrase.ts";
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
  return { first, tablet, laptop, phrase, handle, next: crypto.generateRootKey().phrase() };
}

async function deviceId(store: SecretStore): Promise<string> {
  const session = await loadSession(crypto, store, hub.rootKey);
  return toHex(session?.deviceKeyId ?? new Uint8Array());
}

/** The entry of the device of `kept` in the list that the device of `store` reads. */
async function listed(store: SecretStore, kept: SecretStore): Promise<ListedDevice[]> {
  const prepared = await prepareReplacement(crypto, settings(store));
  if (!prepared.ok) throw new Error(prepared.step);
  const id = await deviceId(kept);
  return prepared.devices.filter((device) => device.key_id === id);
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

/** `hub` for every request but the change, for which it calls `instead`. */
const onChange =
  (instead: FetchFunction, rest: FetchFunction = fetch): FetchFunction =>
  (url, init) =>
    (url.endsWith("/root-key-changes") ? instead : rest)(url, init);

/** The browser's fetch, whose cache answers a repeated read of the directory. */
function caching(): FetchFunction {
  const held = new Map<string, Response>();
  return async (url, init) => {
    const kept = init.cache === "reload" ? undefined : held.get(url);
    const response = kept ?? (await fetch(url, init));
    if (url.includes("/directory/")) held.set(url, response.clone());
    return response.clone();
  };
}

const lost = () => Promise.reject(new TypeError("cut"));

/** A store whose write number `failing` rejects, counted from `arm`. */
class FailingStore extends MemorySecretStore {
  #left = 0;
  arm(failing: number) {
    this.#left = failing;
  }
  override replace(...args: Parameters<SecretStore["replace"]>): Promise<boolean> {
    return --this.#left === 0 ? Promise.reject(new Error("full")) : super.replace(...args);
  }
}

async function copyOf<S extends MemorySecretStore>(store: SecretStore, copy: S): Promise<S> {
  const record = await store.get("account");
  if (record !== null) await copy.set("account", record);
  return copy;
}

test.each([
  ["the hub recorded it", 0, () => onChange(lost)],
  [
    "the answer arrived",
    0,
    () => {
      let sent = false;
      const cut: FetchFunction = async (url, init) => {
        sent = true;
        await fetch(url, init);
        return lost();
      };
      return onChange(cut, (url, init) => (sent ? lost() : fetch(url, init)));
    },
  ],
  ["the new root key was in the record", 2, caching],
])("a replacement cut off before %s goes on with the next start", async (_, failing, transport) => {
  const { first, tablet, laptop, phrase, handle, next } = await threeDevices();
  const store = await copyOf(first, new FailingStore());
  const keep = await listed(store, tablet);
  store.arm(failing);
  const options = { ...settings(store, transport()), oldPhrase: phrase, newPhrase: next, keep };
  const cut = await replacePhrase(crypto, options).catch((error: Error) => error.message);
  expect(cut).toEqual(failing > 0 ? "full" : expect.objectContaining({ step: "waiting" }));
  expect(await readAccountRecord(store)).toMatchObject({ replacing: true });
  expect(await openRootKey(crypto, store, phrase)).toMatchObject({ ok: true });

  expect(await resumeReplacement(crypto, settings(store))).toEqual({ ok: true });
  expect(await readAccountRecord(store)).toMatchObject({
    replacing: false,
    rootKey: "phrase_only",
  });
  expect(await resumeReplacement(crypto, settings(store))).toBeNull();
  expect(await openRootKey(crypto, store, next)).toMatchObject({ ok: true });
  expect(await Promise.all([store, tablet, laptop].map(acts))).toEqual([
    "ok",
    "ok",
    "wrong_signer",
  ]);
  // The own feed verifies from the new root key, and what the ended device signed still does.
  const account = (await loadSession(crypto, store, hub.rootKey))?.account ?? new Uint8Array();
  const viewer = await loadViewerState(crypto, store, hub.rootKey);
  const reading = crypto.readPhrase(next);
  expect(viewer?.pinnedRootKey(account)).toEqual(reading.ok && reading.rootKey.verifyingKey);
  const served = await createApiClient(settings(store)).get(
    "/directory/accounts/{account}/root-key",
    { path: { account: toHex(account) } },
  );
  const change = served.ok ? toHex(fromBase64(served.data.changes[0] ?? "")) : "";
  expect(change).toContain(await deviceId(laptop));
  expect(await signIn(handle, phrase)).toBe("other_root_key");
  expect(await signIn(handle, next)).toBeInstanceOf(MemorySecretStore);

  // The kept device learns of it, and from then on knows the new phrase.
  const elsewhere = { ok: false, step: "replaced_elsewhere" };
  expect(await prepareReplacement(crypto, settings(tablet))).toEqual(elsewhere);
  expect(await openRootKey(crypto, tablet, next)).toMatchObject({ ok: true });
});

test("a replacement that cannot be right, or cannot be stored, sends nothing", async () => {
  const { first, tablet, phrase, next } = await threeDevices();
  const store = await copyOf(first, new FailingStore());
  let sent = 0;
  const counting = onChange(() => {
    sent++;
    return lost();
  });
  const keep = await listed(store, tablet);
  const other = crypto.generateRootKey().phrase();
  const right = { ...settings(store, counting), oldPhrase: phrase, newPhrase: next, keep };
  for (const [wrong, expected] of [
    [{ oldPhrase: "words" }, { step: "phrase", which: "old" }],
    [{ oldPhrase: other }, { step: "other_root_key", which: "old" }],
    [{ newPhrase: phrase }, { step: "other_root_key", which: "new" }],
    [
      { keep: keep.map((device) => ({ ...device, recorded_at: device.recorded_at - 1 })) },
      { step: "list_mismatch" },
    ],
  ] as const) {
    expect(await replacePhrase(crypto, { ...right, ...wrong })).toMatchObject(expected);
  }
  store.arm(1);
  await expect(replacePhrase(crypto, right)).rejects.toThrow("full");
  expect(await readAccountRecord(store)).toMatchObject({ replacing: false });
  expect(sent).toBe(0);
});

test("after a refusal the same new phrase is signed again, and no other", async () => {
  const { first, tablet, phrase, next } = await threeDevices();
  // The tablet is blocked after its standing was read.
  const device = await deviceId(tablet);
  const refused = onChange(async (url, init) => {
    const blocked = await blockDevice(crypto, { ...settings(first), phrase, device });
    expect(blocked).toMatchObject({ ok: true });
    return fetch(url, init);
  });
  const keep = await listed(first, tablet);
  const options = { ...settings(first), oldPhrase: phrase, newPhrase: next, keep };
  const answer = await replacePhrase(crypto, { ...options, fetch: refused });
  if (answer.ok || answer.step !== "waiting") throw new Error("not refused");
  expect(answer.error instanceof ApiProblem && answer.error.is("revoked")).toBe(true);
  const newPhrase = crypto.generateRootKey().phrase();
  expect(await replacePhrase(crypto, { ...options, newPhrase })).toMatchObject({ which: "new" });
  expect(await replacePhrase(crypto, options)).toMatchObject({ step: "list_mismatch" });
  expect(await replacePhrase(crypto, { ...options, keep: [] })).toEqual({ ok: true });
  expect(await openRootKey(crypto, first, next)).toMatchObject({ ok: true });
});

test("a stored change ends when another one was first, or when it is too old", async () => {
  const { first, tablet, phrase, next } = await threeDevices();
  const twin = await copyOf(first, new MemorySecretStore());
  const keep = await listed(first, tablet);
  const options = { oldPhrase: phrase, newPhrase: next, keep };

  // The clock is right until the last read before the change is signed.
  let behind = 0;
  const transport: FetchFunction = (url, init) => {
    if (url.endsWith(keep[0]?.key_id ?? "-")) behind = 86_710;
    return fetch(url, init);
  };
  const clock = () => unixSeconds(systemClock() - behind);
  const old = { ...settings(first, onChange(lost, transport)), clock, ...options };
  await replacePhrase(crypto, old).catch(() => {});
  expect(await readAccountRecord(first)).toMatchObject({ replacing: true });
  expect(await resumeReplacement(crypto, settings(first))).toEqual({ ok: false, step: "expired" });
  expect(await readAccountRecord(first)).toMatchObject({ replacing: false });

  const cut = await replacePhrase(crypto, { ...settings(first, onChange(lost)), ...options });
  expect(cut).toMatchObject({ step: "waiting" });
  // Signed again by a clock that went back, it still waits for the first one.
  behind = 0;
  await replacePhrase(crypto, old).catch(() => {});
  const offline = settings(first, onChange(lost));
  expect(await resumeReplacement(crypto, offline)).toMatchObject({ step: "waiting" });
  const newPhrase = crypto.generateRootKey().phrase();
  const won = await replacePhrase(crypto, { ...settings(twin), ...options, newPhrase });
  expect(won).toEqual({ ok: true });
  const elsewhere = { ok: false, step: "replaced_elsewhere" };
  expect(await resumeReplacement(crypto, settings(first))).toEqual(elsewhere);
  expect(await readAccountRecord(first)).toMatchObject({ replacing: false });
  expect(await openRootKey(crypto, first, newPhrase)).toMatchObject({ ok: true });
});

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

test("a change that cannot name every ended device names the first and the last", () => {
  const ended = ["a", "b", "c", "d", "e"];
  expect(listedAsEnded(ended, 5)).toEqual(ended);
  expect(listedAsEnded(ended, 3)).toEqual(["a", "d", "e"]);
  expect(listedAsEnded(ended, 0)).toEqual([]);
});
