// The way back by mail, over the bindings of the web and of the phone builds.
// crates/ws-ffi/tests/recovery.rs holds the rules.

import { pinOrganisation, pinServedRootKey } from "../src/directory.ts";
import {
  CryptoError,
  finalizeAccount,
  fromBase64,
  loadCrypto,
  loadViewerState,
  MemorySecretStore,
  prepareReplacement,
  type RootKey,
  readReplacements,
  servedRecovery,
  signInWithPhrase,
  toBase64Url,
  toHex,
  type ViewerState,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { hexOf, loadFixture } from "./helpers.ts";

const f = loadFixture();
const ADDRESS = "Erika.Mustermann@Example.org";

let crypto: WhitespaceCrypto;
let rootKey: RootKey;
let successor: RootKey;
beforeAll(async () => {
  crypto = await loadCrypto();
  rootKey = rootKeyOf(f.accountPhrase);
  successor = rootKeyOf(f.successorPhrase);
});

function rootKeyOf(phrase: string): RootKey {
  const read = crypto.readPhrase(phrase);
  if (!read.ok) throw new Error("the fixture's phrase");
  return read.rootKey;
}

function newViewer(): ViewerState {
  const viewer = crypto.createViewerState(f.hubRootKey, () => f.now);
  for (const certificate of f.hubKeyCertificates) viewer.addHubKeyCertificate(certificate);
  return viewer;
}

function codeOf(run: () => unknown): string {
  try {
    run();
  } catch (error: unknown) {
    if (error instanceof CryptoError) return error.code;
    throw error;
  }
  throw new Error("expected a CryptoError");
}

test("the root key says which address the account has, turns the way back off and removes it", () => {
  const viewer = newViewer();
  viewer.pinOwnRootKey(f.account, f.accountRootKey);
  const none = crypto.noRecoveryConsent(f.account, f.hubRootKey);
  expect([none.address, none.envelope]).toEqual(["none", null]);
  let before = none;
  let newest: Uint8Array | null = null;
  const said = [
    { address: { text: ADDRESS, wayBack: true }, state: "way-back" },
    { address: { text: ADDRESS, wayBack: false }, state: "notices" },
    { address: null, state: "none" },
  ];
  for (const { address, state } of said) {
    const { envelope, salt } = rootKey.signRecoveryConsent({ before, address, signedAt: f.now });
    before = viewer.verifyRecoveryConsent(f.account, envelope, newest);
    expect(before.address).toBe(state);
    expect(salt !== null && before.isFor(ADDRESS, salt)).toBe(address !== null);
    newest = before.envelope;
  }
});

test("an address that no encoding can hold is refused, not changed", () => {
  const before = crypto.noRecoveryConsent(f.account, f.hubRootKey);
  const text = "erika\ud800@example.org";
  const address = { text, wayBack: true };
  const sign = () => rootKey.signRecoveryConsent({ before, address, signedAt: f.now });
  expect(codeOf(sign)).toBe("invalid_input");
  expect(codeOf(() => before.isFor(text, new Uint8Array(32)))).toBe("invalid_input");
});

/** The hub's answer after the account came back by mail with the successor's root key. */
function afterRecovery() {
  const { envelope: consent } = rootKey.signRecoveryConsent({
    before: crypto.noRecoveryConsent(f.account, f.hubRootKey),
    address: { text: ADDRESS, wayBack: true },
    signedAt: f.now,
  });
  const recovery = successor.recover({
    account: f.account,
    hubRootKey: f.hubRootKey,
    oldRootKey: f.accountRootKey,
    previous: null,
    end: [f.active.deviceKeyId],
    consent,
    signedAt: f.now,
  });
  return { statement: toBase64Url(f.successorStatement), changes: [toBase64Url(recovery)] };
}

test("a person is told of a way back by mail before their app takes it", () => {
  const viewer = newViewer();
  viewer.pinOwnRootKey(f.account, f.accountRootKey);
  const served = afterRecovery();
  expect(codeOf(() => pinServedRootKey(viewer, f.account, served))).toBe("root_key_recovered");
  const found = servedRecovery(viewer, f.account, served);
  if (found === null) throw new Error("no recovery");
  expect(hexOf(found.rootKey)).toBe(hexOf(successor.verifyingKey));
  expect(found.recoveredAt).toBe(f.now);
  expect(viewer.recoveredAt(f.account)).toBeNull();

  viewer.takeRecovery(found);
  pinServedRootKey(viewer, f.account, served);
  expect(servedRecovery(viewer, f.account, served)).toBeNull();
  expect(viewer.recoveredAt(f.account)).toBe(f.now);

  // The hub calls the same account an organisation, which has no way back by mail.
  const organisation = () => pinOrganisation(newViewer(), f.account, served, null, () => true);
  expect(codeOf(organisation)).toBe("root_key_changed");
});

test("the words that were lost sign nobody in after a way back by mail, and say since when", async () => {
  const served: Record<string, object> = {
    "account-lookups": { account: toHex(f.account) },
    "hub-keys": { certificates: f.hubKeyCertificates.map(toBase64Url) },
    "root-key": afterRecovery(),
  };
  const result = await signInWithPhrase(crypto, {
    baseUrl: "http://127.0.0.1",
    fetch: async (url) =>
      Response.json(served[/hub-keys|root-key|account-lookups/.exec(url)?.[0] ?? ""]),
    hubRootKey: f.hubRootKey,
    store: new MemorySecretStore(),
    clock: () => f.now,
    phrase: f.accountPhrase,
  });
  expect(result).toEqual({ ok: false, step: "recovered", at: f.now });
});

test("a device from before a way back by mail reads when it was, and never takes the new root key", async () => {
  const served: Record<string, object> = {
    "account-lookups": { account: toHex(f.account) },
    "hub-keys": { certificates: f.hubKeyCertificates.map(toBase64Url) },
    "root-key": { statement: toBase64Url(f.rootKeyStatement), changes: [] },
  };
  const store = new MemorySecretStore();
  const options = {
    baseUrl: "http://127.0.0.1",
    fetch: async (url: string, init: RequestInit) => {
      const what = /hub-keys|root-key|account-lookups/.exec(url)?.[0];
      if (what !== undefined) return Response.json(served[what]);
      // The hub's word that it took the new device: whose key signed the request.
      const signature = new Headers(init.headers).get("Whitespace-Signature") ?? "";
      const key_id = toHex(fromBase64(signature).subarray(17, 49));
      return Response.json({ key_id, recorded_at: f.now }, { status: 201 });
    },
    hubRootKey: f.hubRootKey,
    store,
    clock: () => f.now,
    allowCleartextSigning: true,
  };
  const signedIn = await signInWithPhrase(crypto, { ...options, phrase: f.accountPhrase });
  if (!signedIn.ok) throw new Error(signedIn.step);
  await finalizeAccount(crypto, store, f.hubRootKey, signedIn.record);
  const none = { ok: true, changes: 0, kept: [], endedAt: null };
  expect(await readReplacements(crypto, options)).toEqual({ ...none, recoveredAt: null });

  served["root-key"] = afterRecovery();
  const own = async () =>
    (await loadViewerState(crypto, store, f.hubRootKey))?.pinnedRootKey(f.account);
  // Also at the next start: reading it is no yes to it.
  for (const _ of ["first", "second"]) {
    expect(await readReplacements(crypto, options)).toEqual({ ...none, recoveredAt: f.now });
    expect(await own()).toEqual(f.accountRootKey);
  }
  expect(await prepareReplacement(crypto, options)).toMatchObject({
    ...{ ok: false, step: "unverified", code: "root_key_recovered" },
  });
});
