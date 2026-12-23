// Likes through the screens: the like control on the feed and on another
// account's page, the author's way to who liked, and the author's list. Each
// test checks what a person sees and what the hub received.

import { MESSAGES } from "@whitespace/i18n";
import { typeScale } from "@whitespace/ui";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen, within } from "expo-router/testing-library";
import { AccessibilityInfo } from "react-native";
import { FeedScreen } from "../feed/FeedScreen";
import { PeopleList } from "../people/PeopleList";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import type { Outcome } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { inSentence, LONG_HANDLE, LONG_NAME, RTL_NAME } from "../testing/fixtures";
import {
  deferred,
  imagePost,
  memoryApi,
  OWN,
  photo,
  profileOf,
  refused,
  textPost,
  type World,
} from "../testing/memoryApi";
import { type Look, renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const de = MESSAGES.de;
const B = "b".repeat(32);
const C = "c".repeat(32);
const D = "d".repeat(32);
/** The own post, with an id of the form the hub writes, as the author's list asks. */
const O1 = `01${"0".repeat(63)}1`;

function world(): Partial<World> {
  return {
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [B, profileOf(B, LONG_HANDLE, LONG_NAME)],
      [C, profileOf(C, "noa", RTL_NAME)],
    ]),
    posts: new Map([
      [B, [textPost("b1", B, "Morning light on the harbour.", 1_800_000_300)]],
      [C, [textPost("c1", C, "Low tide again.", 1_800_000_200)]],
      [OWN, [textPost(O1, OWN, "My own post.", 1_800_000_100)]],
    ]),
    following: [B, C],
    likes: new Map([["c1", [OWN]]]),
  };
}

type Memory = ReturnType<typeof memoryApi>;

async function renderFeed(memory: Memory, look: Look = {}) {
  await renderScreens(
    memory.api,
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <FeedScreen api={memory.api} />,
    },
    "/",
    look,
  );
}

/** The like control of the post with this text. */
function controlOf(text: string) {
  const card = screen.getByText(text).parent?.parent;
  if (card === null || card === undefined) throw new Error(`no card for ${text}`);
  return within(card).getByTestId("like-control");
}

const selected = (element: ReturnType<typeof controlOf>) =>
  (element.props as { accessibilityState?: { selected?: boolean } }).accessibilityState?.selected;

const likeRequests = (memory: Memory) =>
  memory.requests.filter((request) => request.includes("/social/post-likes"));

