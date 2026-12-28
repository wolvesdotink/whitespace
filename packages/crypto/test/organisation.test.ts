// The keys of an organisation over the bindings of the web and of the phone
// builds. crates/ws-ffi/tests/organisation.rs holds the rules.

import {
  CryptoError,
  compareCode,
  loadCrypto,
  type Session,
  type ViewerState,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { hexOf, loadFixture } from "./helpers.ts";

const f = loadFixture();
const organisation = new Uint8Array(16).fill(0x0e);

let crypto: WhitespaceCrypto;
let device: Session;
beforeAll(async () => {
  crypto = await loadCrypto();
  device = crypto.generateSession(f.account, f.hubRootKey);
});

function codeOf(run: () => unknown): string {
  try {
    run();
  } catch (error: unknown) {
    if (error instanceof CryptoError) return error.code;
    throw error;
  }
  throw new Error("expected a CryptoError");
}

test("a device keeps an organisation's keys as shares that no other device opens", () => {
  const voice = crypto.generateVoiceKey(organisation);
  const root = crypto.generateOrganisationRootKey(organisation);
  const kept = voice.shareWithSelf(device);

  const opened = device.openShare(organisation, voice.verifyingKey, kept);
  const session = opened.session(device);
  expect(hexOf(session.account)).toBe(hexOf(organisation));
  expect(hexOf(session.audience)).toBe(hexOf(device.audience));
  expect(hexOf(session.deviceKeyId)).toBe(hexOf(voice.keyId));
  const again = device.openShare(organisation, root.verifyingKey, root.shareWithSelf(device));
  expect(hexOf(again.rootKey().keyId)).toBe(hexOf(root.keyId));

  const other = crypto.generateSession(f.account, f.hubRootKey);
  expect(codeOf(() => other.openShare(organisation, voice.verifyingKey, kept))).toBe(
    "bad_signature",
  );
  expect(codeOf(() => device.openShare(organisation, root.verifyingKey, kept))).toBe(
    "wrong_signer",
  );
  expect(codeOf(() => opened.rootKey())).toBe("wrong_key_kind");
});

test("a share goes to a device that the pinned root key certified, with its own receiving key", () => {
  const viewer: ViewerState = crypto.createViewerState(f.hubRootKey, () => f.now);
  for (const certificate of f.hubKeyCertificates) viewer.addHubKeyCertificate(certificate);
  viewer.pinRootKey(f.account, f.rootKeyStatement, []);
  const voice = crypto.generateVoiceKey(organisation);
  const input = { viewer, account: f.account, standing: f.active.standing };

  const share = voice.shareWith({ ...input, receivingKey: f.receivingKey });
  expect(share).toHaveLength(1727);
  // Sealed to the device of the fixture, not to this one.
  expect(codeOf(() => device.openShare(organisation, voice.verifyingKey, share))).toBe(
    "bad_signature",
  );
  const receivingKey = device.receivingKey(f.now);
  expect(codeOf(() => voice.shareWith({ ...input, receivingKey }))).toBe("wrong_signer");
});

// `crates/modules/identity/src/store/organisations.rs` has the same example: the
// hub looks for this code at the website of an organisation.
test("the code of a root key is the one the hub looks for", () => {
  expect(compareCode(crypto, new Uint8Array(2593).fill(0x41))).toBe(
    "35204 06941 07146 24773 09301 81368",
  );
});
