// The likes of stories through the screens: the heart in the viewer, what it
// asks of the hub and when, and the author's way to who likes a story.

import { MESSAGES } from "@whitespace/i18n";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { Text } from "react-native";
import { PeopleList } from "../people/PeopleList";
import type { Outcome, Story } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { StoriesScreen } from "../stories/StoriesScreen";
import { deferred, memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const B = "b".repeat(32);
const NOW = 1_800_000_000;

function story(id: string, account: string): Story {
  return {
    id,
    account,
    content: { kind: "text", text: `The words of ${id}.` },
    language: "en",
    cameBackAt: null,
    paidPartnership: false,
    mentioned: null,
    publishedAt: NOW - 600,
    expiresAt: NOW - 600 + 86400,
  };
}

function hub() {
  return memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [B, profileOf(B, "aurelia", "Aurelia")],
    ]),
    stories: new Map([
      [B, [story("s1", B), story("s2", B)]],
      [OWN, [story("mine", OWN)]],
    ]),
    storyLikes: new Map([
      ["s1", [OWN]],
      ["mine", [B]],
    ]),
    time: NOW,
  });
}

type Memory = ReturnType<typeof hub>;

async function open(memory: Memory, account: string) {
  await renderScreens(
    memory.api,
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <Text>home screen</Text>,
      "account-stories/[account]": () => <StoriesScreen api={memory.api} account={account} />,
      "story-likes/[story]": () => <PeopleList api={memory.api} list="likers" story="mine" />,
    },
    `/account-stories/${account}`,
  );
  await screen.findByTestId("story");
}

const heart = () => screen.getByTestId("like-control");
const likeRequests = (memory: Memory) =>
  memory.requests.filter((request) => request.includes("/social/story-likes"));
const press = (name: string) => fireEvent.press(screen.getByRole("button", { name }));

it("shows which stories the person likes by what came with the feed, and sends only their taps", async () => {
  const memory = hub();
  await act(async () => void storesFor(memory.api).feed.load());
  expect(likeRequests(memory)).toEqual(["GET /social/story-likes"]);
  await open(memory, B);
  expect(heart()).toBeSelected();
  await press(en["stories.next"]);
  expect(heart()).not.toBeSelected();
  await fireEvent.press(heart());
  expect(heart()).toBeSelected();
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["storyLike.added"]);
  // The viewer opened again still knows it.
  await press(en["stories.close"]);
  await act(() => router.push(`/account-stories/${B}`));
  await screen.findByTestId("story");
  await press(en["stories.next"]);
  expect(heart()).toBeSelected();
  expect(likeRequests(memory)).toEqual(["GET /social/story-likes", "PUT /social/story-likes/s2"]);
});

it("asks for the likes only on a tap where the feed was not read, and keeps no like it is unsure of", async () => {
  const memory = hub();
  await open(memory, B);
  expect(heart()).toHaveAccessibleName(en["storyLike.unread"]);
  expect(likeRequests(memory)).toEqual([]);
  await fireEvent.press(heart());
  expect(heart()).toBeSelected();
  memory.queue("setStoryLike", refused({ kind: "unreachable" }));
  await fireEvent.press(heart());
  expect(heart()).toHaveAccessibleName(en["like.unsureOff"]);
  await press(en["stories.next"]);
  expect(heart()).not.toBeSelected();
  await press(en["stories.previous"]);
  expect(heart()).toHaveAccessibleName(en["storyLike.unread"]);
});

it("keeps a like that a slower read of the likes does not hold yet", async () => {
  const memory = hub();
  const { storyLikes, feed } = storesFor(memory.api);
  await act(async () => void feed.load());
  const older = deferred<Outcome<{ ids: string[]; nextCursor: string | null }>>();
  memory.queue(
    "readLikedStories",
    { ok: true, value: { ids: [], nextCursor: "next" } },
    older.promise,
  );
  await open(memory, B);
  await press(en["stories.next"]);
  await act(async () => void feed.refresh());
  await fireEvent.press(heart());
  await act(async () => older.resolve({ ok: true, value: { ids: ["s1"], nextCursor: null } }));
  await press(en["stories.previous"]);
  expect(heart()).toBeSelected();
  await press(en["stories.next"]);
  expect(storyLikes.get("s2")).toMatchObject({ kind: "ready", on: true });
});

it("offers the author no heart but the list of who likes the story, until it ends", async () => {
  const memory = hub();
  await open(memory, OWN);
  expect(screen.queryByTestId("like-control")).toBeNull();
  await fireEvent.press(screen.getByRole("link", { name: en["storyLikers.open"] }));
  expect(screen).toHavePathname("/story-likes/mine");
  expect(await screen.findByText("Aurelia")).toBeOnTheScreen();
  expect(screen.getByTestId("likers-total")).toHaveTextContent("1 person likes this story.");
  memory.world.stories.set(OWN, []);
  await press(en["common.back"]);
  await fireEvent.press(screen.getByRole("link", { name: en["storyLikers.open"] }));
  expect(await screen.findByText(en["storyLikers.gone"])).toBeOnTheScreen();
});
