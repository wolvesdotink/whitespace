// The home tab of a signed-in account: the following feed, as a person sees
// it, and what the hub receives.

import { MESSAGES } from "@whitespace/i18n";
import { graphemes, palettes, storyRing } from "@whitespace/ui";
import { Stack, useRouter } from "expo-router";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { AppState, Pressable, Text } from "react-native";
import { ProblemNotice } from "../components/ProblemNotice";
import { FeedScreen } from "../feed/FeedScreen";
import { storedFeedSeen } from "../feed/rules";
import type { AccountApi, Story } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { ROW_STEP } from "../state/storyRow";
import { storedOpened } from "../stories/opened";
import { StoriesScreen } from "../stories/StoriesScreen";
import {
  inSentence,
  LONG_HANDLE,
  LONG_NAME,
  LONGEST_POST,
  RTL_NAME,
  RTL_TEXT,
} from "../testing/fixtures";
import {
  deferred,
  memoryApi,
  OWN,
  profileOf,
  refused,
  textPost,
  type World,
} from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";
import { type Look, renderScreens, showRows } from "../testing/screens";

const en = MESSAGES.en;
const de = MESSAGES.de;
const B = "b".repeat(32);
const C = "c".repeat(32);
const D = "d".repeat(32);

function world(): Partial<World> {
  return {
    profiles: new Map([
      [B, profileOf(B, LONG_HANDLE, LONG_NAME)],
      [C, profileOf(C, "noa", RTL_NAME)],
      [D, profileOf(D, "empty", "")],
    ]),
    posts: new Map([
      [B, [textPost("b1", B, "Morning light on the harbour.", 1_800_000_300)]],
      [C, [textPost("c1", C, RTL_TEXT, 1_800_000_200)]],
      [D, [textPost("d1", D, "A post by an account without a name.", 1_800_000_100)]],
    ]),
    following: [B, C, D],
  };
}

async function renderFeed(api: AccountApi, look: Look = {}) {
  await renderScreens(api, { index: () => <FeedScreen api={api} /> }, "/", look);
}

it("shows the loading text at once, before the hub answers", async () => {
  const memory = memoryApi(world());
  memory.queue("readFeed", new Promise(() => {}));
  await renderFeed(memory.api);
  expect(screen.getByRole("heading", { name: en["feed.title"] })).toBeOnTheScreen();
  expect(screen.getByText(en["timeline.loading"])).toBeOnTheScreen();
});

it("shows the posts newest first with their authors, and reads each author once", async () => {
  const memory = memoryApi(world());
  await renderFeed(memory.api);
  expect(await screen.findByText("Morning light on the harbour.")).toBeOnTheScreen();
  const texts = screen
    .getAllByText(/harbour|שלום|without a name/)
    .map((node) => (node.props as { children?: unknown }).children);
  expect(texts).toEqual([
    "Morning light on the harbour.",
    RTL_TEXT,
    "A post by an account without a name.",
  ]);
  expect(screen.getByText(LONG_NAME)).toBeOnTheScreen();
  expect(screen.getByText(`@${LONG_HANDLE}`)).toBeOnTheScreen();
  expect(screen.getByText(RTL_NAME)).toBeOnTheScreen();
  // A blank name shows a stand-in, never an empty line.
  expect(screen.getByText(en["feed.unnamed"])).toBeOnTheScreen();
  expect(memory.count("GET /posts/feed")).toBe(1);
  expect(memory.count("GET /profiles/by-account/")).toBe(3);
});

it("holds the report of each post in its menu", async () => {
  await renderFeed(memoryApi(world()).api);
  await screen.findByText("Morning light on the harbour.");
  const report = { name: `Report the post by ${inSentence(LONG_NAME)}` };
  expect(screen.queryByRole("link", report)).toBeNull();
  const [menu] = screen.getAllByRole("button", { name: en["postMenu.label"] });
  if (menu === undefined) throw new Error("no menu");
  await fireEvent.press(menu);
  expect(screen.getByRole("link", report)).toBeOnTheScreen();
});

