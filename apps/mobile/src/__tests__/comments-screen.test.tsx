// A post's comments through the screens: the way in from every timeline,
// the list with its writers and pages, the sentence for comments that did
// not verify, the states of a list, and the read stopped on leaving; the
// writing of a comment, the own comments others do not see with their
// states, and their deletion; and for the post's author, hiding a comment
// and the list of hidden ones.

import { MESSAGES } from "@whitespace/i18n";
import { Stack } from "expo-router";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { AccessibilityInfo, Text } from "react-native";
import { CommentsScreen } from "../comments/CommentsScreen";
import { HiddenCommentsScreen } from "../comments/HiddenCommentsScreen";
import { FeedScreen } from "../feed/FeedScreen";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import type {
  CommentsPage,
  Outcome,
  OwnComment,
  OwnComments,
  PostComment,
} from "../session/controller";
import type { Problem } from "../session/problems";
import { inSentence, LONG_NAME, RTL_NAME } from "../testing/fixtures";
import { deferred, memoryApi, OWN, profileOf, refused, textPost } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const B = "b".repeat(32);
const C = "c".repeat(32);
const D = "d".repeat(32);
/** A post of B's, with an id of the form the hub writes. */
const P = `01${"0".repeat(63)}1`;
/** The own account's post, which has no comments. */
const OWN_POST = `01${"0".repeat(63)}2`;

function comment(id: string, writer: string, text: string): PostComment {
  return { id, writer, text, language: "en", receivedAt: 1_800_000_000 };
}

function world() {
  return {
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [B, profileOf(B, "aurelia", LONG_NAME)],
      [C, profileOf(C, "noa", RTL_NAME)],
    ]),
    posts: new Map([
      [B, [textPost(P, B, "Morning light on the harbour.", 1_800_000_300)]],
      [OWN, [textPost(OWN_POST, OWN, "My own post.", 1_800_000_100)]],
    ]),
    following: [B],
    comments: new Map([
      [
        P,
        [
          comment("k1", C, "The light is lovely."),
          comment("k2", B, `A word without end: ${"a".repeat(300)}`),
          comment("k3", D, "No profile here."),
        ],
      ],
    ]),
  };
}

type Memory = ReturnType<typeof memoryApi>;

async function renderComments(memory: Memory, post = P, author?: string) {
  await renderScreens(
    memory.api,
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <Text>home screen</Text>,
      "post-comments/[post]": () => (
        <CommentsScreen api={memory.api} post={post} {...(author !== undefined && { author })} />
      ),
      "hidden-comments/[post]": () => <HiddenCommentsScreen api={memory.api} post={post} />,
    },
    `/post-comments/${post}`,
  );
}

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
  expect(screen.getAllByTestId("byline").map((row) => within(row).getAllByText(/./)[0])).toEqual([
    screen.getByText(RTL_NAME),
    screen.getByText(LONG_NAME),
  ]);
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
  expect(memory.commentSignals.map((signal) => signal.aborted)).toEqual([false]);
  await fireEvent.press(screen.getByRole("button", { name: en["common.back"] }));
  expect(await screen.findByText("home screen")).toBeOnTheScreen();
  expect(memory.commentSignals.map((signal) => signal.aborted)).toEqual([true]);
});

async function write(text: string) {
  await fireEvent.changeText(await screen.findByLabelText(en["comments.label"]), text);
}

it("sends a comment, says so while it sends, and shows it waiting among the own comments", async () => {
  const memory = memoryApi(world());
  const answer = deferred<Outcome<"waiting">>();
  memory.queue("sendComment", answer.promise);
  await renderComments(memory);
  await write("  A fine harbour.  ");
  await fireEvent.press(screen.getByRole("button", { name: en["comments.send"] }));
  expect(screen.getByRole("button", { name: en["comments.sending"] })).toBeDisabled();
  answer.resolve({ ok: true, value: "waiting" });
  const own = await screen.findByTestId("own-comment");
  expect(own).toHaveTextContent(`${en["comments.state.waiting"]}A fine harbour.`);
  expect(screen.getByLabelText(en["comments.label"])).toHaveProp("value", "");
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["comments.sent"]);
  expect(memory.count("GET /comments/mine")).toBe(2);
});

