// The account deletion and the account export in the session layer, with the
// real client core, a store in memory and a hub in memory. An export that
// opens needs the real hub: `flow.hub.test.tsx` has it. Here are the answers
// that do not open and the refusals.

import type { FetchFunction } from "@whitespace/api-client";
import * as core from "@whitespace/crypto";
import {
  loadCrypto,
  loadRootKey,
  readAccountRecord,
  toHex,
  type WhitespaceCrypto,
} from "@whitespace/crypto";
import type { ExportFile } from "../session/accountExport";
import type { SessionController, SessionState } from "../session/controller";
import { type FakeHub, fakeHub, framedExport, problem } from "../testing/fakeHub";
import {
  type EnvironmentExtras,
  environmentFor,
  memoryChannels,
  newDevice,
  startedController,
  stateMatching,
  type TestDevice,
} from "../testing/session";

let crypto: WhitespaceCrypto;
let hubRootKey: Uint8Array;

beforeAll(async () => {
  crypto = await loadCrypto();
  const root = crypto.generateRootKey();
  hubRootKey = root.verifyingKey;
  root.dispose();
});

const controllers: SessionController[] = [];

afterEach(() => {
  for (const controller of controllers.splice(0)) controller.dispose();
});

const DELETION = "POST /identity/accounts/{account}/deletion";
const EXPORT = "POST /identity/accounts/{account}/export";

async function start(
  device: TestDevice,
  hub: FakeHub,
  extras: EnvironmentExtras = {},
  fetch: FetchFunction = hub.fetch,
) {
  const controller = await startedController(environmentFor(device, { fetch, hubRootKey }, extras));
  controllers.push(controller);
  return controller;
}

function signedIn(state: SessionState) {
  if (state.status !== "signed_in") throw new Error(`expected signed_in, got ${state.status}`);
  return state;
}

async function signedInDevice(extras: EnvironmentExtras = {}, fetch?: FetchFunction) {
  const device = newDevice();
  const hub = fakeHub(crypto);
  const controller = await start(device, hub, extras, fetch ?? hub.fetch);
  await controller.create();
  controller.finishOnboarding();
  controller.putPhraseOff();
  controller.finishOnboarding();
  return { device, hub, controller, state: signedIn(controller.getState()) };
}

it("reads every page of the account's devices, those that act first", async () => {
  const { hub, state } = await signedInDevice();
  const key = (key_id: string, recorded_at: number, revoked_at: number | null = null) => ({
    key_id,
    recorded_at,
    revoked_at,
  });
  const pages = [
    { devices: [key("a", 1), key("b", 2, 9)], next_cursor: "b" },
    { devices: [key("c", 3)], next_cursor: null, changed_terms: ["v2"] },
  ];
  hub.queue(
    "GET /identity/accounts/{account}/keys",
    ...pages.map((body) => ({ status: 200, body })),
  );
  const read = await state.api.readDevices();
  expect(read.ok && read.value.devices.map(({ id, endedAt }) => [id, endedAt])).toEqual([
    ["c", null],
    ["a", null],
    ["b", 9],
  ]);
  expect(read.ok && read.value.changedTerms).toEqual(["v2"]);
  const asked = hub.requests.filter(({ path }) => path.endsWith("/keys"));
  expect(asked.map(({ query }) => query)).toEqual([undefined, "cursor=b"]);
});

it("ends the read of a list of devices that does not end", async () => {
  const { hub, state } = await signedInDevice();
  const body = { devices: [], next_cursor: "b" };
  const pages = Array.from({ length: 101 }, () => ({ status: 200, body }));
  hub.queue("GET /identity/accounts/{account}/keys", ...pages);
  expect(await state.api.readDevices()).toEqual({ ok: false, problem: { kind: "server" } });
});

it("does not say that the old words count while it cannot read what became of a change", async () => {
  let broken = false;
  const fails = () => Promise.reject(new Error("the store failed"));
  const { state } = await signedInDevice({
    loadCore: async () => ({
      ...core,
      readAccountRecord: (store) => (broken ? fails() : core.readAccountRecord(store)),
      replaceRootKey: () => {
        broken = true;
        return fails();
      },
    }),
  });
  const { replacement } = state.api;
  const change = { from: "old", fresh: "new", keep: [], keepPasskeys: [] };
  expect(await replacement.replace(change)).toMatchObject({ kind: "waiting" });
  // `null` would say that no change is stored.
  expect(await replacement.resume()).toMatchObject({ kind: "problem" });
});