it.each(["light", "dark"] as const)(
  "draws the author in the panel's text color in %s",
  async (scheme) => {
    await renderFeed(memoryApi(world()).api, { scheme });
    expect(await screen.findByText(LONG_NAME)).toHaveStyle({ color: palettes[scheme].onPanel });
  },
);

it("leads from the author line to the author's page, with the account in the address", async () => {
  await renderFeed(memoryApi(world()).api);
  await fireEvent.press(
    await screen.findByRole("link", {
      name: `${inSentence(LONG_NAME)}, @${inSentence(LONG_HANDLE)}, open their page`,
    }),
  );
  expect(screen).toHavePathname(`/u/${LONG_HANDLE}`);
  expect(screen).toHaveSearchParams({ handle: LONG_HANDLE, account: B });
});

it("keeps an unverified post in its place with the timeline's sentence", async () => {
  const memory = memoryApi(world());
  memory.queue("readFeed", {
    ok: true,
    value: {
      posts: [
        textPost("b1", B, "Before", 1_800_000_300),
        { id: "x", kind: "unverified" },
        textPost("c1", C, "After", 1_800_000_100),
      ],
      nextCursor: null,
    },
  });
  await renderFeed(memory.api);
  await screen.findByText("Before");
  const texts = screen
    .getAllByText(/Before|After|could not be checked/)
    .map((node) => (node.props as { children?: unknown }).children);
  expect(texts).toEqual(["Before", en["timeline.unverified"], "After"]);
});

it("opens the longest post the hub takes in full", async () => {
  expect(graphemes(LONGEST_POST)).toHaveLength(5000);
  const memory = memoryApi({
    ...world(),
    posts: new Map([[B, [textPost("b1", B, LONGEST_POST, 1_800_000_300)]]]),
  });
  await renderFeed(memory.api);
  await fireEvent.press(await screen.findByRole("button", { name: en["feed.readMore"] }));
  expect(screen.getByText(LONGEST_POST)).toBeOnTheScreen();
});

it("says how to find someone when the feed is empty, and leads to Explore", async () => {
  await renderFeed(memoryApi().api);
  expect(await screen.findByText(en["feed.emptyTitle"])).toBeOnTheScreen();
  expect(screen.getByText(en["feed.emptyBody"])).toBeOnTheScreen();
  expect(screen.queryByTestId("timeline-mark")).toBeNull();
  await fireEvent.press(screen.getByRole("button", { name: en["feed.emptyAction"] }));
  expect(screen).toHavePathname("/explore");
});

