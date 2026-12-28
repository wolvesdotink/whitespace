// A post's comments through the screens: the way in from every timeline,
// the list with its writers and pages, the sentence for comments that did
// not verify, the states of a list, and the read stopped on leaving; for
// the post's author, hiding a comment, the list of hidden ones and the
// switch; and the closed form. The account's own comments:
// own-comments.test.tsx.

import { MESSAGES } from "@whitespace/i18n";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { AccessibilityInfo, Text } from "react-native";
import { FeedScreen } from "../feed/FeedScreen";
import type { ImageRead } from "../images/read";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import type { CommentsFrom, CommentsPage, Outcome } from "../session/controller";
import { storesFor } from "../state/accountStores";
import {
  B,
  C,
  comment,
  confirm,
  HOME,
  OWN_POST,
  own,
  P,
  press,
  renderComments,
  renderOwn,
  world,
  write,
} from "../testing/comments";
import { inSentence, LONG_NAME, RTL_NAME } from "../testing/fixtures";
import { deferred, imagePost, memoryApi, OWN, photo, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";
import { systemBack } from "../testing/systemBack";

const en = MESSAGES.en;

it.each([
  ["the feed", "/", true, P, { author: B }],
  ["the account's page", "/u/aurelia", false, P, { author: B }],
  ["the own profile", "/", false, OWN_POST, { author: OWN }],
])("leads from the post on %s to its comments", async (_, url, feed, post, author) => {
  const { api } = memoryApi(world());
  await renderScreens(
    api,
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => (feed ? <FeedScreen api={api} /> : <OwnProfileScreen api={api} />),
      "post-comments/[post]": () => <Text>comments screen</Text>,
    },
    url,
  );
  await fireEvent.press(await screen.findByRole("link", { name: en["comments.open"] }));
  expect(screen).toHavePathname(`/post-comments/${post}`);
  expect(screen).toHaveSearchParams({ post, ...author });
});

it("shows each comment with its writer and its text, oldest first, and pages on request", async () => {
  const memory = memoryApi(world(), { pageSize: 2 });
  memory.world.comments.get(P)?.push(comment("k4", B, "The second writer again."));
  await renderComments(memory);
  expect(await screen.findByText("The light is lovely.")).toBeOnTheScreen();
  // The post itself stands first, with its author.
  expect(screen.getByText("Morning light on the harbour.")).toBeOnTheScreen();
  expect(
    screen
      .getAllByTestId("byline")
      .flatMap((row) => [LONG_NAME, RTL_NAME].filter((name) => within(row).queryByText(name))),
  ).toEqual([LONG_NAME, RTL_NAME, LONG_NAME]);
  expect(screen.getByText(`A word without end: ${"a".repeat(300)}`)).toBeOnTheScreen();
  expect(screen.queryByText("No profile here.")).toBeNull();
  await fireEvent.press(screen.getByRole("button", { name: en["comments.loadMore"] }));
  expect(await screen.findByText("No profile here.")).toBeOnTheScreen();
  expect(screen.getByText(en["people.noProfile"])).toBeOnTheScreen();
  expect(memory.count(`GET /comments/by-post/${P}`)).toBe(2);
  // The next page names a writer the list shows without asking for their profile again.
  expect(memory.count(`GET /profiles/by-account/${B}`)).toBe(1);
  await fireEvent.press(
    screen.getByRole("link", {
      name: `${inSentence(RTL_NAME)}, @${inSentence("noa")}, open their page`,
    }),
  );
  expect(screen).toHavePathname("/u/noa");
});

it("leaves out the post and the comments of blocked accounts, and reads no name for them", async () => {
  const memory = memoryApi({ ...world(), blocked: [B, C] });
  await renderComments(memory);
  expect(await screen.findByText("No profile here.")).toBeOnTheScreen();
  expect(screen.queryByText("The light is lovely.")).toBeNull();
  expect(screen.getByText(en["comments.postBlocked"])).toBeOnTheScreen();
  expect(screen.queryByTestId("comment-writer")).toBeNull();
  for (const id of [B, C]) expect(memory.count(`GET /profiles/by-account/${id}`)).toBe(0);
});

