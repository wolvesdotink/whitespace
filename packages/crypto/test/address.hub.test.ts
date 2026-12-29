// The email address of an account, against the real hub: the code, what the
// root key signs, and a new root key that signs for the same address.

import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ApiProblem, createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  askWayBackCode,
  beginWayBack,
  blockDevice,
  createAccount,
  finalizeAccount,
  finishWayBack,
  forgetRootKey,
  forgetWayBack,
  listDevices,
  loadCrypto,
  loadRootKey,
  loadSession,
  MemorySecretStore,
  openRootKey,
  prepareReplacement,
  readAccountRecord,
  readAddress,
  readReplacements,
  readWayBack,
  replaceRootKey,
  resumeReplacement,
  type SecretStore,
  type SignedAddress,
  sendAddress,
  signAddress,
  signInWithPhrase,
  toHex,
  type WhitespaceCrypto,
  waysBack,
} from "../src/index.ts";
import { change } from "../src/wayBackStore.ts";
import { clientOf } from "./accounts.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";

const folder = mkdtempSync(join(tmpdir(), "ws-mails-"));
const mails = join(folder, "mails");
const ADDRESS = "Mira.North@mail.example";

let hub: TestHub;
let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
  hub = await startHub({ env: { WS_TEST_HUB_MAILS: mails } });
});

afterAll(async () => {
  await stopAllHubs();
  rmSync(folder, { recursive: true });
});

const settings = (store: SecretStore, fetch?: FetchFunction) => ({
  baseUrl: hub.url,
  hubRootKey: hub.rootKey,
  store,
  allowCleartextSigning: true,
  ...(fetch !== undefined && { fetch }),
});

/** A device that made an account, and the account's 24 words. */
async function newAccount() {
  const store = new MemorySecretStore();
  const created = await createAccount(crypto, settings(store));
  if (!created.ok) throw new Error(created.step);
  await finalizeAccount(crypto, store, hub.rootKey, created.record);
  return { store, phrase: (await loadRootKey(crypto, store))?.phrase() ?? "" };
}

async function read(store: SecretStore) {
  const state = await readAddress(crypto, settings(store));
  if (!state.ok) throw new Error(state.step);
  return state;
}

/** What the root key of `phrase` says next. */
async function sign(
  store: SecretStore,
  phrase: string,
  address: { readonly text: string; readonly wayBack: boolean } | null,
  before?: string | null,
): Promise<SignedAddress> {
  const opened = await openRootKey(crypto, store, phrase);
  if (!opened.ok) throw new Error(opened.step);
  const { rootKey } = opened;
  const last = before === undefined ? (await read(store)).consent : before;
  const made = await signAddress(crypto, { ...settings(store), rootKey, before: last, address });
  rootKey.dispose();
  if (!made.ok) throw new Error(made.step);
  return made.signed;
}

const send = async (store: SecretStore, signed: SignedAddress, code: string | null = null) => {
  const sent = await sendAddress(crypto, { ...settings(store), signed, code });
  if (sent.ok) return "ok";
  return sent.step === "read" && sent.error instanceof ApiProblem
    ? sent.error.read().code
    : sent.step;
};

/** What the list of the devices says of the last statement. */
async function markOf(store: SecretStore) {
  const session = await loadSession(crypto, store, hub.rootKey);
  if (session === null) throw new Error("not signed in");
  const listed = await listDevices(clientOf(hub, session), toHex(session.account));
  if (!listed.ok) throw new Error("no list");
  return listed.emailMark;
}

/** Has the hub write to `address`, and reads the code in the last mail to it. */
async function codeFor(store: SecretStore, address: string): Promise<string> {
  const session = await loadSession(crypto, store, hub.rootKey);
  if (session === null) throw new Error("not signed in");
  const body = { address, language: "en" as const };
  const asked = await clientOf(hub, session).post("/identity/email/codes", { body });
  expect(asked).toMatchObject({ ok: true });
  return mailed(address, /\b\d{8}\b/);
}

