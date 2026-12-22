// An account's stories through the screens: the way in from a page, the
// viewer with its steps and its end, a story that stops on a set clock,
// the viewer moving on by itself, and the states of the read.

import { MESSAGES } from "@whitespace/i18n";
import { Stack } from "expo-router";
import { act, fireEvent, screen, within } from "expo-router/testing-library";
import { AccessibilityInfo, AppState, Text } from "react-native";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import type { AccountStories, Outcome, Story } from "../session/controller";
import { readingTimeMs } from "../stories/advance";
import { StoriesScreen } from "../stories/StoriesScreen";
import { inSentence } from "../testing/fixtures";
import { deferred, memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const B = "b".repeat(32);
const NOW = 1_800_000_000;
/** A text story the hub published `ago` seconds before `NOW`. */
function story(id: string, text: string, ago: number): Story {
  const publishedAt = NOW - ago;
  return {
    id,
    account: B,
    content: { kind: "text", text },
    language: "en",
    publishedAt,
    expiresAt: publishedAt + 86400,
  };
}
const FIRST = story("s1", "Fog over the bay.", 3 * 3600);
const SECOND = story("s2", "The fog lifted.", 600);
/** The text of a text story, for assertions that look for it on screen. */
function textOf(s: Story): string {
  if (s.content.kind !== "text") throw new Error("not a text story");
  return s.content.text;
}

function world(stories: Story[] = [FIRST, SECOND]) {
  return {
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [B, profileOf(B, "aurelia", "Aurelia")],
    ]),
    stories: new Map([
      [B, stories],
      [OWN, [{ ...FIRST, account: OWN }]],
    ]),
    time: NOW,
  };
}

type Memory = ReturnType<typeof memoryApi>;

/** Opens the viewer by its address; closing it then goes to the home screen. */
async function renderStories(memory: Memory, account = B) {
  await renderScreens(
    memory.api,
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <Text>home screen</Text>,
      "account-stories/[account]": () => <StoriesScreen api={memory.api} account={account} />,
    },
    `/account-stories/${account}`,
  );
}

it.each([
  ["the account's page", "/u/aurelia", B],
  ["the own profile", "/", OWN],
])("leads from %s to the account's stories", async (_, url, account) => {
  const memory = memoryApi(world());
  const own = profileOf(OWN, "quill", "Quill");
  memory.queue("readProfile", {
    ok: true,
    value: { ...own, updated_at: own.created_at, held_handles: [] },
  });
  const { api } = memory;
  await renderScreens(
    api,
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <OwnProfileScreen api={api} />,
      "account-stories/[account]": () => <Text>stories screen</Text>,
    },
    url,
  );
  await fireEvent.press(await screen.findByRole("link", { name: en["stories.open"] }));
  expect(screen).toHavePathname(`/account-stories/${account}`);
});

it.each([
  ["no live story", { ok: true, value: { stories: [], failed: false } }],
  ["only stories that failed", { ok: true, value: { stories: [], failed: true } }],
  ["a read that failed", refused({ kind: "unreachable" })],
  [
    "only a story that stopped by the clock",
    { ok: true, value: { stories: [story("old", "Old.", 86100)], failed: false } },
  ],
] as const)("shows no way in for an account with %s", async (_, answer) => {
  const memory = memoryApi(world());
  memory.queue("readStories", answer as Outcome<AccountStories>);
  await renderScreens(memory.api, {}, "/u/aurelia");
  expect(await screen.findByText("Aurelia")).toBeOnTheScreen();
  await act(async () => {});
  expect(memory.count(`GET /stories/by-account/${B}`)).toBe(1);
  expect(screen.queryByRole("link", { name: en["stories.open"] })).toBeNull();
});

