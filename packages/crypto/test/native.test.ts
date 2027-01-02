// What only the phone builds have: keys that come out sealed, and the store
// over the native library. jest.native.config.cjs runs it.

import { chmodSync, existsSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  claim,
  dropLeaving,
  forgetProvenRootKey,
  holdRootKey,
  storeEnrolled,
} from "../src/account.ts";
import { deviceStore } from "../src/deviceStore.ts";
import { PieceServer } from "../src/generated/native/index";
import { scannedSize } from "../src/imageHeader.ts";
import {
  CryptoError,
  discardPendingAccount,
  forgetRootKey,
  loadCrypto,
  loadRootKey,
  markSignedOut,
  readAccountRecord,
} from "../src/index.ts";
import { getRandomValues } from "../src/nativeModule.ts";
import { encodePhoto } from "../src/phonePhoto.ts";
import { change, forgetWayBack, withKept } from "../src/wayBackStore.ts";
import { hexOf, loadFixture } from "./helpers.ts";
import { handRootKey, unlock } from "./nodePlayer.ts";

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

test("an export request opens one answer, and says why it did not", async () => {
  const request = (await loadCrypto()).createExportRequest(f.account, f.hubRootKey);
  expect(request.body().recipient_key.length).toBeGreaterThan(2000);
  const open = () => codeOf(() => request.open("no header", new Uint8Array(9), f.now));
  expect(open()).toBe("malformed");
  // The first answer took the key with it.
  expect(open()).toBe("invalid_input");
});

test("the advertising label reaches a signed story, of text and of a photo", async () => {
  const crypto = await loadCrypto();
  const session = crypto.generateSession(f.account, f.hubRootKey);
  const image = {
    contentId: crypto.contentId(f.account),
    size: 16,
    mediaType: "image/png",
    width: 9,
    height: 16,
    aspectRatio: 4 as const,
  };
  const manifest = session.signStoryManifest(image, new Uint8Array(32), f.now).envelope;
  const labels = [false, true].flatMap((paidPartnership) => {
    const options = { paidPartnership, createdAt: f.now };
    const stories = [
      session.signStory("Hi.", options),
      session.signImageStory(image, manifest, options),
    ];
    // After the envelope's header, the version, the account, the created at
    // and the length of no language.
    return stories.map(({ envelope }) => envelope[42 + 1 + 16 + 8 + 1]);
  });
  expect(labels).toEqual([0, 0, 1, 1]);
});

test("words and a mention reach a signed story, which does not name the account", async () => {
  const crypto = await loadCrypto();
  const session = crypto.generateSession(f.account, f.hubRootKey);
  const image = {
    contentId: crypto.contentId(f.account),
    size: 16,
    mediaType: "image/png",
    width: 9,
    height: 16,
    aspectRatio: 4 as const,
  };
  const manifest = session.signStoryManifest(image, new Uint8Array(32), f.now).envelope;
  const mention = "51".repeat(16);
  const words = { place: "bottom", text: "Off to the lake" } as const;
  expect(crypto.storyWordsFault(words)).toBeNull();
  expect(crypto.storyWordsFault({ ...words, text: "" })).toBe("malformed");
  const { envelope, body } = session.signImageStory(image, manifest, {
    ...{ words, mention, createdAt: f.now },
  });
  const signed = hexOf(envelope);
  expect(signed).toContain(`03${hexOf(new TextEncoder().encode(words.text))}`);
  expect(signed).not.toContain(mention);
  expect(body).toHaveProperty("mention", expect.stringMatching(/^UVFRUVFRUVFRUVFRUVFRU[\w-]{43}$/));
});

