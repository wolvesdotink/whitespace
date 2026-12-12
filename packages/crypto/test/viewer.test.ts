// The viewer state against the fixture that crates/ws-ffi/tests/viewer.rs
// builds from test seeds and checks against its own expectations.

import { CryptoError, loadCrypto, type ViewerState, type WhitespaceCrypto } from "../src/index.ts";
import { hexOf, loadFixture, type Published } from "./helpers.ts";

const f = loadFixture();

let crypto: WhitespaceCrypto;
beforeAll(async () => {
  crypto = await loadCrypto();
});

function ready(): ViewerState {
  const state = crypto.createViewerState(f.hubRootKey);
  for (const certificate of f.hubKeyCertificates) state.addHubKeyCertificate(certificate, f.now);
  state.pinRootKey(f.account, f.rootKeyStatement, f.now);
  return state;
}

function verify(state: ViewerState, published: Published, time = f.now) {
  return state.verifyPost(
    {
      record: published.record,
      post: published.post,
      standings: [published.standing],
      requestedPost: published.postId,
    },
    time,
  );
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

test("a published post verifies", () => {
  const post = verify(ready(), f.active);
  expect(post.postIdText).toBe(f.active.postIdText);
  expect(post.accountText).toBe("ac".repeat(16));
  expect(hexOf(post.signerKeyId)).toBe(hexOf(f.active.deviceKeyId));
  expect(post.createdAt).toBe(f.now - 600);
  expect(post.receivedAt).toBe(f.now - 500);
  expect(post.publishedAt).toBe(f.now - 400);
  expect(post.language).toBe("en");
  expect(post.paidPartnership).toBe(false);
  expect(post.blocks).toEqual([
    {
      kind: "text",
      typeCode: 1,
      text: "Hello from the fixture.",
      imageOriginal: null,
      aspectRatio: null,
      altText: null,
    },
  ]);
  expect(Object.isFrozen(post)).toBe(true);
});

test("what does not check out is refused", () => {
  const state = ready();
  const tampered = f.active.post.slice();
  tampered[tampered.length - 1] = (tampered[tampered.length - 1] ?? 0) ^ 1;
  // The record names the post by its id, a hash of the envelope, so a
  // changed post no longer belongs to its record.
  expect(codeOf(() => verify(state, { ...f.active, post: tampered }))).toBe("publication_mismatch");
  expect(codeOf(() => verify(state, { ...f.active, record: f.revoked.record }))).toBe(
    "publication_mismatch",
  );
  expect(codeOf(() => verify(state, { ...f.active, postId: f.revoked.postId }))).toBe(
    "publication_mismatch",
  );
  expect(
    codeOf(() =>
      state.verifyPost(
        {
          record: f.active.record,
          post: f.active.post,
          standings: [],
          requestedPost: f.active.postId,
        },
        f.now,
      ),
    ),
  ).toBe("wrong_signer");
});

test("a post by a revoked key is refused and the revocation survives a restart", () => {
  const state = ready();
  expect(state.knowsRevocation(f.account, f.revoked.deviceKeyId)).toBe(false);
  expect(codeOf(() => verify(state, f.revoked))).toBe("wrong_signer");
  expect(state.knowsRevocation(f.account, f.revoked.deviceKeyId)).toBe(true);

  const restored = crypto.restoreViewerState(f.hubRootKey, state.exportForDeviceStorage(), f.now);
  expect(restored.knowsRevocation(f.account, f.revoked.deviceKeyId)).toBe(true);
  expect(verify(restored, f.active).postIdText).toBe(f.active.postIdText);
});

test("the clock floor never goes back", () => {
  const state = ready();
  expect(state.clockFloor).toBe(f.now);
  // A clock set back reads as the floor.
  expect(verify(state, f.active, f.now - 10_000).postIdText).toBe(f.active.postIdText);
  expect(state.clockFloor).toBe(f.now);
  const restored = crypto.restoreViewerState(f.hubRootKey, state.exportForDeviceStorage(), 0);
  expect(restored.clockFloor).toBe(f.now);
});

test("pins come from the directory or from the account itself", () => {
  const state = ready();
  expect(hexOf(state.pinnedRootKey(f.account) ?? new Uint8Array())).toBe(hexOf(f.accountRootKey));
  expect(state.pinnedRootKey(new Uint8Array(16))).toBeNull();
  const other = crypto.generateRootKey().verifyingKey;
  expect(codeOf(() => state.pinOwnRootKey(f.account, other))).toBe("root_key_changed");
});

test("stored state refuses damage and another hub", () => {
  const stored = ready().exportForDeviceStorage();
  const damaged = stored.slice();
  damaged[20] = (damaged[20] ?? 0) ^ 1;
  expect(codeOf(() => crypto.restoreViewerState(f.hubRootKey, damaged, f.now))).toBe(
    "state_corrupt",
  );
  const otherHub = crypto.generateRootKey().verifyingKey;
  expect(codeOf(() => crypto.restoreViewerState(otherHub, stored, f.now))).toBe("wrong_hub");
});