it("shows the stories oldest first, steps both ways by button and by tap, sends nothing more, and closes after the last", async () => {
  const memory = memoryApi(world());
  await renderStories(memory);
  expect(await screen.findByText(textOf(FIRST))).toBeOnTheScreen();
  expect(screen.getByRole("heading", { name: "Aurelia" })).toBeOnTheScreen();
  expect(screen.getByText("Published 3 hours ago")).toBeOnTheScreen();
  expect(screen.getByRole("button", { name: en["stories.previous"] })).toBeDisabled();
  // Another account's stories cannot be deleted here.
  expect(screen.queryByRole("button", { name: en["stories.delete"] })).toBeNull();
  await fireEvent.press(screen.getByRole("button", { name: en["stories.next"] }));
  expect(screen.getByText(textOf(SECOND))).toBeOnTheScreen();
  expect(screen.getByText("Published 10 minutes ago")).toBeOnTheScreen();
  expect(screen.getByTestId("announcements")).toHaveTextContent("Story published 10 minutes ago.");
  // A tap on the start half goes back, on the end half on.
  const frame = screen.getByTestId("story");
  await fireEvent(frame, "layout", { nativeEvent: { layout: { width: 300, height: 533 } } });
  await fireEvent.press(screen.getByText(textOf(SECOND)), { nativeEvent: { locationX: 10 } });
  expect(screen.getByText(textOf(FIRST))).toBeOnTheScreen();
  await fireEvent.press(screen.getByText(textOf(FIRST)), { nativeEvent: { locationX: 290 } });
  expect(screen.getByText(textOf(SECOND))).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["stories.previous"] }));
  await fireEvent.press(screen.getByRole("button", { name: en["stories.next"] }));
  await fireEvent.press(screen.getByRole("button", { name: en["stories.next"] }));
  expect(await screen.findByText("home screen")).toBeOnTheScreen();
  expect(memory.requests).toEqual([
    `GET /profiles/by-account/${B}`,
    `GET /stories/by-account/${B}`,
  ]);
});

it.each([
  ["a few words", "Fog.", 5_000],
  ["83 characters", "a".repeat(83), 5_000],
  ["100 characters", "a".repeat(100), 6_000],
  ["100 characters of two code points each", "👍🏽".repeat(100), 6_000],
  ["1000 characters", "a".repeat(1000), 60_000],
  ["5000 characters", "a".repeat(5000), 60_000],
])("gives a story of %s its reading time", (_, text, ms) => {
  expect(readingTimeMs(text)).toBe(ms);
});

it("moves on by itself, keeps the time left across a pause, goes back after the last, and sends nothing for it", async () => {
  jest.useFakeTimers({ doNotFake: ["Date"] });
  try {
    const memory = memoryApi(world());
    await renderStories(memory);
    expect(await screen.findByText(textOf(FIRST))).toBeOnTheScreen();
    await act(async () => {
      jest.advanceTimersByTime(readingTimeMs(textOf(FIRST)) - 1);
    });
    await fireEvent.press(screen.getByRole("button", { name: en["stories.pause"] }));
    await act(async () => {
      jest.advanceTimersByTime(3_600_000);
    });
    expect(screen.getByText(textOf(FIRST))).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["stories.play"] }));
    await act(async () => {
      jest.advanceTimersByTime(1);
    });
    expect(screen.getByText(textOf(SECOND))).toBeOnTheScreen();
    await act(async () => {
      jest.advanceTimersByTime(readingTimeMs(textOf(SECOND)));
    });
    expect(screen.getByText("home screen")).toBeOnTheScreen();
    expect(memory.requests).toEqual([
      `GET /profiles/by-account/${B}`,
      `GET /stories/by-account/${B}`,
    ]);
  } finally {
    jest.useRealTimers();
  }
});

it("starts paused with reduced motion, moves on when the story on screen stops by the clock, and says the last one ended", async () => {
  jest.useFakeTimers({ doNotFake: ["Date", "performance"] });
  jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValueOnce(true);
  // The listeners this test's screen sets, not those of earlier tests.
  const changes = jest.spyOn(AppState, "addEventListener");
  const earlier = changes.mock.calls.length;
  try {
    const memory = memoryApi(world());
    await renderStories(memory);
    expect(await screen.findByText(textOf(FIRST))).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: en["stories.play"] })).toBeOnTheScreen();
    // One second before the first stops, it still shows.
    const firstStops = FIRST.expiresAt - 300 - NOW;
    memory.world.time = NOW + firstStops - 1;
    await act(async () => {
      jest.advanceTimersByTime((firstStops - 1) * 1000);
    });
    expect(screen.getByText(textOf(FIRST))).toBeOnTheScreen();
    // A device that slept past the end: the clock is past it and no timer
    // ran. The app coming back to the front checks.
    memory.world.time = NOW + firstStops;
    await act(async () => {
      for (const [event, listener] of changes.mock.calls.slice(earlier)) {
        if (event === "change") listener("active");
      }
    });
    expect(screen.queryByText(textOf(FIRST))).toBeNull();
    expect(screen.getByText(textOf(SECOND))).toBeOnTheScreen();
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["stories.endedNext"]);
    // A device clock behind the moment the timer fires only delays the end.
    const secondStops = SECOND.expiresAt - 300 - memory.world.time;
    await act(async () => {
      jest.advanceTimersByTime(secondStops * 1000);
    });
    expect(screen.getByText(textOf(SECOND))).toBeOnTheScreen();
    // The clock passes the end long before the timer's time has run, as
    // after a sleep the app did not notice: a minute on, the check ran.
    memory.world.time = SECOND.expiresAt - 300;
    await act(async () => {
      jest.advanceTimersByTime(60_000);
    });
    expect(screen.queryByText(textOf(SECOND))).toBeNull();
    const ended = `This story has ended. ${inSentence("Aurelia")} has no later story right now.`;
    expect(screen.getByTestId("stories-none")).toHaveTextContent(ended);
    expect(screen.getByTestId("announcements")).toHaveTextContent(ended);
    expect(screen.queryByRole("button", { name: en["stories.next"] })).toBeNull();
    expect(memory.count("GET /stories/")).toBe(1);
  } finally {
    jest.useRealTimers();
  }
});

