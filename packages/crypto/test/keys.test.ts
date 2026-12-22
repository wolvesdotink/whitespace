import { format, inspect } from "node:util";
import { wasmBase64 } from "../src/generated/wasm.ts";
import * as glue from "../src/generated/ws_ffi.js";
import {
  CryptoError,
  fromBase64,
  loadCrypto,
  maxUnixSeconds,
  type PostDraft,
  RootKey,
  type UnixSeconds,
  unixSeconds,
  unixSecondsFromMillis,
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

/** A draft of one text block. */
function textDraft(text: string, language?: string): PostDraft {
  const blocks = [{ kind: "text", text }] as const;
  return language === undefined ? { blocks } : { blocks, language };
}

/** Every way a logger, a crash reporter or JSON could show a value. */
function shown(value: object): string {
  return [
    JSON.stringify(value),
    JSON.stringify({ value }),
    String(value),
    inspect(value),
    inspect(value, { showHidden: true, depth: 10 }),
    // Without the class's own inspection, as a logger that ignores it would.
    inspect(value, { customInspect: false, showHidden: true, depth: 10, getters: true }),
    format("%o %O %j", value, value, value),
    Object.keys(value).join(","),
    Object.getOwnPropertyNames(value).join(","),
  ].join("\n");
}

test("the secret detector finds every ordinary form", () => {
  const secret = new Uint8Array(32).map((_, i) => (i * 37 + 11) % 256);
  const stored = new Uint8Array([1, 2, 3, 4, 5, 6, ...secret]);
  // A positive control for each form: the detector must fire on a real leak.
  for (const leak of [
    hexOf(secret),
    hexOf(secret).toUpperCase(),
    Buffer.from(stored).toString("base64"),
    Buffer.from(stored).toString("base64url"),
    JSON.stringify([...stored]),
    JSON.stringify(stored),
    JSON.stringify({ seed: Buffer.from(stored) }),
    inspect(Buffer.from(stored)),
    inspect(stored),
    inspect([...stored]),
    inspect({ key: { seed: stored } }, { depth: 10 }),
    format("%o", stored),
    String([...stored]),
  ]) {
    expect([leak, contains(leak, secret)]).toEqual([leak, true]);
  }
  expect(contains(`RootKey { keyId: ${"ab".repeat(32)} }`, secret)).toBe(false);
});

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

test("a root key reads back from its phrase, and a text that is none says why", () => {
  const root = crypto.generateRootKey();
  const words = root.phrase().split(" ");
  const read = crypto.readPhrase(words.join("\n").toUpperCase());
  expect(read.ok && hexOf(read.rootKey.keyId)).toBe(hexOf(root.keyId));
  const faults = [words.with(6, "whitespace"), words.slice(1), Array(24).fill("abandon")].map(
    (wrong) => crypto.readPhrase(wrong.join(" ")),
  );
  expect(faults).toEqual([
    { ok: false, fault: { kind: "wrong_word", position: 7 } },
    { ok: false, fault: { kind: "wrong_count" } },
    { ok: false, fault: { kind: "wrong_checksum" } },
  ]);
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

test("times must be whole seconds up to the year 9999", () => {
  const session = crypto.generateSession(account, hub);
  const root = crypto.generateRootKey();
  const input = { method: "GET", path: "/profiles/me", rawQuery: "", body: new Uint8Array() };
  const millis = 1_700_000_000_000;
  // Values that are not numbers, which an untyped caller can pass. The
  // generated glue would coerce "1700000000" and `true` to numbers.
  const notNumbers: unknown[] = ["1700000000", true, null, undefined, 1_700_000_000n, [1], {}];
  const bad: unknown[] = [
    -1,
    1.5,
    Number.NaN,
    Number.POSITIVE_INFINITY,
    maxUnixSeconds + 1,
    millis,
    ...notNumbers,
  ];
  for (const value of bad) {
    expect(codeOf(() => unixSeconds(value as number))).toBe("invalid_input");
    // The signing methods check too, for a caller that casts past the type.
    const cast = value as UnixSeconds;
    expect(codeOf(() => session.signRequest(input, cast))).toBe("invalid_input");
    expect(codeOf(() => root.certifyDevice(account, session.deviceKey, cast))).toBe(
      "invalid_input",
    );
    expect(codeOf(() => root.revokeDevice(account, session.deviceKeyId, cast))).toBe(
      "invalid_input",
    );
    expect(codeOf(() => session.signPost(textDraft("Hi."), { createdAt: cast }))).toBe(
      "invalid_input",
    );
    expect(codeOf(() => session.signOut(cast))).toBe("invalid_input");
    const certificate = root.certifyDevice(account, session.deviceKey, unixSeconds(1_800_000_000));
    expect(codeOf(() => session.createAccountBody(certificate, root.verifyingKey, cast))).toBe(
      "invalid_input",
    );
    expect(codeOf(() => session.addDeviceBody(certificate, root.verifyingKey, cast))).toBe(
      "invalid_input",
    );
    expect(codeOf(() => session.signer(() => cast)(input))).toBe("invalid_input");
  }
  expect(session.isSignedOut).toBe(false);
  expect(session.signRequest(input, unixSeconds(maxUnixSeconds))).toHaveLength(4511);
  expect(unixSecondsFromMillis(millis)).toBe(Math.floor(millis / 1000));
  expect(unixSecondsFromMillis(1_800_000_123_999)).toBe(1_800_000_123);
});

test("text with a lone surrogate is refused before it is encoded", () => {
  const session = crypto.generateSession(account, hub);
  for (const bad of ["a\ud800", "\udc00b", "x\ud83dy", "\ude00\ud83d"]) {
    expect(codeOf(() => session.signPost(textDraft(bad), { createdAt: now }))).toBe(
      "invalid_input",
    );
    expect(codeOf(() => session.signPost(textDraft("Hi.", bad), { createdAt: now }))).toBe(
      "invalid_input",
    );
    for (const field of ["method", "path", "rawQuery"] as const) {
      const input = { method: "GET", path: "/profiles/me", rawQuery: "", body: new Uint8Array() };
      expect(codeOf(() => session.signRequest({ ...input, [field]: bad }, now))).toBe(
        "invalid_input",
      );
    }
  }
  // A valid surrogate pair is one code point and passes.
  const post = session.signPost(textDraft("Hello \ud83d\ude00"), { createdAt: now });
  const verified = new TextDecoder().decode(post.envelope);
  expect(verified).toContain("Hello \u{1f600}");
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
  expect(codeOf(() => session.signPost(textDraft("Hi."), { createdAt: now }))).toBe("signed_out");
  expect(codeOf(() => session.exportForDeviceStorage())).toBe("signed_out");
});

test("a text post gets its id from the envelope", () => {
  const session = crypto.generateSession(account, hub);
  const post = session.signPost(textDraft("Hello.", "en"), { createdAt: now });
  expect(post.postIdText).toBe(crypto.postIdText(post.envelope));
  expect(post.postIdText).toBe(hexOf(post.postId));
  expect(hexOf(fromBase64(post.body.post))).toBe(hexOf(post.envelope));
  // The publish rule refuses text the hub would refuse.
  expect(codeOf(() => session.signPost(textDraft(" padded"), { createdAt: now }))).toBe(
    "invalid_format",
  );
  expect(codeOf(() => session.signPost(textDraft("e\u0301"), { createdAt: now }))).toBe(
    "not_normalized",
  );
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
  const session = crypto.generateSession(account, hub);
  const deviceKey = session.deviceKey;
  root.dispose();
  session.dispose();
  expect(codeOf(() => root.certifyDevice(account, deviceKey, now))).toBe("unexpected");
  expect(codeOf(() => root.revokeDevice(account, new Uint8Array(32), now))).toBe("unexpected");
  const input = { method: "GET", path: "/profiles/me", rawQuery: "", body: new Uint8Array() };
  expect(codeOf(() => session.signRequest(input, now))).toBe("unexpected");
  expect(codeOf(() => session.signPost(textDraft("Hi."), { createdAt: now }))).toBe("unexpected");
});

test("errors carry no input: not in JSON, strings, inspection, the stack or a cause", () => {
  const root = crypto.generateRootKey();
  const session = crypto.generateSession(account, hub);
  const rootStored = root.exportForDeviceStorage();
  const sessionStored = session.exportForDeviceStorage();
  const damaged = rootStored.slice();
  damaged[0] = (damaged[0] ?? 0) ^ 1;
  const otherHub = crypto.generateRootKey().verifyingKey;
  const failures: [() => unknown, Uint8Array, string][] = [
    [() => crypto.restoreRootKey(damaged), rootStored.subarray(6), "state_corrupt"],
    [() => crypto.restoreRootKey(sessionStored), sessionStored.subarray(54), "wrong_key_kind"],
    [() => crypto.restoreSession(rootStored, hub), rootStored.subarray(6), "wrong_key_kind"],
    [() => crypto.restoreSession(sessionStored, otherHub), sessionStored.subarray(54), "wrong_hub"],
  ];
  for (const [run, secret, code] of failures) {
    let caught: unknown;
    try {
      run();
    } catch (error: unknown) {
      caught = error;
    }
    expect(caught).toBeInstanceOf(CryptoError);
    const error = caught as CryptoError;
    expect(error.code).toBe(code);
    expect(error.message).toBe(code);
    expect(error.cause).toBeUndefined();
    expect("cause" in error).toBe(false);
    const text = [shown(error), error.stack ?? "", inspect(error, { customInspect: false })].join(
      "\n",
    );
    expect(contains(text, secret)).toBe(false);
  }
});

test("a failed conversion of the hub key copies no secret into WebAssembly memory", async () => {
  // The loaded instance: init returns the exports once the module is loaded.
  const { memory } = await glue.default({ module_or_path: fromBase64(wasmBase64) });
  // A stored session made here, so its seed has never been in WebAssembly
  // memory. (Deriving a key leaves copies of its seed on the WebAssembly
  // stack, see the README, so a key the module made cannot serve here.)
  const seed = new Uint8Array(32);
  globalThis.crypto.getRandomValues(seed);
  const stored = new Uint8Array([
    ...[0x77, 0x73, 0x6b, 0x73, 1, 2],
    ...account,
    ...crypto.hubAudience(hub),
    ...seed,
  ]);
  const window = Buffer.from(seed.subarray(4, 28));
  const inMemory = () => Buffer.from(memory.buffer).indexOf(window) !== -1;
  expect(inMemory()).toBe(false);

  const throwing = {
    get length(): number {
      throw new Error("conversion failed");
    },
  } as unknown as Uint8Array;
  // The glue converts the hub key before the secret, so the secret never
  // reaches WebAssembly memory.
  expect(() => glue.Session.restore(throwing, stored)).toThrow("conversion failed");
  expect(inMemory()).toBe(false);
  // The wrapper refuses such an argument before the module sees anything.
  expect(codeOf(() => crypto.restoreSession(stored, throwing))).toBe("invalid_input");
  expect(inMemory()).toBe(false);

  // A positive control: a call that copies the bytes in and frees them
  // without wiping leaves them where the check finds them.
  glue.contentId(stored);
  expect(inMemory()).toBe(true);
});

test("only loadCrypto makes the classes", () => {
  const make = RootKey as unknown as new (token: symbol, inner: unknown) => RootKey;
  expect(() => new make(Symbol("ws-ffi"), {})).toThrow(TypeError);
});
