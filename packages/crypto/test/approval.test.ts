// A device that is signed in lets a new one in, over the bindings of the web
// and of the phone builds. crates/ws-protocol/tests/approval_vectors.rs holds
// the rules.

import { inspect } from "node:util";
import {
  CryptoError,
  loadCrypto,
  type NewDevice,
  type OfferedDevice,
  type RootKey,
  unixSeconds,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { hexOf, loadFixture } from "./helpers.ts";

const f = loadFixture();

let crypto: WhitespaceCrypto;
let rootKey: RootKey;
beforeAll(async () => {
  crypto = await loadCrypto();
  const read = crypto.readPhrase(f.accountPhrase);
  if (!read.ok) throw new Error("the fixture's phrase");
  rootKey = read.rootKey;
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

/** What a camera sees that stands straight before the code: `scale` pixels to a module. */
function photo(modules: Uint8Array, scale: number) {
  const side = Math.sqrt(modules.length);
  const width = (side + 8) * scale;
  const luma = new Uint8Array(width * width).fill(230);
  for (let y = 0; y < side * scale; y++) {
    for (let x = 0; x < side * scale; x++) {
      const dark = modules[Math.floor(y / scale) * side + Math.floor(x / scale)] === 1;
      if (dark) luma[(y + 4 * scale) * width + x + 4 * scale] = 30;
    }
  }
  return { luma, width };
}

function expectLetIn(device: NewDevice, offered: OfferedDevice) {
  const approved = device.openAnswer(offered.approve(rootKey, f.account, f.now), f.now);
  expect(hexOf(approved.account)).toBe(hexOf(f.account));
  expect(hexOf(approved.rootKey)).toBe(hexOf(rootKey.verifyingKey));
  expect(hexOf(approved.session.account)).toBe(hexOf(f.account));
  const body = approved.session.addDeviceBody(approved.certificate, approved.rootKey, f.now);
  expect(body.certificate).not.toBe("");
}

test("a new device shows its code, and the one that scans it lets it in", () => {
  const device = crypto.newDevice(f.hubRootKey);
  const { luma, width } = photo(crypto.drawCode(device.code()), 4);
  const scanned = crypto.readCode(luma, width, width) ?? "";
  expect(scanned).toBe(device.code());
  expect(crypto.readApprovalCode(scanned)).toEqual({
    boxName: device.boxName,
    shownByNewDevice: true,
  });

  expectLetIn(device, crypto.offeredDevice(scanned, device.offer, f.hubRootKey));
});

test("a device that is signed in shows the code, and the six digits let the new one in", () => {
  const shown = crypto.showApproval(f.hubRootKey, () => f.now);
  expect(crypto.readApprovalCode(shown.code())).toEqual({
    boxName: shown.boxName,
    shownByNewDevice: false,
  });
  const device = crypto.scannedApproval(shown.code(), f.hubRootKey);
  const taken = shown.takeOffer(device.offer);
  const digits = device.digits(taken.nonce);
  expect(digits).toMatch(/^[0-9]{6}$/);

  const other = digits === "000000" ? "000001" : "000000";
  expect(codeOf(() => taken.confirm(other))).toBe("hash_mismatch");
  expectLetIn(device, taken.confirm(digits));
});

test("a shown code takes one offer, and none after ten minutes", () => {
  let now = f.now;
  const shown = crypto.showApproval(f.hubRootKey, () => now);
  const { offer } = crypto.scannedApproval(shown.code(), f.hubRootKey);
  const late = crypto.showApproval(f.hubRootKey, () => now);
  const lateOffer = crypto.scannedApproval(late.code(), f.hubRootKey).offer;
  now = unixSeconds(f.now + 599);
  shown.takeOffer(offer);
  expect(codeOf(() => shown.takeOffer(offer))).toBe("expired");
  now = unixSeconds(f.now + 600);
  expect(codeOf(() => late.takeOffer(lateOffer))).toBe("expired");
});

test("what a log prints of either side holds no part of the code", () => {
  for (const side of [crypto.newDevice(f.hubRootKey), crypto.showApproval(f.hubRootKey)]) {
    const printed = inspect(side, { getters: true, showHidden: true }) + JSON.stringify(side);
    expect(printed).not.toContain(side.code().slice(4, 20));
  }
});

test("a picture without a code and a text that is no approval code say so", () => {
  expect(crypto.readCode(new Uint8Array(64 * 64), 64, 64)).toBeNull();
  const { luma, width } = photo(crypto.drawCode("A"), 4);
  expect(crypto.readCode(luma, width, width)).toBe("A");
  for (const [w, h] of [
    [width, width - 1],
    [width + 0.5, width],
    [width * 8, width / 8],
    [-width, -width],
    [Number.NaN, width],
  ] as const) {
    expect(crypto.readCode(luma, w, h)).toBeNull();
  }
  expect(codeOf(() => crypto.readApprovalCode("https://example.org"))).toBe("malformed");
});
