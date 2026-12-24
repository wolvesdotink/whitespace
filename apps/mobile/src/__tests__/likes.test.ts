// The like store: whether this account likes the posts its screens show,
// and every answer the hub can give to a like. It runs against the account
// API in memory, and each test checks what the person sees and what the hub
// received.

import type { Outcome } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { Announcer } from "../state/announcer";
import { LikeStore, postLikes } from "../state/likes";
import { deferred, memoryApi, OWN, refused, textPost } from "../testing/memoryApi";

const B = "b".repeat(32);

/** A world where B published `count` posts, `p0` newest, and the own account likes `liked`. */
function world(count = 3, liked: string[] = []) {
  const posts = Array.from({ length: count }, (_, at) =>
    textPost(`p${at}`, B, `Post ${at}`, 1_800_000_000 - at),
  );
  return {
    posts: new Map([[B, posts]]),
    likes: new Map(liked.map((id) => [id, [OWN]])),
  };
}

function setup(count = 3, liked: string[] = []) {
  const memory = memoryApi(world(count, liked));
  const announcer = new Announcer();
  const store = new LikeStore(postLikes(memory.api), announcer);
  const said = () => announcer.getSnapshot()?.message;
  return { memory, store, announcer, said };
}

async function flush() {
  for (let i = 0; i < 10; i += 1) await Promise.resolve();
}

/** What the control shows: `on`, `off`, `unsure` (send again), or the state's kind. */
function shown(store: LikeStore, id: string): string {
  const state = store.get(id);
  if (state.kind !== "ready") return state.kind;
  if (state.held === null && state.sending === null) return "unsure";
  return state.on ? "on" : "off";
}

const likeRequests = (memory: ReturnType<typeof memoryApi>) =>
  memory.requests.filter((request) => request.includes("/social/post-likes"));