it("takes the post away when its author is blocked from here, and brings it back after the lift", async () => {
  const memory = memoryApi(world());
  await renderComments(memory);
  await screen.findByText("Morning light on the harbour.");
  const changeAbove = async (on: boolean) => {
    await act(() => router.push(`/hidden-comments/${P}`));
    await act(() => storesFor(memory.api).blockStore.change(B, on));
    await act(() => router.back());
  };
  await changeAbove(true);
  expect(await screen.findByText(en["comments.postBlocked"])).toBeOnTheScreen();
  expect(screen.queryByText("Morning light on the harbour.")).toBeNull();
  await changeAbove(false);
  expect(await screen.findByText("Morning light on the harbour.")).toBeOnTheScreen();
  expect(screen.getByTestId("comment-writer")).toBeOnTheScreen();
});

it("offers the like and the report on another account's post, and says so when the like finds it gone", async () => {
  await renderComments(memoryApi(world()), OWN_POST);
  await screen.findByText("My own post.");
  expect(screen.queryByTestId("like-control")).toBeNull();
  expect(screen.queryByRole("button", { name: en["postMenu.label"] })).toBeNull();
  await screen.unmount();

  const memory = memoryApi(world());
  await renderComments(memory);
  const report = { name: `Report the post by ${inSentence(LONG_NAME)}` };
  await fireEvent.press(await screen.findByRole("button", { name: en["postMenu.label"] }));
  expect(screen.getByRole("link", report)).toBeOnTheScreen();
  expect(await screen.findByText("The light is lovely.")).toBeOnTheScreen();
  const like = await screen.findByRole("button", { name: en["like.toggle"] });
  memory.world.posts.set(B, []);
  await fireEvent.press(like);
  const page = within(screen.getByTestId("comments"));
  expect(await page.findByText(en["problem.postGone"])).toBeOnTheScreen();
  expect(screen.queryByText("Morning light on the harbour.")).toBeNull();
  expect(screen.queryByText("The light is lovely.")).toBeNull();
  expect(screen.queryByRole("button", { name: en["comments.loadMore"] })).toBeNull();
});

it("says that some comments could not be checked, without a number, and pages on past them", async () => {
  const memory = memoryApi(world());
  memory.queue("readComments", {
    ok: true,
    value: { comments: [], failed: true, nextCursor: "2" },
  });
  await renderComments(memory);
  expect(await screen.findByTestId("comments-failed")).toHaveTextContent(en["comments.failed"]);
  expect(screen.queryByText(en["comments.emptyTitle"])).toBeNull();
  await fireEvent.press(screen.getByRole("button", { name: en["comments.loadMore"] }));
  expect(await screen.findByText("No profile here.")).toBeOnTheScreen();
  expect(screen.getByTestId("comments-failed")).toBeOnTheScreen();
});

it.each([
  [
    "loading while the hub has not answered",
    P,
    deferred<Outcome<CommentsPage>>().promise,
    [en["comments.loading"]],
    1,
  ],
  ["empty", OWN_POST, null, [en["comments.emptyTitle"], en["comments.emptyBody"]], 1],
  [
    "gone, for a post the hub does not publish",
    `01${"f".repeat(64)}`,
    null,
    [en["problem.postGone"]],
    1,
  ],
  ["gone, for an address that holds no post id", "abc", null, [en["problem.postGone"]], 0],
])("says when the list is %s", async (_, post, answer, texts, requests) => {
  const memory = memoryApi(world());
  if (answer !== null) memory.queue("readComments", answer);
  await renderComments(memory, post);
  for (const text of texts) expect(await screen.findByText(text)).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
  expect(memory.count("GET /comments/by-post/")).toBe(requests);
});

