import { inspect } from "node:util";
import {
  CryptoError,
  fromBase64,
  loadCrypto,
  RootKey,
  type Session,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { contains, hexOf, loadFixture } from "./helpers.ts";

const fixture = loadFixture();
const account = fixture.account;
const hub = fixture.hubRootKey;
const now = fixture.now;

let crypto: WhitespaceCrypto;
beforeAll(async () => {
  crypto = await loadCrypto();
});

function codeOf(run: () => unknown): string {
  try {
    run();
  } catch (error: unknown) {
    expect(error).toBeInstanceOf(CryptoError);
    return (error as CryptoError).code;
  }
  throw new Error("expected a CryptoError");
}

/** Every way a logger, a crash reporter or JSON could show a value. */
function shown(value: RootKey | Session): string {
  return [
    JSON.stringify(value),
    JSON.stringify({ value }),
    String(value),
    inspect(value),
    inspect(value, { showHidden: true, depth: 10 }),
    Object.keys(value).join(","),
    Object.getOwnPropertyNames(value).join(","),
  ].join("\n");
}

test("a root key restores from its stored form", () => {
  const root = crypto.generateRootKey();
  const stored = root.exportForDeviceStorage();
  const restored = crypto.restoreRootKey(stored);
  expect(hexOf(restored.keyId)).toBe(hexOf(root.keyId));
  expect(hexOf(restored.verifyingKey)).toBe(hexOf(root.verifyingKey));
  expect(root.verifyingKey[0]).toBe(0x41);
  // The caller's array is left as it was.
  expect(hexOf(crypto.restoreRootKey(stored).keyId)).toBe(hexOf(root.keyId));
  // Two keys differ: the random source works.
  expect(hexOf(crypto.generateRootKey().keyId)).not.toBe(hexOf(root.keyId));
});

test("the reservation body carries the root key", () => {
  const root = crypto.generateRootKey();
  const body = root.reservationBody();
  expect(Object.keys(body)).toEqual(["root_key"]);
  expect(hexOf(fromBase64(body.root_key))).toBe(hexOf(root.verifyingKey));
});

test("no secret shows in JSON, strings or inspection", () => {
  const root = crypto.generateRootKey();
  const session = crypto.generateSession(account, hub);
  const rootSecret = root.exportForDeviceStorage().subarray(6);
  const sessionSecret = session.exportForDeviceStorage().subarray(54);
  expect(rootSecret).toHaveLength(32);
  expect(sessionSecret).toHaveLength(32);
  for (const [value, secret] of [
    [root, rootSecret],
    [session, sessionSecret],
  ] as const) {
    const text = shown(value);
    expect(contains(text, secret)).toBe(false);
    // The check above can find the secret: it finds it in its own hex.
    expect(contains(hexOf(secret), secret)).toBe(true);
  }
  expect(JSON.stringify(root)).toBe(JSON.stringify({ type: "RootKey", keyId: hexOf(root.keyId) }));
  expect(inspect(session)).toBe(
    `Session { account: ${session.accountText}, deviceKeyId: ${hexOf(session.deviceKeyId)} }`,
  );
});

test("a session restores for its own hub only", () => {
  const session = crypto.generateSession(account, hub);
  const stored = session.exportForDeviceStorage();
  const restored = crypto.restoreSession(stored, hub);
  expect(restored.accountText).toBe(hexOf(account));
  expect(hexOf(restored.deviceKeyId)).toBe(hexOf(session.deviceKeyId));
  expect(hexOf(restored.audience)).toBe(hexOf(crypto.hubAudience(hub)));

  const otherHub = crypto.generateRootKey().verifyingKey;
  expect(codeOf(() => crypto.restoreSession(stored, otherHub))).toBe("wrong_hub");
  // A root key is not a device key, and the other way round.
  const rootStored = crypto.generateRootKey().exportForDeviceStorage();
  expect(codeOf(() => crypto.restoreSession(rootStored, hub))).toBe("wrong_key_kind");
  expect(codeOf(() => crypto.restoreRootKey(stored))).toBe("wrong_key_kind");
  expect(codeOf(() => crypto.restoreRootKey(new Uint8Array(38)))).toBe("state_corrupt");
});

test("a session needs a hub root key, not a device key", () => {
  const deviceKey = crypto.generateSession(account, hub).deviceKey;
  expect(codeOf(() => crypto.generateSession(account, deviceKey))).toBe("unsupported_algorithm");
  expect(codeOf(() => crypto.generateSession(account, new Uint8Array(3)))).toBe("invalid_input");
  expect(codeOf(() => crypto.generateSession(new Uint8Array(15), hub))).toBe("invalid_input");
});

test("times must be whole seconds a JavaScript number holds exactly", () => {
  const session = crypto.generateSession(account, hub);
  const input = { method: "GET", path: "/profiles/me", rawQuery: "", body: new Uint8Array() };
  for (const bad of [-1, 1.5, Number.NaN, Number.POSITIVE_INFINITY, 2 ** 53]) {
    expect(codeOf(() => session.signRequest(input, bad))).toBe("invalid_input");
  }
  expect(session.signRequest(input, 2 ** 53 - 1)).toHaveLength(4511);
});

test("the enrolment body checks the certificate", () => {
  const root = crypto.generateRootKey();
  const session = crypto.generateSession(account, hub);
  const certificate = root.certifyDevice(account, session.deviceKey, now);
  const body = session.createAccountBody(certificate, root.verifyingKey, now);
  expect(body.account).toBe(hexOf(account));
  expect(hexOf(fromBase64(body.certificate))).toBe(hexOf(certificate));

  // A certificate for another device key, or from another root key, is refused.
  const other = crypto.generateSession(account, hub);
  expect(codeOf(() => other.createAccountBody(certificate, root.verifyingKey, now))).toBe(
    "wrong_signer",
  );
  // The envelope names its signer's key id, so another root key is the wrong signer.
  const stranger = crypto.generateRootKey().verifyingKey;
  expect(codeOf(() => session.addDeviceBody(certificate, stranger, now))).toBe("wrong_signer");
  const forged = certificate.slice();
  forged[forged.length - 1] = (forged[forged.length - 1] ?? 0) ^ 1;
  expect(codeOf(() => session.addDeviceBody(forged, root.verifyingKey, now))).toBe("bad_signature");
});

test("signing out drops the device key", () => {
  const session = crypto.generateSession(account, hub);
  const signedOut = session.signOut(now);
  expect(Object.keys(signedOut.body)).toEqual(["sign_out"]);
  expect(hexOf(fromBase64(signedOut.body.sign_out))).toBe(hexOf(signedOut.envelope));
  expect(session.isSignedOut).toBe(true);
  const input = { method: "GET", path: "/profiles/me", rawQuery: "", body: new Uint8Array() };
  expect(codeOf(() => session.signRequest(input, now))).toBe("signed_out");
  expect(codeOf(() => session.signTextPost("Hi.", { createdAt: now }))).toBe("signed_out");
  expect(codeOf(() => session.exportForDeviceStorage())).toBe("signed_out");
});

test("a text post gets its id from the envelope", () => {
  const session = crypto.generateSession(account, hub);
  const post = session.signTextPost("Hello.", { language: "en", createdAt: now });
  expect(post.postIdText).toBe(crypto.postIdText(post.envelope));
  expect(post.postIdText).toBe(hexOf(post.postId));
  expect(hexOf(fromBase64(post.body.post))).toBe(hexOf(post.envelope));
  // The publish rule refuses text the hub would refuse.
  expect(codeOf(() => session.signTextPost(" padded", { createdAt: now }))).toBe("invalid_format");
  expect(codeOf(() => session.signTextPost("e\u0301", { createdAt: now }))).toBe("not_normalized");
});

test("a revocation names the device key", () => {
  const root = crypto.generateRootKey();
  const session = crypto.generateSession(account, hub);
  const revocation = root.revokeDevice(account, session.deviceKeyId, now);
  expect(hexOf(fromBase64(revocation.body.revocation))).toBe(hexOf(revocation.envelope));
  expect(codeOf(() => root.revokeDevice(account, new Uint8Array(31), now))).toBe("invalid_input");
});

test("content ids", () => {
  const data = new TextEncoder().encode("whitespace");
  expect(crypto.contentIdText(data)).toBe(hexOf(crypto.contentId(data)));
  expect(crypto.contentId(data)).toHaveLength(33);
});

test("a disposed key signs nothing", () => {
  const root = crypto.generateRootKey();
  root.dispose();
  expect(codeOf(() => root.keyId)).toBe("unexpected");
});

test("only loadCrypto makes the classes", () => {
  const make = RootKey as unknown as new (token: symbol, inner: unknown) => RootKey;
  expect(() => new make(Symbol("ws-ffi"), {})).toThrow(TypeError);
});
