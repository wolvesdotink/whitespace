// The state owners of a signed-in account: the paged lists, the follow
// store, the draft, and how they keep each other right. They run against
// the account API in memory, and each test checks what the hub received.

import type { Outcome, Post } from "../session/controller";
import type { Problem } from "../session/problems";
import { authorOf, inBatches, storesFor } from "../state/accountStores";
import { DraftStore } from "../state/draft";
import { FollowStore } from "../state/follows";
import { PagedList } from "../state/pagedList";
import {
  deferred,
  memoryApi,
  OWN,
  profileOf,
  refused,
  STORED_THEN_LOST,
  textPost,
} from "../testing/memoryApi";

const B = "b".repeat(32);
const C = "c".repeat(32);

type Item = { id: string };
const page = (
  ids: string[],
  nextCursor: string | null,
): Outcome<{ items: Item[]; nextCursor: string | null }> => ({
  ok: true,
  value: { items: ids.map((id) => ({ id })), nextCursor },
});

/** A list over scripted answers, with the cursors it asked for. An `Error` is thrown. */
function scripted(
  ...answers: (
    | Outcome<{ items: Item[]; nextCursor: string | null }>
    | Promise<Outcome<{ items: Item[]; nextCursor: string | null }>>
    | Error
  )[]
) {
  const cursors: (string | null)[] = [];
  const list = new PagedList<Item>(async (cursor) => {
    cursors.push(cursor);
    const next = answers.shift();
    if (next === undefined) throw new Error("no answer left");
    if (next instanceof Error) throw next;
    return next;
  });
  return { list, cursors };
}

const ids = (list: PagedList<Item>) => list.getSnapshot().items.map((item) => item.id);

