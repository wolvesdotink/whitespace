// Passkeys and key files that open an account, over the bindings of the web
// and of the phone builds. crates/ws-ffi/tests/openers.rs holds the rules.

import { inspect } from "node:util";
import {
  CryptoError,
  fromBase64,
  loadCrypto,
  type OpenerEntry,
  type OpenerList,
  type RootKey,
  type ViewerState,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { nativePasskeys } from "../src/passkey.ts";
import { changeToSuccessor, hexOf, loadFixture } from "./helpers.ts";
import { memoryPasskeys } from "./passkeys.ts";

const f = loadFixture();
const secrets = [1, 2, 3].map((byte) => new Uint8Array(32).fill(byte));
const [first = new Uint8Array(), second = new Uint8Array(), third = new Uint8Array()] = secrets;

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

const entry = (secret: Uint8Array, name: string, credentialId: Uint8Array | null) =>
  crypto.opener(secret).entry({
    account: f.account,
    hubRootKey: f.hubRootKey,
    rootKey: rootKey.verifyingKey,
    credentialId,
    name,
    madeAt: f.now,
  });

/** The list after `before`, which keeps all of it. */
const listWith = (before: OpenerList, add: OpenerEntry | null) =>
  rootKey.signOpeners({
    before,
    keep: before.openers.map(({ id }) => id),
    add,
    signedAt: f.now,
  });

test("a passkey opens the account on a device that knows nothing of it", () => {
  const none = crypto.noOpeners(f.account, f.hubRootKey);
  expect([none.openers, none.envelope]).toEqual([[], null]);
  const signed = listWith(none, entry(first, "iCloud Keychain", new Uint8Array([7, 8])));
  const [copy] = signed.shares;
  const opener = crypto.opener(first);
  if (copy === undefined) throw new Error("no copy");
  expect(hexOf(copy.id)).toBe(hexOf(opener.id));

  const viewer = newViewer();
  const answer = {
    share: copy.share,
    openers: signed.envelope,
    statement: f.rootKeyStatement,
    changes: [],
  };
  // The answer for one passkey with another one in hand.
  expect(codeOf(() => viewer.signIn({ ...answer, opener: crypto.opener(second) }))).toBe(
    "bad_signature",
  );
  expect(viewer.pinnedRootKey(f.account)).toBeNull();
  const opened = viewer.signIn({ ...answer, opener });
  expect(hexOf(opened.account)).toBe(hexOf(f.account));
  expect(hexOf(opened.rootKey.keyId)).toBe(hexOf(rootKey.keyId));
  expect(opened.openers.openers).toEqual([
    {
      id: opener.id,
      credentialId: new Uint8Array([7, 8]),
      name: "iCloud Keychain",
      madeOn: Math.floor(f.now / 86_400),
    },
  ]);
  // The device knows the account from now on.
  const again = opener.openShare(f.account, rootKey.verifyingKey, copy.share);
  expect(hexOf(again.keyId)).toBe(hexOf(rootKey.keyId));
});

test("a list takes in the opener that another device asks for, and lets one go", () => {
  const viewer = newViewer();
  viewer.pinRootKey(f.account, f.rootKeyStatement, []);
  const one = listWith(crypto.noOpeners(f.account, f.hubRootKey), entry(first, "one", first));
  let list = viewer.verifyOpeners(f.account, one.envelope, null);

  // The device of the fixture's standing did not sign this request.
  const device = crypto.generateSession(f.account, f.hubRootKey);
  const request = device.requestOpener(entry(second, "two", null), f.now);
  expect(codeOf(() => viewer.verifyOpenerRequest(f.account, f.active.standing, request))).toBe(
    "wrong_signer",
  );

  const asked = viewer.verifyOpenerRequest(f.account, f.active.standing, f.openerRequest);
  const id = crypto.opener(second).id;
  const madeOn = Math.floor(f.now / 86_400);
  expect(asked.info).toEqual({ id, credentialId: null, name: "two", madeOn });
  const two = listWith(list, asked);
  expect(two.shares.map(({ id }) => hexOf(id))).toEqual([hexOf(crypto.opener(second).id)]);
  list = viewer.verifyOpeners(f.account, two.envelope, one.envelope);
  const keep = list.openers.filter(({ credentialId }) => credentialId === null);
  expect(keep.map(({ name }) => name)).toEqual(["two"]);
  const signOff = { before: list, keep: keep.map(({ id }) => id), signedAt: f.now };
  const three = rootKey.signOpeners({ ...signOff, add: null });
  expect(three.shares).toEqual([]);
  list = viewer.verifyOpeners(f.account, three.envelope, list.envelope);
  expect(list.openers.map(({ name }) => name)).toEqual(["two"]);
  expect(codeOf(() => viewer.verifyOpeners(f.account, two.envelope, three.envelope))).toBe(
    "broken_chain",
  );
});

test("a new root key goes to the openers that stay, and one of them signs in with it", () => {
  const none = crypto.noOpeners(f.account, f.hubRootKey);
  const { envelope } = listWith(none, entry(first, "one", first));
  const viewer = newViewer();
  viewer.pinRootKey(f.account, f.rootKeyStatement, []);
  const before = viewer.verifyOpeners(f.account, envelope, null);
  const keep = before.openers.map(({ id }) => id);
  const signed = successor.signOpeners({ before, keep, add: null, signedAt: f.now });
  const [copy] = signed.shares;
  if (copy === undefined) throw new Error("no copy");
  const opened = newViewer().signIn({
    opener: crypto.opener(first),
    share: copy.share,
    openers: signed.envelope,
    statement: f.successorStatement,
    changes: [fromBase64(changeToSuccessor(crypto, f))],
  });
  expect(hexOf(opened.rootKey.keyId)).toBe(hexOf(successor.keyId));
  expect(opened.openers.openers).toEqual(before.openers);
});

const id = new Uint8Array([7]);
const phone = nativePasskeys(
  {
    create: async () => ({ id, account: null, secret: third.slice() }),
    open: async () => ({ id, account: f.account, secret: third.slice() }),
    close: () => {},
  },
  "app.example",
);

test.each([
  ["the double of the tests", memoryPasskeys()],
  ["a phone", phone],
])(
  "the secret of a new passkey opens nothing until the passkey is used: %s",
  async (_, passkeys) => {
    const made = await passkeys.create({ account: f.account, name: "alice", existing: [] });
    if (!made.ok || made.secret === null) throw new Error("no secret");
    const { secret } = made;
    const none = crypto.noOpeners(f.account, f.hubRootKey);
    const signed = listWith(none, entry(secret, "one", made.id));
    const [copy] = signed.shares;
    if (copy === undefined) throw new Error("no copy");
    const openedBy = (bytes: Uint8Array) =>
      crypto.opener(bytes).openShare(f.account, rootKey.verifyingKey, copy.share);
    expect(codeOf(() => openedBy(secret))).toBe("invalid_input");
    const used = await passkeys.open([made.id]);
    if (!used.ok) throw new Error(used.reason);
    expect(hexOf(openedBy(used.secret).keyId)).toBe(hexOf(rootKey.keyId));
  },
);

test("an opener shows its id and nothing of its secret", () => {
  const opener = crypto.opener(third);
  const id = hexOf(opener.id);
  expect(JSON.stringify(opener)).toBe(JSON.stringify({ type: "Opener", id }));
  expect(inspect(opener)).toBe(`Opener { id: ${id} }`);
  expect(third).toEqual(new Uint8Array(32).fill(3));
  expect(codeOf(() => crypto.opener(new Uint8Array(31)))).toBe("invalid_input");
  // Half of a character, which would come back as another name.
  expect(codeOf(() => entry(third, "\ud83d", null))).toBe("invalid_input");
});
