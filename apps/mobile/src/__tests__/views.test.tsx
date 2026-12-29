// What the app reports as viewed, when, and where the account reads how often
// its own posts and stories were viewed.

import { loadCrypto } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { CommentsScreen } from "../comments/CommentsScreen";
import { ExploreScreen } from "../explore/ExploreScreen";
import { FeedScreen } from "../feed/FeedScreen";
import { PeopleList } from "../people/PeopleList";
import type { Story } from "../session/controller";
import { endStores, storesFor } from "../state/accountStores";
import { AGAIN_MS, BATCH_MS, SeenStore } from "../state/seen";
import { StoriesScreen } from "../stories/StoriesScreen";
import { fakeHub, problem } from "../testing/fakeHub";
import { manualClock } from "../testing/manualClock";
import { memoryApi, OWN, photo, profileOf, refused, textPost } from "../testing/memoryApi";
import { renderScreens, showRows, turnApp } from "../testing/screens";
import { environmentFor, newDevice, startedController } from "../testing/session";
import { HUB_ROOT_KEY, SIGNED_AT } from "../testing/signedPosts";

const en = MESSAGES.en;
const B = "b".repeat(32);
const NOW = 1_800_000_000;
/** Ids of the form the hub writes. */
const id = (n: number) => `01${n.toString(16).padStart(64, "0")}`;

type Memory = ReturnType<typeof memoryApi>;
const reports = (memory: Memory) => memory.requests.filter((r) => r.startsWith("POST /"));

const story = (n: number, account: string): Story => ({
  id: id(n),
  account,
  content: { kind: "text", text: `Story ${n}.` },
  language: "en",
  cameBackAt: null,
  paidPartnership: false,
  mentioned: null,
  publishedAt: NOW - 60,
  expiresAt: NOW - 60 + 86_400,
});

function world() {
  return memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [B, profileOf(B, "aurelia", "Aurelia")],
    ]),
    posts: new Map([
      [B, [3, 2, 1].map((n) => textPost(id(n), B, `Post ${n}.`, NOW + n))],
      [OWN, [textPost(id(9), OWN, "My post.", NOW)]],
    ]),
    following: [B],
    stories: new Map([
      [B, [story(21, B), story(22, B)]],
      [OWN, [story(29, OWN)]],
    ]),
    views: new Map([
      [id(9), 12],
      [id(29), 1],
    ]),
    time: NOW,
  });
}

/** Sends what waits, as the app does when it leaves the front, and comes back. */
async function flushed(memory: Memory) {
  await turnApp("background");
  await turnApp("active");
  return reports(memory);
}

describe("collecting what was seen", () => {
  function setup() {
    const memory = world();
    const { clock, advance } = manualClock();
    return { memory, advance, store: new SeenStore(memory.api, clock) };
  }

  it("reports together what was seen in 30 seconds, posts and stories apart and in no order of seeing", async () => {
    const { memory, advance, store } = setup();
    for (const n of [3, 1, 2]) store.saw("posts", id(n));
    store.saw("stories", id(21));
    await advance(BATCH_MS - 1);
    expect(reports(memory)).toEqual([]);
    await advance(1);
    expect(reports(memory)).toEqual([
      `POST /posts/views ${id(1)},${id(2)},${id(3)}`,
      `POST /stories/views ${id(21)}`,
    ]);
  });

  it("reports the same again only after ten minutes, and never sends a failed report twice", async () => {
    const { memory, advance, store } = setup();
    memory.queue("reportSeen", refused({ kind: "unreachable" }));
    store.saw("posts", id(1));
    await advance(BATCH_MS);
    store.saw("posts", id(1));
    await advance(AGAIN_MS - BATCH_MS - 1);
    store.saw("posts", id(1));
    await advance(BATCH_MS);
    expect(reports(memory)).toHaveLength(1);
    store.saw("posts", id(1));
    await advance(BATCH_MS);
    expect(reports(memory)).toHaveLength(2);
  });

  it("reports at once at 50 of a kind and when the app leaves the front, and nothing after the session's end", async () => {
    const { memory, store } = setup();
    for (let n = 100; n < 150; n += 1) store.saw("posts", id(n));
    expect(reports(memory)).toHaveLength(1);
    store.saw("posts", id(1));
    expect(await flushed(memory)).toEqual([expect.anything(), `POST /posts/views ${id(1)}`]);
    storesFor(memory.api).seen.saw("posts", id(2));
    endStores(memory.api);
    expect(await flushed(memory)).toHaveLength(2);
  });
});