it("keeps the text after a lost answer and sends the same signed comment again", async () => {
  const memory = memoryApi(world());
  memory.queue("sendComment", refused({ kind: "unreachable" }));
  await renderComments(memory);
  await write("Once only.");
  await fireEvent.press(screen.getByRole("button", { name: en["comments.send"] }));
  expect(await screen.findByTestId("comment-problem")).toHaveTextContent(en["problem.unreachable"]);
  expect(screen.getByLabelText(en["comments.label"])).toHaveProp("value", "Once only.");
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["problem.unreachable"]);
  await fireEvent.press(screen.getByRole("button", { name: en["comments.sendAgain"] }));
  expect(await screen.findByTestId("own-comment")).toHaveTextContent(
    `${en["comments.state.waiting"]}Once only.`,
  );
  expect(memory.sentComments).toEqual(["comment-1", "comment-1"]);
});

// The signed comment is dropped only after a refusal that holds for any
// comment with this text. A refusal of the request alone, such as the
// clock, keeps it: an earlier try may have reached the hub.
it.each<[string, Problem, string, string]>([
  [
    "too many waiting",
    { kind: "too_many_waiting" },
    en["comments.error.tooManyWaiting"],
    en["comments.sendAgain"],
  ],
  ["the rate limit", { kind: "rate_limited" }, en["problem.rateLimited"], en["comments.sendAgain"]],
  ["a clock the hub refuses", { kind: "clock" }, en["problem.clock"], en["comments.sendAgain"]],
  ["a post that is gone", { kind: "post_gone" }, en["problem.postGone"], en["comments.send"]],
  [
    "a comment it held and deleted",
    { kind: "comment_deleted" },
    en["comments.error.deleted"],
    en["comments.send"],
  ],
  [
    "a deleted account",
    { kind: "account_deleted" },
    en["problem.accountDeleted"],
    en["comments.send"],
  ],
])(
  "says in a sentence that the hub refused the comment for %s",
  async (_, problem, sentence, button) => {
    const memory = memoryApi(world());
    memory.queue("sendComment", refused(problem));
    await renderComments(memory);
    await write("Refused.");
    await fireEvent.press(screen.getByRole("button", { name: en["comments.send"] }));
    expect(await screen.findByTestId("comment-problem")).toHaveTextContent(sentence);
    expect(screen.getByRole("button", { name: button })).toBeEnabled();
  },
);

it("refuses a comment over the limit before it signs, in the composer's words", async () => {
  const memory = memoryApi(world());
  await renderComments(memory);
  await write("a".repeat(2001));
  expect(
    await screen.findByText("1 character too many. Make the comment shorter."),
  ).toBeOnTheScreen();
  expect(screen.getByRole("button", { name: en["comments.send"] })).toBeDisabled();
  expect(memory.sentComments).toEqual([]);
});

function own(
  id: string,
  state: OwnComment["state"],
  reason: OwnComment["reason"] = null,
  appeal: OwnComment["appeal"] = null,
) {
  return { id, text: `Words of ${id}.`, state, reason, appeal };
}

it("shows each own comment that others do not see with its state and reason, and no count", async () => {
  const memory = memoryApi(world());
  memory.queue("readOwnComments", {
    ok: true,
    value: {
      comments: [
        own("o1", "waiting"),
        own("o2", "rephrase", "mockery"),
        own("o3", "held", "threat"),
        own("o4", "unreviewable"),
        own("o5", "hidden"),
        own("o6", "unknown"),
      ],
      failed: true,
    },
  });
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  expect(screen.getByRole("heading", { name: en["comments.ownRule"] })).toBeOnTheScreen();
  expect(screen.getByTestId("own-comments-failed")).toHaveTextContent(en["comments.ownFailed"]);
  const texts = screen.getAllByTestId("own-comment").map((panel) =>
    within(panel)
      .getAllByText(/./)
      .map((node) => node.props["children"]),
  );
  expect(texts).toEqual([
    [en["comments.state.waiting"], "Words of o1."],
    [
      en["comments.state.rephrase"],
      en["comments.rephrase"],
      en["comments.appeal"],
      en["comments.reason.mockery"],
      "Words of o2.",
    ],
    [
      en["comments.state.held"],
      en["comments.appeal"],
      en["comments.reason.threat"],
      "Words of o3.",
    ],
    [en["comments.state.unreviewable"], en["comments.resend"], "Words of o4."],
    [en["comments.state.hidden"], "Words of o5."],
    [en["comments.state.unknown"], "Words of o6."],
  ]);
});