it("says why the comments did not load and tries again", async () => {
  const memory = memoryApi(world());
  memory.queue("readComments", refused({ kind: "unreachable" }));
  await renderComments(memory);
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
  expect(await screen.findByText("The light is lovely.")).toBeOnTheScreen();
});

it("stops its read when the person leaves", async () => {
  const memory = memoryApi(world());
  memory.queue("readComments", deferred<Outcome<CommentsPage>>().promise);
  await renderComments(memory);
  await screen.findByText(en["comments.loading"]);
  // The post and its comments.
  expect(memory.commentSignals.map((signal) => signal.aborted)).toEqual([false, false]);
  await fireEvent.press(screen.getByRole("button", { name: en["common.back"] }));
  expect(await screen.findByText(HOME)).toBeOnTheScreen();
  expect(memory.commentSignals.map((signal) => signal.aborted)).toEqual([true, true]);
});

it("keeps an unsent comment for its post on every way back, and asks nothing", async () => {
  const back = systemBack();
  const memory = memoryApi(world());
  await renderComments(memory);
  // From the screen that led here, so there is a page to swipe back to.
  await act(() => router.replace("/"));
  const open = async () => {
    await act(() => router.push(`/post-comments/${P}`));
    await screen.findByText("The light is lovely.");
  };
  await open();
  await write("A start");
  for (const leave of [() => press(en["common.back"]), back.button, back.swipe]) {
    await leave();
    expect(await screen.findByText(HOME)).toBeOnTheScreen();
    await open();
    expect(screen.getByLabelText(en["comments.label"])).toHaveProp("value", "A start");
  }
  expect(storesFor(memory.api).kept.read(`comment:${P}`)).toMatchObject({ text: "A start" });
});

it.each([
  ["taken, and lets its words go", { ok: true, value: "waiting" } as const, ""],
  ["refused, and keeps its words", refused({ kind: "comments_closed" }), "On its way"],
])("lets a comment on its way arrive after the person left: %s", async (_name, answer, text) => {
  const memory = memoryApi(world());
  await renderComments(memory);
  await screen.findByText("The light is lovely.");
  await write("On its way");
  const sent = deferred<Outcome<"waiting">>();
  memory.queue("sendComment", sent.promise);
  await press(en["comments.send"]);
  await press(en["common.back"]);
  expect(await screen.findByText(HOME)).toBeOnTheScreen();
  const words = () => storesFor(memory.api).kept.read(`comment:${P}`);
  expect(words()).toMatchObject({ text: "On its way", sent: "maybe" });
  await act(async () => sent.resolve(answer));
  expect(words()).toMatchObject({ text, sent: null });
});

it("holds the comment field until the post stands above it, under its own heading", async () => {
  const memory = memoryApi(world());
  const page = deferred<Outcome<CommentsPage>>();
  memory.queue("readComments", page.promise);
  await renderComments(memory);
  await screen.findByText(en["comments.loading"]);
  expect(screen.queryByTestId("comment-writer")).toBeNull();
  await act(async () => page.resolve(refused({ kind: "unreachable" })));
  expect(await screen.findByTestId("comment-writer")).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
  expect(await screen.findByRole("heading", { name: en["comments.post"] })).toBeOnTheScreen();
});

it("stops the download of the post's photo while another screen is on top", async () => {
  const signals: AbortSignal[] = [];
  const held = (signal: AbortSignal) => {
    signals.push(signal);
    return deferred<ImageRead>().promise;
  };
  const posts = new Map([[OWN, [imagePost(OWN_POST, OWN, [photo("held")], 1_800_000_100)]]]);
  await renderComments(
    memoryApi({ ...world(), posts, images: new Map([["held", held]]) }),
    OWN_POST,
  );
  await waitFor(() => expect(signals).toHaveLength(1));
  await act(() => router.push(`/hidden-comments/${OWN_POST}`));
  await waitFor(() => expect(signals[0]?.aborted).toBe(true));
});

