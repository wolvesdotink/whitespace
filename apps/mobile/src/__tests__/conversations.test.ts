// How the pages of the messages ask for new ones, and what they join. What
// `Messages` itself does is tested in packages/crypto against the hub.

import { ApiProblem } from "@whitespace/api-client";
import type {
  Conversation,
  Group,
  GroupResult,
  MessageLine,
  StartResult,
} from "@whitespace/crypto";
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

it("looks no more, uploads nothing and marks nothing once it rests under a page that is still open", async () => {
  const { store, messages, advance, pending } = opened([
    conversation("1", { lines: 1, unread: true }),
  ]);
  const seen = jest.fn(async () => {});
  const uploadPhotos: typeof messages.uploadPhotos = (options) => {
    options?.onStart?.("1", 1);
    return new Promise(() => {});
  };
  Object.assign(messages, { seen, uploadPhotos });
  store.watch(ADA);
  await advance(0);
  expect(store.getSnapshot().uploads.size).toBe(1);
  await store.rest(async () => new Map());
  expect(store.getSnapshot().uploads.size).toBe(0);
  await store.seen(ADA);
  expect(seen).not.toHaveBeenCalled();
  expect(pending()).toEqual([]);
  expect(messages.sync).toHaveBeenCalledTimes(1);
});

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

it("answers no story of somebody about whom the person has to answer first", async () => {
  const { store, messages } = opened([conversation("1")]);
  const send = jest.fn(async () => 1);
  const start = jest.fn(async (): Promise<StartResult> => ({ ok: true, id: "1" }));
  const cameBack = () => ({ at: 1, asks: true });
  Object.assign(messages, { send, start, cameBack });
  await store.look();
  // It would wait there, and the page of the story would say that it is on its way.
  expect(await store.answer(ADA, "01", "Nice.")).toEqual({ failed: { kind: "came_back" } });
  start.mockResolvedValueOnce({ ok: false, error: "came_back" });
  expect(await store.answer(ADA, "01", "Nice.")).toEqual({ failed: { kind: "came_back" } });
  expect(send).not.toHaveBeenCalled();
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
    const { lines, asking: _, ...rest } = await store.read(ADA, most);
    const texts = lines.map((one) => (one.kind === "message" ? one.text : one.kind)).join(" ");
    return { texts, ...rest };
  };
  expect(await shown(50)).toEqual({ texts: "a b d c over e", earlier: false, open: "2" });
  expect(await shown(2)).toEqual({ texts: "over e", earlier: true, open: "2" });
  expect((await store.read(BEN, 50)).open).toBe("3");
});

it("takes no message for a direct chat that another device replaced, and says that the last ones perhaps did not arrive", async () => {
  const own = { ...line(10, "Are you there?"), account: "c".repeat(32), state: "sent" } as const;
  const old = conversation("1", { lines: 1, at: 10 });
  const next = conversation("2", { state: "asking", lines: 1, at: 20 });
  const replaces = { id: "1", without: null };
  const { store, messages } = opened([old, { ...next, replaces }], {
    1: [own],
    2: [line(20, "Here I am.")],
  });
  const wrote = jest.fn(async () => 1);
  const start = jest.fn(async () => ({ ok: true, id: "1" }) as const);
  Object.assign(messages, { send: wrote, start, moved: (id: string) => id === "1" });
  await store.look();
  const kinds = async () => (await store.read(ADA, 50)).lines.map(({ kind }) => kind);
  expect(await store.read(ADA, 50)).toMatchObject({ open: null, asking: "2" });
  expect(await kinds()).toEqual(["message", "moved", "message"]);
  // The button of the page leads to the question, and a story says where it is.
  expect(await store.start(ADA)).toBeNull();
  expect(await store.answer(ADA, "01", "Nice.")).toEqual({ failed: { kind: "asks" } });
  expect(start).not.toHaveBeenCalled();
  expect(wrote).not.toHaveBeenCalled();

  // Also with a conversation of its own beside them.
  messages.conversations = [conversation("3"), old, { ...next, replaces }];
  await store.look();
  expect(await store.read(ADA, 50)).toMatchObject({ open: null, asking: "2" });

  // Whatever became of the new one, and wherever it stands.
  messages.conversations = [{ ...next, replaces, state: "open" }, old];
  await store.look();
  expect((await store.read(ADA, 50)).open).toBe("2");
  messages.conversations = [old, { ...next, replaces, state: "gone" }];
  await store.look();
  expect((await store.read(ADA, 50)).open).toBeNull();
  expect(await kinds()).toEqual(["message", "moved", "message", "over"]);
  expect(await store.start(ADA)).toBeNull();
  expect(start).toHaveBeenCalledWith(ADA);
  // One that this device lost later goes on, also while the old one still works.
  const replace = jest.fn(async () => ({ ok: true, id: "4", waiting: false }) as const);
  Object.assign(messages, { replace });
  messages.conversations = [old, { ...next, replaces, state: "behind" }];
  expect(await store.start(ADA)).toBeNull();
  expect(replace).toHaveBeenCalledWith("2");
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
    // Somebody started this one in the place of another.
    inGroup("9", { state: "asking" }),
  ]);
  expect(chats).toEqual<Chat[]>([
    { place: "6", group, at: null, unread: false, live: true },
    { place: "9", group, at: null, unread: false, live: false, asks: true },
    { place: ADA, group: null, at: 30, unread: true, live: true },
    { place: "5", group, at: 25, unread: false, live: true },
    { place: BEN, group: null, at: 20, unread: false, live: true },
    { place: "8", group, at: null, unread: false, live: false },
  ]);
});

