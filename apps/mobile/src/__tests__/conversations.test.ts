// How the pages of the messages ask for new ones, and what they join. What
// `Messages` itself does is tested in packages/crypto against the hub.

import { waitFor } from "@testing-library/react-native";
import { ApiProblem } from "@whitespace/api-client";
import type {
  Conversation,
  Group,
  GroupResult,
  MessageLine,
  Messages,
  StartResult,
  Unsent,
} from "@whitespace/crypto";
import { png } from "@whitespace/crypto/test-png";
import { answerTo, type Chat, ConversationStore, chatsOf, shownText } from "../messages/store";
import { flush, manualClock } from "../testing/manualClock";
import { memoryApi } from "../testing/memoryApi";
import { memoryPhotos } from "../testing/memoryPhotos";
import { noMessages } from "../testing/noMessages";
import { turnApp } from "../testing/screens";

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

/** An answer of the hub that refuses with this code. */
function refusal(code: string): ApiProblem {
  const members = { type: "about:blank", title: null, detail: null, instance: null, pointer: null };
  return new ApiProblem(403, { ...members, code, block: null, objects: null }, {}, new Headers());
}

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
  const store = new ConversationStore(api, async () => new Map(), clock);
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

it("sends the AVIF of a photo if it is done at the press, and else the JPEG", async () => {
  const kit = memoryPhotos({ avif: true });
  const { store, messages } = opened([conversation("1")], {}, kit.kit);
  const sent: string[] = [];
  Object.assign(messages, {
    sendPhoto: async (_: string, { bytes, mediaType }: { bytes: Uint8Array; mediaType: string }) =>
      sent.push(`${mediaType} ${bytes.subarray(4, 12).join()}`),
  });
  await store.look();
  const blob = Object.assign(new Blob([png(800, 1000, 1)]), { release: jest.fn() });
  const avif = `image/avif ${Buffer.from("ftypavif").join()}`;

  await store.choosePhoto(ADA, { name: "a.png", blob });
  // The picked file goes once the encoder has read it.
  await waitFor(() => expect(blob.release).toHaveBeenCalledTimes(1));
  expect(await store.sendPhoto("1", ADA, "")).toBeNull();
  expect(sent).toEqual([avif]);

  kit.avifSteps.push(() => new Promise(() => {}));
  await store.choosePhoto(ADA, { name: "a.png", blob });
  await waitFor(() => expect(kit.begun).toHaveLength(2));
  expect(await store.sendPhoto("1", ADA, "")).toBeNull();
  expect(sent).toEqual([avif, expect.stringMatching(/^image\/jpeg /)]);
  expect(kit.begun[1]?.aborted).toBe(true);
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
  const deleted = refusal("not_a_member");
  for (const [i, error] of (["account_left", deleted] as const).entries()) {
    replace.mockResolvedValueOnce({ ok: false, error, accounts: [] });
    expect(await store.start(ADA)).toBeNull();
    expect(start).toHaveBeenCalledTimes(i + 1);
  }
});