it("keeps a comment just sent when another is deleted before the read of the own comments returns", async () => {
  const memory = memoryApi({ ...world(), ownComments: new Map([[P, [own("o1", "waiting")]]]) });
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  const read = deferred<Outcome<OwnComments>>();
  memory.queue("readOwnComments", read.promise);
  await write("New one.");
  await fireEvent.press(screen.getByRole("button", { name: en["comments.send"] }));
  await waitFor(() =>
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["comments.sent"]),
  );
  // What the hub held when the read began: the new comment and o1.
  const held = [...(memory.world.ownComments.get(P) ?? [])];
  await fireEvent.press(screen.getByRole("button", { name: en["commentMenu.label"] }));
  await fireEvent.press(screen.getByRole("button", { name: en["commentMenu.delete"] }));
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", { name: en["commentMenu.delete"] }),
  );
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["commentMenu.deleted"]);
  read.resolve({ ok: true, value: { comments: held, failed: false } });
  expect(await screen.findByText("New one.")).toBeOnTheScreen();
  expect(screen.queryByText("Words of o1.")).toBeNull();
});

it.each([
  ["one that others do not see", "own"],
  ["a published one", "published"],
])("deletes an own comment, %s, after a question", async (_, where) => {
  const memory = memoryApi({
    ...world(),
    comments: new Map([[P, [comment("k1", C, "Not mine."), comment("k9", OWN, "Mine.")]]]),
    ownComments: new Map([
      [P, [{ id: "o1", text: "Mine.", state: "waiting", reason: null, appeal: null }]],
    ]),
  });
  await renderComments(memory);
  await screen.findByText("Not mine.");
  // The own comment above the list and the own one in it have a menu;
  // another writer's comment has none.
  const menus = screen.getAllByRole("button", { name: en["commentMenu.label"] });
  expect(menus).toHaveLength(2);
  const [above, inList] = menus;
  const menu = where === "own" ? above : inList;
  if (menu === undefined) throw new Error("no menu");
  await fireEvent.press(menu);
  await fireEvent.press(screen.getByRole("button", { name: en["commentMenu.delete"] }));
  expect(screen.getByText(en["commentMenu.confirm"])).toBeOnTheScreen();
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", { name: en["commentMenu.delete"] }),
  );
  expect(await screen.findAllByText("Mine.")).toHaveLength(1);
  expect(memory.requests).toContain(`DELETE /comments/${where === "own" ? "o1" : "k9"}`);
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["commentMenu.deleted"]);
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
  ["a reader whose link did not name the author", OWN_POST, undefined, 0],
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
  expect(screen.queryAllByTestId("toggle-closed")).toHaveLength(hides);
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
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", { name: en["comments.hide"] }),
  );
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
  const memory = memoryApi({ ...authorWorld(), hiddenComments: new Set(["k1"]) });
  await renderComments(memory, OWN_POST, OWN);
  await screen.findByText("Mine.");
  expect(screen.queryByText("Not nice.")).toBeNull();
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

it("puts the replaced comment's text into an empty field, marks the comment and shows the notice", async () => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "rephrase", "mockery")]]]),
  });
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  await fireEvent.press(screen.getByTestId("replace-comment"));
  expect(screen.getByLabelText(en["comments.label"])).toHaveProp("value", "Words of o1.");
  expect(screen.getByText(en["comments.replacing"])).toBeOnTheScreen();
  expect(screen.getByTestId("cancel-replace")).toBeOnTheScreen();
  expect(screen.getByTestId("replacing-mark")).toHaveTextContent(en["comments.replacingMark"]);
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["comments.replacingAnnounce"]);
});