it("shows a group with the one that took its place on one page, and keeps what somebody began to write", async () => {
  const group: Group = { founder: BEN, name: "Choir", full: false };
  const old = { ...conversation("1", { lines: 1, at: 10 }), with: null, group } as const;
  const { store, messages, advance } = opened([old], {
    "1": [line(10, "Before.")],
    "2": [line(20, "After.")],
  });
  store.watch(null);
  await advance(0);
  store.write("1", "I began");
  const next = { ...old, id: "2", at: 20, unread: true, replaces: { id: "1", without: BEN } };
  messages.conversations = [{ ...old, state: "ended" }, next];
  messages.before = (id: string) => (id === "2" ? ["1"] : []);
  await store.look();

  expect(store.goesOnIn("1")).toBe("2");
  const { lines, open } = await store.read("2", 50);
  expect(lines).toMatchObject([
    { text: "Before.", conversation: "1", number: 1 },
    { kind: "goesOn", without: BEN },
    { text: "After.", conversation: "2", number: 1 },
  ]);
  expect(open).toBe("2");
  expect(store.draftOf("2")).toBe("I began");
  const { conversations } = store.getSnapshot();
  expect(chatsOf(conversations, store.placeOf)).toMatchObject([{ place: "2", at: 20 }]);

  // This device lost no place in one that it has from a backup.
  messages.conversations = [
    { ...old, state: "ended" },
    { ...next, restoredAsNext: true },
  ];
  await store.look();
  const [, between] = (await store.read("2", 50)).lines;
  expect(between).toMatchObject({ kind: "goesOn", restored: true });
  // Nobody wrote in the new one yet, and the page still says why it takes nothing.
  const before = conversation("1", { lines: 1, at: 10, state: "ended" });
  const empty = conversation("2", { state: "restored", replaces: { id: "1", without: null } });
  messages.conversations = [before, { ...empty, restoredAsNext: true }];
  await store.look();
  const shown = (await store.read(ADA, 50)).lines;
  expect(shown.map(({ kind }) => kind)).toEqual(["message", "goesOn", "over"]);

  // Another one took the place of the same group, and the old lines show there now.
  const third = { ...next, id: "3" };
  messages.conversations = [{ ...old, state: "ended" }, next, third];
  messages.before = (id: string) => (id === "1" ? [] : ["1"]);
  await store.look();
  store.write("2", "For these");
  store.write("3", "For those");
  expect([store.draftOf("2"), store.draftOf("3")]).toEqual(["For these", "For those"]);
});

it("starts again with one person in the place of what this device lost, unless one of them ended that", async () => {
  const { store, messages, advance } = opened([conversation("1", { state: "behind" })]);
  store.watch(ADA);
  await advance(0);
  const start = jest.fn(async () => ({ ok: true, id: "3" }) as const);
  const replace = jest.fn(
    async (): Promise<GroupResult> => ({ ok: true, id: "2", waiting: false }),
  );
  Object.assign(messages, { start, replace });
  expect(await store.start(ADA)).toBeNull();
  expect(replace).toHaveBeenCalledWith("1");
  replace.mockResolvedValueOnce({ ok: false, error: "already_replaced", accounts: [] });
  expect(await store.start(ADA)).toEqual({ kind: "goes_on" });
  // The hub did not answer, and this one takes no message before it does.
  replace.mockResolvedValueOnce({ ok: true, id: "2", waiting: true });
  expect(await store.start(ADA)).toEqual({ kind: "unreachable" });
  expect(start).not.toHaveBeenCalled();
  // The hub does not know it any more after this account ended it, as a backup does not say.
  const members = { type: "about:blank", title: null, detail: null, instance: null, pointer: null };
  const code = { ...members, code: "not_a_member", block: null, objects: null };
  const deleted = new ApiProblem(403, code, {}, new Headers());
  for (const [i, error] of (["account_left", deleted] as const).entries()) {
    replace.mockResolvedValueOnce({ ok: false, error, accounts: [] });
    expect(await store.start(ADA)).toBeNull();
    expect(start).toHaveBeenCalledTimes(i + 1);
  }
});
