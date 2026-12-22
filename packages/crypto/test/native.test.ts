// What only the phone builds have: keys that come out sealed, and the store
// over the native library. jest.native.config.cjs runs it.

import { deviceStore } from "../src/deviceStore.ts";
import { CryptoError, loadCrypto } from "../src/index.ts";
import { hexOf, loadFixture } from "./helpers.ts";

const f = loadFixture();

function codeOf(run: () => unknown): string | undefined {
  try {
    run();
  } catch (error) {
    return error instanceof CryptoError ? error.code : "no CryptoError";
  }
  return undefined;
}

test("a key comes out sealed, and opens only as what it was sealed as", async () => {
  const crypto = await loadCrypto();
  const root = crypto.generateRootKey();
  const session = crypto.generateSession(f.account, f.hubRootKey);
  const sealedRoot = root.exportForDeviceStorage();
  const sealedSession = session.exportForDeviceStorage();
  // The plain form starts with a fixed header; two sealed ones share nothing.
  expect(hexOf(sealedRoot.subarray(0, 24))).not.toBe(
    hexOf(root.exportForDeviceStorage().subarray(0, 24)),
  );
  expect(hexOf(crypto.restoreRootKey(sealedRoot).keyId)).toBe(hexOf(root.keyId));
  const restored = crypto.restoreSession(sealedSession, f.hubRootKey);
  expect(hexOf(restored.deviceKeyId)).toBe(hexOf(session.deviceKeyId));

  expect(codeOf(() => crypto.restoreRootKey(sealedSession))).toBe("state_corrupt");
  sealedSession[30] = (sealedSession[30] ?? 0) ^ 1;
  expect(codeOf(() => crypto.restoreSession(sealedSession, f.hubRootKey))).toBe("state_corrupt");
});

test("the device store keeps a value for the next start and replaces only the one expected", async () => {
  const vault = { unlock: () => {}, forgetRootKey: () => {} };
  const { secrets, values } = deviceStore(vault);
  const [a, b] = [new Uint8Array([1, 2]), new Uint8Array([3])];
  expect(await secrets.get("account")).toBeNull();
  expect(await secrets.replace("account", a, b)).toBe(false);
  expect(await secrets.replace("account", null, a)).toBe(true);
  expect(await secrets.replace("account", null, b)).toBe(false);
  expect(await secrets.replace("account", b, a)).toBe(false);
  expect(await secrets.replace("account", a, b)).toBe(true);
  values.setItem("whitespace.name", "Zoë");

  const next = deviceStore(vault);
  expect(await next.secrets.get("account")).toEqual(b);
  expect(next.values.getItem("whitespace.name")).toBe("Zoë");
  await next.secrets.delete("account");
  next.values.removeItem("whitespace.name");
  expect(await secrets.get("account")).toBeNull();
  expect(values.getItem("whitespace.name")).toBeNull();
});

test("a store that could not unlock rejects, and tries again on the next call", async () => {
  let locked = true;
  const { secrets } = deviceStore({
    unlock: () => {
      if (locked) throw new Error("the phone is locked");
    },
    forgetRootKey: () => {},
  });
  await expect(secrets.get("account")).rejects.toThrow("the phone is locked");
  locked = false;
  expect(await secrets.get("account")).toBeNull();
});