it("keeps the field's text when it is not empty and the person presses the replace control", async () => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "rephrase", "mockery")]]]),
  });
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  await write("My new wording.");
  await fireEvent.press(screen.getByTestId("replace-comment"));
  expect(screen.getByLabelText(en["comments.label"])).toHaveProp("value", "My new wording.");
  expect(screen.getByText(en["comments.replacing"])).toBeOnTheScreen();
});

it("sends with replaces on the first send and on Try sending again", async () => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "rephrase", "mockery")]]]),
  });
  memory.queue("sendComment", refused({ kind: "unreachable" }));
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  await fireEvent.press(screen.getByTestId("replace-comment"));
  await fireEvent.press(screen.getByRole("button", { name: en["comments.send"] }));
  expect(await screen.findByTestId("comment-problem")).toHaveTextContent(en["problem.unreachable"]);
  await fireEvent.press(screen.getByRole("button", { name: en["comments.sendAgain"] }));
  expect(await screen.findByTestId("announcements")).toHaveTextContent(en["comments.replaced"]);
  expect(memory.sentComments).toEqual(["comment-1", "comment-1"]);
  expect(memory.sentReplaces).toEqual(["o1", "o1"]);
});

it("says that the earlier comment can no longer be replaced and reads the own comments again", async () => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "rephrase", "mockery")]]]),
  });
  memory.queue("sendComment", refused({ kind: "not_replaceable" }));
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  const readsBefore = memory.count("GET /comments/mine");
  await fireEvent.press(screen.getByTestId("replace-comment"));
  await fireEvent.press(screen.getByRole("button", { name: en["comments.send"] }));
  expect(await screen.findByTestId("comment-problem")).toHaveTextContent(
    en["comments.error.notReplaceable"],
  );
  expect(screen.queryByTestId("replacing-notice")).toBeNull();
  expect(screen.getByLabelText(en["comments.label"])).toHaveProp("value", "Words of o1.");
  expect(memory.count("GET /comments/mine")).toBeGreaterThan(readsBefore);
  // The next send is a new comment: it names no earlier one.
  await fireEvent.press(screen.getByRole("button", { name: en["comments.send"] }));
  await waitFor(() =>
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["comments.sent"]),
  );
  expect(memory.sentReplaces).toEqual(["o1", undefined]);
});

it("leaves replacing mode on cancel, drops the signed comment, and keeps the text", async () => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "rephrase", "mockery")]]]),
  });
  memory.queue("sendComment", refused({ kind: "unreachable" }));
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  await fireEvent.press(screen.getByTestId("replace-comment"));
  await fireEvent.press(screen.getByRole("button", { name: en["comments.send"] }));
  await screen.findByTestId("comment-problem");
  expect(screen.getByRole("button", { name: en["comments.sendAgain"] })).toBeEnabled();
  await fireEvent.press(screen.getByTestId("cancel-replace"));
  expect(screen.queryByTestId("replacing-notice")).toBeNull();
  expect(screen.getByLabelText(en["comments.label"])).toHaveProp("value", "Words of o1.");
  expect(screen.getByRole("button", { name: en["comments.send"] })).toBeEnabled();
  await fireEvent.press(screen.getByRole("button", { name: en["comments.send"] }));
  await waitFor(() =>
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["comments.sent"]),
  );
  expect(memory.sentReplaces).toEqual(["o1", undefined]);
});

it("does not start replacing while a send is running", async () => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "rephrase", "mockery")]]]),
  });
  const answer = deferred<Outcome<"waiting">>();
  memory.queue("sendComment", answer.promise);
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  await write("Sending now.");
  await fireEvent.press(screen.getByRole("button", { name: en["comments.send"] }));
  expect(screen.getByRole("button", { name: en["comments.sending"] })).toBeDisabled();
  expect(screen.getByTestId("replace-comment")).toBeDisabled();
  answer.resolve({ ok: true, value: "waiting" });
  await waitFor(() =>
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["comments.sent"]),
  );
});

it("ends replacing mode when the comment being replaced is deleted", async () => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "rephrase", "mockery"), own("o2", "waiting")]]]),
  });
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  await fireEvent.press(screen.getByTestId("replace-comment"));
  expect(screen.getByTestId("replacing-notice")).toBeOnTheScreen();
  const menu = screen.getAllByRole("button", { name: en["commentMenu.label"] })[0];
  if (menu === undefined) throw new Error("no menu");
  await fireEvent.press(menu);
  await fireEvent.press(screen.getByRole("button", { name: en["commentMenu.delete"] }));
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", { name: en["commentMenu.delete"] }),
  );
  expect(screen.queryByTestId("replacing-notice")).toBeNull();
});