describe("the mark after everything new", () => {
  /** The posts and the mark, from top to bottom. */
  const shown = () =>
    screen
      .getAllByText(/harbour|שלום|without a name|new one|seen everything/)
      .map((node) => (node.props as { children?: unknown }).children);
  const HARBOUR = "Morning light on the harbour.";
  const UNNAMED = "A post by an account without a name.";
  /** The rows `first` to `last` are on screen. */
  const seeRows = (first: number, last: number) => showRows("home-feed", first, last);
  const refresh = () => fireEvent.press(screen.getByRole("button", { name: en["feed.refresh"] }));
  const publish = (memory: ReturnType<typeof memoryApi>, id: string, at: number) =>
    memory.world.posts.set(B, [
      textPost(id, B, `A new one, ${id}`, at),
      ...(memory.world.posts.get(B) ?? []),
    ]);

  it("moves up to the newest post only once the person has reached it", async () => {
    const storage = memoryStorage();
    const memory = memoryApi(world(), { storage });
    await renderFeed(memory.api);
    await screen.findByText(HARBOUR);
    expect(shown()).toEqual([HARBOUR, RTL_TEXT, UNNAMED, en["feed.end"]]);
    // The last post was not on screen yet, so nothing is remembered.
    await seeRows(0, 1);
    await refresh();
    expect(shown()).toEqual([HARBOUR, RTL_TEXT, UNNAMED, en["feed.end"]]);
    await seeRows(1, 2);
    // It stays where the person reads until the feed is read again.
    expect(shown()).toEqual([HARBOUR, RTL_TEXT, UNNAMED, en["feed.end"]]);
    publish(memory, "b2", 1_800_000_400);
    await refresh();
    const once = ["A new one, b2", en["feed.endBefore"], HARBOUR, RTL_TEXT, UNNAMED];
    expect(shown()).toEqual(once);
    // Until the list reports again, what it reported was the list of before.
    await refresh();
    expect(shown()).toEqual(once);
    await seeRows(0, 1);
    await refresh();
    expect(shown()).toEqual([en["feed.endBefore"], ...once.filter((_, at) => at !== 1)]);
  });

  it("comes back at the same place after the app was closed", async () => {
    const storage = memoryStorage();
    storedFeedSeen(storage).of(OWN).write(1_800_000_200);
    await renderFeed(memoryApi(world(), { storage }).api);
    await screen.findByText(HARBOUR);
    expect(shown()).toEqual([HARBOUR, en["feed.endBefore"], RTL_TEXT, UNNAMED]);
  });

  it("claims nothing while older new posts are not loaded, or when the last read failed", async () => {
    const storage = memoryStorage();
    const memory = memoryApi(world(), { pageSize: 2, storage });
    await renderFeed(memory.api);
    await screen.findByText(HARBOUR);
    expect(shown()).toEqual([HARBOUR, RTL_TEXT]);
    await seeRows(0, 1);
    expect(storedFeedSeen(storage).of(OWN).read()).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: en["timeline.loadMore"] }));
    await screen.findByText(UNNAMED);
    expect(shown()).toEqual([HARBOUR, RTL_TEXT, UNNAMED, en["feed.end"]]);
    memory.queue("readFeed", refused({ kind: "server" }));
    await refresh();
    await screen.findByText(en["problem.server"]);
    expect(shown()).toEqual([HARBOUR, RTL_TEXT, UNNAMED]);
  });
});

