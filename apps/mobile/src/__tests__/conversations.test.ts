// How the pages of the messages ask for new ones, and what they join. What
// `Messages` itself does is tested in packages/crypto against the hub.

import type { Conversation, Group, MessageLine } from "@whitespace/crypto";
import { png } from "@whitespace/crypto/test-png";
import { type Chat, ConversationStore, chatsOf, shownText } from "../messages/store";
import { manualClock } from "../testing/manualClock";
import { memoryApi } from "../testing/memoryApi";
import { memoryPhotos } from "../testing/memoryPhotos";
import { noMessages } from "../testing/noMessages";

const ADA = "a".repeat(32);
const BEN = "b".repeat(32);

const conversation = (
  id: string,
  more: Partial<Extract<Conversation, { group: null }>> = {},
): Conversation => ({
  id,
  with: ADA,
  group: null,
  state: "open",
  lines: 0,
  at: null,
  unread: false,
  ...more,
});
const line = (at: number, text: string): MessageLine => ({
  kind: "message",
  id: null,
  account: ADA,
  at,
  text,
  replyTo: null,
  state: "received",
});

/** A store over `Messages` that hold `all` with their lines, and count the calls of `sync`. */
function opened(
  all: Conversation[],
  lines: Record<string, MessageLine[]> = {},
  photos = memoryPhotos().kit,
) {
  const messages = {
    ...noMessages,
    conversations: all,
    sync: jest.fn(async () => null),
    lines: async (id: string, from: number, to: number) => (lines[id] ?? []).slice(from - 1, to),
  };
  const openMessages = jest.fn(async () => messages);
  const { clock, advance, pending } = manualClock();
  const api = {
    ...memoryApi().api,
    account: "c".repeat(32),
    openMessages,
    photos,
    holdsMessages: async () => true,
  };
  const store = new ConversationStore(api, async () => new Map(), clock.after);
  return { store, messages, openMessages, advance, pending };
}

it("looks every five seconds while something comes, then every thirty, and never without a page", async () => {
  const { store, messages, openMessages, advance, pending } = opened([]);
  const leave = [store.watch(null), store.watch(ADA)];
  await advance(0);
  expect(openMessages).toHaveBeenCalledTimes(1);
  expect(pending()).toEqual([5_000]);
  for (let look = 0; look < 30 && pending()[0] === 5_000; look++) await advance(5_000);
  expect(pending()).toEqual([30_000]);

  messages.conversations = [conversation("1", { lines: 1, at: 7 })];
  await advance(30_000);
  expect(store.getSnapshot().conversations).toHaveLength(1);
  expect(pending()).toEqual([5_000]);
  leave[0]?.();
  expect(pending()).toEqual([5_000]);
  leave[1]?.();
  expect(pending()).toEqual([]);
});

it("joins the conversations with one person by time, each in its own order", async () => {
  const over = conversation("1", { state: "gone", lines: 3, at: 30 });
  const all = [over, conversation("2", { lines: 2, at: 40 }), conversation("3", { with: BEN })];
  const { store } = opened(all, {
    // The clock of this device was behind when it wrote the second line.
    1: [line(10, "a"), line(5, "b"), line(30, "c")],
    2: [line(20, "d"), line(40, "e")],
  });
  await store.look();
  const shown = async (most: number) => {
    const { lines, ...rest } = await store.read(ADA, most);
    const texts = lines.map((one) => (one.kind === "message" ? one.text : one.kind)).join(" ");
    return { texts, ...rest };
  };
  expect(await shown(50)).toEqual({ texts: "a b d c over e", earlier: false, open: "2" });
  expect(await shown(2)).toEqual({ texts: "over e", earlier: true, open: "2" });
  expect((await store.read(BEN, 50)).open).toBe("3");
});

it("says who is in a group that the hub has not confirmed yet", async () => {
  const { store, messages } = opened([]);
  await store.look();
  Object.assign(messages, {
    startGroup: async () => {
      const group = { founder: "f".repeat(32), name: null, full: false };
      messages.conversations = [{ ...conversation("1"), state: "new", with: null, group }];
      return { ok: true, id: "1", waiting: true };
    },
  });
  await store.startGroup([ADA, BEN], null);
  expect(store.members("1")).toEqual([ADA, BEN]);
  messages.conversations = messages.conversations.map((one) => ({ ...one, state: "refused" }));
  await store.look();
  expect(store.members("1")).toEqual([]);
});