it.each([
  ["does not stay", "opener_ends", "not_ticked"],
  ["did not stay at the first try", "not_chosen", "not_chosen"],
] as const)("says of a key file that it %s, and wipes it", async (_, step, why) => {
  const { state } = await signedInDevice({
    loadCore: async () => ({
      ...core,
      replaceRootKey: async () => ({ ok: false, step }),
    }),
  });
  const from = { opener: "f0", name: "f0.txt", account: null, secret: new Uint8Array([7]) };
  expect(
    await state.api.replacement.replace({ from, fresh: null, keep: [], keepPasskeys: [] }),
  ).toEqual({ kind: "problem", problem: { kind: "key_file", why } });
  expect(from.secret).toEqual(new Uint8Array(1));
});

describe("deleting the account", () => {
  it("ends signed out with the reason, keeps the root key, forgets the opened stories, and stays so after a restart", async () => {
    const { device, hub, controller, state } = await signedInDevice();
    state.api.openedStorage().write(new Set(["s1"]));
    await controller.deleteAccount();
    expect(device.opened.of(state.account).read().size).toBe(0);
    expect(controller.getState()).toEqual({
      status: "signed_out",
      record: state.record,
      account: state.account,
      gone: "deletion_accepted",
      busy: false,
      problem: null,
    });
    expect(hub.deleted.has(state.account)).toBe(true);
    expect((await readAccountRecord(device.store))?.state).toBe("signed_out");
    // The root key stays until the person removes it on the signed-out screen.
    const root = await loadRootKey(crypto, device.store);
    expect(root).not.toBeNull();
    root?.dispose();
    // The old API no longer signs: its key handle is gone.
    expect(await state.api.readProfile()).toMatchObject({ ok: false });
    const again = await start(device, hub);
    expect(again.getState()).toMatchObject({ status: "signed_out", gone: "deletion_accepted" });
  });

  it.each([
    ["ends as if it had arrived when the answer is lost", 1],
    ["stays signed in when the status is lost too, and a retry ends as the first one would", 2],
  ])("%s", async (_, lost) => {
    let lose = lost;
    const hubFetch: { current: FetchFunction | undefined } = { current: undefined };
    // The hub records the deletion, and its answer never arrives.
    const losing: FetchFunction = async (input, init) => {
      const fetch = hubFetch.current;
      if (fetch === undefined) throw new Error("no hub");
      const response = await fetch(input, init);
      if (lose > 0 && input.endsWith("/deletion")) {
        lose -= 1;
        throw new TypeError("connection reset");
      }
      return response;
    };
    const device = newDevice();
    const hub = fakeHub(crypto);
    hubFetch.current = hub.fetch;
    const controller = await start(device, hub, {}, losing);
    await controller.create();
    const state = signedIn(controller.getState());

    await controller.deleteAccount();
    expect(hub.deleted.has(state.account)).toBe(true);
    if (lost === 2) {
      expect(controller.getState()).toMatchObject({
        status: "signed_in",
        busy: null,
        problem: { kind: "unreachable" },
      });
      expect((await readAccountRecord(device.store))?.state).toBe("finalized");
      // The hub refuses the retry, because it knows no key of the account.
      await controller.deleteAccount();
    }
    expect(controller.getState()).toMatchObject({
      status: "signed_out",
      gone: "deletion_accepted",
    });
    expect(hub.count(DELETION)).toBe(lost);
  });

  it("sends one deletion for two taps", async () => {
    const { hub, controller } = await signedInDevice();
    await Promise.all([controller.deleteAccount(), controller.deleteAccount()]);
    expect(hub.count(DELETION)).toBe(1);
    expect(controller.getState()).toMatchObject({
      status: "signed_out",
      gone: "deletion_accepted",
    });
  });

  it.each([
    ["the account is locked", problem(409, "account_busy"), { kind: "account_busy" }],
    ["the device is new", problem(403, "device_too_new"), { kind: "device_too_new" }],
    ["the device was blocked", problem(401, "wrong_signer"), { kind: "device_not_accepted" }],
    ["the hub is down", problem(503, "unavailable"), { kind: "server" }],
    ["a proxy answers 404", problem(404, "not_found"), { kind: "refused" }],
  ])("stays signed in and sends nothing again when %s", async (_, answer, expected) => {
    const { device, hub, controller, state } = await signedInDevice();
    hub.queue(DELETION, answer);
    await controller.deleteAccount();
    expect(controller.getState()).toEqual({ ...state, busy: null, problem: expected });
    expect((await readAccountRecord(device.store))?.state).toBe("finalized");
    // The screens keep their account API, so what they show stays.
    expect(signedIn(controller.getState()).api).toBe(state.api);
    expect(hub.count(DELETION)).toBe(1);
    expect(hub.deleted.size).toBe(0);
  });

  it("sends nothing from a tab whose account another tab signed out", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    const a = await start(device, hub);
    await a.create();
    const b = await start(device, hub);
    await a.signOut();
    // No channel: b still shows the account signed in.
    expect(b.getState().status).toBe("signed_in");
    await b.deleteAccount();
    expect(hub.count(DELETION)).toBe(0);
    expect(b.getState()).toMatchObject({ status: "signed_out", gone: null });
  });

  it("sends nothing from a tab whose record another tab replaced, though the hub gave the same account id", async () => {
    const device = newDevice();
    const account = "c".repeat(32);
    const hub = fakeHub(crypto, undefined, { accounts: [account, account] });
    const a = await start(device, hub);
    await a.create();
    const b = await start(device, hub);
    await a.signOut();
    await a.removeSignedOut();
    await a.create();
    expect(signedIn(a.getState()).account).toBe(account);
    // No channel: b still shows the first record signed in.
    expect(signedIn(b.getState()).account).toBe(account);
    await b.deleteAccount();
    expect(hub.count(DELETION)).toBe(0);
    expect(await readAccountRecord(device.store)).toMatchObject({ state: "finalized" });
  });

  it.each([
    ["the signed-out", "signed_out", false],
    ["the welcome", "none", true],
  ] as const)("brings the other tab to %s screen with the reason", async (_, status, kept) => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    const channels = memoryChannels();
    const a = await start(device, hub, { channel: channels.open() });
    await a.create();
    // Another write, without a reason, comes while this tab reads the record.
    const other = channels.open();
    let meanwhile = () => {};
    const store = {
      ...device.store,
      get: async (key: Parameters<typeof device.store.get>[0]) => {
        const read = await device.store.get(key);
        meanwhile();
        // check-allow(test-clock): lets the channel deliver before the read ends.
        await new Promise((resolve) => setTimeout(resolve, 0));
        return read;
      },
    };
    const b = await start({ ...device, store }, hub, { channel: channels.open() });
    expect(b.getState().status).toBe("signed_in");
    const phrase = await a.readPhrase();
    if (kept) await a.forgetPhrase();
    meanwhile = () => {
      meanwhile = () => {};
      other.post();
    };
    await a.deleteAccount(kept && phrase.ok ? phrase.value.join(" ") : null);
    const reason = (s: SessionState) =>
      s.status === "none" ? s.ended : s.status === "signed_out" ? s.gone : null;
    const state = await stateMatching(b, (s) => reason(s) === "deletion_accepted");
    expect(state.status).toBe(status);
  });

  it("ends in one signed-out record when two tabs delete at once", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    const a = await start(device, hub);
    await a.create();
    const record = (await readAccountRecord(device.store))?.id;
    const b = await start(device, hub);
    await Promise.all([a.deleteAccount(), b.deleteAccount()]);
    for (const tab of [a, b]) {
      expect(tab.getState()).toMatchObject({
        status: "signed_out",
        record,
        gone: "deletion_accepted",
      });
    }
    expect(await readAccountRecord(device.store)).toMatchObject({
      id: record,
      state: "signed_out",
    });
    expect(hub.deleted.size).toBe(1);
  });
});