describe("PagedList", () => {
  it("reads nothing until asked, then the first page once", async () => {
    const { list, cursors } = scripted(page(["a"], null));
    expect(list.getSnapshot().first.kind).toBe("idle");
    await list.load();
    await list.load();
    expect(cursors).toEqual([null]);
    expect(ids(list)).toEqual(["a"]);
    expect(list.getSnapshot().more.kind).toBe("end");
  });

  it("walks the pages on request and shows an item that moved pages once", async () => {
    const { list, cursors } = scripted(page(["c", "b"], "1"), page(["b", "a"], null));
    await list.load();
    await list.loadMore();
    expect(cursors).toEqual([null, "1"]);
    expect(ids(list)).toEqual(["c", "b", "a"]);
    await list.loadMore();
    expect(cursors).toEqual([null, "1"]);
  });

  it("keeps the cursor of a failed page and reads it again on retry", async () => {
    const { list, cursors } = scripted(
      page(["b"], "1"),
      { ok: false, problem: { kind: "unreachable" } },
      page(["a"], null),
    );
    await list.load();
    await list.loadMore();
    expect(list.getSnapshot().more).toEqual({
      kind: "error",
      cursor: "1",
      problem: { kind: "unreachable" },
    });
    await list.loadMore();
    expect(cursors).toEqual([null, "1", "1"]);
    expect(ids(list)).toEqual(["b", "a"]);
  });

  it("keeps the items when a refresh fails and says why", async () => {
    const { list } = scripted(page(["a"], null), { ok: false, problem: { kind: "server" } });
    await list.load();
    await list.refresh();
    expect(ids(list)).toEqual(["a"]);
    expect(list.getSnapshot().first).toEqual({ kind: "error", problem: { kind: "server" } });
    expect(list.getSnapshot().refreshing).toBe(false);
  });

  it("drops the answer of a read a refresh replaced", async () => {
    const slow = deferred<Outcome<{ items: Item[]; nextCursor: string | null }>>();
    const { list } = scripted(page(["a"], "1"), slow.promise, page(["fresh"], null));
    await list.load();
    const more = list.loadMore();
    await list.refresh();
    slow.resolve(page(["old"], null));
    await more;
    expect(ids(list)).toEqual(["fresh"]);
  });

  it("offers the next page again when a refresh that replaced its read fails", async () => {
    const slow = deferred<Outcome<{ items: Item[]; nextCursor: string | null }>>();
    const failing = deferred<Outcome<{ items: Item[]; nextCursor: string | null }>>();
    const { list, cursors } = scripted(
      page(["b"], "1"),
      slow.promise,
      failing.promise,
      page(["a"], null),
    );
    await list.load();
    const more = list.loadMore();
    const refresh = list.refresh();
    slow.resolve(page(["a"], null));
    await more;
    failing.resolve({ ok: false, problem: { kind: "unreachable" } });
    await refresh;
    expect(list.getSnapshot()).toMatchObject({
      first: { kind: "error", problem: { kind: "unreachable" } },
      items: [{ id: "b" }],
      more: { kind: "idle", cursor: "1" },
      refreshing: false,
    });
    await list.loadMore();
    expect(cursors).toEqual([null, "1", null, "1"]);
    expect(ids(list)).toEqual(["b", "a"]);
  });

  it("reads no next page of the old walk while a refresh runs", async () => {
    const fresh = deferred<Outcome<{ items: Item[]; nextCursor: string | null }>>();
    const { list, cursors } = scripted(page(["b"], "1"), fresh.promise);
    await list.load();
    const refresh = list.refresh();
    await list.loadMore();
    fresh.resolve(page(["c", "b"], "2"));
    await refresh;
    expect(cursors).toEqual([null, null]);
    expect(list.getSnapshot().more).toEqual({ kind: "idle", cursor: "2" });
  });

  it("reads the first page again on load after markStale, and only then", async () => {
    const { list, cursors } = scripted(page(["a"], null), page(["b", "a"], null));
    await list.load();
    list.markStale();
    await list.load();
    await list.load();
    expect(cursors).toEqual([null, null]);
    expect(ids(list)).toEqual(["b", "a"]);
  });

  it("stays stale when marked while its first page is read", async () => {
    const slow = deferred<Outcome<{ items: Item[]; nextCursor: string | null }>>();
    const { list, cursors } = scripted(slow.promise, page(["b", "a"], null));
    const first = list.load();
    list.markStale();
    slow.resolve(page(["a"], null));
    await first;
    expect(list.getSnapshot().stale).toBe(true);
    await list.load();
    expect(cursors).toEqual([null, null]);
    expect(ids(list)).toEqual(["b", "a"]);
  });

  it("turns a reader that throws into a problem it can try again", async () => {
    const unexpected = { kind: "unexpected" } as const;
    const { list } = scripted(
      new Error("malformed"),
      page(["b"], "1"),
      new Error("malformed"),
      new Error("malformed"),
    );
    await expect(list.load()).resolves.toBeUndefined();
    expect(list.getSnapshot().first).toEqual({ kind: "error", problem: unexpected });
    await list.retry();
    expect(ids(list)).toEqual(["b"]);
    await expect(list.loadMore()).resolves.toBeUndefined();
    expect(list.getSnapshot().more).toEqual({ kind: "error", cursor: "1", problem: unexpected });
    await expect(list.refresh()).resolves.toBeUndefined();
    expect(list.getSnapshot()).toMatchObject({
      first: { kind: "error", problem: unexpected },
      items: [{ id: "b" }],
      refreshing: false,
    });
  });

  it("keeps an item out that was filtered while a page was read", async () => {
    const next = deferred<Outcome<{ items: Item[]; nextCursor: string | null }>>();
    const fresh = deferred<Outcome<{ items: Item[]; nextCursor: string | null }>>();
    const { list } = scripted(page(["c", "b"], "1"), next.promise, fresh.promise);
    await list.load();
    const more = list.loadMore();
    list.filter((item) => item.id !== "a");
    next.resolve(page(["a", "z"], null));
    await more;
    expect(ids(list)).toEqual(["c", "b", "z"]);
    const refresh = list.refresh();
    list.filter((item) => item.id !== "c");
    fresh.resolve(page(["c", "b"], null));
    await refresh;
    expect(ids(list)).toEqual(["b"]);
  });

  it("filters without asking the hub", async () => {
    const { list, cursors } = scripted(page(["a", "b"], null));
    await list.load();
    list.filter((item) => item.id !== "a");
    expect(ids(list)).toEqual(["b"]);
    expect(cursors).toEqual([null]);
  });
});