describe("the like control", () => {
  it("shows whether the account likes each post, as a toggle a screen reader hears", async () => {
    const memory = memoryApi(world());
    await renderFeed(memory);
    await screen.findByText("Low tide again.");
    const [first, second] = screen.getAllByRole("button", { name: en["like.toggle"] });
    expect(first).toBe(controlOf("Morning light on the harbour."));
    expect(selected(controlOf("Morning light on the harbour."))).toBe(false);
    expect(selected(controlOf("Low tide again."))).toBe(true);
    expect(second).toBeDefined();
    // One read for the page's posts.
    expect(likeRequests(memory)).toEqual(["GET /social/post-likes?post_ids=b1,c1"]);
  });

  it("claims no state and takes no tap until the hub answered", async () => {
    const memory = memoryApi(world());
    const answer = deferred<Outcome<ReadonlyMap<string, boolean>>>();
    memory.queue("readLikes", answer.promise);
    await renderFeed(memory);
    await screen.findByText("Low tide again.");
    const [checking] = screen.getAllByRole("button", { name: en["like.checking"] });
    expect(checking).toBeDisabled();
    expect(screen.queryByRole("button", { name: en["like.toggle"] })).toBeNull();
    expect(selected(controlOf("Low tide again."))).toBeUndefined();
    answer.resolve({
      ok: true,
      value: new Map([
        ["b1", false],
        ["c1", true],
      ]),
    });
    expect(await screen.findAllByRole("button", { name: en["like.toggle"] })).toHaveLength(2);
  });

  it("likes at once, tells the hub, and says so", async () => {
    const memory = memoryApi(world());
    await renderFeed(memory);
    await screen.findByText("Low tide again.");
    await fireEvent.press(controlOf("Morning light on the harbour."));
    expect(selected(controlOf("Morning light on the harbour."))).toBe(true);
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["like.added"]);
    await fireEvent.press(controlOf("Low tide again."));
    expect(selected(controlOf("Low tide again."))).toBe(false);
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["like.removed"]);
    expect(likeRequests(memory).slice(1)).toEqual([
      "PUT /social/post-likes/b1",
      "DELETE /social/post-likes/c1",
    ]);
  });

  it("says it could not check, and checks again on a tap", async () => {
    const memory = memoryApi(world());
    memory.queue("readLikes", refused({ kind: "unreachable" }));
    await renderFeed(memory);
    await screen.findByText("Low tide again.");
    const [retry] = screen.getAllByRole("button", { name: en["like.unread"] });
    await fireEvent.press(retry as never);
    expect(await screen.findAllByRole("button", { name: en["like.toggle"] })).toHaveLength(2);
    expect(likeRequests(memory)).toHaveLength(2);
  });

  it("says the hub's rate limit at the post and shows the like taken back", async () => {
    const memory = memoryApi(world());
    memory.queue("setLike", refused({ kind: "rate_limited" }));
    await renderFeed(memory);
    await screen.findByText("Low tide again.");
    await fireEvent.press(controlOf("Morning light on the harbour."));
    expect(selected(controlOf("Morning light on the harbour."))).toBe(false);
    expect(screen.getByTestId("like-problem")).toHaveTextContent(en["problem.rateLimited"]);
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["problem.rateLimited"]);
    expect(likeRequests(memory).slice(1)).toEqual(["PUT /social/post-likes/b1"]);
  });

  it("says the hub answered that the person's own account was deleted, not the author's", async () => {
    const memory = memoryApi(world());
    memory.queue("setLike", refused({ kind: "account_deleted" }));
    await renderFeed(memory);
    await screen.findByText("Low tide again.");
    await fireEvent.press(controlOf("Morning light on the harbour."));
    expect(selected(controlOf("Morning light on the harbour."))).toBe(false);
    expect(screen.getByTestId("like-problem")).toHaveTextContent(
      "Whitespace answered that your account was deleted.",
    );
    expect(screen.getByTestId("announcements")).toHaveTextContent(
      "Whitespace answered that your account was deleted.",
    );
  });

  it("leads a suspended person from the refused like to the decision", async () => {
    const memory = memoryApi(world());
    memory.queue("setLike", refused({ kind: "account_suspended" }));
    await renderFeed(memory);
    await screen.findByText("Low tide again.");
    await fireEvent.press(controlOf("Morning light on the harbour."));
    const problem = within(screen.getByTestId("like-problem"));
    expect(problem.getByRole("button", { name: en["statements.link"] })).toBeOnTheScreen();
  });

  it("offers to send the like again after a lost answer, and shows no heart meanwhile", async () => {
    const memory = memoryApi(world());
    memory.queue("setLike", refused({ kind: "unreachable" }));
    await renderFeed(memory);
    await screen.findByText("Low tide again.");
    await fireEvent.press(controlOf("Morning light on the harbour."));
    const again = screen.getByRole("button", { name: en["like.unsureOn"] });
    expect(selected(again)).toBeUndefined();
    expect(screen.getByTestId("like-problem")).toHaveTextContent(en["problem.unreachable"]);
    await fireEvent.press(again);
    expect(selected(controlOf("Morning light on the harbour."))).toBe(true);
    expect(likeRequests(memory).slice(1)).toEqual([
      "PUT /social/post-likes/b1",
      "PUT /social/post-likes/b1",
    ]);
  });

  it("takes a post that is gone out of the feed and says so", async () => {
    const memory = memoryApi(world());
    await renderFeed(memory);
    await screen.findByText("Low tide again.");
    memory.world.posts.set(B, []);
    await fireEvent.press(controlOf("Morning light on the harbour."));
    expect(screen.queryByText("Morning light on the harbour.")).toBeNull();
    expect(screen.getByText("Low tide again.")).toBeOnTheScreen();
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["like.gone"]);
  });

  it("shows a like given on an account's page in the feed, without a read", async () => {
    const memory = memoryApi(world());
    await renderFeed(memory);
    await screen.findByText("Morning light on the harbour.");
    await fireEvent.press(
      screen.getByRole("link", {
        name: `${inSentence(LONG_NAME)}, @${inSentence(LONG_HANDLE)}, open their page`,
      }),
    );
    await fireEvent.press(await screen.findByRole("button", { name: en["like.toggle"] }));
    await fireEvent.press(screen.getByRole("button", { name: en["common.back"] }));
    await screen.findByText("Morning light on the harbour.");
    expect(selected(controlOf("Morning light on the harbour."))).toBe(true);
    // The feed's read, the page's PUT, and no read for a post the feed shows.
    expect(likeRequests(memory)).toEqual([
      "GET /social/post-likes?post_ids=b1,c1",
      "PUT /social/post-likes/b1",
    ]);
  });

  it("offers no control on a post that did not verify, and asks nothing about it", async () => {
    const memory = memoryApi(world());
    memory.world.posts.set(B, [
      textPost("b1", B, "Morning light on the harbour.", 1_800_000_300),
      { id: "x1", kind: "unverified" },
    ]);
    await renderFeed(memory);
    await screen.findByText(en["timeline.unverified"]);
    expect(screen.getAllByTestId("like-control")).toHaveLength(2);
    expect(likeRequests(memory)).toEqual(["GET /social/post-likes?post_ids=b1,c1"]);
  });

  it("lets go of a page's posts when the page closes, and asks again when it opens", async () => {
    const memory = memoryApi({ ...world(), following: [] });
    await renderFeed(memory);
    await screen.findByText(en["feed.emptyTitle"]);
    const open = async () => {
      await act(() => router.push(`/u/${LONG_HANDLE}?account=${B}`));
      await screen.findByRole("button", { name: en["like.toggle"] });
    };
    await open();
    await fireEvent.press(screen.getByRole("button", { name: en["common.back"] }));
    await screen.findByText(en["feed.emptyTitle"]);
    expect(storesFor(memory.api).likes.get("b1").kind).toBe("loading");
    await open();
    expect(likeRequests(memory)).toEqual([
      "GET /social/post-likes?post_ids=b1",
      "GET /social/post-likes?post_ids=b1",
    ]);
  });

  it("takes a post that is gone off the page and moves focus to the page's list, not the feed's", async () => {
    const memory = memoryApi(world());
    await renderFeed(memory);
    await screen.findByText("Low tide again.");
    await act(() => router.push(`/u/${LONG_HANDLE}?account=${B}`));
    const page = await screen.findByTestId("account-timeline");
    memory.world.posts.set(B, []);
    const moved = jest.spyOn(AccessibilityInfo, "sendAccessibilityEvent").mockClear();
    await fireEvent.press(within(page).getByRole("button", { name: en["like.toggle"] }));
    expect(within(page).queryByText("Morning light on the harbour.")).toBeNull();
    // Once: the feed under the page is not in view, so it moves no focus.
    expect(moved.mock.calls).toEqual([
      [
        expect.objectContaining({ props: expect.objectContaining({ testID: "timeline-start" }) }),
        "focus",
      ],
    ]);
    moved.mockRestore();
    // The feed under the page let the post go too.
    await fireEvent.press(screen.getByRole("button", { name: en["common.back"] }));
    await screen.findByText("Low tide again.");
    expect(screen.queryByText("Morning light on the harbour.")).toBeNull();
  });

  it("offers no like of a blocked account's posts, and empty hearts after the block", async () => {
    const memory = memoryApi({ ...world(), likes: new Map([["b1", [OWN]]]) });
    await renderFeed(memory);
    await screen.findByText("Low tide again.");
    await act(() => router.push(`/u/${LONG_HANDLE}?account=${B}`));
    const page = await screen.findByTestId("account-timeline");
    const heart = () => within(page).getByTestId("like-control");
    expect(selected(heart())).toBe(true);
    const { blockStore } = storesFor(memory.api);
    await act(async () => {
      await blockStore.change(B, true);
    });
    expect(within(page).queryByTestId("like-control")).toBeNull();
    await act(async () => {
      await blockStore.change(B, false);
    });
    expect(selected(heart())).toBe(false);
  });

  it("names the toggle in German", async () => {
    await renderFeed(memoryApi(world()), { locale: "de" });
    expect(await screen.findAllByRole("button", { name: de["like.toggle"] })).toHaveLength(2);
  });

  it("shows no number and reads no author's list on the feed or another account's page", async () => {
    const memory = memoryApi({
      ...world(),
      likes: new Map([
        ["b1", [C, D, OWN]],
        ["c1", [OWN]],
      ]),
    });
    await renderFeed(memory);
    await screen.findByText("Low tide again.");
    await fireEvent.press(controlOf("Low tide again."));
    expect(screen.queryByTestId("likers-total")).toBeNull();
    expect(screen.queryByText(/3/)).toBeNull();
    await fireEvent.press(
      screen.getByRole("link", {
        name: `${inSentence(LONG_NAME)}, @${inSentence(LONG_HANDLE)}, open their page`,
      }),
    );
    await screen.findByRole("button", { name: en["like.toggle"] });
    expect(screen.queryByText(/3/)).toBeNull();
    expect(memory.requests.filter((request) => request.endsWith("/likers"))).toEqual([]);
  });
});