describe("what counts as seen", () => {
  const SEEN = { shown: 100, covers: 100, ms: 1000 };

  it.each([
    ["the feed", "home-feed", FeedScreen],
    ["Explore", "explore-sample", ExploreScreen],
  ])(
    "on %s, half of a post or of the screen for a second, and no post that only shows",
    async (_, list, Screen) => {
      const memory = world();
      memory.queue("readExplore", {
        ok: true,
        value: { posts: memory.world.posts.get(B) ?? [], nextCursor: null },
      });
      await renderScreens(memory.api, { index: () => <Screen api={memory.api} /> });
      await screen.findByText("Post 3.");
      await showRows(list, 0, 2, { shown: 49, covers: 49, ms: 60_000 });
      await showRows(list, 0, 2, { shown: 100, covers: 100, ms: 999 });
      expect(await flushed(memory)).toEqual([]);
      await showRows(list, 0, 0, { shown: 50, ms: 1000 });
      await showRows(list, 1, 1, { covers: 50, ms: 1000 });
      expect(await flushed(memory)).toEqual([`POST /posts/views ${id(2)},${id(3)}`]);
    },
  );

  it("on another account's page", async () => {
    const memory = world();
    await renderScreens(memory.api, {}, "/u/aurelia");
    await screen.findByText("Post 3.");
    await showRows("account-timeline", 0, 0, SEEN);
    expect(await flushed(memory)).toEqual([`POST /posts/views ${id(3)}`]);
  });

  it("nothing behind another screen or in the background, and what still shows a second after it is back", async () => {
    const memory = world();
    await renderScreens(memory.api, {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <FeedScreen api={memory.api} />,
    });
    await screen.findByText("Post 3.");
    await turnApp("background");
    await showRows("home-feed", 0, 0, SEEN);
    await turnApp("active");
    await act(async () => router.push("/explore"));
    await showRows("home-feed", 0, 0, SEEN);
    expect(await flushed(memory)).toEqual([]);
    jest.useFakeTimers({ doNotFake: ["performance"] });
    try {
      await act(async () => router.back());
      await act(async () => jest.advanceTimersByTime(999));
      expect(await flushed(memory)).toEqual([]);
      await act(async () => jest.advanceTimersByTime(1000));
      expect(await flushed(memory)).toEqual([`POST /posts/views ${id(3)}`]);
    } finally {
      jest.useRealTimers();
    }
  });

  it("no post that left the list while the app was in the background", async () => {
    const memory = world();
    await renderScreens(memory.api, { index: () => <FeedScreen api={memory.api} /> });
    await screen.findByText("Post 3.");
    await turnApp("background");
    await showRows("home-feed", 0, 0, SEEN);
    memory.world.posts.set(B, []);
    const { refreshControl } = screen.getByTestId("home-feed").props;
    await act(async () => refreshControl.props.onRefresh());
    expect(screen.queryByText("Post 3.")).toBeNull();
    jest.useFakeTimers({ doNotFake: ["performance"] });
    try {
      await turnApp("active");
      await act(async () => jest.advanceTimersByTime(1000));
      expect(await flushed(memory)).toEqual([]);
    } finally {
      jest.useRealTimers();
    }
  });

  it("a post whose page is open, unless it is the account's own", async () => {
    for (const [post, text, sent] of [
      [id(1), "Post 1.", [`POST /posts/views ${id(1)}`]],
      [id(9), "My post.", []],
    ] as const) {
      const memory = world();
      await renderScreens(memory.api, {
        index: () => <CommentsScreen api={memory.api} post={post} />,
      });
      await screen.findByText(text);
      expect(await flushed(memory)).toEqual(sent);
    }
  });

  it("each story that showed, and not one whose photo did not load", async () => {
    const memory = world();
    const [first] = memory.world.stories.get(B) ?? [];
    if (first === undefined) throw new Error("no story");
    const failing = {
      ...first,
      id: id(23),
      content: { kind: "image" as const, image: photo("c1"), words: null },
    };
    memory.world.stories.set(B, [first, failing]);
    memory.world.images.set("c1", { kind: "failed", failure: "unreachable" });
    await renderScreens(memory.api, {
      index: () => <StoriesScreen api={memory.api} account={B} />,
    });
    await screen.findByText("Story 21.");
    await fireEvent.press(screen.getByRole("button", { name: en["stories.next"] }));
    expect(await flushed(memory)).toEqual([`POST /stories/views ${id(21)}`]);
  });
});