describe("reading the likes of shown posts", () => {
  it("shows no state until the hub answered, then the hub's", async () => {
    const { memory, store } = setup(2, ["p1"]);
    const answer = deferred<Outcome<ReadonlyMap<string, boolean>>>();
    memory.queue("readLikes", answer.promise);
    store.show({}, ["p0", "p1"]);
    expect(shown(store, "p0")).toBe("loading");
    expect(shown(store, "p1")).toBe("loading");
    answer.resolve({
      ok: true,
      value: new Map([
        ["p0", false],
        ["p1", true],
      ]),
    });
    await flush();
    expect(shown(store, "p0")).toBe("off");
    expect(shown(store, "p1")).toBe("on");
  });

  it("asks once per post while any screen shows it, at most 50 to a request", async () => {
    const { memory, store } = setup(120);
    const feed = {};
    const page = {};
    const first = Array.from({ length: 60 }, (_, at) => `p${at}`);
    store.show(feed, first);
    await flush();
    // The next page adds 60 posts; the page shows ten the feed shows.
    store.show(
      feed,
      Array.from({ length: 120 }, (_, at) => `p${at}`),
    );
    store.show(page, first.slice(0, 10));
    await flush();
    const reads = likeRequests(memory).map((request) => request.split("=")[1]?.split(",").length);
    expect(reads).toEqual([50, 10, 50, 10]);
    // The page closes: the feed still shows its posts, so nothing is read again.
    store.show(page, []);
    store.show(page, first.slice(0, 10));
    await flush();
    expect(likeRequests(memory)).toHaveLength(4);
  });

  it("forgets a post once no screen shows it, and asks again when one does", async () => {
    const { memory, store } = setup(1, ["p0"]);
    const page = {};
    store.show(page, ["p0"]);
    await flush();
    store.show(page, []);
    expect(shown(store, "p0")).toBe("loading");
    store.show(page, ["p0"]);
    await flush();
    expect(shown(store, "p0")).toBe("on");
    expect(likeRequests(memory)).toEqual([
      "GET /social/post-likes?post_ids=p0",
      "GET /social/post-likes?post_ids=p0",
    ]);
  });

  it("drops an answer for a post that no screen shows any more", async () => {
    const { memory, store } = setup(1, ["p0"]);
    const late = deferred<Outcome<ReadonlyMap<string, boolean>>>();
    const newer = deferred<Outcome<ReadonlyMap<string, boolean>>>();
    memory.queue("readLikes", late.promise, newer.promise);
    const page = {};
    store.show(page, ["p0"]);
    store.show(page, []);
    store.show(page, ["p0"]);
    // The first read's answer arrives while the second read runs: it was
    // for a post the screen had let go, so the post waits for the second.
    late.resolve({ ok: true, value: new Map([["p0", true]]) });
    await flush();
    expect(shown(store, "p0")).toBe("loading");
    newer.resolve({ ok: true, value: new Map([["p0", false]]) });
    await flush();
    expect(shown(store, "p0")).toBe("off");
  });

  it("says it could not check, and reads every failed post again on a tap", async () => {
    const { memory, store } = setup(2, ["p0"]);
    memory.queue("readLikes", refused({ kind: "rate_limited" }));
    store.show({}, ["p0", "p1"]);
    await flush();
    expect(store.get("p0")).toEqual({ kind: "unread", problem: { kind: "rate_limited" } });
    expect(store.get("p1").kind).toBe("unread");
    // Nothing is sent again by itself.
    expect(likeRequests(memory)).toHaveLength(1);
    store.toggle("p1");
    await flush();
    expect(shown(store, "p0")).toBe("on");
    expect(shown(store, "p1")).toBe("off");
    expect(likeRequests(memory)).toEqual([
      "GET /social/post-likes?post_ids=p0,p1",
      "GET /social/post-likes?post_ids=p0,p1",
    ]);
  });

  it("reads again only the posts whose read failed, not those the hub answered", async () => {
    const { memory, store } = setup(2, ["p1"]);
    memory.queue("readLikes", refused({ kind: "unreachable" }));
    store.show({}, ["p0"]);
    await flush();
    store.show({}, ["p1"]);
    await flush();
    expect(shown(store, "p0")).toBe("unread");
    expect(shown(store, "p1")).toBe("on");
    store.toggle("p0");
    await flush();
    expect(shown(store, "p0")).toBe("off");
    expect(likeRequests(memory)).toEqual([
      "GET /social/post-likes?post_ids=p0",
      "GET /social/post-likes?post_ids=p1",
      "GET /social/post-likes?post_ids=p0",
    ]);
  });

  it("lets go of a post a screen no longer lists, and reads it when the screen lists it again", async () => {
    const { memory, store } = setup(2, ["p0"]);
    const feed = {};
    store.show(feed, ["p0", "p1"]);
    await flush();
    // A refresh or a removal: the screen lists only p1 now.
    store.show(feed, ["p1"]);
    expect(shown(store, "p0")).toBe("loading");
    expect(shown(store, "p1")).toBe("off");
    store.show(feed, ["p0", "p1"]);
    await flush();
    expect(shown(store, "p0")).toBe("on");
    expect(likeRequests(memory)).toEqual([
      "GET /social/post-likes?post_ids=p0,p1",
      "GET /social/post-likes?post_ids=p0",
    ]);
  });

  it("claims nothing for a post the hub's answer left out", async () => {
    const { memory, store } = setup(2);
    memory.queue("readLikes", { ok: true, value: new Map([["p0", true]]) });
    store.show({}, ["p0", "p1"]);
    await flush();
    expect(shown(store, "p0")).toBe("on");
    expect(store.get("p1")).toEqual({ kind: "unread", problem: { kind: "unexpected" } });
  });

  it("takes a tap while the state loads for nothing", async () => {
    const { memory, store } = setup(1);
    memory.queue("readLikes", new Promise(() => {}));
    store.show({}, ["p0"]);
    store.toggle("p0");
    await flush();
    expect(likeRequests(memory)).toEqual(["GET /social/post-likes?post_ids=p0"]);
  });
});

