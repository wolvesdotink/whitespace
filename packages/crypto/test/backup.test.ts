// The keys around a backup of messages, without a hub (messaging protocol,
// section 11).

import { loadCrypto } from "../src/index.ts";
import { loadFixture } from "./helpers.ts";

const f = loadFixture();

test("a device seals to the newest key that the current root key signed", async () => {
  const crypto = await loadCrypto();
  const viewer = crypto.createViewerState(f.hubRootKey, () => f.now);
  const [old, now] = [crypto.generateRootKey(), crypto.generateRootKey()];
  const sign = (root: typeof old, number: number) =>
    root.signBackupKey(f.account, number, f.now).envelope;
  expect(() => viewer.backupKey(f.account, sign(now, 1), null)).toThrow("invalid_input");

  viewer.pinOwnRootKey(f.account, now.verifyingKey);
  const held = sign(now, 2);
  expect(viewer.backupKey(f.account, held, null)).toEqual({ key: now.backupKey, number: 2 });
  expect(() => viewer.backupKey(f.account, sign(now, 1), held)).toThrow("broken_chain");
  expect(() => viewer.backupKey(f.account, sign(old, 9), held)).toThrow("wrong_signer");
  // The number of a replaced root key counts for nothing.
  expect(viewer.backupKey(f.account, sign(now, 1), sign(old, 9)).number).toBe(1);
});

test("a device signs nothing as its backup but an index", async () => {
  const crypto = await loadCrypto();
  const session = crypto.generateSession(f.account, f.hubRootKey);
  const { backupKey } = crypto.generateRootKey();
  const seal = () => session.sealBackup(new Uint8Array([1, 2, 3]), backupKey);
  expect(seal).toThrow("malformed");
});
