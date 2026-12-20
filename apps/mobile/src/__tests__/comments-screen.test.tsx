// A post's comments through the screens: the way in from every timeline,
// the list with its writers and pages, the sentence for comments that did
// not verify, the states of a list, and the read stopped on leaving.

import { MESSAGES } from "@whitespace/i18n";
import { Stack } from "expo-router";
import { fireEvent, screen, within } from "expo-router/testing-library";
import { Text } from "react-native";
import { CommentsScreen } from "../comments/CommentsScreen";
import { FeedScreen } from "../feed/FeedScreen";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import type { CommentsPage, Outcome, PostComment } from "../session/controller";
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
