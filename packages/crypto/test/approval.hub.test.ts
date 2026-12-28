// A device that is signed in lets a new one in, over the box at the real hub.

import { createApiClient } from "@whitespace/api-client";
import {
  type ApproveDeviceOptions,
  approveDevice,
  loadCrypto,
  loadRootKey,
  loadSession,
  MemorySecretStore,
  type RootKey,
  readAccountRecord,
  type SignInByApprovalOptions,
  signInByApproval,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { type Account, newAccount } from "./accounts.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";

let hub: TestHub;
let crypto: WhitespaceCrypto;
let fern: Person;
let moss: Person;

interface Person extends Account {
  readonly store: MemorySecretStore;
}

async function person(handle: string): Promise<Person> {
  const store = new MemorySecretStore();
  const account = await newAccount(crypto, hub, store);
  const body = { handle, display_name: "Someone" };
  expect(await account.client.put("/profiles/me", { body })).toMatchObject({ ok: true });
  return { ...account, store };
}

beforeAll(async () => {
  crypto = await loadCrypto();
  hub = await startHub();
  fern = await person("approve.fern");
  moss = await person("approve.moss");
});

afterAll(() => stopAllHubs());

/** A value that one side of the exchange hands to the other, as a camera or a person does. */
function handed<T>() {
  let give: (value: T) => void = () => {};
  const value = new Promise<T>((resolve) => {
    give = resolve;
  });
  return { value, give };
}

const settings = () => ({
  baseUrl: hub.url,
  hubRootKey: hub.rootKey,
  allowCleartextSigning: true,
  signal: new AbortController().signal,
  // One turn of the event loop in place of two seconds.
  pause: () => new Promise<void>((resolve) => setImmediate(resolve)),
  showCode: () => {},
});

async function rootKeyOf({ store }: Person): Promise<RootKey> {
  const rootKey = await loadRootKey(crypto, store);
  if (rootKey === null) throw new Error("no root key");
  return rootKey;
}

const approve = (by: Person, code: string | null, other: Partial<ApproveDeviceOptions> = {}) =>
  approveDevice(crypto, {
    ...settings(),
    code,
    account: by.session.account,
    askDigits: () => Promise.reject(new Error("asked for digits")),
    openRootKey: () => rootKeyOf(by),
    ...other,
  });

/** A new device: what it stored, how its sign-in went, and the code it shows, if it does. */
function newDevice(code: string | null, other: Partial<SignInByApprovalOptions> = {}) {
  const store = new MemorySecretStore();
  const shown = handed<string>();
  const asked: (string | null)[] = [];
  const result = signInByApproval(crypto, {
    ...settings(),
    store,
    code,
    showCode: ({ text }) => shown.give(text),
    showDigits: () => {},
    confirm: async ({ handle }) => {
      asked.push(handle);
      return true;
    },
    ...other,
  });
  return { store, asked, result, code: shown.value };
}

/** Whose profile the device in `store` reads as its own. */
async function handleOf(store: MemorySecretStore): Promise<string | null> {
  const session = await loadSession(crypto, store, hub.rootKey);
  if (session === null) return null;
  const client = createApiClient({ ...settings(), signer: session.signer() });
  const read = await client.get("/profiles/me");
  return read.ok ? read.data.handle : null;
}

test("a new device shows a code, asks whose account it is, and is signed in", async () => {
  const device = newDevice(null);
  expect(await approve(fern, await device.code)).toEqual({ ok: true });
  expect(await device.result).toMatchObject({ ok: true, record: { state: "finalized" } });
  expect(device.asked).toEqual(["approve.fern"]);
  expect(await handleOf(device.store)).toBe("approve.fern");
});

test("a computer shows the code, and the digits of the phone let it in, also after a slip", async () => {
  const [code, digits] = [handed<string>(), handed<string>()];
  const again: boolean[] = [];
  const approved = approve(fern, null, {
    showCode: ({ text }) => code.give(text),
    askDigits: async (slipped) => {
      again.push(slipped);
      const right = await digits.value;
      return slipped ? right : right.replace(/^./, (digit) => String(9 - Number(digit)));
    },
  });
  const device = newDevice(await code.value, { showDigits: digits.give });
  expect(await approved).toEqual({ ok: true });
  expect(again).toEqual([false, true]);
  expect(await device.result).toMatchObject({ ok: true });
  expect(await handleOf(device.store)).toBe("approve.fern");
});

test("who photographed the code answers first, and the new device stays out of their account", async () => {
  const signOuts: number[] = [];
  const sentByOwner: (string | undefined)[] = [];
  const both = handed<void>();
  const device = newDevice(null, {
    fetch: async (url, init) => {
      // It looks into the box once both have answered.
      if (url.includes("/approval-boxes/") && init.method === "GET") await both.value;
      const response = await fetch(url, init);
      if (url.endsWith("/sign-outs")) signOuts.push(response.status);
      return response;
    },
    confirm: async ({ handle }) => handle === "approve.fern",
  });
  const code = await device.code;
  // Both read the box before the first one answers.
  const owner = approve(fern, code, {
    fetch: (url, init) => {
      sentByOwner.push(init.method);
      return fetch(url, init);
    },
    openRootKey: async () => {
      expect(await approve(moss, code)).toEqual({ ok: true });
      return rootKeyOf(fern);
    },
  });
  expect(await owner).toEqual({ ok: false, step: "used" });
  both.give();
  expect(await device.result).toEqual({ ok: false, step: "refused" });
  expect(signOuts).toEqual([201]);
  // Whoever comes second leaves the box to the device that waits for the answer in it.
  expect(sentByOwner).not.toContain("DELETE");
  expect(await readAccountRecord(device.store)).toBeNull();
});

test("a no on the device that is signed in ends the wait of the new one", async () => {
  const device = newDevice(null);
  const refused = approve(fern, await device.code, { openRootKey: async () => null });
  expect(await refused).toEqual({ ok: false, step: "refused" });
  expect(await device.result).toEqual({ ok: false, step: "ended" });
  expect(device.asked).toEqual([]);
});

test("a root key that is not the account's lets nobody in and asks nobody", async () => {
  const device = newDevice(null);
  const openRootKey = async () => crypto.generateRootKey();
  expect(await approve(fern, await device.code, { openRootKey })).toEqual({ ok: true });
  expect(await device.result).toEqual({
    ok: false,
    step: "unverified",
    code: "root_key_changed",
  });
  expect(device.asked).toEqual([]);
  expect(await readAccountRecord(device.store)).toBeNull();
});

test("a person who leaves before they answer, or right after their yes, is signed in nowhere", async () => {
  for (const answers of [false, true]) {
    const leaving = new AbortController();
    const reads: (AbortSignal | null | undefined)[] = [];
    const device = newDevice(null, {
      signal: leaving.signal,
      fetch: (url, init) => {
        if (url.includes("/directory/")) reads.push(init.signal);
        return fetch(url, init);
      },
      confirm: () =>
        new Promise((resolve) => {
          setImmediate(() => {
            if (answers) resolve(true);
            leaving.abort();
          });
        }),
    });
    expect(await approve(fern, await device.code)).toEqual({ ok: true });
    expect(await device.result).toEqual({ ok: false, step: "stopped" });
    expect(await readAccountRecord(device.store)).toBeNull();
    expect(reads.map((signal) => signal?.aborted)).toEqual([true, true]);
  }
});

test("a person who leaves right after they opened the root key signs nothing", async () => {
  const leaving = new AbortController();
  const device = newDevice(null);
  const rootKey = await rootKeyOf(fern);
  const approved = approve(fern, await device.code, {
    signal: leaving.signal,
    openRootKey: () =>
      new Promise((resolve) => {
        setImmediate(() => {
          resolve(rootKey);
          leaving.abort();
        });
      }),
  });
  expect(await approved).toEqual({ ok: false, step: "stopped" });
  expect(await device.result).toEqual({ ok: false, step: "ended" });
});

test("three wrong tries at the digits end it", async () => {
  const code = handed<string>();
  let tries = 0;
  const approved = approve(fern, null, {
    showCode: ({ text }) => code.give(text),
    askDigits: async () => {
      tries += 1;
      return "none";
    },
  });
  const device = newDevice(await code.value);
  expect(await approved).toEqual({ ok: false, step: "digits" });
  expect(tries).toBe(3);
  expect(await device.result).toEqual({ ok: false, step: "ended" });
});

test("answers of the hub that have another shape sign nobody in and ask nobody", async () => {
  for (const [path, body] of [
    ["/hub-keys", {}],
    ["/root-key", {}],
    ["/root-key", { statement: "*" }],
    ["/root-key", null],
    ["/profiles/me", {}],
    ["/profiles/me", { handle: 7 }],
  ] as const) {
    const device = newDevice(null, {
      fetch: async (url, init) => (url.endsWith(path) ? Response.json(body) : fetch(url, init)),
    });
    expect(await approve(fern, await device.code)).toEqual({ ok: true });
    expect(await device.result).toEqual({ ok: false, step: "unverified", code: "malformed" });
    expect(device.asked).toEqual([]);
    expect(await readAccountRecord(device.store)).toBeNull();
  }
});
