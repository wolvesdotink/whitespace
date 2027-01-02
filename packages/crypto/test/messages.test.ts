// What the store of conversations holds, without a hub.

import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  type ConversationState,
  loadCrypto,
  MemoryMessageStore,
  Messages,
  type Session,
} from "../src/index.ts";
import { loadMessenger } from "../src/loadMessenger.ts";
import { HEAD } from "../src/messageStore.ts";
import { chainBefore, fromBackup, savedBefore } from "../src/messages.ts";
import { SMALLEST_AVIF } from "../src/webDecoder.ts";
import { loadFixture } from "./helpers.ts";

const f = loadFixture();
const idOf = (session: Session) => Buffer.from(session.deviceKeyId).toString("hex");

async function opening(session: Session, store: MemoryMessageStore, fetch?: FetchFunction) {
  const crypto = await loadCrypto();
  const viewer = crypto.createViewerState(f.hubRootKey);
  const client = createApiClient({
    baseUrl: "http://127.0.0.1:9",
    signer: session.signer(),
    allowCleartextSigning: true,
    ...(fetch !== undefined && { fetch }),
  });
  return Messages.open({ crypto, client, session, viewer, store, clock: () => f.now });
}

test("a tab of an ended session writes nothing any more and leaves the next one alone", async () => {
  const crypto = await loadCrypto();
  const [before, after] = [1, 2].map(() => crypto.generateSession(f.account, f.hubRootKey));
  if (before === undefined || after === undefined) throw new Error("no sessions");
  const store = new MemoryMessageStore();
  const tab = await opening(before, store);
  expect((await store.load(idOf(before))).size).toBeGreaterThan(1);
  await store.erase();
  await opening(after, store);
  const rows = await store.load(idOf(after));
  await expect(tab.sync()).rejects.toMatchObject({ code: "signed_out" });
  expect((await store.load(idOf(before))).size).toBe(0);
  // Also one that opens the conversations only now.
  await opening(before, store);
  expect(await store.load(idOf(after))).toEqual(rows);
  // The rows of one open for no other.
  const sealed = new Map([...rows].filter(([name]) => name !== HEAD));
  const open = await loadMessenger();
  expect(() => before.openMessenger(open, sealed, f.now)).toThrow("state_corrupt");
});

test("unsent words are kept sealed while a look for messages hangs, until the session ends", async () => {
  const session = (await loadCrypto()).generateSession(f.account, f.hubRootKey);
  const store = new MemoryMessageStore();
  let isAsked = () => {};
  const asked = new Promise<void>((resolve) => {
    isAsked = resolve;
  });
  const messages = await opening(session, store, () => {
    isAsked();
    return new Promise(() => {});
  });
  void messages.sync();
  await asked;
  const write = jest.spyOn(store, "write");
  // Long enough that no random bytes and no random name hold them by chance.
  const [ada, ben] = ["the talk with Ada", "the talk with Ben"];
  const texts = { [ada]: "I began to write", [ben]: "Dear Ben, I began" };
  await messages.keepUnsent(() => new Map(Object.entries(texts)));
  await messages.keepUnsent(() => new Map([[ben, ""]]));
  expect(await (await opening(session, store)).unsent()).toEqual({
    [ada]: { text: "I began to write", at: f.now },
  });
  const rows = write.mock.calls.flatMap(([, , changes]) => [...changes]);
  expect(rows).toHaveLength(4);
  for (const [name, bytes] of rows) {
    expect(name + Buffer.from(bytes ?? []).toString("latin1")).not.toMatch(/talk with|I began/i);
  }

  await store.erase();
  const late = messages.keepUnsent(() => new Map([[ada, "A late word"]]));
  await expect(late).rejects.toMatchObject({ code: "signed_out" });
  expect((await store.load(idOf(session))).size).toBe(0);
});

test("an entry of the queue that this version cannot read is refused, not an error", async () => {
  const session = (await loadCrypto()).generateSession(f.account, f.hubRootKey);
  const messenger = session.openMessenger(await loadMessenger(), new Map(), f.now);
  messenger.saved();
  const entry = { number: 1, kind: "poll", group_id: "00".repeat(32), received_at: 1, data: "" };
  for (const text of ["", "{}", JSON.stringify(entry)]) {
    expect(messenger.process(text, undefined, BigInt(f.now))).toBe("null");
  }
  // This version reads the notice, and knows no such conversation.
  const data = Buffer.from(f.account).toString("base64url");
  const notice = JSON.stringify({ ...entry, kind: "replaced", data });
  const answer = JSON.parse(messenger.process(notice, undefined, BigInt(f.now)));
  expect(answer).toEqual({ outcome: { kind: "refused" } });
});