describe("a run of posts by one account", () => {
  const AT = 1_800_000_000;
  const HOUR = 3600;
  /** The feed of `authors`, one post an hour each, newest first, named by its place. */
  const inOrder = (...authors: string[]) => ({
    ...world(),
    posts: new Map(
      [B, C].map((author) => [
        author,
        authors.flatMap((by, n) =>
          by === author ? [textPost(`p${n}`, by, `post ${n}`, AT - n * HOUR)] : [],
        ),
      ]),
    ),
  });
  const shown = () =>
    screen
      .queryAllByText(/^post \d+$|seen everything/)
      .map((node) => (node.props as { children?: unknown }).children);
  const label = (id: "feed.openRun" | "feed.closeRun", more: number) =>
    en[id].replace("{more, number}", String(more)).replace("{name}", inSentence(LONG_NAME));
  const press = (name: string) => fireEvent.press(screen.getByRole("button", { name }));
  const names = (...posts: number[]) => posts.map((n) => `post ${n}`);

  it("stands behind its newest post, and opens and closes in place", async () => {
    const memory = memoryApi(inOrder(C, B, B, B, B, C, B, B, B));
    await renderFeed(memory.api);
    await screen.findByText("post 1");
    // Three in a row stand by themselves, and the post of another account between two runs shows.
    expect(shown()).toEqual([...names(0, 1, 5, 6, 7, 8), en["feed.end"]]);
    // The hub is not asked about posts that do not show.
    expect(memory.requests).toContain("GET /social/post-likes?post_ids=p0,p1,p5,p6,p7,p8");
    expect(screen.getByRole("button", { name: label("feed.openRun", 3) })).toBeCollapsed();
    await press(label("feed.openRun", 3));
    expect(shown()).toEqual([...names(0, 1, 2, 3, 4, 5, 6, 7, 8), en["feed.end"]]);
    expect(screen.getByRole("button", { name: label("feed.closeRun", 3) })).toBeExpanded();
    await press(label("feed.closeRun", 3));
    expect(shown()).toEqual([...names(0, 1, 5, 6, 7, 8), en["feed.end"]]);
  });

  it("takes in what the next page brings of it, and a newer post, and stays closed", async () => {
    const memory = memoryApi(inOrder(B, B, B, B, B, B, C), { pageSize: 4 });
    await renderFeed(memory.api);
    await screen.findByText("post 0");
    expect(shown()).toEqual(names(0));
    expect(screen.getByRole("button", { name: label("feed.openRun", 3) })).toBeOnTheScreen();
    await press(en["timeline.loadMore"]);
    expect(await screen.findByText("post 6")).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: label("feed.openRun", 5) })).toBeOnTheScreen();
    expect(shown()).toEqual([...names(0, 6), en["feed.end"]]);
    memory.world.posts.set(B, [
      textPost("p99", B, "post 99", AT + 1),
      ...(memory.world.posts.get(B) ?? []),
    ]);
    await press(en["feed.refresh"]);
    expect(await screen.findByText("post 99")).toBeOnTheScreen();
    expect(shown()).toEqual(names(99));
  });

  it("is open if its posts stood there by themselves before the next page made them a run", async () => {
    const memory = memoryApi(inOrder(C, B, B, B, B), { pageSize: 3 });
    await renderFeed(memory.api);
    await screen.findByText("post 0");
    await press(en["timeline.loadMore"]);
    expect(await screen.findByText("post 4")).toBeOnTheScreen();
    expect(shown()).toEqual([...names(0, 1, 2, 3, 4), en["feed.end"]]);
    await press(label("feed.closeRun", 3));
    expect(shown()).toEqual([...names(0, 1), en["feed.end"]]);
  });

  it("ends at the mark, at a post nobody could verify, and after a day", async () => {
    const storage = memoryStorage();
    storedFeedSeen(storage)
      .of(OWN)
      .write(AT - 4 * HOUR);
    const memory = memoryApi(inOrder(...Array.from({ length: 8 }, () => B)), { storage });
    await renderFeed(memory.api);
    await screen.findByText("post 0");
    expect(shown()).toEqual([...names(0), en["feed.endBefore"], ...names(4)]);
    // Also while the mark is gone.
    memory.queue("readFeed", refused({ kind: "server" }));
    await press(en["feed.refresh"]);
    await screen.findByText(en["problem.server"]);
    expect(shown()).toEqual(names(0, 4));

    const at = (n: number, ago: number) => textPost(`p${n}`, B, `post ${n}`, AT - ago);
    const posts = [
      at(0, 0),
      at(1, 1),
      at(2, 2),
      { id: "x", kind: "unverified" as const },
      at(3, 3),
    ];
    memory.queue("readFeed", { ok: true, value: { posts, nextCursor: null } });
    await press(en["feed.refresh"]);
    expect(await screen.findByText(en["timeline.unverified"])).toBeOnTheScreen();
    expect(screen.getByText("post 3")).toBeOnTheScreen();

    // All of them new, and the last a second more than a day older than the first.
    const day = 24 * HOUR;
    const daily = [at(10, -2 * day), at(11, 1 - 2 * day), at(12, 2 - 2 * day), at(13, 1 - day)];
    memory.queue("readFeed", { ok: true, value: { posts: daily, nextCursor: null } });
    await press(en["feed.refresh"]);
    expect(await screen.findByText("post 13")).toBeOnTheScreen();
    expect(screen.getByText("post 11")).toBeOnTheScreen();
  });
});