test("the device store keeps a value for the next start and replaces only the one expected", async () => {
  const vault = { unlock: () => {}, handRootKey, forgetRootKey: () => {} };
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

test("the rows of the messages change all at once, also when a write was interrupted", async () => {
  const { messages } = deviceStore({ unlock: () => {}, handRootKey, forgetRootKey: () => {} });
  const [one, two] = [new Uint8Array([1]), new Uint8Array([2])];
  const rows = (...all: [string, Uint8Array | null][]) => new Map(all);
  expect(await messages.write("d1", one, rows(["head", two]))).toBe(false);
  const first = rows(["head", one], ["index", one], ["ab", one], ["message-0-1", one]);
  expect(await messages.write("d1", null, first)).toBe(true);
  expect(await messages.write("d1", null, rows(["index", two]))).toBe(false);
  await expect(messages.write("d1", one, rows(["~index", two]))).rejects.toThrow();
  expect([...(await messages.load("d1")).keys()].sort()).toEqual(["ab", "head", "index"]);

  const folder = join(tmpdir(), `ws-native-${process.pid}`, "messages", "d1");
  const file = (name: string) => join(folder, name);
  // Stopped before the list was there: nothing of it counts.
  writeFileSync(file("~index"), two);
  expect(await messages.read("d1", ["index"])).toEqual([one]);
  // Stopped after it, with one of the changes made.
  writeFileSync(file("head"), two);
  writeFileSync(file("~~list"), "head\nindex\n-ab\n");
  expect(await messages.read("d1", ["head", "index", "ab", "message-0-1"])).toEqual([
    two,
    two,
    null,
    one,
  ]);

  // An erasing that stops at a file leaves no rows without their head.
  mkdirSync(file("kept/file"), { recursive: true });
  chmodSync(file("kept"), 0);
  await messages.erase().catch(() => {});
  expect(await messages.read("d1", ["head", "index", "message-0-1"])).toEqual([null, null, null]);
  expect(await messages.write("d1", null, first)).toBe(true);
  const erased = join(folder, "../../messages-erased");
  if (existsSync(erased)) chmodSync(join(erased, "d1/kept"), 0o700);
  await messages.erase();
  expect([existsSync(erased), existsSync(folder)]).toEqual([false, false]);
});

test("the vault forgets a root key once, and not one a newer record holds", async () => {
  let calls = 0;
  let fails = false;
  const forget = () => {
    calls++;
    if (fails) throw new Error("the Keystore failed");
    unlock(true);
  };
  const { secrets } = deviceStore({ unlock, handRootKey, forgetRootKey: forget });
  await secrets.forgetRootKey?.(null);
  calls = 0;
  const [held, bare] = [new Uint8Array([1]), new Uint8Array([2])];
  await secrets.set("account", held);
  expect(await secrets.forgetRootKey?.(null)).toBe(false);
  expect(calls).toBe(0);
  await secrets.replace("account", held, bare);
  fails = true;
  await expect(secrets.forgetRootKey?.(bare)).rejects.toThrow("the Keystore failed");
  fails = false;
  await secrets.forgetRootKey?.(bare);
  await secrets.forgetRootKey?.(bare);
  expect(calls).toBe(2);
  await secrets.delete("account");
});

test("the new root key of a way back outlives the end of another account's", async () => {
  const crypto = await loadCrypto();
  const { secrets } = deviceStore({ unlock, handRootKey, forgetRootKey: () => unlock(true) });
  const waits = crypto.generateRootKey();
  const account = "ab".repeat(16);
  await change(secrets, () => [
    {
      known: { account, handle: null, times: null },
      ...{ device: "", key: new Uint8Array([1]) },
      last: { rootKey: waits.exportForDeviceStorage(), step: null },
    },
  ]);
  const sealed = () => withKept(secrets, ([one]) => one?.last?.rootKey.slice() ?? new Uint8Array());
  const opened = async () => hexOf(crypto.restoreRootKey(await sealed()).keyId);
  await secrets.forgetRootKey?.(null);
  expect(await opened()).toBe(hexOf(waits.keyId));
  // Once it is gone, the deletion that was due takes place.
  const copy = await sealed();
  await forgetWayBack(secrets, account);
  await secrets.forgetRootKey?.(null);
  expect(codeOf(() => crypto.restoreRootKey(copy))).toBe("state_corrupt");
});

test("the storage key of a root key that comes back is there before the record needs it, and goes only after it", async () => {
  const crypto = await loadCrypto();
  let forgotten = 0;
  let uses = Number.POSITIVE_INFINITY;
  const vault = {
    unlock,
    handRootKey: () => {
      if (uses-- === 0) throw new Error("the phone is locked");
      handRootKey();
    },
    forgetRootKey: () => {
      forgotten++;
      unlock(true);
    },
  };
  const { secrets } = deviceStore(vault);
  /** The key id of the root key in the record, as the next start of the app opens it. */
  const opened = async () => {
    const next = deviceStore(vault).secrets;
    await readAccountRecord(next);
    return hexOf((await loadRootKey(crypto, next))?.keyId ?? new Uint8Array());
  };
  const root = crypto.generateRootKey();
  const id = hexOf(root.keyId);
  const session = crypto.generateSession(f.account, f.hubRootKey);
  await secrets.delete("account");
  await secrets.forgetRootKey?.(null);
  const bare = await storeEnrolled(secrets, session, root.verifyingKey);
  await readAccountRecord(secrets);
  forgotten = 0;

  // The phone locks after it sealed the root key: nothing shows that the copy opens.
  uses = 1;
  await expect(holdRootKey(crypto, secrets, bare, root, "list")).rejects.toThrow("unexpected");
  expect(await readAccountRecord(secrets)).toEqual(bare);
  uses = Number.POSITIVE_INFINITY;
  await holdRootKey(crypto, secrets, bare, root, "list");
  expect(await opened()).toBe(id);
  expect(await forgetRootKey(crypto, secrets, bare)).toBeNull();
  expect(await opened()).toBe(id);
  await dropLeaving(secrets, bare, "list");
  expect(await opened()).toBe(id);

  // Signing out, signing in again and giving up leave the same root key.
  const signedOut = await markSignedOut(secrets, bare);
  const before = await secrets.get("account");
  const options = { baseUrl: "", hubRootKey: f.hubRootKey, store: secrets };
  const { parsed } = await claim(crypto, options, root, "held", f.account, { before });
  expect(await opened()).toBe("");
  expect(await discardPendingAccount(secrets, parsed.info)).toBe(true);
  expect(await opened()).toBe(id);
  expect(signedOut).toMatchObject({ state: "signed_out" });
  expect(forgotten).toBe(0);

  await secrets.delete("account");
  const held = await storeEnrolled(secrets, session, root);
  expect(await forgetProvenRootKey(crypto, secrets, held)).toMatchObject({
    rootKey: "phrase_only",
  });
  expect(forgotten).toBe(1);
  await secrets.delete("account");
});

test("a root key made after a failed forget opens at the next start", async () => {
  const crypto = await loadCrypto();
  const root = crypto.generateRootKey();
  let deleted = false;
  const vault = {
    unlock: () => {
      unlock(deleted);
      deleted = false;
    },
    handRootKey,
    forgetRootKey: () => {
      deleted = true;
      throw new Error("the phone is locked");
    },
  };
  const { secrets } = deviceStore(vault);
  await secrets.set("account", new Uint8Array([1]));
  await secrets.delete("account");
  await expect(secrets.forgetRootKey?.(null)).rejects.toThrow("the phone is locked");
  const sealed = root.exportForDeviceStorage();
  vault.unlock();
  expect(hexOf(crypto.restoreRootKey(sealed).keyId)).toBe(hexOf(root.keyId));
});

test("the key of the root key is handed over once for each sealing and each opening", async () => {
  const crypto = await loadCrypto();
  let handed = 0;
  let isLocked = false;
  const { secrets } = deviceStore({
    unlock,
    handRootKey: () => {
      if (isLocked) throw new Error("the phone is locked");
      handed++;
      handRootKey();
    },
    forgetRootKey: () => {},
  });
  await secrets.get("account");
  const root = crypto.generateRootKey();
  expect(handed).toBe(0);
  const sealed = root.exportForDeviceStorage();
  expect(handed).toBe(1);
  crypto.restoreRootKey(sealed).dispose();
  expect(handed).toBe(2);
  isLocked = true;
  expect(() => crypto.restoreRootKey(sealed)).toThrow();
});

test("a store that could not unlock rejects, and tries again on the next call", async () => {
  let locked = true;
  let unlocks = 0;
  const { secrets } = deviceStore({
    unlock: () => {
      unlocks++;
      if (locked) throw new Error("the phone is locked");
    },
    handRootKey,
    forgetRootKey: () => {},
  });
  await expect(secrets.get("account")).rejects.toThrow("the phone is locked");
  locked = false;
  expect(await secrets.get("account")).toBeNull();
  expect(await secrets.get("account")).toBeNull();
  expect(unlocks).toBe(2);
});

test("random values fill the view they are given and nothing beside it", () => {
  const all = new Uint8Array(80);
  getRandomValues(all.subarray(4, 76));
  expect([...all.subarray(0, 4), ...all.subarray(76)]).toEqual([0, 0, 0, 0, 0, 0, 0, 0]);
  // Two pieces and the rest of a third, each its own draw.
  const pieces = [4, 36, 68].map((at) => hexOf(all.subarray(at, at + 8)));
  expect(new Set([...pieces, "0".repeat(16)]).size).toBe(4);
});

test("the app hears what the player asks the piece server for, and brings it", async () => {
  const server = PieceServer.open();
  const piece = new Uint8Array([1, 2, 3]);
  const id = hexOf((await loadCrypto()).contentId(piece));
  const player = fetch(`${server.address()}${id}`);
  while (server.wanted()?.[0] !== id) await new Promise((resolve) => setImmediate(resolve));
  expect(() => server.put(id, new Uint8Array([1, 2]))).toThrow();
  server.put(id, piece);
  expect(new Uint8Array(await (await player).arrayBuffer())).toEqual(piece);
  server.close();
  expect(server.wanted()).toBeUndefined();
});

test("a photo comes back as an AVIF, or with the reason why not", async () => {
  const [width, height] = [90, 61];
  const pixels = Uint8Array.from({ length: width * height * 3 }, (_, at) => (at * 7) % 251);
  const photo = { pixels, width, height };
  // crates/ws-native/tests/photo.rs reads the picture. A library that was built
  // without the encoder says so.
  const made = await encodePhoto(photo);
  if (process.env["WS_LIBAOM_DIR"] === undefined) {
    expect(made).toEqual({ kind: "failed", code: "media_type_not_supported" });
  } else {
    expect(made.kind === "encoded" && scannedSize(made.file, "image/avif")).toEqual(
      expect.objectContaining({ width, height }),
    );
  }
  expect(await encodePhoto({ ...photo, width: 2161 })).toEqual({
    kind: "failed",
    code: "over_limit",
  });
  const gone = new AbortController();
  const waiting = encodePhoto(photo, gone.signal);
  gone.abort();
  expect((await waiting).kind).toBe(made.kind === "encoded" ? "aborted" : "failed");
});
