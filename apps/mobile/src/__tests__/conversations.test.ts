// How the pages of the messages ask for new ones, and what they join. What
// `Messages` itself does is tested in packages/crypto against the hub.

import type { Conversation, MessageLine } from "@whitespace/crypto";
import { type Chat, ConversationStore, chatsOf, shownText } from "../messages/store";
import { manualClock } from "../testing/manualClock";

const ADA = "a".repeat(32);
const BEN = "b".repeat(32);

const conversation = (id: string, more: Partial<Conversation> = {}): Conversation => ({
  id,
  with: ADA,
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
function opened(all: Conversation[], lines: Record<string, MessageLine[]> = {}) {
  const messages = {
    conversations: all,
    sync: jest.fn(async () => null),
    seen: async () => {},
    start: async () => ({ ok: false, error: "not_reachable" }) as const,
    send: async () => null,
    end: async () => {},
    lines: async (id: string, from: number, to: number) => (lines[id] ?? []).slice(from - 1, to),
    reported: () => null,
  };
  const openMessages = jest.fn(async () => messages);
  const { clock, advance, pending } = manualClock();
  const store = new ConversationStore({ openMessages }, async () => new Map(), clock.after);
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

it("shows no more of a text than a composer lets through", () => {
  const family = "👩‍👩‍👧‍👦";
  expect(shownText("ä".repeat(2_000))).toBe("ä".repeat(2_000));
  expect(shownText("\n".repeat(65_535))).toBe(`${"\n".repeat(2_000)}…`);
  // 25 bytes each.
  expect(shownText(family.repeat(401))).toBe(`${family.repeat(400)}…`);
});

it("lists each person once, the newest message first, and nobody without a message", () => {
  const chats = chatsOf([
    conversation("1", { at: 10, unread: true }),
    conversation("2", { with: BEN, at: 20 }),
    conversation("3", { at: 30 }),
    conversation("4", { with: "c".repeat(32) }),
  ]);
  expect(chats).toEqual<Chat[]>([
    { account: ADA, at: 30, unread: true },
    { account: BEN, at: 20, unread: false },
  ]);
});