it("shows an own comment once when the list already shows it published", async () => {
  const memory = memoryApi({
    ...world(),
    comments: new Map([[P, [comment("k9", OWN, "Mine.")]]]),
    ownComments: new Map([
      [P, [{ id: "k9", text: "Mine.", state: "waiting", reason: null, appeal: null }]],
    ]),
  });
  await renderComments(memory);
  expect(await screen.findAllByText("Mine.")).toHaveLength(1);
  expect(screen.queryByTestId("own-comment")).toBeNull();
});

/** The own post with a comment of C's and one of the own account's. */
function authorWorld() {
  return {
    ...world(),
    comments: new Map([[OWN_POST, [comment("k1", C, "Not nice."), comment("k9", OWN, "Mine.")]]]),
  };
}

const hideName = (name: string) => en["comments.hideName"].replace("{name}", inSentence(name));

it.each([
  ["the post's author, on another account's comment only", OWN_POST, OWN, 1],
  ["a reader who is not the author, the writer of a comment included", P, B, 0],
  ["the author, from an address that does not name them", OWN_POST, undefined, 1],
])("offers Hide, the hidden comments and the toggle to %s", async (_, post, author, hides) => {
  const memory = memoryApi({
    ...authorWorld(),
    comments: new Map([[post, [comment("k1", C, "Not nice."), comment("k9", OWN, "Mine.")]]]),
  });
  await renderComments(memory, post, author);
  await screen.findByText("Not nice.");
  expect(screen.queryAllByRole("button", { name: /^Hide/ })).toHaveLength(hides);
  if (hides > 0) expect(screen.getByRole("button", { name: hideName(RTL_NAME) })).toBeOnTheScreen();
  expect(screen.queryAllByTestId("hidden-comments-link")).toHaveLength(hides);
  expect(screen.queryAllByTestId("comments-from")).toHaveLength(hides);
  // The author pins their own comment too.
  expect(screen.queryAllByRole("button", { name: /^Pin/ })).toHaveLength(hides * 2);
});

const pinName = (key: "comments.pinName" | "comments.unpinName", name: string) => ({
  name: en[key].replace("{name}", inSentence(name)),
});
/** The texts of the comments on the screen in their order, the pinned one marked. */
const rows = () =>
  screen
    .getAllByText(/^(The pinned comment|One|Two|Three)\.$|^Pinned by/)
    .map((row) => String(row.props["children"]));

it("shows the pinned comment first and once, on every page and after another is pinned", async () => {
  const comments = [
    comment("k1", C, "One."),
    comment("k2", C, "Two."),
    comment("k3", B, "Three."),
    comment("k4", B, "The pinned comment."),
  ];
  const memory = memoryApi(
    {
      ...world(),
      comments: new Map([[OWN_POST, comments]]),
      pinnedComments: new Set(["k4"]),
    },
    { pageSize: 2 },
  );
  await renderComments(memory, OWN_POST, OWN);
  await screen.findByText("The pinned comment.");
  const first = [en["comments.pinned"], "The pinned comment.", "One.", "Two."];
  expect(rows()).toEqual(first);
  await fireEvent.press(screen.getByRole("button", { name: en["comments.loadMore"] }));
  await screen.findByText("Three.");
  expect(rows()).toEqual([...first, "Three."]);
  await fireEvent.press(screen.getByRole("button", pinName("comments.pinName", LONG_NAME)));
  await waitFor(() =>
    expect(rows()).toEqual([
      en["comments.pinned"],
      "Three.",
      "One.",
      "Two.",
      "The pinned comment.",
    ]),
  );
});