it.each([
  ["Show older posts", false],
  ["Try again after a failed next page", true],
])("offers %s only once a refresh has ended", async (_, failed) => {
  const memory = memoryApi(world(), { pageSize: 2 });
  await renderFeed(memory.api);
  await screen.findByText("Morning light on the harbour.");
  const name = failed ? en["common.tryAgain"] : en["timeline.loadMore"];
  if (failed) {
    memory.queue("readFeed", refused({ kind: "server" }));
    await fireEvent.press(screen.getByRole("button", { name: en["timeline.loadMore"] }));
    await screen.findByText(en["problem.server"]);
  }
  const older = () => memory.requests.filter((r) => r === "GET /posts/feed?cursor=2").length;
  const before = older();
  const refreshed = deferred<Awaited<ReturnType<AccountApi["readFeed"]>>>();
  memory.queue("readFeed", refreshed.promise);
  await fireEvent.press(screen.getByRole("button", { name: en["feed.refresh"] }));
  expect(screen.getByRole("button", { name })).toBeDisabled();
  await fireEvent.press(screen.getByRole("button", { name }));
  expect(older()).toBe(before);
  await act(async () => refreshed.resolve(await memory.api.readFeed(null)));
  expect(screen.getByRole("button", { name: en["timeline.loadMore"] })).toBeEnabled();
  await fireEvent.press(screen.getByRole("button", { name: en["timeline.loadMore"] }));
  expect(await screen.findByText("A post by an account without a name.")).toBeOnTheScreen();
  expect(older()).toBe(before + 1);
});

it("speaks German", async () => {
  await renderFeed(memoryApi().api, { locale: "de" });
  expect(await screen.findByText(de["feed.emptyTitle"])).toBeOnTheScreen();
  expect(screen.getByRole("button", { name: de["feed.refresh"] })).toBeOnTheScreen();
  expect(screen.getByRole("heading", { name: "Folge ich" })).toBeOnTheScreen();
});

it("says why the feed did not load and tries again", async () => {
  const memory = memoryApi(world());
  memory.queue("readFeed", refused({ kind: "unreachable" }));
  await renderFeed(memory.api);
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
  expect(await screen.findByText("Morning light on the harbour.")).toBeOnTheScreen();
});

it("reads a feed that failed again when the person comes back to the app, and no other", async () => {
  const listen = jest.spyOn(AppState, "addEventListener");
  const memory = memoryApi(world());
  memory.queue("readFeed", refused({ kind: "unreachable" }));
  await renderFeed(memory.api);
  await screen.findByText(en["problem.unreachable"]);
  const back = () =>
    act(() => {
      for (const [, changed] of listen.mock.calls) changed("active");
    });
  await back();
  expect(await screen.findByText("Morning light on the harbour.")).toBeOnTheScreen();
  const reads = memory.count("GET /posts/feed");
  await back();
  expect(memory.count("GET /posts/feed")).toBe(reads);
});

it("leads a closed and a suspended account to the decision, where trying again changes nothing", async () => {
  const memory = memoryApi(world());
  memory.queue("readFeed", refused({ kind: "account_closed" }));
  const retry = { label: en["common.tryAgain"], onPress: () => {} };
  const index = () => (
    <>
      <FeedScreen api={memory.api} />
      <ProblemNotice problem={{ kind: "account_suspended" }} action={retry} />
      <ProblemNotice problem={{ kind: "account_suspended" }} />
    </>
  );
  await renderScreens(memory.api, { index, decisions: () => <Text>decisions screen</Text> });
  expect(await screen.findByText(en["problem.accountClosed"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
  const way = { name: en["statements.link"] };
  expect(screen.getAllByRole("button", way)).toHaveLength(3);
  await fireEvent.press(within(screen.getByTestId("home-feed")).getByRole("button", way));
  expect(await screen.findByText("decisions screen")).toBeOnTheScreen();
});

it("leads a blocked device to the devices page, and keeps Try again where the screen has it", async () => {
  const memory = memoryApi(world());
  memory.queue("readFeed", refused({ kind: "device_paused" }));
  const index = () => (
    <>
      <FeedScreen api={memory.api} />
      <ProblemNotice problem={{ kind: "device_paused" }} />
    </>
  );
  const page = () => <Text>devices screen</Text>;
  await renderScreens(memory.api, { index, "signed-in-devices": page });
  const feed = within(await screen.findByTestId("home-feed"));
  expect(await feed.findByRole("button", { name: en["common.tryAgain"] })).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["devices.title"] }));
  expect(await screen.findByText("devices screen")).toBeOnTheScreen();
});