describe("exporting the account", () => {
  function saving() {
    const saved: ExportFile[] = [];
    const saveFile = async (file: ExportFile) => {
      saved.push({ ...file, bytes: file.bytes.slice() });
    };
    return { saved, saveFile };
  }

  it("sends nothing on a platform that cannot save a file", async () => {
    const { hub, state } = await signedInDevice();
    expect(await state.api.exportAccount()).toEqual({ ok: false, problem: { kind: "unexpected" } });
    expect(hub.count(EXPORT)).toBe(0);
  });

  it.each([
    ["does not open", framedExport()],
    ["ended before its last chunk", framedExport({ last: false })],
    ["is not a sealed export", new TextEncoder().encode("not an export")],
  ])("keeps nothing of an answer that %s", async (_, bytes) => {
    const { saved, saveFile } = saving();
    const { hub, state } = await signedInDevice({ saveFile });
    hub.answerExportsWith(bytes);
    expect(await state.api.exportAccount()).toEqual({
      ok: false,
      problem: { kind: "export_failed" },
    });
    expect(saved).toEqual([]);
  });

  it.each([
    ["another export runs", problem(409, "export_in_progress"), { kind: "export_busy" }],
    ["the hub runs as many as it can", problem(429, "export_busy"), { kind: "export_busy" }],
    [
      "the device is no longer accepted",
      problem(401, "wrong_signer"),
      { kind: "device_not_accepted" },
    ],
    ["the answer is lost", "lost", { kind: "unreachable" }],
  ] as const)("says so when %s, and sends nothing again", async (_, answer, expected) => {
    const { saved, saveFile } = saving();
    const { hub, state } = await signedInDevice({ saveFile });
    hub.queue(EXPORT, answer);
    expect(await state.api.exportAccount()).toEqual({ ok: false, problem: expected });
    expect(hub.count(EXPORT)).toBe(1);
    expect(saved).toEqual([]);
  });

  it("stops and keeps nothing when the person leaves while it runs", async () => {
    const { saved, saveFile } = saving();
    const hubFetch: { current: FetchFunction | undefined } = { current: undefined };
    let arrived = () => {};
    const sent = new Promise<void>((resolve) => {
      arrived = resolve;
    });
    // The export's answer waits until the request is stopped, as a browser's
    // fetch does.
    const slow: FetchFunction = (input, init) => {
      const fetch = hubFetch.current;
      if (fetch === undefined) throw new Error("no hub");
      if (!input.endsWith("/export")) return fetch(input, init);
      arrived();
      return new Promise((_, reject) => {
        init.signal?.addEventListener("abort", () => {
          reject(new DOMException("The operation was aborted.", "AbortError"));
        });
      });
    };
    const device = newDevice();
    const hub = fakeHub(crypto);
    hubFetch.current = hub.fetch;
    const controller = await start(device, hub, { saveFile }, slow);
    await controller.create();
    const state = signedIn(controller.getState());
    const stop = new AbortController();
    const outcome = state.api.exportAccount(stop.signal);
    await sent;
    stop.abort();
    expect((await outcome).ok).toBe(false);
    expect(saved).toEqual([]);
  });

  /**
   * A client core whose export requests open any answer to `bundle`: the
   * core checked the seal, and the bundle inside is what a hub framed.
   */
  function opensTo(bundle: (account: string, hub: string) => string) {
    return async () => ({
      ...core,
      loadCrypto: async () => {
        const loaded = await core.loadCrypto();
        const create = loaded.createExportRequest.bind(loaded);
        loaded.createExportRequest = (account, hubRoot) => {
          const request = create(account, hubRoot);
          request.open = () =>
            new TextEncoder().encode(bundle(toHex(account), toHex(loaded.hubAudience(hubRoot))));
          return request;
        };
        return loaded;
      },
    });
  }

  const line = (value: object) => `${JSON.stringify(value)}\n`;
  const header = (account: string, hub: string) =>
    line({
      type: "header",
      format: "whitespace-account-export",
      version: 1,
      account,
      hub,
      exported_at: 1_800_000_000,
    });
  const record = line({ type: "record", section: "profiles" });

  it("saves an opened bundle whose frame holds, under the account's name, with its count", async () => {
    const { saved, saveFile } = saving();
    const loadCore = opensTo(
      (account, hub) => header(account, hub) + record + line({ type: "end", records: 1 }),
    );
    const { hub, state } = await signedInDevice({ saveFile, loadCore });
    hub.answerExportsWith(framedExport());
    const outcome = await state.api.exportAccount();
    expect(outcome).toEqual({
      ok: true,
      value: {
        name: `whitespace-export-${state.account}-2027-01-15.jsonl`,
        records: 1,
        exportedAt: 1_800_000_000,
      },
    });
    expect(saved.map((file) => file.name)).toEqual([
      `whitespace-export-${state.account}-2027-01-15.jsonl`,
    ]);
  });

  it("saves the bundle of an organisation the person owns, and no other in its place", async () => {
    const { saved, saveFile } = saving();
    const organisation = "5".repeat(32);
    const end = line({ type: "end", records: 1 });
    let inside = organisation;
    const loadCore = opensTo((account, hub) => {
      expect(account).toBe(organisation);
      return header(inside, hub) + record + end;
    });
    const { hub, state } = await signedInDevice({ saveFile, loadCore });
    hub.answerExportsWith(framedExport());
    const ask = () => state.api.exportAccount(undefined, organisation);
    const name = `whitespace-export-${organisation}-2027-01-15.jsonl`;
    expect(await ask()).toMatchObject({ ok: true, value: { name } });
    expect(hub.requests.at(-1)).toMatchObject({
      path: `/identity/accounts/${state.account}/export`,
      query: `organisation=${organisation}`,
      signed: true,
    });
    inside = state.account;
    expect(await ask()).toEqual({ ok: false, problem: { kind: "export_failed" } });
    hub.queue(EXPORT, problem(404, "organisation_not_found"));
    expect(await ask()).toEqual({ ok: false, problem: { kind: "voice", why: "export" } });
    expect(saved.map((file) => file.name)).toEqual([name]);
  });

  it.each(["leaves the screen", "signs out"])(
    "saves nothing when the person %s as the answer arrives",
    async (what) => {
      const { saved, saveFile } = saving();
      const loadCore = opensTo(
        (account, hub) => header(account, hub) + record + line({ type: "end", records: 1 }),
      );
      const [device, hub, stop] = [newDevice(), fakeHub(crypto), new AbortController()];
      hub.answerExportsWith(framedExport());
      const answerLate: FetchFunction = async (input, init) => {
        const answer = await hub.fetch(input, init);
        if (input.endsWith("/export")) {
          if (what === "signs out") await controller.signOut();
          else stop.abort();
        }
        return answer;
      };
      const controller = await start(device, hub, { saveFile, loadCore }, answerLate);
      await controller.create();
      const { api } = signedIn(controller.getState());
      expect((await api.exportAccount(stop.signal)).ok).toBe(false);
      expect(saved).toEqual([]);
    },
  );

  it("saves nothing of an opened bundle that names another hub", async () => {
    const { saved, saveFile } = saving();
    const bundle = (account: string) =>
      header(account, "cd".repeat(32)) + record + line({ type: "end", records: 1 });
    const { hub, state } = await signedInDevice({ saveFile, loadCore: opensTo(bundle) });
    hub.answerExportsWith(framedExport());
    expect(await state.api.exportAccount()).toEqual({
      ok: false,
      problem: { kind: "export_failed" },
    });
    expect(saved).toEqual([]);
  });

  it("refuses with the API of a record this tab replaced, though the hub gave the same account id", async () => {
    const { saveFile } = saving();
    const device = newDevice();
    const account = "c".repeat(32);
    const hub = fakeHub(crypto, undefined, { accounts: [account, account] });
    const controller = await start(device, hub, { saveFile });
    await controller.create();
    const old = signedIn(controller.getState()).api;
    await controller.signOut();
    await controller.removeSignedOut();
    await controller.create();
    expect(signedIn(controller.getState()).account).toBe(account);
    expect(await old.exportAccount()).toEqual({ ok: false, problem: { kind: "unexpected" } });
    expect(hub.count(EXPORT)).toBe(0);
  });

  it("refuses with an API of an account that signed out", async () => {
    const { saveFile } = saving();
    const { hub, controller, state } = await signedInDevice({ saveFile });
    await controller.signOut();
    expect(await state.api.exportAccount()).toEqual({ ok: false, problem: { kind: "unexpected" } });
    expect(hub.count(EXPORT)).toBe(0);
  });
});

