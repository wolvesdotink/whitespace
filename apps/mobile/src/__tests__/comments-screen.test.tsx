// A post's comments through the screens: the way in from every timeline,
// the list with its writers and pages, the sentence for comments that did
// not verify, the states of a list, and the read stopped on leaving; the
// writing of a comment, the own comments others do not see with their
// states, and their deletion.

import { MESSAGES } from "@whitespace/i18n";
import { Stack } from "expo-router";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { Text } from "react-native";
import { CommentsScreen } from "../comments/CommentsScreen";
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

async function renderComments(memory: Memory, post = P) {
  await renderScreens(
    memory.api,
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <Text>home screen</Text>,
      "post-comments/[post]": () => <CommentsScreen api={memory.api} post={post} />,
    },
    `/post-comments/${post}`,
  );
}

it.each([
  ["the feed", "/", true, P],
  ["the account's page", "/u/aurelia", false, P],
  ["the own profile", "/", false, OWN_POST],
])("leads from the post on %s to its comments", async (_, url, feed, post) => {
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
});

it("shows each comment with its writer and its text, oldest first, and pages on request", async () => {
  const memory = memoryApi(world(), { pageSize: 2 });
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

function own(id: string, state: OwnComment["state"], reason: OwnComment["reason"] = null) {
  return { id, text: `Words of ${id}.`, state, reason };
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
    [en["comments.state.rephrase"], en["comments.reason.mockery"], "Words of o2."],
    [en["comments.state.held"], en["comments.reason.threat"], "Words of o3."],
    [en["comments.state.unreviewable"], "Words of o4."],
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
    ownComments: new Map([[P, [{ id: "o1", text: "Mine.", state: "waiting", reason: null }]]]),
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
    ownComments: new Map([[P, [{ id: "k9", text: "Mine.", state: "waiting", reason: null }]]]),
  });
  await renderComments(memory);
  expect(await screen.findAllByText("Mine.")).toHaveLength(1);
  expect(screen.queryByTestId("own-comment")).toBeNull();
});