it("sends a device the hub no longer accepts to sign out", async () => {
  const memory = memoryApi(world());
  memory.queue("readFeed", refused({ kind: "device_not_accepted" }));
  await renderFeed(memory.api);
  expect(await screen.findByText(en["problem.deviceNotAccepted"])).toBeOnTheScreen();
});

it("reads the first page and the story row again on the button and on pull to refresh, and nothing else", async () => {
  const memory = memoryApi(world());
  await renderFeed(memory.api);
  await screen.findByText("Morning light on the harbour.");
  memory.world.posts.set(B, [
    textPost("b2", B, "A new one", 1_800_000_400),
    ...(memory.world.posts.get(B) ?? []),
  ]);
  await fireEvent.press(screen.getByRole("button", { name: en["feed.refresh"] }));
  expect(await screen.findByText("A new one")).toBeOnTheScreen();
  const list = screen.getByTestId("home-feed");
  const control = (list.props as { refreshControl: { props: { onRefresh: () => void } } })
    .refreshControl;
  await act(async () => control.props.onRefresh());
  expect(memory.count("GET /posts/feed")).toBe(3);
  // Authors the feed already showed are read again on a first page: a name
  // may have changed. Likes are read once per post while the feed shows it,
  // so a refresh reads only those of the new post. The story row, the
  // blocked accounts and the liked stories are read with each first page.
  expect(
    memory.requests.filter(
      (r) => !r.startsWith("GET /posts/feed") && !r.startsWith("GET /profiles/by-account/"),
    ),
  ).toEqual([
    "GET /stories/following",
    "GET /social/blocks",
    "GET /social/story-likes",
    "GET /social/post-likes?post_ids=b1,c1,d1",
    "GET /stories/following",
    "GET /social/blocks",
    "GET /social/story-likes",
    "GET /social/post-likes?post_ids=b2",
    "GET /stories/following",
    "GET /social/blocks",
    "GET /social/story-likes",
  ]);
});

it("keeps the posts when a refresh fails and says why above them", async () => {
  const memory = memoryApi(world());
  await renderFeed(memory.api);
  await screen.findByText("Morning light on the harbour.");
  memory.queue("readFeed", refused({ kind: "server" }));
  await fireEvent.press(screen.getByRole("button", { name: en["feed.refresh"] }));
  expect(await screen.findByText(en["problem.server"])).toBeOnTheScreen();
  expect(screen.getByText("Morning light on the harbour.")).toBeOnTheScreen();
});

it("loads older posts on request", async () => {
  const memory = memoryApi(world(), { pageSize: 2 });
  await renderFeed(memory.api);
  await screen.findByText("Morning light on the harbour.");
  expect(screen.queryByText("A post by an account without a name.")).toBeNull();
  await fireEvent.press(screen.getByRole("button", { name: en["timeline.loadMore"] }));
  expect(await screen.findByText("A post by an account without a name.")).toBeOnTheScreen();
  expect(memory.requests).toContain("GET /posts/feed?cursor=2");
});

/** A live story of `account`, published `ago` seconds before the world's clock. */
function storyOf(account: string, ago: number): Story {
  const publishedAt = 1_800_000_000 - ago;
  return {
    id: `s-${account}`,
    account,
    content: { kind: "text", text: "A story." },
    language: "en",
    paidPartnership: false,
    mentioned: null,
    publishedAt,
    expiresAt: publishedAt + 86_400,
  };
}

/** A stand-in viewer that closes back to where it was opened. */
function Viewer() {
  const router = useRouter();
  return (
    <Pressable role="button" onPress={() => router.back()}>
      <Text>close viewer</Text>
    </Pressable>
  );
}

/** The feed, with the stand-in viewer. */
async function renderFeedWithViewer(api: AccountApi) {
  await renderScreens(api, {
    _layout: () => <Stack screenOptions={{ headerShown: false }} />,
    index: () => <FeedScreen api={api} />,
    "account-stories/[account]": Viewer,
  });
}