it("shortens the control's name without cutting inside a character and collapses white space", async () => {
  const flag = "\u{1F1E9}\u{1F1EA}";
  const text = `${"a".repeat(38)}\n${flag}bbbbb`;
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([
      [
        P,
        [{ id: "o1", text, state: "rephrase" as const, reason: "mockery" as const, appeal: null }],
      ],
    ]),
  });
  await renderComments(memory);
  await screen.findByText(text);
  const button = screen.getByTestId("replace-comment");
  const name: string = button.props["accessibilityLabel"] ?? button.props["aria-label"] ?? "";
  expect(name).not.toContain("\n");
  expect(name).not.toContain("\u{1F1E9}");
  expect(name).toContain("a".repeat(38));
});

it("keeps the signed comment of a lost answer when the comment it replaces is deleted", async () => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "rephrase", "mockery"), own("o2", "waiting")]]]),
  });
  const answer = deferred<Outcome<"waiting">>();
  memory.queue("sendComment", answer.promise);
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  await fireEvent.press(screen.getByTestId("replace-comment"));
  await fireEvent.press(screen.getByRole("button", { name: en["comments.send"] }));
  expect(screen.getByRole("button", { name: en["comments.sending"] })).toBeDisabled();
  const menu = screen.getAllByRole("button", { name: en["commentMenu.label"] })[0];
  if (menu === undefined) throw new Error("no menu");
  await fireEvent.press(menu);
  await fireEvent.press(screen.getByRole("button", { name: en["commentMenu.delete"] }));
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", { name: en["commentMenu.delete"] }),
  );
  answer.resolve({ ok: false, problem: { kind: "unreachable" } });
  await waitFor(() =>
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["problem.unreachable"]),
  );
  // The hub may hold the first try: the same request goes out again.
  await fireEvent.press(screen.getByRole("button", { name: en["comments.sendAgain"] }));
  expect(await screen.findByTestId("comment-problem")).toHaveTextContent(
    en["comments.error.notReplaceable"],
  );
  expect(memory.sentComments).toEqual(["comment-1", "comment-1"]);
  expect(memory.sentReplaces).toEqual(["o1", "o1"]);
});

it("fills a field that holds only white space when the replace control is pressed", async () => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "rephrase", "mockery")]]]),
  });
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  await write("   ");
  await fireEvent.press(screen.getByTestId("replace-comment"));
  expect(screen.getByLabelText(en["comments.label"])).toHaveProp("value", "Words of o1.");
});

// Comments switch: the author's control and the closed form.

it("turns comments off and on", async () => {
  const memory = memoryApi(authorWorld());
  await renderComments(memory, OWN_POST, OWN);
  await screen.findByText("Not nice.");
  const toggle = screen.getByTestId("toggle-closed");
  expect(toggle).toHaveTextContent(en["comments.turnOff"]);

  await fireEvent.press(toggle);
  expect(await screen.findByTestId("closed-notice")).toHaveTextContent(en["comments.closed"]);
  expect(screen.getByTestId("toggle-closed")).toHaveTextContent(en["comments.turnOn"]);
  expect(screen.queryByTestId("comment-writer")).toBeNull();
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["comments.turnedOff"]);
  expect(memory.requests).toContain(`PUT /comments/by-post/${OWN_POST}/closed`);

  await fireEvent.press(screen.getByTestId("toggle-closed"));
  await waitFor(() => expect(screen.queryByTestId("closed-notice")).toBeNull());
  expect(screen.getByTestId("toggle-closed")).toHaveTextContent(en["comments.turnOff"]);
  expect(screen.getByTestId("comment-writer")).toBeOnTheScreen();
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["comments.turnedOn"]);
  expect(memory.requests).toContain(`DELETE /comments/by-post/${OWN_POST}/closed`);
});