it("pins a comment in place of another and takes the pin away, and says so", async () => {
  const comments = [comment("k1", C, "One."), comment("k2", B, "Two.")];
  const memory = memoryApi({ ...world(), comments: new Map([[OWN_POST, comments]]) });
  await renderComments(memory, OWN_POST, OWN);
  await screen.findByText("One.");
  const change = async (name: ReturnType<typeof pinName>, said: string) => {
    await fireEvent.press(screen.getByRole("button", name));
    await waitFor(() => expect(screen.getByTestId("announcements")).toHaveTextContent(said));
  };
  // The mark and the button say so even when the list cannot be read again.
  memory.queue("readComments", refused({ kind: "unreachable" }));
  await change(pinName("comments.pinName", RTL_NAME), en["comments.pinnedNow"]);
  expect(rows()).toEqual([en["comments.pinned"], "One.", "Two."]);
  await change(pinName("comments.pinName", LONG_NAME), en["comments.pinnedNow"]);
  expect(rows()).toEqual([en["comments.pinned"], "Two.", "One."]);
  await change(pinName("comments.unpinName", LONG_NAME), en["comments.unpinned"]);
  expect(rows()).toEqual(["One.", "Two."]);
  expect(memory.requests.filter((request) => request.endsWith("/pinned"))).toEqual([
    "PUT /comments/k1/pinned",
    "PUT /comments/k2/pinned",
    "DELETE /comments/k2/pinned",
  ]);
  // One that left meanwhile is not called pinned.
  memory.queue("setCommentPinned", { ok: true, value: "gone" });
  await change(pinName("comments.pinName", RTL_NAME), en["comments.notFound"]);
  expect(rows()).toEqual(["Two."]);
});

it.each<[string, Outcome<"done" | "gone"> | null, boolean]>([
  ["takes it out of the list once the hub did", null, false],
  [
    "takes it out and does not call it hidden when the hub holds no such comment",
    { ok: true, value: "gone" },
    false,
  ],
  ["keeps it and says why when the hub refused", refused({ kind: "unreachable" }), true],
])("asks before it hides a comment, and %s", async (_, answer, stays) => {
  const memory = memoryApi(authorWorld());
  if (answer !== null) memory.queue("setCommentHidden", answer);
  await renderComments(memory, OWN_POST, OWN);
  await fireEvent.press(await screen.findByRole("button", { name: hideName(RTL_NAME) }));
  expect(screen.getByText(en["comments.hideConfirm"])).toBeOnTheScreen();
  await confirm(en["comments.hide"]);
  expect(memory.requests).toContain("PUT /comments/k1/hidden");
  if (stays) {
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    expect(screen.getByText("Not nice.")).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: en["common.tryAgain"] })).toBeOnTheScreen();
  } else {
    await waitFor(() => expect(screen.queryByText("Not nice.")).toBeNull());
    expect(screen.getByTestId("announcements")).toHaveTextContent(
      answer === null ? en["comments.hidden"] : en["comments.notFound"],
    );
  }
});

it("lists the hidden comments, shows one again, and says when none is hidden", async () => {
  const memory = memoryApi({ ...authorWorld(), hiddenComments: new Set(["k1"]), blocked: [C] });
  await renderComments(memory, OWN_POST, OWN);
  await screen.findByText("Mine.");
  expect(screen.queryByText("Not nice.")).toBeNull();
  // The hub ends a page early where it may show none of many.
  const early = { comments: [], failed: false, nextCursor: "0" };
  memory.queue("readHiddenComments", { ok: true, value: early });
  await fireEvent.press(screen.getByTestId("hidden-comments-link"));
  expect(screen).toHavePathname(`/hidden-comments/${OWN_POST}`);
  expect(await screen.findByText("Not nice.")).toBeOnTheScreen();
  expect(screen.queryByText("Mine.")).toBeNull();
  await fireEvent.press(
    screen.getByRole("button", {
      name: en["comments.showAgainName"].replace("{name}", inSentence(RTL_NAME)),
    }),
  );
  expect(await screen.findByText(en["comments.hiddenEmptyTitle"])).toBeOnTheScreen();
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["comments.shownAgain"]);
  expect(memory.requests).toContain("DELETE /comments/k1/hidden");
  expect(memory.world.hiddenComments.size).toBe(0);
});