test("a photo that no receiver would load or show is refused before it is sealed", async () => {
  const session = (await loadCrypto()).generateSession(f.account, f.hubRootKey);
  const messages = await opening(session, new MemoryMessageStore());
  const send = (mediaType: string, size: number) =>
    messages.sendPhoto("00".repeat(32), { bytes: new Uint8Array(size), mediaType });
  for (const type of ["image/gif", "image/avif"]) {
    await expect(send(type, 1)).rejects.toMatchObject({ code: "media_type_not_supported" });
  }
  const largest = (await loadCrypto()).hubImageMaxBytes - 40;
  await expect(send("image/png", largest + 1)).rejects.toMatchObject({ code: "over_limit" });
});

test("a photo that came as AVIF opens only in the form that our apps write", async () => {
  const crypto = await loadCrypto();
  const session = crypto.generateSession(f.account, f.hubRootKey);
  const messenger = session.openMessenger(await loadMessenger(), new Map(), f.now);
  // A changed client seals what it likes, and says of it what it likes.
  const opened = (file: Uint8Array) => {
    const made = messenger.enclose("image/png", file);
    const [key, sealed] = [made.slice(0, 32), made.slice(32)];
    const names = {
      content_id: crypto.contentIdText(sealed),
      key: Buffer.from(key).toString("hex"),
    };
    const photo = { ...names, size: file.length, media_type: "image/avif", locations: [] };
    return messenger.reveal(JSON.stringify(photo), sealed);
  };
  const avif = Uint8Array.from(Buffer.from(SMALLEST_AVIF, "base64"));
  expect(opened(avif)).toEqual(avif);
  expect(() => opened(Uint8Array.of(...avif, 0))).toThrow("malformed");
});

test("one conversation goes on in the next, but not in a refused one, and never in a circle", () => {
  const one = (id: string, old: string | null, state: ConversationState = "ended") => ({
    id,
    state,
    goesOn: old !== null,
    ...(old !== null && { replaces: { id: old, without: null } }),
  });
  const all = [one("a", null), one("b", "a"), one("c", "b", "open"), one("d", "c", "open")];
  expect(chainBefore(all, "c")).toEqual(["a", "b"]);
  expect(chainBefore(all, "d")).toEqual([]);
  expect(chainBefore([one("a", null, "behind"), one("b", "a", "refused")], "b")).toEqual([]);

  const circle = [one("a", "b"), one("b", "a"), one("c", "a", "open"), one("d", "d")];
  const before = circle.map(({ id }) => chainBefore(circle, id));
  expect(before).toEqual([[], [], ["a"], []]);
});

test("a backup names the old conversation only while the account can go on in a later one", () => {
  const one = (id: string, state: ConversationState, old: string | null = null) => ({
    ...{ id, state, goesOn: old !== null && state !== "asking" },
    ...(old !== null && { replaces: { id: old, without: null } }),
  });
  const named = (state: ConversationState) =>
    savedBefore([one("a", "ended"), one("b", state, "a")], "b");
  for (const state of ["open", "behind", "stuck", "restored"] as const) {
    expect(named(state)).toBe("a");
  }
  for (const state of ["new", "refused", "asking", "left", "gone", "ended"] as const) {
    expect(named(state)).toBeUndefined();
  }
  const chain = (last: ConversationState) => [
    one("a", "ended"),
    one("b", "ended", "a"),
    one("c", last, "b"),
  ];
  expect(["b", "c"].map((id) => savedBefore(chain("open"), id))).toEqual(["a", "b"]);
  // Nobody is left in the last one, but others can still write in the first.
  expect(["b", "c"].map((id) => savedBefore(chain("gone"), id))).toEqual([undefined, undefined]);
});

test("a restored conversation goes on in the place of one that is over here, and in no circle", () => {
  const known = (id: string, state: ConversationState, old?: string) => ({
    ...{ id, state, with: "a", group: null, lines: 1, at: 1, unread: false, waiting: [] },
    ...(old !== undefined && { goesOn: true, replaces: { id: old, without: null } }),
  });
  const saved = { id: "new", with: "a", group: null, replaces: "old" };
  const goesOn = (all: Parameters<typeof fromBackup>[1], chat = saved) =>
    fromBackup(chat, all).goesOn === true;
  expect(goesOn([])).toBe(true);
  for (const state of ["restored", "behind", "ended"] as const) {
    expect(goesOn([known("old", state)])).toBe(true);
  }
  for (const state of ["open", "new", "asking", "left", "gone"] as const) {
    expect(goesOn([known("old", state)])).toBe(false);
  }
  expect(goesOn([known("old", "restored", "older"), known("older", "restored", "new")])).toBe(
    false,
  );
  expect(goesOn([], { ...saved, replaces: "new" })).toBe(false);
});