it.each([
  ["loading", deferred<Outcome<AccountStories>>().promise, null, en["stories.loading"]],
  [
    "without a live story",
    { ok: true, value: { stories: [], failed: false } },
    null,
    `${inSentence("Aurelia")} has no story right now. A story ends 24 hours after it is published.`,
  ],
  ["for an account that does not exist", null, "c".repeat(32), en["stories.missing"]],
  ["for an address that holds no account id", null, "abc", en["stories.missing"]],
] as const)("says when the account's stories are %s", async (_, answer, account, words) => {
  const memory = memoryApi(world());
  if (answer !== null) memory.queue("readStories", answer as Promise<Outcome<AccountStories>>);
  await renderStories(memory, account ?? B);
  // Each sentence stands in the live region the loading sentence had.
  expect((await screen.findByText(words)).props["aria-live"]).toBe("polite");
  expect(screen.getByRole("button", { name: en["stories.close"] })).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["stories.next"] })).toBeNull();
  expect(memory.count("GET /stories/")).toBe(account === "abc" ? 0 : 1);
});

it("says, without a number, that some stories could not be checked, and shows the rest", async () => {
  const memory = memoryApi(world());
  memory.queue("readStories", { ok: true, value: { stories: [SECOND], failed: true } });
  await renderStories(memory);
  expect(await screen.findByTestId("stories-failed")).toHaveTextContent(en["stories.failed"]);
  expect(screen.getByText(textOf(SECOND))).toBeOnTheScreen();
});

it("says why the stories did not load and tries again", async () => {
  const memory = memoryApi(world());
  memory.queue("readStories", refused({ kind: "unreachable" }));
  await renderStories(memory);
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
  expect(await screen.findByText(textOf(FIRST))).toBeOnTheScreen();
});

it("stops its read when the person leaves", async () => {
  const memory = memoryApi(world());
  const answer = deferred<Outcome<AccountStories>>();
  memory.queue("readStories", answer.promise);
  await renderStories(memory);
  await screen.findByText(en["stories.loading"]);
  await fireEvent.press(screen.getByRole("button", { name: en["stories.close"] }));
  expect(await screen.findByText("home screen")).toBeOnTheScreen();
  expect(memory.storySignals.map((signal) => signal.aborted)).toEqual([true]);
});

it("deletes the own story on screen after the question, keeps it when that fails, and shows the next", async () => {
  const memory = memoryApi(world());
  const mine = [FIRST, SECOND].map((one) => ({ ...one, account: OWN }));
  memory.world.stories.set(OWN, mine);
  memory.queue("deleteStory", refused({ kind: "unreachable" }));
  await renderStories(memory, OWN);
  await fireEvent.press(await screen.findByRole("button", { name: en["stories.delete"] }));
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(en["stories.deleteConfirm"]);
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", { name: en["stories.delete"] }),
  );
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  expect(screen.getByText(textOf(FIRST))).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
  expect(await screen.findByText(textOf(SECOND))).toBeOnTheScreen();
  expect(screen.queryByText(textOf(FIRST))).toBeNull();
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["stories.deleted"]);
  await fireEvent.press(screen.getByRole("button", { name: en["stories.delete"] }));
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", { name: en["stories.delete"] }),
  );
  expect(await screen.findByTestId("stories-none")).toHaveTextContent(
    `${inSentence("Quill")} has no story right now. A story ends 24 hours after it is published.`,
  );
  expect(memory.count("DELETE /stories/")).toBe(3);
  expect(memory.world.stories.get(OWN)).toEqual([]);
});
