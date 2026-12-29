// The email address of an account, against the real hub: the code, what the
// root key signs, and a new root key that signs for the same address.

import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ApiProblem, createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  beginWayBack,
  blockDevice,
  createAccount,
  finalizeAccount,
  forgetWayBack,
  loadCrypto,
  loadRootKey,
  loadSession,
  MemorySecretStore,
  openRootKey,
  prepareReplacement,
  readAddress,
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
  expect(await read(store)).toEqual({ ok: true, address: null, fits: true, consent: null });
  const signed = await sign(store, phrase, { text: ADDRESS, wayBack: false });
  const code = await codeFor(store, ADDRESS);
  const wrong = code === "00000000" ? "00000001" : "00000000";
  expect(await send(store, signed, wrong)).toBe("email_code_wrong");
  // The same statement again, also after an answer that got lost.
  expect(await send(store, signed, code)).toBe("ok");
  expect(await send(store, signed, code)).toBe("ok");
  const { address } = await read(store);
  expect(address).toMatchObject({ text: ADDRESS, language: "en", use: "notices" });

  const early = (await read(store)).consent;
  expect(await send(store, await sign(store, phrase, { text: ADDRESS, wayBack: true }))).toBe("ok");
  expect((await read(store)).address?.use).toBe("way-back");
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
  expect(await readWayBack(crypto, own)).toEqual(begun);
  expect(await waysBack(store)).toEqual([{ account, handle: "mira", times: begun.times }]);

  const token = await mailed(address, /(?<=\/stop#)\S+/);
  expect(await anybody.post("/identity/recovery-links/stop", { body: { token } })).toMatchObject({
    ok: true,
  });
  // The key stays until the person gives it up.
  expect(await readWayBack(crypto, own)).toEqual({ ok: true, times: null });
  expect(await waysBack(store)).toHaveLength(1);
  await forgetWayBack(store, account);
  expect(await store.get("way-back")).toBeNull();
});

test.each(["before", "after"])(
  "a refusal in another tab, %s the hub took the key, leaves the key",
  async (order) => {
    const [{ store: owner, phrase }, address] = [await newAccount(), `tabs.${order}@mail.example`];
    await give(owner, phrase, address, true);
    const account = (await loadSession(crypto, owner, hub.rootKey))?.accountText ?? "";
    const store = new MemorySecretStore();
    const body = { address, language: "en" as const };
    await createApiClient({ baseUrl: hub.url }).post("/identity/email-requests", { body });
    const code = await mailed(address, /(?<=get back into the account: )\d{8}/);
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
    expect(await readWayBack(crypto, { ...settings(store), account })).toEqual(await right);
  },
);