describe("a post with images", () => {
  /** An own post with an image, with an id of the form the hub writes. */
  const O2 = `01${"0".repeat(63)}2`;

  function imageWorld(): Partial<World> {
    const base = world();
    return {
      ...base,
      posts: new Map([
        [
          B,
          [
            imagePost(
              "b2",
              B,
              ["From the ridge.", photo("ridge", 4 / 5, "The ridge at dawn.")],
              1_800_000_400,
            ),
          ],
        ],
        [C, [textPost("c1", C, "Low tide again.", 1_800_000_200)]],
        [OWN, [imagePost(O2, OWN, ["My own photo.", photo("own")], 1_800_000_100)]],
      ]),
    };
  }

  /** Tells a list which rows are on screen, as it does after a layout. */
  async function onScreen(testID: string, last: number) {
    const viewableItems = Array.from({ length: last + 1 }, (_, index) => ({ index }));
    await fireEvent(screen.getByTestId(testID), "viewableItemsChanged", {
      viewableItems,
      changed: [],
    });
  }

  /** The post's card: the nearest element around `text` that holds a like control. */
  function cardOf(text: string) {
    let node = screen.getByText(text).parent;
    while (node !== null && within(node).queryAllByTestId("like-control").length === 0) {
      node = node.parent;
    }
    if (node === null) throw new Error(`no card with a like control for ${text}`);
    return node;
  }

  /** The test ids of the card's header and blocks, in reading order. */
  const order = (card: ReturnType<typeof cardOf>) =>
    within(card)
      .getAllByTestId(/^(post-date|like-control|images-[^-]+-\d+)$/)
      .map((node) => (node.props as { testID: string }).testID);

  const imageRequests = (memory: Memory) =>
    memory.requests.filter((request) => request.startsWith("GET /v1/objects/"));

  it("carries the like control in its header, above its images, in the feed and on its author's page", async () => {
    const memory = memoryApi(imageWorld());
    await renderFeed(memory);
    await screen.findByText("From the ridge.");
    await onScreen("home-feed", 1);
    const feedCard = cardOf("From the ridge.");
    expect(order(feedCard)).toEqual(["post-date", "like-control", "images-b2-1"]);
    expect(within(feedCard).getByRole("button", { name: en["like.toggle"] })).toBeEnabled();
    // One read for the feed's posts, the image post among them.
    expect(likeRequests(memory)).toEqual(["GET /social/post-likes?post_ids=b2,c1"]);

    await fireEvent.press(
      screen.getByRole("link", {
        name: `${inSentence(LONG_NAME)}, @${inSentence(LONG_HANDLE)}, open their page`,
      }),
    );
    await screen.findByTestId("account-timeline");
    await onScreen("account-timeline", 0);
    const card = cardOf("From the ridge.");
    expect(order(card)).toEqual(["post-date", "like-control", "images-b2-1"]);
    await fireEvent.press(within(card).getByRole("button", { name: en["like.toggle"] }));
    expect(selected(within(card).getByTestId("like-control"))).toBe(true);
    expect(likeRequests(memory)).toEqual([
      "GET /social/post-likes?post_ids=b2,c1",
      "PUT /social/post-likes/b2",
    ]);
    // The feed's download serves the page as well.
    expect(imageRequests(memory)).toEqual(["GET /v1/objects/ridge"]);
  });

  it("offers the list of who likes an own post with images in its menu", async () => {
    const memory = memoryApi(imageWorld());
    await renderScreens(memory.api, {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <OwnProfileScreen api={memory.api} />,
      "likes/[post]": () => <PeopleList api={memory.api} list="likers" post={O2} />,
    });
    await screen.findByText("My own photo.");
    expect(screen.queryByTestId("like-control")).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: en["postMenu.label"] }));
    const menu = screen.getByTestId("post-menu");
    const entries = within(menu)
      .getAllByRole(/^(link|button)$/)
      .map((entry) => (entry.props as { accessibilityLabel?: string }).accessibilityLabel);
    expect(entries).toEqual([en["likers.open"], en["postMenu.delete"]]);
    await fireEvent.press(within(menu).getByRole("link", { name: en["likers.open"] }));
    expect(screen).toHavePathname(`/likes/${O2}`);
  });
});