const previews = () =>
  within(screen.getByTestId("story-row"))
    .getAllByRole("button")
    .map((node) => (node.props as { accessibilityLabel?: string }).accessibilityLabel);

it("shows the followed accounts with a live story in the hub's order, and a preview opens their stories", async () => {
  // The hub's order: C's story is newer than B's; D has none.
  const memory = memoryApi({
    ...world(),
    stories: new Map([
      [B, [storyOf(B, 3600)]],
      [C, [storyOf(C, 60)]],
    ]),
  });
  await renderFeedWithViewer(memory.api);
  await screen.findByText("Morning light on the harbour.");
  await screen.findByTestId("story-row");
  expect(previews()).toEqual([
    `${inSentence(RTL_NAME)}, new story, open their stories`,
    `${inSentence(LONG_NAME)}, new story, open their stories`,
  ]);
  await fireEvent.press(
    screen.getByRole("button", { name: `${inSentence(RTL_NAME)}, new story, open their stories` }),
  );
  expect(screen).toHavePathname(`/account-stories/${C}`);
});

it.each([
  ["no account in the answer", { ok: true, value: [] } as const],
  ["a failed read", refused({ kind: "server" })],
])("shows no row for %s, and the feed below loads", async (_, answer) => {
  const memory = memoryApi({ ...world(), stories: new Map([[B, [storyOf(B, 60)]]]) });
  memory.queue("readStoryRow", answer);
  await renderFeed(memory.api);
  expect(await screen.findByText("Morning light on the harbour.")).toBeOnTheScreen();
  expect(memory.count("GET /stories/following")).toBe(1);
  expect(screen.queryByTestId("story-row")).toBeNull();
});

it("shows the picture of an author at the post and in the story row, and asks for it once", async () => {
  const hub = world();
  const picture = `01${"ab".repeat(32)}`;
  hub.profiles?.set(B, { ...profileOf(B, LONG_HANDLE, LONG_NAME), picture });
  const memory = memoryApi({ ...hub, stories: new Map([[B, [storyOf(B, 60)]]]) });
  await renderFeed(memory.api);
  const hidden = { includeHiddenElements: true };
  const drawn = [`story-${B}-thumbnail-image`, "page-avatar-image"];
  for (const id of drawn) await screen.findAllByTestId(id, hidden);
  expect(memory.count("GET /media/pictures/")).toBe(1);
});

it("does not read the row again when the feed comes back into view from a viewer", async () => {
  const memory = memoryApi({ ...world(), stories: new Map([[B, [storyOf(B, 60)]]]) });
  await renderFeedWithViewer(memory.api);
  await screen.findByTestId("story-row");
  expect(memory.count("GET /stories/following")).toBe(1);
  await fireEvent.press(
    screen.getByRole("button", { name: `${inSentence(LONG_NAME)}, new story, open their stories` }),
  );
  await fireEvent.press(await screen.findByRole("button", { name: "close viewer" }));
  expect(await screen.findByTestId("story-row")).toBeOnTheScreen();
  expect(memory.count("GET /stories/following")).toBe(1);
});

it.each([
  ["a storage that keeps it", memoryStorage(), "open their stories", 0],
  ["a storage that fails", memoryStorage(true), "new story, open their stories", storyRing.width],
])(
  "draws a preview as opened once the viewer showed its newest story, with %s, and reads no row for it",
  async (_, storage, after, ring) => {
    const memory = memoryApi(
      {
        ...world(),
        stories: new Map([[B, [storyOf(B, 600), { ...storyOf(B, 60), id: "s-new" }]]]),
      },
      { storage },
    );
    await renderScreens(memory.api, {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <FeedScreen api={memory.api} />,
      "account-stories/[account]": () => <StoriesScreen api={memory.api} account={B} />,
    });
    const preview = (label: string) =>
      screen.findByRole("button", { name: `${inSentence(LONG_NAME)}, ${label}` });
    // The viewer starts with the oldest story; the ring is for the newest.
    await fireEvent.press(await preview("new story, open their stories"));
    await fireEvent.press(await screen.findByRole("button", { name: en["stories.close"] }));
    await fireEvent.press(await preview("new story, open their stories"));
    await fireEvent.press(await screen.findByRole("button", { name: en["stories.next"] }));
    await fireEvent.press(screen.getByRole("button", { name: en["stories.close"] }));
    expect(await preview(after)).toBeOnTheScreen();
    expect(screen.getByTestId(`story-${B}-ring`, { includeHiddenElements: true })).toHaveStyle({
      borderWidth: ring,
    });
    expect(memory.count("GET /stories/following")).toBe(1);
  },
);