const choice = (from: CommentsFrom) => screen.getByTestId(`comments-from-${from}`);

it("sets who can comment, says so, and keeps the field while somebody can", async () => {
  const memory = memoryApi(authorWorld());
  await renderComments(memory, OWN_POST, OWN);
  await screen.findByText("Not nice.");
  expect(screen.getByTestId("comments-from")).toHaveProp("aria-label", en["comments.from"]);
  expect(choice("everyone")).toBeSelected();
  const path = `/comments/by-post/${OWN_POST}/closed`;
  for (const [from, said, asked] of [
    ["nobody", "comments.nowNobody", `PUT ${path}`],
    ["followers", "comments.nowFollowers", `PUT ${path}?except=followers`],
    ["everyone", "comments.nowEveryone", `DELETE ${path}`],
  ] as const) {
    await fireEvent.press(choice(from));
    await waitFor(() => expect(choice(from)).toBeSelected());
    expect(screen.getByTestId("announcements")).toHaveTextContent(en[said]);
    expect(memory.requests.at(-1)).toBe(asked);
    const off = from === "nobody" ? 1 : 0;
    expect(screen.queryAllByTestId("closed-notice")).toHaveLength(off);
    expect(screen.queryAllByTestId("comment-writer")).toHaveLength(1 - off);
    expect(screen.queryByTestId("followers-notice")).toBeNull();
  }
});

it("says before and after a send that only followers can comment, and keeps the words", async () => {
  const memory = memoryApi({ ...authorWorld(), commentsFrom: new Map([[P, "followers"]]) });
  await renderComments(memory, P);
  expect(await screen.findByTestId("followers-notice")).toHaveTextContent(
    en["comments.followersOnly"],
  );
  await write("May I?");
  await fireEvent.press(screen.getByRole("button", { name: en["comments.send"] }));
  expect(await screen.findByTestId("comment-problem")).toHaveTextContent(
    en["comments.followersOnly"],
  );
  expect(screen.getByDisplayValue("May I?")).toBeOnTheScreen();
});

it("says why the switch failed, and offers no retry once a page says that comments are off", async () => {
  const memory = memoryApi(authorWorld(), { pageSize: 1 });
  memory.queue("setCommentsFrom", refused({ kind: "unreachable" }));
  await renderComments(memory, OWN_POST, OWN);
  await screen.findByText("Not nice.");
  await fireEvent.press(choice("nobody"));
  expect(await screen.findByTestId("toggle-problem")).toHaveTextContent(
    `${en["problem.unreachable"]}${en["common.tryAgain"]}`,
  );
  expect(screen.getByTestId("comment-writer")).toBeOnTheScreen();
  // The hub had taken the request whose answer was lost.
  memory.world.commentsFrom.set(OWN_POST, "nobody");
  await fireEvent.press(screen.getByRole("button", { name: en["comments.loadMore"] }));
  await screen.findByTestId("closed-notice");
  expect(screen.queryByTestId("toggle-problem")).toBeNull();
});

it.each([
  ["a reader", P, 0],
  ["the author, with the switch", OWN_POST, 1],
])("shows the closed form for %s", async (_, post, switches) => {
  const memory = memoryApi({
    ...authorWorld(),
    comments: new Map([[post, [comment("k1", C, "Not nice.")]]]),
    commentsFrom: new Map([[post, "nobody"]]),
    ownComments: new Map([[post, [own("o1", "waiting"), own("o2", "rephrase", "mockery")]]]),
  });
  await renderComments(memory, post);
  expect(await screen.findByTestId("closed-notice")).toHaveTextContent(en["comments.closed"]);
  expect(screen.queryByTestId("comment-writer")).toBeNull();
  expect(screen.getByText("Not nice.")).toBeOnTheScreen();
  expect(screen.queryAllByTestId("comments-from")).toHaveLength(switches);
  // A waiting comment says what it waits for, and nothing can be replaced.
  expect(screen.getByText(en["comments.closedWaiting"])).toBeOnTheScreen();
  expect(screen.queryByTestId("replace-comment")).toBeNull();
});