describe("liking and taking back", () => {
  it("shows the like at once, sends it, and says so once the hub took it", async () => {
    const { memory, store, said } = setup(1);
    store.show({}, ["p0"]);
    await flush();
    const answer = deferred<Outcome<null>>();
    memory.queue("setLike", answer.promise);
    store.toggle("p0");
    expect(shown(store, "p0")).toBe("on");
    expect(said()).toBeUndefined();
    answer.resolve({ ok: true, value: null });
    await flush();
    expect(store.get("p0")).toEqual({
      kind: "ready",
      on: true,
      held: true,
      sending: null,
      problem: null,
    });
    expect(said()).toBe("like.added");
    store.toggle("p0");
    await flush();
    expect(shown(store, "p0")).toBe("off");
    expect(said()).toBe("like.removed");
    expect(likeRequests(memory).slice(1)).toEqual([
      "PUT /social/post-likes/p0",
      "DELETE /social/post-likes/p0",
    ]);
    expect(memory.world.likes.get("p0")).toEqual([]);
  });

  it("ends two quick taps in the state seen last, with the request after the first answer", async () => {
    const { memory, store, announcer } = setup(1);
    store.show({}, ["p0"]);
    await flush();
    const first = deferred<Outcome<null>>();
    memory.queue("setLike", first.promise);
    store.toggle("p0");
    store.toggle("p0");
    expect(shown(store, "p0")).toBe("off");
    // Only one request runs per post.
    expect(likeRequests(memory).slice(1)).toEqual(["PUT /social/post-likes/p0"]);
    first.resolve({ ok: true, value: null });
    await flush();
    expect(likeRequests(memory).slice(1)).toEqual([
      "PUT /social/post-likes/p0",
      "DELETE /social/post-likes/p0",
    ]);
    expect(shown(store, "p0")).toBe("off");
    expect(memory.world.likes.get("p0")).toEqual([]);
    // One sentence, for the state the person chose last.
    expect(announcer.getSnapshot()).toEqual({ id: 1, message: "like.removed" });
  });

  it("sends nothing more when three quick taps end where the first request goes", async () => {
    const { memory, store } = setup(1);
    store.show({}, ["p0"]);
    await flush();
    const first = deferred<Outcome<null>>();
    memory.queue("setLike", first.promise);
    store.toggle("p0");
    store.toggle("p0");
    store.toggle("p0");
    first.resolve({ ok: true, value: null });
    await flush();
    expect(likeRequests(memory).slice(1)).toEqual(["PUT /social/post-likes/p0"]);
    expect(shown(store, "p0")).toBe("on");
  });

  it.each([
    ["a rate limit", { kind: "rate_limited", retryAt: 1_800_000_600 } as Problem],
    ["a device the hub no longer accepts", { kind: "device_not_accepted" } as Problem],
    ["a deleted account", { kind: "account_deleted" } as Problem],
    ["a clock the hub refuses", { kind: "clock" } as Problem],
  ])(
    "goes back to the hub's state after %s, says why, and sends nothing again",
    async (_, problem) => {
      const { memory, store, announcer } = setup(1);
      store.show({}, ["p0"]);
      await flush();
      memory.queue("setLike", refused(problem));
      store.toggle("p0");
      await flush();
      expect(store.get("p0")).toEqual({
        kind: "ready",
        on: false,
        held: false,
        sending: null,
        problem,
      });
      expect(announcer.getSnapshot()?.message).toBe(
        problem.kind === "account_deleted" ? "like.accountDeleted" : messageOf(problem).id,
      );
      expect(likeRequests(memory).slice(1)).toEqual(["PUT /social/post-likes/p0"]);
      // The next tap clears the sentence and tries again.
      store.toggle("p0");
      await flush();
      expect(store.get("p0")).toMatchObject({ on: true, held: true, problem: null });
    },
  );

  it.each([
    ["a lost answer", { kind: "unreachable" } as Problem],
    ["a hub error", { kind: "server" } as Problem],
    ["an answer the app cannot read", { kind: "unexpected" } as Problem],
  ])("shows neither state after %s, and sends the choice again on a tap", async (_, problem) => {
    const { memory, store, said } = setup(1);
    store.show({}, ["p0"]);
    await flush();
    memory.queue("setLike", refused(problem));
    store.toggle("p0");
    await flush();
    // The like may have arrived: a heart either way would be a claim.
    expect(shown(store, "p0")).toBe("unsure");
    expect(store.get("p0")).toMatchObject({ on: true, problem });
    expect(said()).toBe(messageOf(problem).id);
    expect(likeRequests(memory).slice(1)).toEqual(["PUT /social/post-likes/p0"]);
    store.toggle("p0");
    await flush();
    expect(shown(store, "p0")).toBe("on");
    expect(likeRequests(memory).slice(1)).toEqual([
      "PUT /social/post-likes/p0",
      "PUT /social/post-likes/p0",
    ]);
    expect(memory.world.likes.get("p0")).toEqual([OWN]);
  });

  it("stays unsure when the hub refuses the choice sent again", async () => {
    const { memory, store } = setup(1);
    store.show({}, ["p0"]);
    await flush();
    memory.queue("setLike", refused({ kind: "unreachable" }), refused({ kind: "rate_limited" }));
    store.toggle("p0");
    await flush();
    store.toggle("p0");
    await flush();
    expect(shown(store, "p0")).toBe("unsure");
    expect(store.get("p0")).toMatchObject({ on: true, problem: { kind: "rate_limited" } });
  });

  it("takes a post the hub no longer publishes out, says so, and sends nothing more", async () => {
    const { memory, store, said } = setup(1);
    const gone: string[] = [];
    store.onGone((id) => gone.push(id));
    store.show({}, ["p0"]);
    await flush();
    memory.world.posts.set(B, []);
    store.toggle("p0");
    await flush();
    expect(store.get("p0")).toEqual({ kind: "gone" });
    expect(gone).toEqual(["p0"]);
    expect(said()).toBe("like.gone");
    store.toggle("p0");
    await flush();
    expect(likeRequests(memory).slice(1)).toEqual(["PUT /social/post-likes/p0"]);
  });

  it("finishes a change after the screen let the post go, then forgets it", async () => {
    const { memory, store } = setup(1);
    const page = {};
    store.show(page, ["p0"]);
    await flush();
    const answer = deferred<Outcome<null>>();
    memory.queue("setLike", answer.promise);
    store.toggle("p0");
    store.show(page, []);
    expect(shown(store, "p0")).toBe("on");
    answer.resolve({ ok: true, value: null });
    await flush();
    expect(shown(store, "p0")).toBe("loading");
  });

  it("shares one entry between two screens that show the same post", async () => {
    const memory = memoryApi(world(1));
    const stores = storesFor(memory.api);
    const feed = {};
    const page = {};
    stores.likes.show(feed, ["p0"]);
    stores.likes.show(page, ["p0"]);
    await flush();
    stores.likes.toggle("p0");
    await flush();
    expect(shown(stores.likes, "p0")).toBe("on");
    stores.likes.show(page, []);
    expect(shown(stores.likes, "p0")).toBe("on");
    expect(likeRequests(memory)).toEqual([
      "GET /social/post-likes?post_ids=p0",
      "PUT /social/post-likes/p0",
    ]);
  });
});

describe("the stores of one account", () => {
  it("take a post that is gone out of the feed and the own profile", async () => {
    const memory = memoryApi({ ...world(2), following: [B] });
    const stores = storesFor(memory.api);
    await stores.feed.load();
    stores.likes.show({}, ["p0", "p1"]);
    await flush();
    memory.world.posts.set(B, [textPost("p1", B, "Post 1", 1_800_000_000)]);
    stores.likes.toggle("p0");
    await flush();
    expect(stores.feed.getSnapshot().items.map((entry) => entry.id)).toEqual(["p1"]);
  });
});