/** What `pattern` finds in the last mail to `address`, once it does. */
async function mailed(address: string, pattern: RegExp): Promise<string> {
  for (;;) {
    try {
      const lines = readFileSync(mails, "utf8").split("\n").filter(Boolean);
      const mail = lines.map((line) => JSON.parse(line)).findLast(({ to }) => to === address);
      const found = pattern.exec(mail?.text ?? "")?.[0];
      if (found !== undefined) return found;
    } catch (error: unknown) {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    }
    // check-allow(test-clock): it asks until the mail is there, and jest ends a test that never gets one.
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
}

/** Gives the account an address of its own, so that no test reads the mail of another. */
async function give(store: SecretStore, phrase: string, text: string, wayBack: boolean) {
  const signed = await sign(store, phrase, { text, wayBack });
  expect(await send(store, signed, await codeFor(store, text))).toBe("ok");
}

/** Replaces the root key and keeps this device alone. */
async function replace(
  store: SecretStore,
  from: string,
  fetch?: FetchFunction,
  newPhrase = crypto.generateRootKey().phrase(),
) {
  const ready = await prepareReplacement(crypto, settings(store));
  if (!ready.ok) throw new Error(ready.step);
  const options = { ...settings(store, fetch), from, newPhrase, keep: [], keepOpeners: [] };
  return { newPhrase, result: await replaceRootKey(crypto, options) };
}

test("an account gets the address that its root key signed and whose code came back", async () => {
  const { store, phrase } = await newAccount();
  const nothing = { ok: true, address: null, fits: true, consent: null, consentedOn: null };
  expect(await read(store)).toEqual(nothing);
  expect(await markOf(store)).toBeNull();
  const signed = await sign(store, phrase, { text: ADDRESS, wayBack: false });
  const code = await codeFor(store, ADDRESS);
  const wrong = code === "00000000" ? "00000001" : "00000000";
  expect(await send(store, signed, wrong)).toBe("email_code_wrong");
  // The same statement again, also after an answer that got lost.
  expect(await send(store, signed, code)).toBe("ok");
  expect(await send(store, signed, code)).toBe("ok");
  const { address, consentedOn } = await read(store);
  expect(address).toMatchObject({ text: ADDRESS, language: "en", use: "notices" });
  expect(consentedOn).toBe(address?.confirmedOn);
  const mark = await markOf(store);
  expect(mark).toEqual(expect.any(String));

  const early = (await read(store)).consent;
  expect(await send(store, await sign(store, phrase, { text: ADDRESS, wayBack: true }))).toBe("ok");
  expect((await read(store)).address?.use).toBe("way-back");
  expect(await markOf(store)).not.toBe(mark);
  // Another device was first.
  const late = await sign(store, phrase, { text: ADDRESS, wayBack: false }, early);
  expect(await send(store, late)).toBe("broken_chain");

  expect(await send(store, await sign(store, phrase, null))).toBe("ok");
  expect(await read(store)).toMatchObject({ address: null, fits: true });
});

test("a device takes no older word about the address, and shows none that was not signed", async () => {
  const { store, phrase } = await newAccount();
  await give(store, phrase, "old@mail.example", true);
  const answers: string[] = [];
  const answering = (change: (view: { email: object }) => object): FetchFunction => {
    return async (url, init) => {
      const response = await fetch(url, init);
      if (!url.endsWith("/identity/email")) return response;
      answers.push(await response.clone().text());
      return Response.json(change(await response.json()));
    };
  };
  const other = answering((view) => ({
    ...view,
    email: { ...view.email, address: "thief@mail.example" },
  }));
  const swapped = await readAddress(crypto, settings(store, other));
  expect(swapped).toMatchObject({ ok: true, address: null, fits: false });

  const old = JSON.parse(answers[0] ?? "");
  const off = await sign(store, phrase, { text: "old@mail.example", wayBack: false });
  expect(await send(store, off)).toBe("ok");
  for (const view of [old, { ...old, consent: null }]) {
    const stale = await readAddress(
      crypto,
      settings(
        store,
        answering(() => view),
      ),
    );
    expect(stale).toEqual({ ok: false, step: "unverified", code: "broken_chain" });
  }
});

test("an answer of another shape says nothing of the address", async () => {
  const { store } = await newAccount();
  const email = { address: ADDRESS, language: "en", confirmed_on: 1, salt: "" };
  const { language: _, ...partial } = email;
  const none = { consent: null };
  for (const answer of [
    null,
    [],
    42,
    {},
    { email },
    { ...none, email: {} },
    { ...none, email: partial },
    { ...none, email: null, consented_on: "today" },
  ]) {
    const state = await readAddress(
      crypto,
      settings(store, async () => Response.json(answer)),
    );
    expect(state).toEqual({ ok: false, step: "unverified", code: "malformed" });
  }
});

test.each([true, false])("a new root key signs for the same address, way back %s", async (on) => {
  const { store, phrase } = await newAccount();
  const text = `kept.${on}@mail.example`;
  await give(store, phrase, text, on);
  // The hub cannot read the address at first, and can when the change arrives.
  let reads = 0;
  const { newPhrase, result } = await replace(store, phrase, async (url, init) => {
    const fails = url.endsWith("/identity/email") && reads++ === 0;
    return fails ? new Response("", { status: 500 }) : fetch(url, init);
  });
  expect(result).toMatchObject({ ok: true });
  expect(result).not.toHaveProperty("address_unread");
  const use = on ? "way-back" : "notices";
  expect((await read(store)).address).toMatchObject({ text, use });
  // The new root key is the one that goes on.
  expect(await send(store, await sign(store, newPhrase, { text, wayBack: !on }))).toBe("ok");
});

/** Waits until the caller gives up. */
const never: FetchFunction = (_, init) =>
  new Promise((_resolve, reject) => {
    init?.signal?.addEventListener("abort", () => reject(new DOMException("late", "AbortError")));
  });

/** What the hub, or somebody between, can do to a question about the address. */
const ANSWERS: Record<string, FetchFunction> = {
  "no answer": () => Promise.reject(new TypeError("cut")),
  "an answer that never comes": never,
  "a failure": async () => new Response("", { status: 500 }),
  "something that is no object": async () => Response.json(42),
};

test.each(Object.entries(ANSWERS))("%s about the address holds no change up", async (_, answer) => {
  const { store, phrase } = await newAccount();
  const { result } = await replace(store, phrase, (url, init) =>
    url.endsWith("/identity/email") ? answer(url, init) : fetch(url, init),
  );
  expect(result).toMatchObject({ ok: true, address_unread: true });
});

test("a hub that wants a word about the address gets it with the same new phrase", async () => {
  const { store, phrase } = await newAccount();
  await give(store, phrase, "silent@mail.example", true);
  // Neither the first read nor the one after the refusal ever ends by itself.
  const first = await replace(store, phrase, (url, init) =>
    url.endsWith("/identity/email") ? never(url, init) : fetch(url, init),
  );
  expect(first.result).toMatchObject({ ok: false, step: "waiting" });
  const { result } = await replace(store, phrase, undefined, first.newPhrase);
  expect(result).toMatchObject({ ok: true });
  expect((await read(store)).address?.use).toBe("way-back");
});

test("a change whose answer got lost keeps the address when it goes again", async () => {
  const { store, phrase } = await newAccount();
  await give(store, phrase, "lost@mail.example", true);
  const { result } = await replace(store, phrase, (url, init) =>
    url.endsWith("/root-key-changes") ? Promise.reject(new TypeError("cut")) : fetch(url, init),
  );
  expect(result).toMatchObject({ ok: false, step: "waiting" });
  expect(await resumeReplacement(crypto, settings(store))).toMatchObject({ ok: true });
  expect((await read(store)).address).toMatchObject({ text: "lost@mail.example", use: "way-back" });
});

test("a device that a thief blocked replaces the root key, and signs for the address after", async () => {
  const { store, phrase } = await newAccount();
  await give(store, phrase, "blocked@mail.example", true);
  const thief = new MemorySecretStore();
  const entered = await signInWithPhrase(crypto, { ...settings(thief), phrase });
  if (!entered.ok) throw new Error(entered.step);
  await finalizeAccount(crypto, thief, hub.rootKey, entered.record);
  const opened = await openRootKey(crypto, thief, phrase);
  const own = await loadSession(crypto, store, hub.rootKey);
  if (!opened.ok || own === null) throw new Error("not signed in");
  const device = toHex(own.deviceKeyId);
  const { rootKey } = opened;
  const blocked = await blockDevice(crypto, { ...settings(thief), rootKey, device });
  expect(blocked).toMatchObject({ ok: true, dueAt: expect.any(Number) });

  const { newPhrase, result } = await replace(store, phrase);
  expect(result).toMatchObject({ ok: true, address_unread: true });
  const { address, consent } = await read(store);
  expect([address?.text, address?.use, consent]).toEqual(["blocked@mail.example", null, null]);
  const again = await sign(store, newPhrase, { text: "blocked@mail.example", wayBack: true });
  expect(await send(store, again)).toBe("ok");
  expect((await read(store)).address?.use).toBe("way-back");
});

test("no other device can use up what the owner needs to take the address along", async () => {
  const shared = hub;
  // Each device may ask twelve times for what only it needs, and all together once for the rest.
  hub = await startHub({
    env: {
      WS_TEST_HUB_MAILS: mails,
      WS_API_RATE_LIMIT_OWN_KEYS: "device=12/3600",
      WS_API_RATE_LIMIT_ACCOUNT_READ: "account=1/3600",
    },
  });
  try {
    const { store, phrase } = await newAccount();
    await give(store, phrase, "busy@mail.example", true);
    const thief = new MemorySecretStore();
    const entered = await signInWithPhrase(crypto, { ...settings(thief), phrase });
    if (!entered.ok) throw new Error(entered.step);
    await finalizeAccount(crypto, thief, hub.rootKey, entered.record);
    let asked = await readAddress(crypto, settings(thief));
    while (asked.ok) asked = await readAddress(crypto, settings(thief));
    expect(asked).toMatchObject({ step: "read", error: { status: 429 } });

    const { result } = await replace(store, phrase);
    expect(result).toMatchObject({ ok: true });
    expect(result).not.toHaveProperty("address_unread");
  } finally {
    hub = shared;
  }
});

test("a device that knows nothing begins a way back, and the link in the mail stops it", async () => {
  const [{ store: owner, phrase }, address] = [await newAccount(), "way.back@mail.example"];
  await give(owner, phrase, address, true);
  const session = await loadSession(crypto, owner, hub.rootKey);
  const account = session?.accountText ?? "";
  const store = new MemorySecretStore();
  const anybody = createApiClient({ baseUrl: hub.url });
  const body = { address, language: "en" as const };
  expect(await anybody.post("/identity/email-requests", { body })).toMatchObject({ ok: true });
  const code = await mailed(address, /(?<=get back into the account: )\d{8}/);
  const begin = (typed: string, fetch?: FetchFunction) =>
    beginWayBack(crypto, {
      ...settings(store, fetch),
      account,
      handle: "mira",
      address,
      code: typed,
    });

  // A refusal leaves no key behind.
  const wrong = await begin(code === "00000000" ? "00000001" : "00000000");
  expect(!wrong.ok && wrong.error instanceof ApiProblem && wrong.error.read().code).toBe(
    "email_code_wrong",
  );
  expect(await waysBack(store)).toEqual([]);

  // The hub took it and the answer got lost: the same key goes on.
  const lost: FetchFunction = async (input, init) => {
    await fetch(input, init);
    throw new TypeError("connection reset");
  };
  expect(await begin(code, lost)).toMatchObject({ ok: false });
  expect(await waysBack(store)).toEqual([{ account, handle: "mira", times: null }]);
  const begun = await begin(code);
  if (!begun.ok) throw begun.error;
  const { startedAt, opensAt, endsAt } = begun.times;
  expect([opensAt - startedAt, endsAt - opensAt]).toEqual([14 * 86_400, 30 * 86_400]);
  const own = { ...settings(store), account };
  expect(await readWayBack(crypto, own)).toMatchObject(begun);
  expect(await waysBack(store)).toEqual([{ account, handle: "mira", times: begun.times }]);

  const token = await mailed(address, /(?<=\/stop#)\S+/);
  expect(await anybody.post("/identity/recovery-links/stop", { body: { token } })).toMatchObject({
    ok: true,
  });
  // The key stays until the person gives it up.
  expect(await readWayBack(crypto, own)).toMatchObject({ ok: true, times: null });
  expect(await waysBack(store)).toHaveLength(1);
  await forgetWayBack(store, account);
  expect(await store.get("way-back")).toBeNull();
});

/** The code that somebody gets who is signed in nowhere. */
async function strangersCode(address: string): Promise<string> {
  const body = { address, language: "en" as const };
  await createApiClient({ baseUrl: hub.url }).post("/identity/email-requests", { body });
  return mailed(address, /(?<=get back into the account: )\d{8}/);
}

test.each(["before", "after"])(
  "a refusal in another tab, %s the hub took the key, leaves the key",
  async (order) => {
    const [{ store: owner, phrase }, address] = [await newAccount(), `tabs.${order}@mail.example`];
    await give(owner, phrase, address, true);
    const account = (await loadSession(crypto, owner, hub.rootKey))?.accountText ?? "";
    const store = new MemorySecretStore();
    const code = await strangersCode(address);
    const begin = (typed: string, fetch: FetchFunction) => {
      const options = { ...settings(store, fetch), account, handle: null, address, code: typed };
      return beginWayBack(crypto, options);
    };
    let [refused, taken] = [() => {}, () => {}];
    const isRefused = new Promise<void>((resolve) => {
      refused = resolve;
    });
    const isTaken = new Promise<void>((resolve) => {
      taken = resolve;
    });
    const wrong = begin(code === "00000000" ? "00000001" : "00000000", async (input, init) => {
      const answer = await fetch(input, init);
      refused();
      if (order === "after") await isTaken;
      return answer;
    });
    const right = begin(code, async (input, init) => {
      await isRefused;
      const answer = await fetch(input, init);
      if (order === "before") await wrong;
      return answer;
    });
    expect(await right).toMatchObject({ ok: true });
    taken();
    expect(await wrong).toMatchObject({ ok: false });
    expect(await readWayBack(crypto, { ...settings(store), account })).toMatchObject(await right);
  },
);

test("the last step gives the account to the device that waited, also if the answer gets lost", async () => {
  const shared = hub;
  hub = await startHub({ env: { WS_TEST_HUB_MAILS: mails, WS_TEST_HUB_WAY_BACK_OPENS: "yes" } });
  try {
    const [{ store: owner, phrase }, address] = [await newAccount(), "last.step@mail.example"];
    await give(owner, phrase, address, true);
    const account = (await loadSession(crypto, owner, hub.rootKey))?.accountText ?? "";
    const store = new MemorySecretStore();
    const begun = await beginWayBack(crypto, {
      ...settings(store),
      ...{ account, address, handle: null },
      code: await strangersCode(address),
    });
    expect(begun).toMatchObject({ ok: true });
    const own = { ...settings(store), account };
    expect(await readWayBack(crypto, own)).toMatchObject({ ok: true, address });

    expect(await askWayBackCode(crypto, own)).toEqual({ ok: true });
    const code = await mailed(address, /(?<=code for the last step: )\d{8}/);
    const wrong = code === "00000000" ? "00000001" : "00000000";
    const finish = (by: FetchFunction, proof = { address, code }) =>
      finishWayBack(crypto, { ...own, ...settings(store, by), ...proof });
    // It signs for no address that the person did not see.
    const unseen = await finish(fetch, { address: "other@mail.example", code });
    expect(unseen).toMatchObject({ ok: false, step: "unverified" });
    // Nothing stays of one that another tab removes meanwhile.
    const before = (await store.get("way-back")) ?? new Uint8Array();
    const removes: FetchFunction = async (input, init) => {
      if (input.endsWith("/root-key")) await forgetWayBack(store, account);
      return fetch(input, init);
    };
    expect(await finish(removes)).toEqual({ ok: false, step: "over" });
    expect(await store.get("way-back")).toBeNull();
    await store.set("way-back", before);

    const refused = await finish(fetch, { address, code: wrong });
    expect(refused).toMatchObject({ ok: false, step: "hub", error: { status: 403 } });
    // A device that signs in meanwhile has to end too, so what was signed does not fit any more.
    const late = await signInWithPhrase(crypto, { ...settings(new MemorySecretStore()), phrase });
    expect(late).toMatchObject({ ok: true });

    // While this tab signs anew, another one does too and is first. The hub took
    // that step, and both answers get lost: the device asks, and has the account.
    const lost: FetchFunction = async (input, init) => {
      const answer = await fetch(input, init);
      if (input.endsWith("/finish") && answer.ok) throw new TypeError("connection reset");
      return answer;
    };
    const unheard = { ok: false, step: "hub", error: { kind: "network" } };
    let other: ReturnType<typeof finish> | null = null;
    const second: FetchFunction = async (input, init) => {
      const answer = await lost(input, init);
      // The last read before it signs.
      if (input.endsWith("/root-key")) {
        other ??= finish(lost);
        await other;
      }
      return answer;
    };
    expect(await finish(second)).toMatchObject(unheard);
    expect(await other).toMatchObject(unheard);
    expect(await readAccountRecord(store)).toBeNull();
    const kept = (await store.get("way-back")) ?? new Uint8Array();
    const record = { state: "finalized", rootKey: "held", account };
    expect(await readWayBack(crypto, own)).toMatchObject({ ok: true, times: null, record });
    expect(await store.get("way-back")).toBeNull();
    // A tab that comes later finds the account, and no request that somebody stopped.
    expect(await readWayBack(crypto, own)).toMatchObject({ record });
    expect(await finish(fetch)).toMatchObject({ ok: true, record });

    // The new root key signed for the same address, which stays the way back.
    expect((await read(store)).address).toMatchObject({ text: address, use: "way-back" });
    expect(await readAddress(crypto, settings(owner))).toMatchObject({ ok: false });

    // If the app ended before it deleted them, no copy of the root key outlives the record's.
    await store.set("way-back", kept);
    const taken = await readAccountRecord(store);
    if (taken !== null) await forgetRootKey(crypto, store, taken);
    expect(await store.get("way-back")).toBeNull();
  } finally {
    hub = shared;
  }
});

test("somebody who came back can come back again, also after a new root key of their own", async () => {
  const shared = hub;
  const env = { WS_TEST_HUB_WAY_BACK_OPENS: "yes", WS_TEST_HUB_OLD_DEVICES: "yes" };
  hub = await startHub({ env: { WS_TEST_HUB_MAILS: mails, ...env } });
  try {
    const [{ store: owner, phrase }, address] = [await newAccount(), "again@mail.example"];
    await give(owner, phrase, address, true);
    const account = (await loadSession(crypto, owner, hub.rootKey))?.accountText ?? "";
    /** Takes the account on a device that knows nothing. */
    const comeBack = async () => {
      const own = { ...settings(new MemorySecretStore()), account, address };
      const code = await strangersCode(address);
      expect(await beginWayBack(crypto, { ...own, code, handle: null })).toMatchObject({
        ok: true,
      });
      expect(await askWayBackCode(crypto, own)).toEqual({ ok: true });
      const last = await mailed(address, /(?<=code for the last step: )\d{8}/);
      expect(await finishWayBack(crypto, { ...own, code: last })).toMatchObject({ ok: true });
      return own.store;
    };
    await comeBack();
    const second = await comeBack();
    // The own ways back are no news to the device that took them.
    const reading = await readReplacements(crypto, settings(second));
    expect(reading).toMatchObject({ ok: true, changes: 2, recoveredAt: null });

    // As if the app had ended before it deleted the copy of the last step.
    const last = { rootKey: new Uint8Array([1]), step: null };
    const known = { account, handle: null, times: null };
    await change(second, () => [{ known, device: "", key: new Uint8Array([1]), last }]);
    const words = (await loadRootKey(crypto, second))?.phrase() ?? "";
    const { result } = await replace(second, words);
    expect(result).toMatchObject({ ok: true });
    expect(await second.get("way-back")).toBeNull();
    const third = await comeBack();
    expect((await read(third)).address).toMatchObject({ text: address, use: "way-back" });
    // The device before did not take this one, and says so.
    const before = await readReplacements(crypto, settings(second));
    expect(before).toMatchObject({ ok: true, recoveredAt: expect.any(Number) });
  } finally {
    hub = shared;
  }
});

test("the last step of one way back never lands in the next one", async () => {
  const shared = hub;
  hub = await startHub({ env: { WS_TEST_HUB_MAILS: mails, WS_TEST_HUB_WAY_BACK_OPENS: "yes" } });
  try {
    const [{ store: owner, phrase }, address] = [await newAccount(), "crossing@mail.example"];
    await give(owner, phrase, address, true);
    const account = (await loadSession(crypto, owner, hub.rootKey))?.accountText ?? "";
    const own = { ...settings(new MemorySecretStore()), account, address };
    const begin = async () => {
      const code = await strangersCode(address);
      expect(await beginWayBack(crypto, { ...own, code, handle: null })).toMatchObject({
        ok: true,
      });
    };
    await begin();
    // While a tab signs, the first one is stopped, and another tab begins the next.
    let crossed = false;
    const crosses: FetchFunction = async (input, init) => {
      if (input.endsWith("/root-key") && !crossed) {
        crossed = true;
        const token = await mailed(address, /(?<=\/stop#)\S+/);
        const client = createApiClient({ baseUrl: hub.url });
        const stopped = await client.post("/identity/recovery-links/stop", { body: { token } });
        expect(stopped).toMatchObject({ ok: true });
        await forgetWayBack(own.store, account);
        await begin();
      }
      return fetch(input, init);
    };
    const finish = (code: string, by: FetchFunction = fetch) =>
      finishWayBack(crypto, { ...own, fetch: by, code });
    await finish("00000000", crosses);
    expect(crossed).toBe(true);
    // A step for the device key of the first one would now be refused for good.
    expect(await askWayBackCode(crypto, own)).toEqual({ ok: true });
    const code = await mailed(address, /(?<=code for the last step: )\d{8}/);
    expect(await finish(code)).toMatchObject({ ok: true });
  } finally {
    hub = shared;
  }
});