describe("FollowStore", () => {
  it("reads once per watched account and forgets it when no page shows it", async () => {
    const memory = memoryApi({ following: [B] });
    const store = new FollowStore(memory.api);
    const stopOne = store.watch(B);
    const stopTwo = store.watch(B);
    await Promise.resolve();
    await Promise.resolve();
    expect(store.get(B)).toEqual({ kind: "ready", on: true, busy: false, problem: null });
    stopOne();
    expect(store.get(B).kind).toBe("ready");
    stopTwo();
    expect(store.get(B).kind).toBe("loading");
    expect(memory.count("GET /social/following/")).toBe(1);
  });

  it("is busy while a change runs, ignores a second press, and tells the feed", async () => {
    const memory = memoryApi();
    const changes: [string, boolean][] = [];
    const store = new FollowStore(memory.api);
    store.onChange((account, on) => changes.push([account, on]));
    store.watch(B);
    await flush();
    const answer = deferred<Outcome<null>>();
    memory.queue("setFollow", answer.promise);
    const first = store.change(B, true);
    expect(store.get(B)).toMatchObject({ kind: "ready", on: false, busy: true });
    await store.change(B, true);
    answer.resolve({ ok: true, value: null });
    await first;
    expect(store.get(B)).toEqual({ kind: "ready", on: true, busy: false, problem: null });
    expect(memory.count("PUT /social/following/")).toBe(1);
    expect(changes).toEqual([[B, true]]);
  });

  it.each([
    ["the following limit", { kind: "following_limit" } as const],
    ["a deleted account", { kind: "account_deleted" } as const],
  ])("keeps the old state after %s and says why", async (_, problem) => {
    const memory = memoryApi();
    const changes: unknown[] = [];
    const store = new FollowStore(memory.api);
    store.onChange((...change) => changes.push(change));
    store.watch(B);
    await flush();
    memory.queue("setFollow", refused(problem));
    await store.change(B, true);
    expect(store.get(B)).toEqual({ kind: "ready", on: false, busy: false, problem });
    expect(changes).toEqual([]);
  });

  it("says why it could not read and reads again on retry", async () => {
    const memory = memoryApi({ following: [B] });
    memory.queue("readFollow", refused({ kind: "unreachable" }));
    const store = new FollowStore(memory.api);
    store.watch(B);
    await flush();
    expect(store.get(B)).toEqual({ kind: "error", problem: { kind: "unreachable" } });
    await store.retry(B);
    expect(store.get(B)).toMatchObject({ kind: "ready", on: true });
  });
});

