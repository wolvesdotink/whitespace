// The sealed format of a backup of messages, without a hub (messaging
// protocol, section 11).

import { loadCrypto, type Session } from "../src/index.ts";
import { loadMessenger } from "../src/loadMessenger.ts";
import { hexOf, loadFixture } from "./helpers.ts";

const f = loadFixture();
const CHAT = "61".repeat(32);
const GROUP = "62".repeat(32);
const [ANNA, BEN] = ["bd".repeat(16), "be".repeat(16)];
const KEY_AT = 4;
const PART_AT = KEY_AT + 32;

async function messengerOf(session: Session) {
  const messenger = session.openMessenger(await loadMessenger(), new Map(), f.now);
  messenger.saved();
  return messenger;
}

const evidence = {
  device: "51".repeat(32),
  epoch: 7,
  tag: "53".repeat(32),
  opening_key: "52".repeat(32),
  plaintext: null as string | null,
};
const photo = {
  content_id: `01${"70".repeat(32)}`,
  key: "71".repeat(32),
  size: 5000,
  media_type: "image/png",
  locations: ["72".repeat(32)],
};
const said = (place: number, text: string, more: object = {}) => ({
  conversation: CHAT,
  place,
  kind: "message",
  id: place.toString(16).padStart(32, "0"),
  account: ANNA,
  at: f.now - 100 + place,
  text,
  replyTo: null,
  evidence: null,
  state: "received",
  ...more,
});

test("another device with the phrase reads what this one backed up, and nobody else", async () => {
  const crypto = await loadCrypto();
  const [phone, tablet] = [1, 2].map(() => crypto.generateSession(f.account, f.hubRootKey));
  if (phone === undefined || tablet === undefined) throw new Error("no sessions");
  const [writer, reader] = [await messengerOf(phone), await messengerOf(tablet)];
  const lines = [
    said(1, "Hello", { evidence }),
    // Longer than a composer allows, from before devices kept the evidence.
    said(2, "a".repeat(3000)),
    said(3, "The garden", { photo, evidence }),
    said(4, "Yes", {
      account: BEN,
      state: "sent",
      replyTo: { id: "01".repeat(16), account: ANNA },
    }),
    said(5, "Nice", { account: BEN, state: "late", replyTo: { story: `01${"73".repeat(32)}` } }),
    said(6, "Hm", { conversation: GROUP, account: BEN, state: "refused" }),
    // Of a version that this one cannot read: what came counts, not the text beside it.
    said(7, "Hello", { evidence: { ...evidence, plaintext: "AgEB" } }),
  ];
  const made = writer.sealLines(JSON.stringify(lines));
  expect(hexOf(made.slice(0, KEY_AT))).toBe("00000007");
  const bytes = made.slice(PART_AT);
  const part = {
    content_id: hexOf(crypto.contentId(bytes)),
    key: hexOf(made.slice(KEY_AT, PART_AT)),
    size: bytes.length,
  };
  const index = {
    account: phone.accountText,
    written_at: f.now,
    conversations: [
      { id: CHAT, with: ANNA, group: null },
      { id: GROUP, with: null, group: { name: null, others: [ANNA] } },
      { id: "63".repeat(32), with: null, group: { name: "Choir", others: [ANNA, BEN] } },
    ],
    parts: [part],
  };

  const root = crypto.generateRootKey();
  const sealed = phone.sealBackup(writer.writeIndex(JSON.stringify(index)), root.backupKey);
  const payload = root.openBackup(sealed, phone.deviceKey, f.account, f.now);
  expect(JSON.parse(reader.readIndex(payload))).toEqual(index);
  const opened = JSON.parse(reader.openLines(JSON.stringify(part), bytes));
  // A report of a photo needs its plaintext, which nothing makes again.
  const plaintext = opened[2].evidence.plaintext;
  expect(plaintext).toMatch(/^[\w-]{100,}$/);
  const kept = { ...lines[2], evidence: { ...evidence, plaintext } };
  const unread = { ...lines[6], id: null, text: null, evidence: null };
  expect(opened).toEqual([...lines.slice(0, 2), kept, ...lines.slice(3, 6), unread]);

  const other = crypto.generateRootKey();
  expect(() => other.openBackup(sealed, phone.deviceKey, f.account, f.now)).toThrow(
    "bad_signature",
  );
  expect(() => root.openBackup(sealed, tablet.deviceKey, f.account, f.now)).toThrow("wrong_signer");
});

test("a new root key takes the earlier backup keys along, and they open what is older", async () => {
  const crypto = await loadCrypto();
  const phone = crypto.generateSession(f.account, f.hubRootKey);
  const messenger = await messengerOf(phone);
  const index = { account: phone.accountText, written_at: f.now, conversations: [], parts: [] };
  const payload = messenger.writeIndex(JSON.stringify(index));
  const [first, second, third] = [0, 1, 2].map(() => crypto.generateRootKey());
  if (!first || !second || !third) throw new Error("no root keys");
  const [oldest, older] = [first, second].map((root) => phone.sealBackup(payload, root.backupKey));
  if (!oldest || !older) throw new Error("no backups");

  const kept = first.backupKeys(f.account, null).sealFor(second);
  const next = second.backupKeys(f.account, kept).sealFor(third);
  const keys = third.backupKeys(f.account, next);
  for (const sealed of [oldest, older]) {
    expect(keys.open(sealed, phone.deviceKey, f.now)).toEqual(payload);
    const anew = keys.reseal(sealed, phone.deviceKey, f.now, third.backupKey);
    expect(third.openBackup(anew, phone.deviceKey, f.account, f.now)).toEqual(payload);
  }
  const alone = third.backupKeys(f.account, null);
  expect(() => alone.open(older, phone.deviceKey, f.now)).toThrow("bad_signature");

  expect(() => second.backupKeys(f.account, next)).toThrow("wrong_signer");
  expect(() => third.backupKeys(new Uint8Array(16).fill(7), next)).toThrow("wrong_account");
  const changed = next.map((byte, at) => (at === next.length - 1 ? byte ^ 1 : byte));
  expect(() => third.backupKeys(f.account, changed)).toThrow("bad_signature");

  expect(JSON.stringify(keys)).toBe('{"type":"BackupKeys"}');
  keys.dispose();
  expect(() => keys.open(oldest, phone.deviceKey, f.now)).toThrow();
});

test("a device signs nothing as its backup but an index of its own account", async () => {
  const crypto = await loadCrypto();
  const session = crypto.generateSession(f.account, f.hubRootKey);
  const messenger = await messengerOf(session);
  const { backupKey } = crypto.generateRootKey();
  const index = { account: ANNA, written_at: f.now, conversations: [], parts: [] };
  const theirs = messenger.writeIndex(JSON.stringify(index));
  expect(() => session.sealBackup(theirs, backupKey)).toThrow("wrong_account");
  expect(() => session.sealBackup(new Uint8Array([1, 2, 3]), backupKey)).toThrow("malformed");
});

test("a line that a restored device could not show again is refused, not lost in silence", async () => {
  const messenger = await messengerOf(
    (await loadCrypto()).generateSession(f.account, f.hubRootKey),
  );
  const lines = [
    said(1, "Hello", { state: "waiting" }),
    said(1, "Hello", { text: null }),
    said(1, "Hello", { photo: { ...photo, locations: [] }, state: "refused" }),
  ];
  for (const line of lines) {
    expect(() => messenger.sealLines(JSON.stringify([line]))).toThrow("invalid_input");
  }
});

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