it("says why the toggle failed and offers Try again", async () => {
  const memory = memoryApi(authorWorld());
  memory.queue("setCommentsClosed", refused({ kind: "unreachable" }));
  await renderComments(memory, OWN_POST, OWN);
  await screen.findByText("Not nice.");
  await fireEvent.press(screen.getByTestId("toggle-closed"));
  const problem = await screen.findByTestId("toggle-problem");
  expect(within(problem).getByText(en["problem.unreachable"])).toBeOnTheScreen();
  expect(screen.getByTestId("comment-writer")).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
  expect(await screen.findByTestId("closed-notice")).toHaveTextContent(en["comments.closed"]);
});

it("offers no retry of a lost switch once a page says that comments are off", async () => {
  const memory = memoryApi(authorWorld(), { pageSize: 1 });
  memory.queue("setCommentsClosed", refused({ kind: "unreachable" }));
  await renderComments(memory, OWN_POST, OWN);
  await screen.findByText("Not nice.");
  await fireEvent.press(screen.getByTestId("toggle-closed"));
  await screen.findByTestId("toggle-problem");
  // The hub had taken the request whose answer was lost.
  memory.world.closedPosts.add(OWN_POST);
  await fireEvent.press(screen.getByRole("button", { name: en["comments.loadMore"] }));
  await screen.findByTestId("closed-notice");
  expect(screen.queryByTestId("toggle-problem")).toBeNull();
});

it("shows the closed form for a reader", async () => {
  const memory = memoryApi({
    ...world(),
    closedPosts: new Set([P]),
  });
  await renderComments(memory);
  expect(await screen.findByTestId("closed-notice")).toHaveTextContent(en["comments.closed"]);
  expect(screen.queryByTestId("comment-writer")).toBeNull();
  expect(screen.getByText("The light is lovely.")).toBeOnTheScreen();
});

it("shows the closed form for the author with the toggle", async () => {
  const memory = memoryApi({
    ...authorWorld(),
    closedPosts: new Set([OWN_POST]),
  });
  await renderComments(memory, OWN_POST, OWN);
  expect(await screen.findByTestId("closed-notice")).toHaveTextContent(en["comments.closed"]);
  expect(screen.getByTestId("toggle-closed")).toHaveTextContent(en["comments.turnOn"]);
  expect(screen.queryByTestId("comment-writer")).toBeNull();
});

it("says in a waiting comment that it waits until comments are on again", async () => {
  const memory = memoryApi({
    ...world(),
    closedPosts: new Set([P]),
    ownComments: new Map([[P, [own("o1", "waiting")]]]),
  });
  await renderComments(memory);
  await screen.findByTestId("closed-notice");
  expect(
    within(screen.getByTestId("own-comment")).getByText(en["comments.closedWaiting"]),
  ).toBeOnTheScreen();
});

it("hides the rephrase control while comments are off", async () => {
  const memory = memoryApi({
    ...world(),
    closedPosts: new Set([P]),
    ownComments: new Map([[P, [own("o1", "rephrase", "mockery")]]]),
  });
  await renderComments(memory);
  await screen.findByTestId("closed-notice");
  expect(screen.queryByTestId("replace-comment")).toBeNull();
});

it("shows comments_closed on a send, keeps the text to copy, hides the field and re-reads the list", async () => {
  const memory = memoryApi(world());
  await renderComments(memory);
  await write("Late arrival.");
  // The hub closes comments between the field opening and the send.
  memory.queue("sendComment", refused({ kind: "comments_closed" }));
  memory.world.closedPosts.add(P);
  const moved = jest.spyOn(AccessibilityInfo, "sendAccessibilityEvent").mockClear();
  await fireEvent.press(screen.getByRole("button", { name: en["comments.send"] }));
  expect(await screen.findByTestId("closed-notice")).toHaveTextContent(en["comments.closed"]);
  expect(screen.queryByTestId("comment-writer")).toBeNull();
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
  memory.queue("setCommentsClosed", { ok: true, value: "gone" });
  await renderComments(memory, OWN_POST, OWN);
  await screen.findByText("Not nice.");
  await fireEvent.press(screen.getByTestId("toggle-closed"));
  expect(await screen.findByText(en["comments.hiddenPostGone"])).toBeOnTheScreen();
  expect(screen.getByTestId("announcements")).toHaveTextContent("");
  expect(screen.getByTestId("toggle-closed")).toHaveTextContent(en["comments.turnOff"]);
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
  await fireEvent.press(screen.getByTestId("toggle-closed"));
  await screen.findByTestId("closed-notice");
  expect(screen.queryByTestId("replacing-mark")).toBeNull();
  // The hub says no to a send that the screen still offered: the list
  // read afterwards finds comments on, and the field comes back.
  await fireEvent.press(screen.getByTestId("toggle-closed"));
  memory.queue("sendComment", refused({ kind: "comments_closed" }));
  await fireEvent.press(await screen.findByRole("button", { name: en["comments.send"] }));
  await waitFor(() =>
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["comments.closed"]),
  );
  expect(await screen.findByTestId("comment-writer")).toBeOnTheScreen();
  expect(screen.queryByTestId("comment-problem")).toBeNull();
});