describe("what somebody began to write", () => {
  const DAY = 86_400;
  const NOW = 1_800_000_000;

  /** The conversations of a device, whose store each `run` of the app reads anew. */
  function device(all = [conversation("1")]) {
    let disk: Unsent = {};
    let at = NOW;
    return {
      kept: () => Object.fromEntries(Object.entries(disk).map(([name, { text }]) => [name, text])),
      /** The time at which the next words get there. */
      setTime: (time: number) => (at = time),
      /** `opens`: whether it opens the messages at once. */
      async run(opens = true) {
        const made = opened(all);
        const messages = Object.assign(made.messages, {
          unsent: async () => disk,
          keepUnsent: jest.fn<Promise<void>, Parameters<Messages["keepUnsent"]>>(async (words) => {
            const next = { ...disk };
            for (const [name, text] of words(disk)) {
              if (text === "") delete next[name];
              else next[name] = { text, at };
            }
            disk = next;
          }),
          send: async (...[, , , words]: Parameters<Messages["send"]>): Promise<number | null> => {
            const { [words?.name ?? ""]: _, ...others } = disk;
            disk = others;
            words?.onWritten();
            return 1;
          },
        });
        if (opens) await made.store.look();
        return { ...made, messages };
      },
    };
  }
  const leave = () => turnApp("background");

  it("is there at the next start, once they rest or leave the app, and asks before it is kept", async () => {
    const { run } = device();
    const first = await run();
    first.store.write(ADA, "I beg");
    first.store.write(ADA, "I began");
    expect(first.store.isUnkept()).toBe(true);
    await first.advance(1_999);
    expect(first.messages.keepUnsent).not.toHaveBeenCalled();
    await first.advance(1);
    expect(first.store.isUnkept()).toBe(false);
    first.store.write(BEN, "Dear Ben");
    await leave();

    const { store } = await run();
    expect([store.draftOf(ADA), store.draftOf(BEN)]).toEqual(["I began", "Dear Ben"]);
    store.write(ADA, "");
    await flush();
    expect((await run()).store.draftOf(ADA)).toBe("");
  });

  it("stays unsent until the message is written down, and is never both", async () => {
    const { kept, run } = device();
    const { store, messages } = await run();
    const { send } = messages;
    let goOn = () => {};
    messages.send = (...all) =>
      new Promise((resolve) => {
        goOn = () => resolve(send(...all));
      });
    store.write(ADA, "Are you there?");
    const sent = store.send("1", ADA, store.draftOf(ADA));
    expect(store.draftOf(ADA)).toBe("");
    store.write(ADA, "Ben");
    await leave();
    expect(kept()).toEqual({ [ADA]: "Are you there?\nBen" });
    goOn();
    expect(await sent).toBeNull();
    await leave();
    expect(kept()).toEqual({ [ADA]: "Ben" });

    messages.send = async () => null;
    store.write(ADA, "Too late.");
    const late = store.send("1", ADA, store.draftOf(ADA));
    store.write(ADA, "Ben");
    expect(await late).toBe("over");
    expect(store.draftOf(ADA)).toBe("Too late.\nBen");
  });

  it("leaves the field of another tab once it is sent, unless that tab changed it", async () => {
    const { run } = device();
    const one = await run();
    one.store.write(ADA, "To Ada");
    one.store.write(BEN, "To Ben");
    await leave();
    const other = await run();
    other.store.write(BEN, "To Ben too");
    await one.store.send("1", ADA, "To Ada");
    await one.store.send("1", BEN, "To Ben");
    await other.store.look();
    expect([other.store.draftOf(ADA), other.store.draftOf(BEN)]).toEqual(["", "To Ben too"]);
  });

  it("is not on the disk of a blocked device, also from the run before, until the block is lifted", async () => {
    const { kept, run } = device();
    const first = await run();
    first.store.write(ADA, "I began");
    await leave();
    first.store.stopKeeping();
    const { store } = await run(false);
    await store.block(true);
    expect(kept()).toEqual({});
    await store.block(false);
    expect(kept()).toEqual({ [ADA]: "I began" });
  });

  it("is on the disk of a blocked device from no tab, and stays in the field of each", async () => {
    const { kept, run } = device();
    const one = await run();
    const other = await run();
    other.store.write(BEN, "To Ben");
    await leave();
    expect(kept()).toEqual({ [BEN]: "To Ben" });
    await one.store.block(true);
    expect(kept()).toEqual({});
    // The other tab only knows it from the hub, and its list of devices comes later.
    Object.assign(other.messages, { sync: async () => refusal("device_paused") });
    await other.store.look();
    expect(other.store.draftOf(BEN)).toBe("To Ben");
  });

  it("makes the browser ask again for what was written while a message was on its way", async () => {
    const { run } = device();
    const { store, messages } = await run();
    const { send, keepUnsent } = messages;
    let writeLine = () => {};
    let answer = () => {};
    messages.send = async (...all) => {
      await new Promise<void>((resolve) => {
        writeLine = resolve;
      });
      const line = await send(...all);
      await new Promise<void>((resolve) => {
        answer = resolve;
      });
      return line;
    };
    // What `UnloadGuard` draws: it looks again only once it hears of a change.
    let asks = store.isUnkept();
    store.subscribe(() => {
      asks = store.isUnkept();
    });
    store.write(ADA, "Hello");
    const sent = store.send("1", ADA, "Hello");
    store.write(ADA, "World");
    await leave();
    expect(asks).toBe(false);
    Object.assign(messages, { keepUnsent: () => new Promise(() => {}) });
    // The line is on the disk, and the hub has not answered yet.
    writeLine();
    await flush();
    expect(asks).toBe(true);
    messages.keepUnsent = keepUnsent;
    answer();
    await sent;
  });

  it("stays with the newer of two groups when the older one ends, and goes with the last", async () => {
    const group: Group = { founder: BEN, name: "Choir", full: false };
    const old = { ...conversation("1"), with: null, group } as const;
    const next = { ...old, id: "2", replaces: { id: "1", without: null } };
    const { kept, run } = device([old, next]);
    const { store, messages } = await run();
    store.write("2", "I began");
    await leave();
    messages.before = (id: string) => (id === "2" ? ["1"] : []);
    messages.conversations = [{ ...old, state: "ended" }, next];
    await store.look();
    expect(store.draftOf("2")).toBe("I began");
    // The hub said that the group is over while a message was on its way there.
    messages.send = async () => {
      messages.conversations = [old, next].map((one) => ({ ...one, state: "ended" }));
      return null;
    };
    expect(await store.send("2", "2", "I began")).toBe("over");
    await flush();
    expect(kept()).toEqual({});
  });

  it("goes with a conversation that the person ends, a group that is over and a story that ended", async () => {
    const group: Group = { founder: BEN, name: "Choir", full: false };
    const choir = { ...conversation("2"), with: null, group } as const;
    const { kept, run, setTime } = device([conversation("1"), choir]);
    const { store, messages } = await run();
    for (const name of [ADA, BEN, "2"]) store.write(name, "I began");
    setTime(NOW - DAY + 60);
    store.write(answerTo("01"), "Nice.");
    await leave();
    setTime(NOW - DAY - 60);
    store.write(answerTo("02"), "Nice.");
    await leave();
    expect(Object.keys(kept())).toHaveLength(5);

    messages.end = async () => {
      messages.conversations = [conversation("1", { state: "left" }), { ...choir, state: "ended" }];
    };
    await store.end("1");
    await flush();
    await run();
    await flush();
    expect(kept()).toEqual({ [BEN]: "I began", [answerTo("01")]: "Nice." });
  });
});