describe("the email address", () => {
  it("does not show where the hub keeps none, and any other failure is one", async () => {
    const { hub, state } = await signedInDevice();
    const { email } = state.api;
    hub.queue("GET /identity/email", problem(503, "email_unavailable"));
    expect(await email.read()).toEqual({ ok: true, value: null });
    hub.queue("GET /identity/email", problem(403, "device_paused"));
    expect(await email.read()).toEqual({ ok: false, problem: { kind: "device_paused" } });
  });

  it("says what each refusal of an address means", async () => {
    const { hub, state } = await signedInDevice();
    const { email } = state.api;
    const address = { text: "mira@mail.example", wayBack: false };
    const signed = await email.sign(null, { before: null, address });
    if (!signed.ok) throw new Error("not signed");
    const cases = [
      [problem(400, "email_invalid"), "invalid"],
      [problem(503, "email_unavailable"), "unavailable"],
      [problem(403, "email_code_wrong"), "code_wrong"],
      [problem(409, "email_code_over"), "code_over"],
      [problem(409, "broken_chain"), "changed"],
      [problem(409, "email_consent_wrong"), "changed"],
      // The key to the account is a new one. With 401 it would be the key of this device.
      [problem(403, "wrong_signer"), "changed"],
      [problem(403, "device_too_new"), "too_new"],
    ] as const;
    for (const [answer, why] of cases) {
      const refused = { ok: false, problem: { kind: "email", why } };
      hub.queue("PUT /identity/email", answer);
      expect(await email.send(signed.value, "12345678")).toEqual(refused);
      hub.queue("POST /identity/email/codes", answer);
      expect(await email.askCode(address.text, "en")).toEqual(refused);
    }
    hub.queue("POST /identity/email/codes", problem(429, "rate_limited"));
    expect(await email.askCode(address.text, "en")).toMatchObject({
      problem: { kind: "rate_limited" },
    });
  });
});