describe("the own numbers", () => {
  const likers = (memory: Memory, post = id(9)) =>
    renderScreens(memory.api, {
      index: () => <PeopleList api={memory.api} list="likers" post={post} />,
    });

  it("stand above who likes the post, and are read again on a refresh", async () => {
    const memory = world();
    await likers(memory);
    expect(await screen.findByText("12 views.")).toBeOnTheScreen();
    memory.world.views.set(id(9), 13);
    const { refreshControl } = screen.getByTestId("people-timeline").props;
    await act(async () => refreshControl.props.onRefresh());
    expect(await screen.findByText("13 views.")).toBeOnTheScreen();
  });

  it("say when the read failed, and show nothing for another account's post", async () => {
    const failed = world();
    failed.queue("readOwnViews", refused({ kind: "unreachable" }));
    await likers(failed);
    expect(await screen.findByText(en["views.unread"])).toBeOnTheScreen();
    await likers(world(), id(1));
    await screen.findByText(en["likers.gone"]);
    expect(screen.queryByTestId("own-views")).toBeNull();
  });

  it("stand under each own story, which is not reported, and under nobody else's", async () => {
    const memory = world();
    memory.world.stories.set(OWN, [story(29, OWN), story(30, OWN)]);
    memory.world.views.set(id(30), 5);
    await renderScreens(memory.api, {
      index: () => <StoriesScreen api={memory.api} account={OWN} />,
    });
    expect(await screen.findByText("1 view.")).toBeOnTheScreen();
    expect(screen.getByText(en["views.private"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["stories.next"] }));
    expect(await screen.findByText("5 views.")).toBeOnTheScreen();
    expect(screen.queryByText("1 view.")).toBeNull();
    expect(await flushed(memory)).toEqual([]);
    const failed = world();
    failed.queue("readOwnViews", refused({ kind: "unreachable" }));
    await renderScreens(failed.api, {
      index: () => <StoriesScreen api={failed.api} account={OWN} />,
    });
    expect(await screen.findByText(en["views.unread"])).toBeOnTheScreen();
    expect(screen.queryByText(en["views.private"])).toBeNull();
    const other = world();
    await renderScreens(other.api, {
      index: () => <StoriesScreen api={other.api} account={B} />,
    });
    await screen.findByText("Story 21.");
    expect(screen.queryByText(en["views.private"])).toBeNull();
    expect(other.requests.filter((r) => r.includes("/views?"))).toEqual([]);
  });
});

describe("the session's requests", () => {
  async function signedIn() {
    const hub = fakeHub(await loadCrypto(), SIGNED_AT);
    const controller = await startedController(
      environmentFor(
        newDevice(),
        { fetch: hub.fetch, hubRootKey: HUB_ROOT_KEY },
        { now: () => SIGNED_AT * 1000 },
      ),
    );
    await controller.create();
    const state = controller.getState();
    if (state.status !== "signed_in") throw new Error(`expected signed_in, got ${state.status}`);
    return { hub, api: state.api };
  }

  it("name what was seen in a signed body, so that no address holds an id", async () => {
    const { hub, api } = await signedIn();
    hub.queue("POST /stories/views", { status: 204, body: null });
    expect(await api.reportSeen("stories", [id(21)])).toEqual({ ok: true, value: null });
    expect(hub.requests.filter((r) => r.path.includes("views"))).toEqual([
      { method: "POST", path: "/stories/views", signed: true },
    ]);
  });

  it.each([
    ["the number", { counts: [{ id: id(9), views: 12 }] }, { ok: true, value: 12 }],
    ["no number", { counts: [] }, { ok: true, value: null }],
    ["another post's", { counts: [{ id: id(1), views: 12 }] }, refused({ kind: "unexpected" })],
    ["one below zero", { counts: [{ id: id(9), views: -1 }] }, refused({ kind: "unexpected" })],
    ["no list", {}, refused({ kind: "unexpected" })],
  ])("read %s of an own post", async (_, body, expected) => {
    const { hub, api } = await signedIn();
    hub.queue("GET /posts/views", { status: 200, body });
    expect(await api.readOwnViews("posts", id(9))).toEqual(expected);
  });

  it("pass on why the hub refused, and ask nothing for an id of another form", async () => {
    const { hub, api } = await signedIn();
    hub.queue("GET /posts/views", problem(429, "rate_limited"));
    expect(await api.readOwnViews("posts", id(9))).toEqual(refused({ kind: "rate_limited" }));
    const before = hub.requests.length;
    expect(await api.readOwnViews("posts", "abc")).toEqual({ ok: true, value: null });
    expect(hub.requests).toHaveLength(before);
  });
});