it.each([
  ["a new comment", false],
  ["a replacement, which ends", true],
])("closes the form when the hub refuses %s, and keeps the text to copy", async (_, replacing) => {
  const memory = await renderOwn(own("o1", "rephrase", "mockery"));
  await write("Late arrival.");
  if (replacing) await fireEvent.press(screen.getByTestId("replace-comment"));
  // The hub closes comments between the field opening and the send.
  memory.queue("sendComment", refused({ kind: "comments_closed" }));
  memory.world.commentsFrom.set(P, "nobody");
  const moved = jest.spyOn(AccessibilityInfo, "sendAccessibilityEvent").mockClear();
  await fireEvent.press(screen.getByRole("button", { name: en["comments.send"] }));
  expect(await screen.findByTestId("closed-notice")).toHaveTextContent(en["comments.closed"]);
  expect(screen.queryByTestId("comment-writer")).toBeNull();
  expect(screen.queryByTestId("replacing-mark")).toBeNull();
  // Focus goes to the start of the list: the field it was in is gone.
  expect(moved).toHaveBeenCalledWith(
    expect.objectContaining({ props: expect.objectContaining({ testID: "timeline-start" }) }),
    "focus",
  );
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["comments.closed"]);
  // The unsent text stays on screen for the person to copy.
  expect(screen.getByText("Late arrival.")).toBeOnTheScreen();
  expect(screen.getByText(en["comments.unsent"])).toBeOnTheScreen();
  // No Send and no retry is offered.
  expect(screen.queryByRole("button", { name: en["comments.send"] })).toBeNull();
  expect(screen.queryByRole("button", { name: en["comments.sendAgain"] })).toBeNull();
});

it("leaves the toggle unchanged and announces nothing when the hub answers 404", async () => {
  const memory = memoryApi(authorWorld());
  memory.queue("setCommentsFrom", { ok: true, value: "gone" });
  await renderComments(memory, OWN_POST, OWN);
  await screen.findByText("Not nice.");
  await fireEvent.press(choice("nobody"));
  expect(await screen.findByText(en["comments.hiddenPostGone"])).toBeOnTheScreen();
  expect(screen.getByTestId("announcements")).toHaveTextContent("");
  expect(choice("everyone")).toBeSelected();
  expect(screen.queryByTestId("closed-notice")).toBeNull();
  expect(screen.getByTestId("comment-writer")).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
});

it("ends replacing when the author turns comments off, and says nothing of the switch once they are on again", async () => {
  const memory = memoryApi({
    ...authorWorld(),
    ownComments: new Map([[OWN_POST, [own("o1", "rephrase", "mockery")]]]),
  });
  await renderComments(memory, OWN_POST, OWN);
  await fireEvent.press(await screen.findByTestId("replace-comment"));
  await fireEvent.press(choice("nobody"));
  await screen.findByTestId("closed-notice");
  expect(screen.queryByTestId("replacing-mark")).toBeNull();
  // The hub says no to a send that the screen still offered: the list
  // read afterwards finds comments on, and the field comes back.
  await fireEvent.press(choice("everyone"));
  memory.queue("sendComment", refused({ kind: "comments_closed" }));
  await fireEvent.press(await screen.findByRole("button", { name: en["comments.send"] }));
  await waitFor(() =>
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["comments.closed"]),
  );
  expect(await screen.findByTestId("comment-writer")).toBeOnTheScreen();
  expect(screen.queryByTestId("comment-problem")).toBeNull();
});