it("draws a preview as new again for a newer story, and forgets an id no answer names", async () => {
  const storage = memoryStorage();
  storedOpened(storage)
    .of(OWN)
    .write(new Set(["s-old", "s-gone"]));
  const memory = memoryApi(
    { ...world(), stories: new Map([[B, [{ ...storyOf(B, 600), id: "s-old" }]]]) },
    { storage },
  );
  await renderFeed(memory.api);
  const preview = (label: string) =>
    screen.findByRole("button", { name: `${inSentence(LONG_NAME)}, ${label}` });
  expect(await preview("open their stories")).toBeOnTheScreen();
  expect([...storedOpened(storage).of(OWN).read()]).toEqual(["s-old"]);
  memory.world.stories.set(B, [{ ...storyOf(B, 600), id: "s-old" }, storyOf(B, 60)]);
  await fireEvent.press(screen.getByRole("button", { name: en["feed.refresh"] }));
  expect(await preview("new story, open their stories")).toBeOnTheScreen();
  expect([...storedOpened(storage).of(OWN).read()]).toEqual([]);
});

it("puts unopened stories first once the row is read again, and shows no request what was opened", async () => {
  const stories = new Map([
    [B, [storyOf(B, 60)]],
    [C, [storyOf(C, 120)]],
    [D, [storyOf(D, 180)]],
  ]);
  const memory = memoryApi({ ...world(), stories });
  await renderFeed(memory.api);
  await screen.findByTestId("story-row");
  const order = () =>
    screen.getAllByTestId(/^story-[bcd]{32}$/).map((node) => String(node.props["testID"])[6]);
  expect(order()).toEqual(["b", "c", "d"]);
  const profiles = () => memory.requests.filter((one) => one.startsWith("GET /profiles/"));
  const before = profiles();
  await act(async () => storesFor(memory.api).opened.open(`s-${B}`));
  // Nothing moves under a person who comes back from the viewer.
  expect(order()).toEqual(["b", "c", "d"]);
  await fireEvent.press(screen.getByRole("button", { name: en["feed.refresh"] }));
  await waitFor(() => expect(order()).toEqual(["c", "d", "b"]));
  expect(screen.getByText(en["storyRow.rule"])).toBeOnTheScreen();
  expect(profiles().slice(before.length)).toEqual(before);
});

it("reads the names of the first accounts of the row only, and of the next on request", async () => {
  const accounts = Array.from({ length: ROW_STEP + 1 }, (_, i) => i.toString(16).padStart(32, "e"));
  const memory = memoryApi({
    following: accounts,
    stories: new Map(accounts.map((account, i) => [account, [storyOf(account, 60 + i)]])),
  });
  await renderFeed(memory.api);
  await screen.findByTestId("story-row");
  expect(previews()).toHaveLength(ROW_STEP + 1); // the previews and "More stories"
  expect(memory.count("GET /profiles/by-account/")).toBe(ROW_STEP);
  await fireEvent.press(screen.getByRole("button", { name: en["storyRow.more"] }));
  expect(await screen.findByTestId(`story-${accounts[ROW_STEP]}`)).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["storyRow.more"] })).toBeNull();
  expect(memory.count("GET /profiles/by-account/")).toBe(ROW_STEP + 1);
});
