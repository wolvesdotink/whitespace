// The way back by mail, over the bindings of the web and of the phone builds.
// crates/ws-ffi/tests/recovery.rs holds the rules.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createApiClient } from "@whitespace/api-client";
import {
  accountStandings,
  pinOrganisation,
  pinServedRootKey,
  rootKeyPast,
} from "../src/directory.ts";
import {
  CryptoError,
  compareCode,
  finalizeAccount,
  fromBase64,
  loadCrypto,
  loadViewerState,
  MemorySecretStore,
  OrganisationKeys,
  prepareReplacement,
  type RootKey,
  readCameBack,
  readPost,
  readReplacements,
  servedRecovery,
  signInWithPhrase,
  toBase64Url,
  toHex,
  unixSeconds,
  type ViewerState,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { changeToSuccessor, hexOf, loadFixture } from "./helpers.ts";
import { problem } from "./world.ts";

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
function afterRecovery(signedAt = f.now) {
  const { envelope: consent } = rootKey.signRecoveryConsent({
    before: crypto.noRecoveryConsent(f.account, f.hubRootKey),
    address: { text: ADDRESS, wayBack: true },
    signedAt,
  });
  const recovery = successor.recover({
    account: f.account,
    hubRootKey: f.hubRootKey,
    oldRootKey: f.accountRootKey,
    previous: null,
    end: [f.active.deviceKeyId],
    consent,
    signedAt,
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

describe("who reads somebody that came back by mail", () => {
  const DAY = 86_400;
  /** A hub that serves one post, and `rootKey` as the author's. */
  function hubWith(rootKey: object, { post, record, standing, postId } = f.active) {
    const certificates = f.hubKeyCertificates.map(toBase64Url);
    const served: Record<string, object> = {
      "hub-keys": { certificates },
      "root-key": rootKey,
      "key-standings": { answers: [toBase64Url(standing)] },
      posts: {
        post: toBase64Url(post),
        publication: toBase64Url(record),
        delisted: [],
        directory: {
          key_standings: [toBase64Url(standing)],
          hub_key_certificates: certificates,
        },
      },
    };
    const client = createApiClient({
      baseUrl: "http://127.0.0.1",
      fetch: async (url) =>
        Response.json(served[/hub-keys|root-key|key-standings|posts/.exec(url)?.[0] ?? ""]),
    });
    const account = toHex(f.account);
    return {
      cameBack: (viewer: ViewerState) => readCameBack(client, viewer, account),
      post: (viewer: ViewerState, shows = true) => {
        const cameBack = shows && ({ cameBack: "shown" } as const);
        return readPost({ client, viewer, postId: hexOf(postId), ...cameBack });
      },
      standings: (viewer: ViewerState, cameBack?: "asked") =>
        accountStandings(client, viewer, account, cameBack),
    };
  }
  const stranger = () => crypto.createViewerState(f.hubRootKey, () => f.now);
  const pinnedOf = (viewer: ViewerState) => {
    const rootKey = viewer.rootKeyPin(f.account);
    return rootKey && hexOf(rootKey);
  };

  /** The answer to which the standings and the posts of the fixture fit. */
  const followed = {
    statement: toBase64Url(f.successorStatement),
    changes: [toBase64Url(f.cameBack.recovery)],
  };
  const cameBackAt = unixSeconds(f.now - 300);

  test("gets the date with what the person published before and after", async () => {
    const before = { ...f.active, standing: f.cameBack.endedStanding };
    for (const published of [before, f.cameBack.published])
      expect(await hubWith(followed, published).post(stranger())).toMatchObject({
        kind: "verified",
        post: { cameBackAt },
      });
    expect(
      await hubWith({ statement: toBase64Url(f.rootKeyStatement) }).post(stranger()),
    ).toMatchObject({ kind: "verified", post: { cameBackAt: null } });
  });

  test.each([
    ["today", 0, true],
    ["90 days ago less a second", 90 * DAY - 1, true],
    ["90 days ago", 90 * DAY, false],
  ])("gets the date for 90 days: %s", async (_, ago, isMarked) => {
    const at = unixSeconds(f.now - ago);
    const viewer = stranger();
    expect(await hubWith(afterRecovery(at)).cameBack(viewer)).toBe(isMarked ? at : null);
    // A conversation asks, however long ago it was.
    expect(viewer.wayBackOf(f.account)).toEqual({ rootKey: successor.verifyingKey, at });
  });

  test("gets the date for 90 days also where the clock was set back", async () => {
    let now: number = f.now;
    const viewer = crypto.createViewerState(f.hubRootKey, () => unixSeconds(now));
    await hubWith({ statement: toBase64Url(f.rootKeyStatement) }).cameBack(viewer);
    now = f.now - 100 * DAY;
    const at = unixSeconds(f.now - 91 * DAY);
    expect(await hubWith(afterRecovery(at)).cameBack(viewer)).toBe(at);
  });

  test("hears of one that was dated back, if they read the person before", async () => {
    const viewer = stranger();
    expect(
      await hubWith({ statement: toBase64Url(f.rootKeyStatement) }).cameBack(viewer),
    ).toBeNull();
    const at = unixSeconds(f.now - 91 * DAY);
    expect(await hubWith(afterRecovery(at)).cameBack(viewer)).toBe(at);
  });

  test("does not go back to the lost root key with an older answer", async () => {
    const viewer = stranger();
    await hubWith(afterRecovery()).cameBack(viewer);
    const older = hubWith({ statement: toBase64Url(f.rootKeyStatement) });
    expect(await older.cameBack(viewer)).toBe(f.now);
    expect(pinnedOf(viewer)).toBe(hexOf(successor.verifyingKey));
  });

  test("takes no root key that the hub did not sign, or that no way back leads to", async () => {
    const { statement, changes } = afterRecovery();
    const forged = f.successorStatement.slice();
    forged.set([(forged.at(-1) ?? 0) ^ 1], forged.length - 1);
    for (const served of [
      { statement: toBase64Url(forged), changes },
      { statement: toBase64Url(f.rootKeyStatement), changes },
    ]) {
      const viewer = stranger();
      expect(await hubWith(served).cameBack(viewer)).toBeNull();
      expect(pinnedOf(viewer)).toBeNull();
    }
    expect(statement).toBe(toBase64Url(f.successorStatement));
  });

  test("keeps a root key that the device knows first hand", async () => {
    const viewer = newViewer();
    viewer.pinOwnRootKey(f.account, f.accountRootKey);
    const stored = crypto.restoreViewerState(
      f.hubRootKey,
      viewer.exportForDeviceStorage(),
      () => f.now,
    );
    for (const kept of [viewer, stored]) {
      expect(await hubWith(afterRecovery()).cameBack(kept)).toBeNull();
      expect(pinnedOf(kept)).toBe(hexOf(f.accountRootKey));
    }
  });

  describe("and does not say that it shows the date gets nothing, also once a post took the root key", () => {
    const refused = { code: "root_key_recovered" };
    const hub = hubWith(followed, f.cameBack.published);
    const taken = async () => {
      const viewer = stranger();
      expect(await hub.post(viewer)).toMatchObject({ kind: "verified" });
      return viewer;
    };

    test("no post", async () => {
      expect(await hub.post(await taken(), false)).toEqual({ kind: "unverified" });
    });

    test("no file of a draft that an organisation shares", async () => {
      const viewer = await taken();
      const manifest = { envelope: new Uint8Array(), receivedAt: f.now };
      const input = { manifest, standings: [], account: f.account };
      const file = { original: "", isSound: false };
      expect(() => viewer.verifySharedDerivation(input, file, new Uint8Array())).toThrow(
        expect.objectContaining(refused),
      );
    });
  });

  test("asks in a conversation about a way back after what was agreed, and about no other change", async () => {
    const account = toHex(f.account);
    const past = (viewer: ViewerState, agreed: string | null) =>
      rootKeyPast(crypto, viewer, account, agreed);
    const viewer = stranger();
    const before = hubWith({ statement: toBase64Url(f.rootKeyStatement) });
    await before.standings(viewer);
    expect(past(viewer, null)).toEqual({ last: null, cameBackAt: null });

    const hub = hubWith(followed, f.cameBack.published);
    // Nobody else gets a device of theirs.
    await expect(hub.standings(viewer)).rejects.toMatchObject({ code: "root_key_recovered" });
    await hub.standings(viewer, "asked");
    const last = crypto.contentIdText(f.cameBack.recovery);
    expect(past(viewer, null)).toEqual({ last, cameBackAt });
    // A yes counts for this way back, and a chain without what was agreed has none.
    expect(past(viewer, last)).toEqual({ last, cameBackAt: null });
    expect(past(viewer, "z".repeat(66))).toEqual({ last, cameBackAt });
    // Also where a post took the root key, and at first contact.
    const reader = stranger();
    expect(await hub.post(reader)).toMatchObject({ kind: "verified" });
    expect(past(reader, null)).toEqual({ last, cameBackAt });
    // New words after a yes: the root key signed that change itself.
    const planned = fromBase64(changeToSuccessor(crypto, f));
    Object.assign(viewer, { rootKeyChanges: () => [f.cameBack.recovery, planned] });
    expect(past(viewer, last)).toEqual({ last: crypto.contentIdText(planned), cameBackAt: null });
    expect(past(viewer, null)).toMatchObject({ cameBackAt });
  });
});

test("a member of an organisation who came back has another code and the date with it, and their devices get no key before somebody compared that code", async () => {
  const organisation = "0c".repeat(16);
  const account = toHex(f.account);
  const id = toHex(f.active.deviceKeyId);
  const listed = { account, owner: false, key_id: id, recorded_at: f.now };
  const device = { ...listed, receiving_key: toBase64Url(f.receivingKey), shares: [] };
  const answers: Record<string, object> = {
    "/identity/receiving-keys": { devices: [device] },
    "/directory/hub-keys": { certificates: f.hubKeyCertificates.map(toBase64Url) },
    [`/directory/accounts/${account}/root-key`]: { statement: toBase64Url(f.rootKeyStatement) },
    [`/directory/key-standings/${id}`]: { answer: toBase64Url(f.active.standing) },
  };
  const client = createApiClient({
    baseUrl: "https://hub.test",
    signer: () => "c2ln",
    fetch: async (url) => {
      const { pathname } = new URL(String(url));
      if (pathname === `/identity/key-shares/${id}`) return new Response(null, { status: 204 });
      const answer = answers[pathname];
      return answer === undefined ? problem(404, "not_found") : Response.json(answer);
    },
  });
  const keys = new OrganisationKeys({
    crypto,
    store: new MemorySecretStore(),
    clientOf: () => client,
    session: crypto.generateSession(new Uint8Array(16).fill(14), f.hubRootKey),
    hubRootKey: f.hubRootKey,
    viewer: async () => crypto.createViewerState(f.hubRootKey, () => f.now),
  });
  // The device keeps the keys it makes, although this hub does not take them.
  await expect(keys.setUp(organisation)).rejects.toThrow();
  const share = async () => {
    const [member] = await keys.members(organisation);
    return keys.share(organisation, "voice", member?.devices ?? []);
  };
  const before = compareCode(crypto, f.accountRootKey);
  await keys.confirm(organisation, account, before, "voice");
  expect(await keys.members(organisation)).toMatchObject([
    { code: before, confirmed: "voice", cameBackAt: null },
  ]);
  expect(await share()).toBe("shared");

  answers[`/directory/accounts/${account}/root-key`] = afterRecovery();
  answers[`/directory/key-standings/${id}`] = { answer: toBase64Url(f.cameBack.endedStanding) };
  const code = compareCode(crypto, successor.verifyingKey);
  expect(await keys.members(organisation)).toMatchObject([
    { code, confirmed: "other_code", cameBackAt: f.now },
  ]);
  expect(await share()).toBe("unconfirmed");
  // From here on the new root key decides, which did not certify the device from before.
  await keys.confirm(organisation, account, code, "voice");
  await expect(share()).rejects.toMatchObject({ code: "wrong_signer" });
});

/** What a viewer state verifies without saying so, and why nobody misses it. */
const UNMARKED: Record<string, string> = {
  verifyRecoveryConsent: "the own account's",
  verifyOpeners: "the own account's",
  verifyOpenerRequest: "the own account's",
  verifyStanding: "the own account's; `keyStandings`, for all others, refuses",
  verifyDerivation: "goes with a post that carries it",
  verifyImageVersions: "goes with a post that carries it",
  verifyDraftDerivation: "goes with a draft that carries it",
  verifySharedDerivation: "nobody signed the draft it goes with, and it refuses",
  verifyFigures: "the hub signs them",
  verifyStoryDerivation: "goes with a story that carries it",
  verifyProviderEntry: "the hub signs it",
};

test("whatever else a viewer state verifies of an account carries the date too", () => {
  const source = readFileSync(join(__dirname, "../src/core.ts"), "utf8");
  const viewer = source.slice(source.indexOf("export class ViewerState"));
  const methods = viewer.slice(0, viewer.indexOf("\n}\n")).split(/^ {2}(?=\w)/m);
  const verifying = methods.filter((method) => method.startsWith("verify"));
  expect(verifying.length).toBeGreaterThan(Object.keys(UNMARKED).length);
  const unmarked = verifying.filter((method) => !/#marked\(|#markOf\(/.test(method));
  expect(unmarked.map((method) => /^\w+/.exec(method)?.[0]).sort()).toEqual(
    Object.keys(UNMARKED).sort(),
  );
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