it("clears replacing state on comments_closed", async () => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "rephrase", "mockery")]]]),
  });
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  await fireEvent.press(screen.getByTestId("replace-comment"));
  expect(screen.getByTestId("replacing-mark")).toBeOnTheScreen();
  memory.queue("sendComment", refused({ kind: "comments_closed" }));
  memory.world.closedPosts.add(P);
  await fireEvent.press(screen.getByRole("button", { name: en["comments.send"] }));
  expect(await screen.findByTestId("closed-notice")).toBeOnTheScreen();
  expect(screen.queryByTestId("replacing-mark")).toBeNull();
  // Ending the replacement must not take the unsent words with it.
  expect(screen.getByTestId("unsent-text")).toBeOnTheScreen();
});

// -- Appeal --

it.each([
  ["an open appeal", "open"],
  ["a rejected appeal", "rejected"],
  ["an appeal value the app does not know", "unknown"],
] as const)("shows no appeal control for a held comment with %s", async (_, appeal) => {
  const memory = memoryApi(world());
  memory.queue("readOwnComments", {
    ok: true,
    value: { comments: [own("o1", "held", "threat", appeal)], failed: false },
  });
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  expect(screen.queryByTestId("appeal-comment")).toBeNull();
});

it("sends one appeal when confirmed, announces it and shows the open sentence", async () => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "held", "threat")]]]),
  });
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  const appealsBefore = memory.requests.filter((r) => r.includes("appeals")).length;
  await fireEvent.press(screen.getByTestId("appeal-comment"));
  expect(screen.getByText(en["comments.appealConfirmDelete"])).toBeOnTheScreen();
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", {
      name: en["comments.appeal"],
    }),
  );
  expect(await screen.findByTestId("appeal-open")).toHaveTextContent(en["comments.appealOpen"]);
  expect(screen.queryByTestId("appeal-comment")).toBeNull();
  const appealsAfter = memory.requests.filter((r) => r.includes("appeals")).length;
  expect(appealsAfter - appealsBefore).toBe(1);
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["comments.appealOpen"]);
});

it("shows the confirmation that says rephrase is still possible for a sent-back comment", async () => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "rephrase", "mockery")]]]),
  });
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  await fireEvent.press(screen.getByTestId("appeal-comment"));
  expect(screen.getByText(en["comments.appealConfirmReplace"])).toBeOnTheScreen();
});

it("promises no rephrase in the confirmation under a post that is gone", async () => {
  const memory = memoryApi(world());
  memory.queue("readOwnComments", {
    ok: true,
    value: { comments: [own("o1", "rephrase", "mockery")], failed: false },
  });
  await renderComments(memory, `01${"f".repeat(64)}`);
  await screen.findByText("Words of o1.");
  expect(screen.queryByTestId("replace-comment")).toBeNull();
  await fireEvent.press(screen.getByTestId("appeal-comment"));
  expect(screen.getByText(en["comments.appealConfirmDelete"])).toBeOnTheScreen();
});

it("sends nothing when the appeal confirmation is cancelled", async () => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "rephrase", "mockery")]]]),
  });
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  await fireEvent.press(screen.getByTestId("appeal-comment"));
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", {
      name: en["common.cancel"],
    }),
  );
  expect(screen.queryByTestId("confirm")).toBeNull();
  expect(memory.requests.filter((r) => r.includes("appeals"))).toEqual([]);
});