describe("the author's way to who liked", () => {
  it("offers the list in each own post's menu, above the deletion, and no like control", async () => {
    const memory = memoryApi(world());
    await renderScreens(memory.api, {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <OwnProfileScreen api={memory.api} />,
      "likes/[post]": () => <PeopleList api={memory.api} list="likers" post={O1} />,
    });
    await screen.findByText("My own post.");
    expect(screen.queryByTestId("like-control")).toBeNull();
    // The card carries no control of its own for it: the menu holds the way.
    expect(screen.queryByRole("link", { name: en["likers.open"] })).toBeNull();
    expect(likeRequests(memory)).toEqual([]);
    await fireEvent.press(screen.getByRole("button", { name: en["postMenu.label"] }));
    const menu = screen.getByTestId("post-menu");
    const entries = within(menu)
      .getAllByRole(/^(link|button)$/)
      .map((entry) => (entry.props as { accessibilityLabel?: string }).accessibilityLabel);
    expect(entries).toEqual([en["likers.open"], en["postMenu.delete"]]);
    await fireEvent.press(within(menu).getByRole("link", { name: en["likers.open"] }));
    expect(screen).toHavePathname(`/likes/${O1}`);
  });

  it("hides the way to the list while a deletion is asked, runs or failed", async () => {
    const memory = memoryApi(world());
    let finish: (answer: Outcome<null>) => void = () => {};
    const api = {
      ...memory.api,
      deletePost: () =>
        new Promise<Outcome<null>>((resolve) => {
          finish = resolve;
        }),
    };
    await renderScreens(api, {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <OwnProfileScreen api={api} />,
    });
    await screen.findByText("My own post.");
    const link = () => screen.queryByRole("link", { name: en["likers.open"] });
    await fireEvent.press(screen.getByRole("button", { name: en["postMenu.label"] }));
    expect(link()).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["postMenu.delete"] }));
    expect(screen.getByText(en["postMenu.confirm"])).toBeOnTheScreen();
    expect(link()).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: en["common.cancel"] }));
    expect(link()).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["postMenu.delete"] }));
    await fireEvent.press(
      within(screen.getByTestId("confirm")).getByRole("button", { name: en["postMenu.delete"] }),
    );
    expect(link()).toBeNull();
    await act(async () => finish({ ok: false, problem: { kind: "unreachable" } }));
    // A failed deletion is still asked: its notice offers to try again.
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    expect(link()).toBeNull();
    // Closed and opened again, the menu starts over.
    await fireEvent.press(screen.getByRole("button", { name: en["postMenu.label"] }));
    await fireEvent.press(screen.getByRole("button", { name: en["postMenu.label"] }));
    expect(link()).toBeOnTheScreen();
  });

  it("names the way in German", async () => {
    const memory = memoryApi(world());
    await renderScreens(
      memory.api,
      {
        _layout: () => <Stack screenOptions={{ headerShown: false }} />,
        index: () => <OwnProfileScreen api={memory.api} />,
      },
      "/",
      { locale: "de" },
    );
    await screen.findByText("My own post.");
    await fireEvent.press(screen.getByRole("button", { name: de["postMenu.label"] }));
    expect(screen.getByRole("link", { name: "Wem dieser Beitrag gefällt" })).toBeOnTheScreen();
  });
});

