// The step that makes a passkey, and a key file, against the real hub and with
// the crypto package's own proof. session-passkeys.test.ts plays that proof.

import * as core from "@whitespace/crypto";
import { startHub, stopAllHubs, type TestHub } from "@whitespace/crypto/test-hub";
import { memoryPasskeys } from "@whitespace/crypto/test-passkeys";
import { nodeFetch } from "../testing/nodeFetch";
import { environmentFor, newDevice, startedController } from "../testing/session";

let hub: TestHub;
let crypto: core.WhitespaceCrypto;

beforeAll(async () => {
  crypto = await core.loadCrypto();
  hub = await startHub();
});

afterAll(() => stopAllHubs());

/** An account whose device holds its root key, and what another tab writes at the end of a proof. */
async function account(handle: string) {
  const device = newDevice();
  const passkeys = memoryPasskeys();
  let file: Uint8Array | null = null;
  const settings = {
    baseUrl: hub.url,
    hubRootKey: hub.rootKey,
    store: device.store,
    allowCleartextSigning: true,
    fetch: nodeFetch,
  };
  /** Takes the last opener off, which the hub refuses: the list and the key are as before. */
  const otherTab = async () => {
    const rootKey = await core.loadRootKey(crypto, device.store);
    const read = await core.readOpeners(crypto, settings);
    if (rootKey === null || !read.ok || read.list === null) throw new Error("nothing to take off");
    const refused = await core.removeLastOpener(crypto, {
      ...settings,
      ...{ rootKey, before: read.list, remove: read.openers.map(({ id }) => core.toHex(id)) },
      fetch: async (url, init) =>
        init.method === "PUT"
          ? Response.json(
              { type: "about:blank", title: "no", status: 409, code: "openers_missing" },
              { status: 409, headers: { "Content-Type": "application/problem+json" } },
            )
          : nodeFetch(url, init),
    });
    expect(refused).toMatchObject({ step: "read" });
  };
  const tab = { writes: true };
  const controller = await startedController(
    environmentFor(
      device,
      {
        ...settings,
        fetch: async (url, init) => {
          const answer = await nodeFetch(url, init);
          if (url.endsWith("/identity/openers/opened") && tab.writes) {
            tab.writes = false;
            await otherTab();
          }
          return answer;
        },
      },
      {
        passkeys,
        oneTab: async () => () => {},
        saveFile: async ({ bytes }) => {
          file = bytes.slice();
        },
        pickSmallFile: async () => file?.slice() ?? null,
      },
    ),
  );
  await controller.create();
  const state = controller.getState();
  if (state.status !== "signed_in") throw new Error(state.status);
  const saved = await state.api.saveProfile({ handle, display_name: handle });
  expect(saved).toMatchObject({ ok: true });
  controller.finishOnboarding();
  const holdsKey = async () => (await core.readAccountRecord(device.store))?.rootKey === "held";
  return { controller, passkeys, api: state.api, tab, holdsKey };
}

const otherTab = { kind: "passkey", why: "other_tab" };

test("a passkey is asked for again when another tab wrote the account record during its proof", async () => {
  const { controller, passkeys, tab, holdsKey } = await account("setup.passkey");
  // The provider gives the secret as the passkey is used, so one press makes, sends and proves it.
  passkeys.secretAtCreation = false;
  const setup = controller.passkeySetup();
  expect(await setup?.read()).toMatchObject({ ok: true, value: { step: "save" } });
  const again = { step: "check", problem: otherTab, another: false };
  expect(await setup?.press("save")).toEqual(again);
  expect(await holdsKey()).toBe(true);
  expect(await setup?.press("check")).toMatchObject({ step: "kept", problem: null });
  expect(tab.writes).toBe(false);
  expect(await holdsKey()).toBe(false);
});

test("so is a key file, on both pages that check one", async () => {
  const { controller, api, tab, holdsKey } = await account("setup.file");
  const { keyFile } = api.passkeys;
  expect(await keyFile?.save("Whoever has this file has the account.")).toMatchObject({ ok: true });
  const choose = async () => {
    const chosen = await keyFile?.open();
    if (!chosen?.ok) throw new Error("no file");
    return chosen.value;
  };
  const signed = await api.passkeys.sign(null, { before: null, add: await choose() });
  if (!signed.ok) throw new Error(signed.problem.kind);
  expect(await api.passkeys.send(signed.value)).toMatchObject({ ok: true });

  expect(await api.passkeys.prove(await choose())).toEqual({ ok: false, problem: otherTab });
  expect(await holdsKey()).toBe(true);
  const setup = controller.passkeySetup();
  expect(await setup?.read()).toMatchObject({ ok: true, value: { step: "file" } });
  tab.writes = true;
  expect(await setup?.file({ ok: true, value: await choose() })).toMatchObject({
    ...{ step: "file", problem: otherTab },
  });
  expect(await holdsKey()).toBe(true);
  expect(await setup?.file({ ok: true, value: await choose() })).toMatchObject({ step: "kept" });
  expect(await holdsKey()).toBe(false);
});