it("sends no second appeal while the first is in flight", async () => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "held", "threat")]]]),
  });
  const held = deferred<Outcome<null>>();
  memory.queue("appealComment", held.promise);
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  await fireEvent.press(screen.getByTestId("appeal-comment"));
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", {
      name: en["comments.appeal"],
    }),
  );
  expect(memory.requests.filter((r) => r.includes("appeals"))).toHaveLength(1);
  const confirm = within(screen.getByTestId("confirm")).getByRole("button", {
    name: en["comments.appeal"],
  });
  expect(confirm).toBeDisabled();
  // The tryReload after success reads the own comments again.
  memory.queue("readOwnComments", {
    ok: true,
    value: { comments: [own("o1", "held", "threat", "open")], failed: false },
  });
  held.resolve({ ok: true, value: null });
  await waitFor(() => {
    expect(screen.queryByTestId("confirm")).toBeNull();
  });
  expect(memory.requests.filter((r) => r.includes("appeals"))).toHaveLength(1);
});

it.each([
  ["no longer lists the comment", { ok: true, value: { comments: [], failed: false } }, true],
  ["still lists it", null, false],
  ["fails", refused({ kind: "unreachable" }), false],
] as const)(
  "rereads the list when the comment can no longer be appealed, and the read %s",
  async (_, reread, left) => {
    const memory = memoryApi({
      ...world(),
      ownComments: new Map([[P, [own("o1", "held", "threat")]]]),
    });
    memory.queue("appealComment", refused({ kind: "appeal_gone" }));
    await renderComments(memory);
    await screen.findByText("Words of o1.");
    const reads = memory.count("GET /comments/mine");
    if (reread !== null) memory.queue("readOwnComments", reread);
    await fireEvent.press(screen.getByTestId("appeal-comment"));
    await fireEvent.press(
      within(screen.getByTestId("confirm")).getByRole("button", {
        name: en["comments.appeal"],
      }),
    );
    if (left) {
      // The control left with its comment: the sentence is announced.
      await waitFor(() => {
        expect(screen.queryByText("Words of o1.")).toBeNull();
      });
      expect(screen.getByTestId("announcements")).toHaveTextContent(en["comments.appealGone"]);
      expect(screen.queryByTestId("appeal-problem")).toBeNull();
    } else {
      expect(await screen.findByTestId("appeal-problem")).toHaveTextContent(
        en["comments.appealGone"],
      );
      expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
      expect(screen.getByText("Words of o1.")).toBeOnTheScreen();
    }
    expect(memory.count("GET /comments/mine")).toBe(reads + 1);
  },
);

it.each([
  ["no connection", { kind: "unreachable" } as Problem, en["problem.unreachable"], true],
  ["the rate limit", { kind: "rate_limited" } as Problem, en["problem.rateLimited"], true],
  [
    "the account is gone",
    { kind: "account_deleted" } as Problem,
    en["problem.accountDeleted"],
    false,
  ],
])("shows a sentence when the appeal is refused for %s", async (_, problem, sentence, hasRetry) => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "held", "threat")]]]),
  });
  memory.queue("appealComment", refused(problem));
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  await fireEvent.press(screen.getByTestId("appeal-comment"));
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", {
      name: en["comments.appeal"],
    }),
  );
  expect(await screen.findByText(sentence)).toBeOnTheScreen();
  if (hasRetry) {
    expect(screen.getByRole("button", { name: en["common.tryAgain"] })).toBeOnTheScreen();
  } else {
    expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
  }
  expect(screen.getByText("Words of o1.")).toBeOnTheScreen();
});

it("shows a rejected appeal with a link to the decisions page", async () => {
  const memory = memoryApi(world());
  memory.queue("readOwnComments", {
    ok: true,
    value: { comments: [own("o1", "held", "threat", "rejected")], failed: false },
  });
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  expect(screen.getByText(en["comments.appealRejected"])).toBeOnTheScreen();
  expect(screen.getByRole("link", { name: en["comments.appealDecisionsLink"] })).toBeOnTheScreen();
});