describe("the author's list of who liked", () => {
  function likedWorld(likers: string[], extra: Partial<World> = {}): Partial<World> {
    return { ...world(), likes: new Map([[O1, likers]]), ...extra };
  }

  async function renderLikers(memory: Memory, look: Look = {}, post = O1) {
    await renderScreens(
      memory.api,
      {
        _layout: () => <Stack screenOptions={{ headerShown: false }} />,
        index: () => <PeopleList api={memory.api} list="likers" post={post} />,
      },
      "/",
      look,
    );
  }

  it("shows the total, that only the author sees it, and each account newest first", async () => {
    const memory = memoryApi(likedWorld([C, B, D]));
    await renderLikers(memory);
    expect(await screen.findByText("3 people like this post.")).toBeOnTheScreen();
    expect(screen.getByText(en["likers.private"])).toBeOnTheScreen();
    const rows = screen.getAllByTestId("byline");
    expect(rows).toHaveLength(3);
    [RTL_NAME, LONG_NAME, en["people.noProfile"]].forEach((name, index) => {
      const row = rows[index];
      expect(row && within(row).getByText(name)).toBeOnTheScreen();
    });
    expect(memory.requests[0]).toBe(`GET /social/post-likes/${O1}/likers`);
  });

  it("sets the total and the line on whom it is for as the profile sets its numbers", async () => {
    await renderLikers(memoryApi(likedWorld([C])));
    const total = await screen.findByText("1 person likes this post.");
    const own = screen.getByText(en["likers.private"]);
    expect(total).toHaveStyle({
      fontSize: typeScale.label.fontSize,
      fontWeight: typeScale.label.fontWeight,
    });
    expect(own).toHaveStyle({ fontSize: typeScale.caption.fontSize });
  });

  it("leads from a row to that account's page", async () => {
    await renderLikers(memoryApi(likedWorld([C])));
    await fireEvent.press(
      await screen.findByRole("link", {
        name: `${inSentence(RTL_NAME)}, @${inSentence("noa")}, open their page`,
      }),
    );
    expect(screen).toHavePathname("/u/noa");
  });

  it("pages as the followers list does", async () => {
    const memory = memoryApi(likedWorld([C, B, D]), { pageSize: 2 });
    await renderLikers(memory);
    await screen.findByText(RTL_NAME);
    expect(screen.queryByText(en["people.noProfile"])).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: en["people.loadMore"] }));
    expect(await screen.findByText(en["people.noProfile"])).toBeOnTheScreen();
    expect(memory.count(`GET /social/post-likes/${O1}/likers`)).toBe(2);
  });

  it("shows the total of the page that arrived last", async () => {
    const memory = memoryApi(likedWorld([C, B, D]));
    memory.queue(
      "readLikers",
      { ok: true, value: { total: 5, accounts: [C, B], nextCursor: "n" } },
      { ok: true, value: { total: 6, accounts: [D], nextCursor: "m" } },
    );
    await renderLikers(memory);
    expect(await screen.findByText("5 people like this post.")).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["people.loadMore"] }));
    expect(await screen.findByText("6 people like this post.")).toBeOnTheScreen();
  });

  it("drops an account blocked on its page, and reads the total again when it shows", async () => {
    const memory = memoryApi(likedWorld([C, B]));
    await renderLikers(memory);
    await fireEvent.press(await screen.findByText(RTL_NAME));
    await screen.findByTestId("account-timeline");
    const again = deferred<Awaited<ReturnType<typeof memory.api.readLikers>>>();
    memory.queue("readLikers", again.promise);
    await act(async () => {
      await storesFor(memory.api).blockStore.change(C, true);
    });
    await fireEvent.press(screen.getByRole("button", { name: en["common.back"] }));
    expect(await screen.findByText(LONG_NAME)).toBeOnTheScreen();
    expect(screen.queryByText(RTL_NAME)).toBeNull();
    // More accounts than this page holds, so the line says what the hub counts.
    again.resolve({ ok: true, value: { total: 7, accounts: [B], nextCursor: "n" } });
    expect(await screen.findByText("7 people like this post.")).toBeOnTheScreen();
  });

  it("leaves out an account deleted since its like, and once all arrived counts no more than the rows", async () => {
    const memory = memoryApi(likedWorld([C, B], { deleted: new Set([B]) }));
    await renderLikers(memory);
    expect(await screen.findByText("1 person likes this post.")).toBeOnTheScreen();
    expect(screen.getByText(RTL_NAME)).toBeOnTheScreen();
    expect(screen.queryByText(LONG_NAME)).toBeNull();
  });

  it("says once that no one likes the post yet", async () => {
    await renderLikers(memoryApi(likedWorld([])));
    expect(await screen.findByText("No one likes this post yet.")).toBeOnTheScreen();
    expect(screen.getByText(en["likers.emptyBody"])).toBeOnTheScreen();
    expect(screen.queryByTestId("likers-total")).toBeNull();
  });

  it("says no one likes the post when the hub still counts a deleted liker it no longer lists", async () => {
    const memory = memoryApi(likedWorld([B], { deleted: new Set([B]) }));
    await renderLikers(memory);
    expect(await screen.findByText("No one likes this post yet.")).toBeOnTheScreen();
    expect(screen.queryByTestId("likers-total")).toBeNull();
    expect(screen.queryByText("1 person likes this post.")).toBeNull();
  });

  it("says that a deleted post is gone, offers no retry, and takes it off the profile", async () => {
    const memory = memoryApi(likedWorld([C]));
    const { ownPosts } = storesFor(memory.api);
    await ownPosts.load();
    expect(ownPosts.getSnapshot().items.map((post) => post.id)).toEqual([O1]);
    memory.world.posts.set(OWN, []);
    await renderLikers(memory);
    expect(await screen.findByText(en["likers.gone"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
    expect(ownPosts.getSnapshot().items).toEqual([]);
  });

  it("keeps an own post on the profile that not everyone can read", async () => {
    const memory = memoryApi(likedWorld([C]));
    const { ownPosts } = storesFor(memory.api);
    const places = { organisation: null, project: "b1".repeat(16), onTimeline: true };
    memory.world.posts.set(OWN, [{ ...textPost(O1, OWN, "Dusk", 1), places }]);
    await ownPosts.load();
    memory.queue("readLikers", { ok: true, value: null });
    await renderLikers(memory);
    expect(await screen.findByText(en["likers.gone"])).toBeOnTheScreen();
    expect(ownPosts.getSnapshot().items).toHaveLength(1);
  });

  it("says the same of another account's post that is still there, and shows no number", async () => {
    const theirs = `01${"0".repeat(63)}2`;
    const memory = memoryApi(
      likedWorld([], {
        posts: new Map([[C, [textPost(theirs, C, "Their post.", 1_800_000_200)]]]),
        likes: new Map([[theirs, [B, D]]]),
      }),
    );
    await renderLikers(memory, {}, theirs);
    expect(await screen.findByText(en["likers.gone"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
    expect(screen.queryByTestId("likers-total")).toBeNull();
    expect(memory.requests).toEqual([`GET /social/post-likes/${theirs}/likers`]);
  });

  it.each([
    ["holds no post id", "abc"],
    ["holds 66 hex digits of a hash algorithm the hub does not know", `02${"a".repeat(64)}`],
  ])("says the same of an address that %s, and asks the hub nothing", async (_, post) => {
    const memory = memoryApi(likedWorld([C]));
    await renderLikers(memory, {}, post);
    expect(await screen.findByText(en["likers.gone"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
    expect(memory.requests).toEqual([]);
  });

  it("says why the list did not load and tries again", async () => {
    const memory = memoryApi(likedWorld([C]));
    memory.queue("readLikers", refused({ kind: "unreachable" }));
    await renderLikers(memory);
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
    expect(await screen.findByText(RTL_NAME)).toBeOnTheScreen();
  });

  it("speaks German", async () => {
    await renderLikers(memoryApi(likedWorld([C])), { locale: "de" });
    expect(await screen.findByText("1 Person gefällt dieser Beitrag.")).toBeOnTheScreen();
    expect(screen.getByText(de["likers.private"])).toBeOnTheScreen();
  });
});