describe("DraftStore", () => {
  it("signs the text, sends it, and empties the draft but keeps the language", async () => {
    const memory = memoryApi();
    let published = 0;
    const draft = new DraftStore(memory.api, () => {
      published += 1;
    });
    draft.setText("  Hello\r\n\r\n\r\nthere  ");
    expect(await draft.send("de")).toBe(true);
    expect(memory.world.posts.get(OWN)?.[0]).toMatchObject({ text: "Hello\n\nthere" });
    expect(draft.getSnapshot()).toEqual({
      text: "",
      language: "de",
      sending: { kind: "published" },
    });
    expect(published).toBe(1);
    draft.setText("Next");
    expect(draft.getSnapshot().sending).toEqual({ kind: "idle", problem: null });
  });

  it.each([["unreachable"], ["server"]] as const)(
    "after a lost answer (%s) sends the same signed post again, never a new one",
    async (kind) => {
      const memory = memoryApi();
      memory.queue("publish", refused({ kind }));
      const draft = new DraftStore(memory.api, () => {});
      draft.setText("Once");
      expect(await draft.send(null)).toBe(false);
      expect(draft.getSnapshot().sending).toMatchObject({ kind: "unknown", problem: { kind } });
      // The text is locked while the outcome is unknown.
      draft.setText("Changed");
      expect(draft.getSnapshot().text).toBe("Once");
      expect(await draft.send(null)).toBe(true);
      expect(memory.publications).toEqual(["post-1", "post-1"]);
      expect(memory.world.posts.get(OWN)).toHaveLength(1);
    },
  );

  it("publishes once when a send again after a lost answer is refused, and the person taps on", async () => {
    const memory = memoryApi();
    memory.queue("publish", STORED_THEN_LOST, refused({ kind: "rate_limited" }));
    const draft = new DraftStore(memory.api, () => {});
    draft.setText("Only once");
    expect(await draft.send(null)).toBe(false);
    expect(await draft.send(null)).toBe(false);
    // The refusal says nothing about whether the hub has the post: the
    // signed post stays, and so does the warning.
    expect(draft.getSnapshot()).toMatchObject({
      text: "Only once",
      sending: { kind: "unknown", problem: { kind: "rate_limited" } },
    });
    draft.setText("Only once, changed");
    expect(await draft.send(null)).toBe(true);
    expect(memory.publications).toEqual(["post-1", "post-1", "post-1"]);
    expect(memory.world.posts.get(OWN)).toHaveLength(1);
  });

  it.each<Problem>([
    { kind: "rate_limited" },
    { kind: "clock" },
    { kind: "device_not_accepted" },
    { kind: "refused" },
    { kind: "unexpected" },
    { kind: "post_text", code: "not_normalized" },
  ])("keeps the signed post after a lost answer when sending again gets $kind", async (problem) => {
    const memory = memoryApi();
    memory.queue("publish", refused({ kind: "unreachable" }), refused(problem));
    const draft = new DraftStore(memory.api, () => {});
    draft.setText("Kept");
    await draft.send(null);
    const kept = draft.getSnapshot().sending;
    expect(await draft.send(null)).toBe(false);
    expect(draft.getSnapshot()).toEqual({
      text: "Kept",
      language: null,
      sending: { kind: "unknown", post: kept.kind === "unknown" && kept.post, problem },
    });
  });

  it("empties the draft and says so when the post was published and deleted since", async () => {
    const memory = memoryApi();
    memory.queue("publish", STORED_THEN_LOST);
    let published = 0;
    const draft = new DraftStore(memory.api, () => {
      published += 1;
    });
    draft.setText("Gone");
    await draft.send(null);
    expect(await memory.api.deletePost("post-1")).toEqual({ ok: true, value: null });
    expect(await draft.send(null)).toBe(false);
    expect(draft.getSnapshot()).toEqual({
      text: "",
      language: null,
      sending: { kind: "idle", problem: { kind: "post_deleted" } },
    });
    expect(published).toBe(0);
    expect(memory.publications).toEqual(["post-1", "post-1"]);
  });

  it("asks the hub for the kept post before an edit, and takes it as published when it is there", async () => {
    const memory = memoryApi();
    memory.queue("publish", STORED_THEN_LOST);
    let published = 0;
    const draft = new DraftStore(memory.api, () => {
      published += 1;
    });
    draft.setText("Only once please");
    await draft.send(null);
    const editing = draft.edit();
    expect(draft.getSnapshot().sending.kind).toBe("checking");
    draft.setText("Changed");
    await editing;
    expect(draft.getSnapshot()).toEqual({
      text: "",
      language: null,
      sending: { kind: "published" },
    });
    expect(published).toBe(1);
    expect(memory.requests).toEqual(["PUT /posts/post-1", "GET /posts/post-1"]);
    expect(memory.world.posts.get(OWN)).toHaveLength(1);
  });

  it("opens the text for editing only when the hub answers that it has no such post", async () => {
    const memory = memoryApi();
    memory.queue("publish", refused({ kind: "unreachable" }));
    const draft = new DraftStore(memory.api, () => {});
    draft.setText("Not there");
    await draft.send(null);
    await draft.edit();
    expect(draft.getSnapshot()).toEqual({
      text: "Not there",
      language: null,
      sending: { kind: "idle", problem: null },
    });
    draft.setText("Not there, changed");
    expect(draft.getSnapshot().text).toBe("Not there, changed");
  });

  it.each<[string, Outcome<Post | null>]>([
    ["fails", refused({ kind: "rate_limited" })],
    ["is lost", refused({ kind: "unreachable" })],
    ["names another post", { ok: true, value: textPost("other", OWN, "Other", 1_800_000_000) }],
    [
      "serves a post that does not verify",
      { ok: true, value: { id: "post-1", kind: "unverified" } },
    ],
  ])("keeps the signed post and the text locked when the read %s", async (_, answer) => {
    const memory = memoryApi();
    memory.queue("publish", refused({ kind: "unreachable" }));
    memory.queue("readOwnPost", answer);
    const draft = new DraftStore(memory.api, () => {});
    draft.setText("Kept");
    await draft.send(null);
    const kept = draft.getSnapshot().sending;
    await draft.edit();
    const problem = answer.ok ? { kind: "unexpected" } : answer.problem;
    expect(draft.getSnapshot()).toEqual({
      text: "Kept",
      language: null,
      sending: { kind: "unknown", post: kept.kind === "unknown" && kept.post, problem },
    });
    draft.setText("Changed");
    expect(draft.getSnapshot().text).toBe("Kept");
    // Sending again still sends the same signed post.
    expect(await draft.send(null)).toBe(true);
    expect(memory.publications).toEqual(["post-1", "post-1"]);
  });

  it("signs a new post only after the person chooses to edit", async () => {
    const memory = memoryApi();
    memory.queue("publish", refused({ kind: "unreachable" }));
    const draft = new DraftStore(memory.api, () => {});
    draft.setText("Once");
    await draft.send(null);
    await draft.edit();
    draft.setText("Once more");
    await draft.send(null);
    expect(memory.publications).toEqual(["post-1", "post-2"]);
  });

  it("keeps the text and says why when the hub refuses it", async () => {
    const memory = memoryApi();
    memory.queue("publish", refused({ kind: "post_text", code: "not_normalized" }));
    const draft = new DraftStore(memory.api, () => {});
    draft.setText("Text");
    expect(await draft.send(null)).toBe(false);
    expect(draft.getSnapshot()).toMatchObject({
      text: "Text",
      sending: { kind: "idle", problem: { kind: "post_text", code: "not_normalized" } },
    });
    draft.setText("Text!");
    expect(draft.getSnapshot().sending).toEqual({ kind: "idle", problem: null });
  });

  it("sends nothing when signing refuses the text", async () => {
    const memory = memoryApi();
    memory.queue("signText", refused({ kind: "post_text", code: "too_long" }));
    const draft = new DraftStore(memory.api, () => {});
    draft.setText("x");
    expect(await draft.send(null)).toBe(false);
    expect(memory.publications).toEqual([]);
  });
});