it("writes an answer to a story down once, says what became of it, and writes nothing if nobody is reached", async () => {
  const lines: MessageLine[] = [];
  const { store, messages } = opened([conversation("1")], { 1: lines });
  let state: "waiting" | "refused" | "sent" = "waiting";
  Object.assign(messages, {
    send: async (_id: string, text: string, replyTo: { story: string }) =>
      lines.push({ ...line(1, text), replyTo, state } as MessageLine),
  });
  await store.look();
  expect(await store.answer(ADA, "01", "Nice.")).toEqual({ failed: "not_reachable" });
  expect(lines).toEqual([]);

  Object.assign(messages, { start: async () => ({ ok: true, id: "1" }) });
  const states = ["waiting", "refused", "sent"] as const;
  for (state of states) {
    expect(await store.answer(ADA, "01", state)).toEqual({ written: state });
  }
  expect(lines).toMatchObject(states.map((text) => ({ text, replyTo: { story: "01" } })));
});

it("says why an answer to a story is not written down, and calls none failed that is", async () => {
  const { store, messages } = opened([conversation("1")]);
  await store.look();
  const stop = async () => {
    throw Object.assign(new Error("the disk is full"), { name: "StorageError" });
  };
  Object.assign(messages, { start: stop });
  expect(await store.answer(ADA, "01", "Nice.")).toEqual({ failed: { kind: "storage" } });

  // Whoever reads of a failure writes the answer again, and it goes twice.
  Object.assign(messages, { start: async () => ({ ok: true, id: "1" }), send: async () => 1 });
  Object.assign(messages, { lines: stop });
  expect(await store.answer(ADA, "01", "Nice.")).toEqual({ written: "waiting" });
});

it("stops the upload and frees every copy of a photo when the session ends", async () => {
  const kit = memoryPhotos();
  const { store, messages } = opened([conversation("1")], {}, kit.kit);
  let stopped: AbortSignal | undefined;
  Object.assign(messages, {
    uploadPhotos: ({ signal }: { signal: AbortSignal }) => {
      stopped = signal;
      return new Promise(() => {});
    },
  });
  await store.look();
  const file = { name: "a.png", blob: new Blob([png(800, 1000, 1)], { type: "image/png" }) };
  await store.choosePhoto(ADA, file);
  const late = store.choosePhoto(BEN, file);
  expect(store.photoOf(ADA)).toMatchObject({ kind: "ready" });
  store.close();
  await late;
  expect(stopped?.aborted).toBe(true);
  expect(kit.made).toHaveLength(2);
  expect(kit.revoked).toEqual(kit.made);
});

it("shows no more of a text than a composer lets through", () => {
  const family = "👩‍👩‍👧‍👦";
  expect(shownText("ä".repeat(2_000))).toBe("ä".repeat(2_000));
  expect(shownText("\n".repeat(65_535))).toBe(`${"\n".repeat(2_000)}…`);
  // 25 bytes each.
  expect(shownText(family.repeat(401))).toBe(`${family.repeat(400)}…`);
});

it("lists each person and group once, the newest message first, and nobody without a message", () => {
  const group: Group = { founder: BEN, name: "Choir", full: false };
  const inGroup = (id: string, more: Partial<Extract<Conversation, { with: null }>>) =>
    ({ ...conversation(id), with: null, group, ...more }) as const;
  const chats = chatsOf([
    conversation("1", { at: 10, unread: true }),
    conversation("2", { with: BEN, at: 20 }),
    conversation("3", { at: 30 }),
    conversation("4", { with: "c".repeat(32) }),
    inGroup("5", { at: 25 }),
    // Somebody just brought this account in.
    inGroup("6", {}),
    // It left this one before it showed, for a block.
    inGroup("7", { state: "left" }),
    // It left this one after somebody named it.
    inGroup("8", { state: "left", lines: 1 }),
  ]);
  expect(chats).toEqual<Chat[]>([
    { place: "6", group, at: null, unread: false, live: true },
    { place: ADA, group: null, at: 30, unread: true, live: true },
    { place: "5", group, at: 25, unread: false, live: true },
    { place: BEN, group: null, at: 20, unread: false, live: true },
    { place: "8", group, at: null, unread: false, live: false },
  ]);
});