describe("the stores of one account", () => {
  const world = () => ({
    profiles: new Map([
      [B, profileOf(B, "bea", "Bea")],
      [C, profileOf(C, "cem", "Cem")],
    ]),
    posts: new Map([
      [B, [textPost("b1", B, "From Bea", 1_800_000_100)]],
      [C, [textPost("c1", C, "From Cem", 1_800_000_050)]],
    ]),
    following: [B, C],
  });

  it("are the same for one API and new for another", () => {
    const one = memoryApi().api;
    expect(storesFor(one)).toBe(storesFor(one));
    expect(storesFor(one)).not.toBe(storesFor(memoryApi().api));
  });

  it("read each author of a feed page once, and keep them for the next page", async () => {
    const memory = memoryApi(
      {
        ...world(),
        posts: new Map([
          [B, [textPost("b2", B, "Two", 1_800_000_300), textPost("b1", B, "One", 1_800_000_100)]],
          [C, [textPost("c1", C, "Cem", 1_800_000_200)]],
        ]),
      },
      { pageSize: 2 },
    );
    const { feed } = storesFor(memory.api);
    await feed.load();
    expect(feed.getSnapshot().items.map((entry) => [entry.id, entry.byline.kind])).toEqual([
      ["b2", "profile"],
      ["c1", "profile"],
    ]);
    await feed.loadMore();
    expect(feed.getSnapshot().items.map((entry) => entry.id)).toEqual(["b2", "c1", "b1"]);
    expect(memory.count("GET /profiles/by-account/")).toBe(2);
  });

  it("show an author without a profile, or whose lookup failed, as such", async () => {
    // Bea's lookup comes first and fails; Cem has no profile.
    const memory = memoryApi({ ...world(), profiles: new Map([[B, profileOf(B, "bea", "Bea")]]) });
    memory.queue("readProfileOf", refused({ kind: "unreachable" }));
    const { feed } = storesFor(memory.api);
    await feed.load();
    const bylines = feed
      .getSnapshot()
      .items.map((entry) => entry.byline.kind)
      .sort();
    expect(bylines).toEqual(["none", "unknown"]);
  });

  it("take an unfollowed account's posts out of the feed at once", async () => {
    const memory = memoryApi(world());
    const { feed, followStore } = storesFor(memory.api);
    await feed.load();
    const stop = followStore.watch(B);
    await flush();
    await followStore.change(B, false);
    expect(feed.getSnapshot().items.map((entry) => entry.id)).toEqual(["c1"]);
    expect(memory.count("GET /posts/feed")).toBe(1);
    stop();
  });

  it("keep an account unfollowed while older posts load out of the next page", async () => {
    const memory = memoryApi(world(), { pageSize: 1 });
    const { feed, followStore } = storesFor(memory.api);
    await feed.load();
    const stop = followStore.watch(C);
    await flush();
    const older = deferred<Outcome<{ posts: Post[]; nextCursor: string | null }>>();
    memory.queue("readFeed", older.promise);
    const more = feed.loadMore();
    await followStore.change(C, false);
    older.resolve({
      ok: true,
      value: { posts: [textPost("c1", C, "From Cem", 1_800_000_050)], nextCursor: null },
    });
    await more;
    expect(feed.getSnapshot().items.map((entry) => entry.id)).toEqual(["b1"]);
    stop();
  });

  it("read the feed again on its next load after a follow", async () => {
    const memory = memoryApi({ ...world(), following: [C] });
    const { feed, followStore } = storesFor(memory.api);
    await feed.load();
    followStore.watch(B);
    await flush();
    await followStore.change(B, true);
    expect(feed.getSnapshot().stale).toBe(true);
    await feed.load();
    expect(feed.getSnapshot().items.map((entry) => entry.id)).toEqual(["b1", "c1"]);
    expect(memory.count("GET /posts/feed")).toBe(2);
  });

  it("put a new post first on the own timeline once it has been read", async () => {
    const memory = memoryApi();
    const { ownPosts, draft } = storesFor(memory.api);
    draft.getSnapshot();
    await ownPosts.load();
    draft.setText("Fresh");
    await draft.send(null);
    await flush();
    expect(ownPosts.getSnapshot().items.map((post) => post.kind === "text" && post.text)).toEqual([
      "Fresh",
    ]);
  });

  it("read the own timeline again on its next load after a send whose answer was lost", async () => {
    const memory = memoryApi();
    memory.queue("publish", STORED_THEN_LOST);
    const { ownPosts, draft } = storesFor(memory.api);
    await ownPosts.load();
    expect(ownPosts.getSnapshot().items).toEqual([]);
    draft.setText("Stored");
    await draft.send(null);
    expect(ownPosts.getSnapshot().stale).toBe(true);
    await ownPosts.load();
    expect(ownPosts.getSnapshot().items.map((post) => post.id)).toEqual(["post-1"]);
    expect(memory.count("GET /posts/by-account/")).toBe(2);
  });

  it("do not read the own timeline after a post if nothing showed it yet", async () => {
    const memory = memoryApi();
    const { draft } = storesFor(memory.api);
    draft.setText("Fresh");
    await draft.send(null);
    expect(memory.count("GET /posts/by-account/")).toBe(0);
  });
});

describe("helpers", () => {
  it("knows no author for a post that did not verify", () => {
    expect(authorOf({ id: "x", kind: "unverified" })).toBeNull();
    expect(authorOf(textPost("y", B, "t", 0))).toBe(B);
  });

  it("runs at most the given number at once", async () => {
    let running = 0;
    let most = 0;
    const gates = Array.from({ length: 9 }, () => deferred<void>());
    const done = inBatches(gates, 4, async (gate) => {
      running += 1;
      most = Math.max(most, running);
      await gate.promise;
      running -= 1;
    });
    for (const gate of gates) {
      await flush();
      gate.resolve();
    }
    await done;
    expect(most).toBe(4);
  });
});

/** Lets the promises that are ready settle. */
async function flush() {
  for (let i = 0; i < 5; i += 1) await Promise.resolve();
}
