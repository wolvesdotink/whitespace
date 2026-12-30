// An account's stories through the screens: the way in from a page, the
// viewer with its steps and its end, a story that stops on a set clock,
// the viewer moving on by itself, and the states of the read.

import { MESSAGES } from "@whitespace/i18n";
import { palettes, space, typeScale } from "@whitespace/ui";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import type { ComponentType } from "react";
import { AccessibilityInfo, AppState, Share, StyleSheet, Text } from "react-native";
import StoriesRoute from "../app/account-stories/[account]";
import ReportStoryRoute from "../app/report/story/[story]";
import { isolate } from "../i18n/isolate";
import type { PostImage } from "../images/read";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import { ReportScreen } from "../report/ReportScreen";
import type {
  AccountApi,
  AccountStories,
  Outcome,
  Story,
  StoryContent,
} from "../session/controller";
import { storesFor } from "../state/accountStores";
import { IMAGE_STORY_MS, readingTimeMs } from "../stories/advance";
import { StoriesScreen } from "../stories/StoriesScreen";
import { inSentence } from "../testing/fixtures";
import { deferred, memoryApi, OWN, photo, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";
import { swipe } from "../testing/swipe";

// The route of the report form takes its account from the session.
let mockApi: AccountApi | null = null;
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => mockApi }));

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
    cameBackAt: null,
    paidPartnership: false,
    mentioned: null,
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
async function renderStories(
  memory: Memory,
  account = B,
  more: Record<string, ComponentType> = {},
) {
  await renderScreens(
    memory.api,
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <Text>home screen</Text>,
      "account-stories/[account]": () => <StoriesScreen api={memory.api} account={account} />,
      ...more,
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
    value: { ...own, updated_at: own.created_at, removed_fields: [], held_handles: [] },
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
  ["no live story", { ok: true, value: { stories: [], failed: false, unsupported: [] } }],
  ["a read that failed", refused({ kind: "unreachable" })],
  [
    "only a story that stopped by the clock",
    {
      ok: true,
      value: { stories: [story("old", "Old.", 86100)], failed: false, unsupported: [] },
    },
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

/** Opens what else there is to do about the story on screen. */
const openMore = async () =>
  fireEvent.press(await screen.findByRole("button", { name: en["stories.more"] }));

it("shows the stories oldest first, steps both ways by button and by tap, sends nothing more, and closes after the last", async () => {
  const memory = memoryApi(world());
  await renderStories(memory);
  expect(await screen.findByText(textOf(FIRST))).toBeOnTheScreen();
  expect(screen.getByRole("heading", { name: "Aurelia" })).toBeOnTheScreen();
  expect(screen.getByLabelText("Published 3 hours ago")).toBeOnTheScreen();
  expect(screen.getByRole("button", { name: en["stories.previous"] })).toBeDisabled();
  // Another account's stories cannot be deleted here.
  expect(screen.queryByRole("button", { name: en["stories.delete"] })).toBeNull();
  await fireEvent.press(screen.getByRole("button", { name: en["stories.next"] }));
  expect(screen.getByText(textOf(SECOND))).toBeOnTheScreen();
  expect(screen.getByLabelText("Published 10 minutes ago")).toBeOnTheScreen();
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

it("steps by a swipe to the side, and closes by one down and by one past the last story", async () => {
  await renderStories(memoryApi(world()));
  await screen.findByText(textOf(FIRST));
  const over = (dx: number, dy = 0) => swipe(screen.getByTestId("story-swipe"), dx, dy);
  await over(60);
  expect(screen.getByText(textOf(FIRST))).toBeOnTheScreen();
  await over(-60);
  expect(screen.getByText(textOf(SECOND))).toBeOnTheScreen();
  await over(60);
  // Up, and too short to mean it.
  await over(0, -60);
  await over(0, 30);
  // Two fingers zoom.
  await swipe(screen.getByTestId("story-swipe"), 0, 60, 2);
  expect(screen.getByText(textOf(FIRST))).toBeOnTheScreen();
  await over(0, 60);
  expect(await screen.findByText("home screen")).toBeOnTheScreen();
  await act(() => router.push(`/account-stories/${B}`));
  await screen.findByText(textOf(FIRST));
  await over(-60);
  await over(-60);
  expect(await screen.findByText("home screen")).toBeOnTheScreen();
});

it("shares the address of the story on screen, which begins with it, and writes none into the history", async () => {
  Object.assign(process.env, { EXPO_PUBLIC_WEB_APP_URL: "https://app.example" });
  const shared = jest
    .spyOn(Share, "share")
    .mockResolvedValue({ action: "sharedAction", activityType: undefined });
  const [one = "", two = ""] = ["ab", "cd"].map((byte) => `01${byte.repeat(32)}`);
  const { api } = memoryApi(world([story(one, "Fog.", 600), story(two, "Sun.", 60)]));
  mockApi = api;
  const routes = { "account-stories/[account]": StoriesRoute };
  const first = await renderScreens(api, routes, `/account-stories/${B}`);
  await screen.findByText("Fog.");
  await fireEvent.press(screen.getByRole("button", { name: en["stories.next"] }));
  expect(screen.getByText("Sun.")).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["share.story"] }));
  expect(await screen.findByText(en["share.closed"])).toBeOnTheScreen();
  // It stands still, so the second press shares the same story.
  expect(screen.getByRole("button", { name: en["stories.play"] })).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["share.story"] }));
  const address = `/account-stories/${B}?story=${two}`;
  await waitFor(() =>
    expect(shared).toHaveBeenCalledWith({ message: `https://app.example${address}` }),
  );
  expect(screen).toHavePathnameWithParams(`/account-stories/${B}`);
  await first.unmount();
  const second = await renderScreens(api, routes, address);
  expect(await screen.findByText("Sun.")).toBeOnTheScreen();
  expect(screen.queryByTestId("stories-sent-gone")).toBeNull();
  await second.unmount();

  // Ended since, it says so above the one that takes its place, or alone.
  const gone = `/account-stories/${B}?story=01${"ef".repeat(32)}`;
  const third = await renderScreens(api, routes, gone);
  expect(await screen.findByText("Fog.")).toBeOnTheScreen();
  expect(screen.getByTestId("stories-sent-gone")).toHaveTextContent(/^The story you were sent is/);
  await fireEvent.press(screen.getByRole("button", { name: en["stories.next"] }));
  expect(screen.queryByTestId("stories-sent-gone")).toBeNull();
  await third.unmount();
  mockApi = memoryApi(world([])).api;
  await renderScreens(mockApi, routes, gone);
  expect(await screen.findByTestId("stories-none")).toHaveTextContent(/^This story has ended\./);
});

it("scrolls a text longer than the frame by a swipe down, and closes only one that fits", async () => {
  await renderStories(memoryApi(world()));
  const words = await screen.findByText(textOf(FIRST));
  const frame = screen.getByTestId("story");
  const holds = (height: number) => fireEvent(words, "contentSizeChange", 300, height);
  await fireEvent(frame, "layout", { nativeEvent: { layout: { width: 300, height: 533 } } });
  await holds(900);
  await swipe(screen.getByTestId("story-swipe"), 0, 60);
  expect(screen.getByText(textOf(FIRST))).toBeOnTheScreen();
  await holds(533);
  await swipe(screen.getByTestId("story-swipe"), 0, 60);
  expect(await screen.findByText("home screen")).toBeOnTheScreen();
});

it.each([
  ["83 characters", "a".repeat(83), 5_000],
  ["100 characters", "a".repeat(100), 6_000],
  ["100 characters of two code points each", "👍🏽".repeat(100), 6_000],
  ["5000 characters", "a".repeat(5000), 60_000],
])("gives a story of %s its reading time", (_, text, ms) => {
  expect(readingTimeMs(text)).toBe(ms);
});

it("moves on by itself, keeps the time left across a pause, goes back after the last, and sends nothing for it but the report of what was seen", async () => {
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
      "POST /stories/views s1",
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
    const memory = memoryApi(world([FIRST, { ...SECOND, paidPartnership: true }]));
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
    expect(screen.getByTestId("announcements")).toHaveTextContent(/next one\. Advertisement\.$/);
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

it("reports the story on screen when asked, and stands still under the form", async () => {
  jest.useFakeTimers({ doNotFake: ["Date"] });
  try {
    const last = imageStory("s3", STORY_IMAGE, 60);
    const memory = memoryApi(world([FIRST, SECOND, last]));
    const picture = jest.fn(async () => await new Promise<never>(() => {}));
    memory.world.images.set("img1", picture);
    await renderStories(memory, B, {
      "report/story/[story]": () => (
        <ReportScreen api={memory.api} subject={{ kind: "story", story: SECOND.id }} />
      ),
    });
    const button = (name: string) => screen.getByRole("button", { name });
    const report = `Report the story by ${inSentence("Aurelia")}`;
    const wait = () =>
      act(async () => {
        jest.advanceTimersByTime(60_000);
      });
    const isOpened = () => memory.api.openedStorage().read().has(last.id);
    await openMore();
    await fireEvent.press(button(report));
    await wait();
    expect(screen.getByText(textOf(FIRST))).toBeOnTheScreen();
    // The question is about one story: going on closes it.
    await fireEvent.press(button(en["stories.next"]));
    expect(screen.queryByTestId("confirm")).toBeNull();
    await openMore();
    await fireEvent.press(button(report));
    await fireEvent.press(button(en["report.open"]));
    expect(screen).toHavePathname(`/report/story/${SECOND.id}`);
    await wait();
    // The story ends under the form: nothing says so, and the next one is
    // not fetched and does not count as opened, until the person is back.
    memory.world.time = SECOND.expiresAt - 300;
    await wait();
    expect(screen).toHavePathname(`/report/story/${SECOND.id}`);
    expect(screen.getByTestId("announcements")).not.toHaveTextContent(en["stories.endedNext"]);
    expect(isOpened()).toBe(false);
    expect(picture).not.toHaveBeenCalled();
    await fireEvent.press(button(en["common.cancel"]));
    expect(await screen.findByTestId("story-image")).toBeOnTheScreen();
    expect(picture).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["stories.endedNext"]);
    expect(isOpened()).toBe(true);
  } finally {
    jest.useRealTimers();
  }
});

it.each([
  ["loading", deferred<Outcome<AccountStories>>().promise, null, en["stories.loading"]],
  [
    "without a live story",
    { ok: true, value: { stories: [], failed: false, unsupported: [] } },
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

it.each([
  ["could not be checked", "failed", "unsupported", { failed: true }],
  ["need a newer version", "unsupported", "failed", { unsupported: ["s0"] }],
] as const)(
  "says, without a number, that some stories %s, and shows the rest",
  async (_, says, not, left) => {
    const memory = memoryApi(world());
    const value = { stories: [SECOND], failed: false, unsupported: [], ...left };
    memory.queue("readStories", { ok: true, value });
    await renderStories(memory);
    expect(await screen.findByTestId(`stories-${says}`)).toHaveTextContent(en[`stories.${says}`]);
    expect(screen.queryByTestId(`stories-${not}`)).toBeNull();
    expect(screen.getByText(textOf(SECOND))).toBeOnTheScreen();
  },
);

it("does not say that an account has no story when its one story needs a newer version, and remembers it as opened", async () => {
  const memory = memoryApi(world());
  const value = { stories: [], failed: false, unsupported: ["s0"] };
  memory.queue("readStories", { ok: true, value });
  await renderStories(memory);
  expect(await screen.findByTestId("stories-unsupported")).toBeOnTheScreen();
  expect(screen.queryByTestId("stories-none")).toBeNull();
  expect([...memory.api.openedStorage().read()]).toEqual(["s0"]);
});

it.each([
  ["its author's label", { paidPartnership: true }, en["advertising.label"]],
  ["the mark", { markedAsAd: true } as const, en["advertising.marked"]],
  [
    "who paid",
    { paidPartnership: true, paidBy: { id: "c".repeat(32), name: "Studio North" } },
    en["advertising.paidBy"].replace("{name}", isolate("Studio North")),
  ],
])("says %s above a story, in its name and when it comes up", async (_, says, label) => {
  const memory = memoryApi(world([FIRST, { ...SECOND, ...says }]));
  await renderStories(memory);
  expect(await screen.findByText(textOf(FIRST))).toBeOnTheScreen();
  expect(screen.queryByText(label)).toBeNull();
  await fireEvent.press(screen.getByRole("button", { name: en["stories.next"] }));
  expect(screen.getByTestId("story-advertising")).toHaveTextContent(label);
  expect(screen.getByLabelText(new RegExp(`^${label}, `))).toBeOnTheScreen();
  // Outside the frame, where no photo lies behind it.
  expect(within(screen.getByTestId("story")).queryByText(label)).toBeNull();
  expect(screen.getByTestId("announcements")).toHaveTextContent(new RegExp(`^${label}\\.`));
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

it("deletes the own story on screen after the question, keeps it when that fails, shows the next, and after the last one says so on the own profile", async () => {
  const memory = memoryApi(world());
  const mine = [FIRST, SECOND].map((one) => ({ ...one, account: OWN }));
  memory.world.stories.set(OWN, mine);
  memory.queue("deleteStory", refused({ kind: "unreachable" }));
  // Opened by its address, the viewer has no screen to go back to.
  await renderStories(memory, OWN, { profile: () => <OwnProfileScreen api={memory.api} /> });
  await fireEvent.press(await screen.findByRole("button", { name: en["stories.delete"] }));
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(en["stories.deleteConfirm"]);
  expect(screen.queryByRole("button", { name: /^Report/ })).toBeNull();
  // What the story row at home shows of the own ones.
  const live = () => storesFor(memory.api).ownStories.getSnapshot();
  expect(live()).toEqual(mine);
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", { name: en["stories.delete"] }),
  );
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  expect(screen.getByText(textOf(FIRST))).toBeOnTheScreen();
  const focused = jest.spyOn(AccessibilityInfo, "sendAccessibilityEvent").mockClear();
  await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
  expect(await screen.findByText(textOf(SECOND))).toBeOnTheScreen();
  expect(focused).toHaveBeenCalledWith(expect.anything(), "focus");
  expect(screen.queryByText(textOf(FIRST))).toBeNull();
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["stories.deleted"]);
  await fireEvent.press(screen.getByRole("button", { name: en["stories.delete"] }));
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", { name: en["stories.delete"] }),
  );
  expect(await screen.findByTestId("story-deleted")).toHaveTextContent(en["stories.deleted"]);
  expect(screen).toHavePathname("/profile");
  expect(memory.count("DELETE /stories/")).toBe(3);
  expect(memory.world.stories.get(OWN)).toEqual([]);
  expect(live()).toEqual([]);
});

it("deletes the device's copy with the own story, says so before, and says of a story that it has none", async () => {
  const memory = memoryApi(world());
  const mine = [FIRST, SECOND].map((one) => ({ ...one, account: OWN }));
  memory.world.stories.set(OWN, mine);
  const { archive } = storesFor(memory.api);
  await archive.turn(true);
  const kept = { at: NOW, text: "Fog.", language: null, paidPartnership: false, photo: null };
  await archive.keep({ ...kept, id: FIRST.id }, async () => new Uint8Array());
  const photo = { size: 1, mediaType: "image/jpeg", altText: "", words: null };
  const video = { contentId: "f1", size: 5e7 + 1, durationMillis: 5000, width: 9, height: 16 };
  await archive.keep({ ...kept, id: SECOND.id, photo, video }, async () => new Uint8Array());
  await renderStories(memory, OWN);
  await fireEvent.press(await screen.findByRole("button", { name: en["stories.delete"] }));
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    `${en["stories.deleteConfirm"]} ${en["stories.deleteKept"]}`,
  );
  expect(screen.queryByTestId("story-not-kept")).toBeNull();
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", { name: en["stories.delete"] }),
  );
  expect(await screen.findByTestId("story-not-kept")).toHaveTextContent(/larger than 50\.0 MB/);
  expect(archive.getSnapshot()).toMatchObject({ stories: [] });
});

it("names whom a story mentions, as a link to a page there is, and nobody it could not read", async () => {
  const gone = "c".repeat(32);
  const memory = memoryApi(
    world([
      { ...FIRST, mentioned: B },
      { ...SECOND, mentioned: gone },
    ]),
  );
  // The first read is of the author, the next of the one mentioned.
  memory.queue("readProfileOf", { ok: true, value: profileOf(B, "aurelia", "Aurelia") });
  memory.queue("readProfileOf", refused({ kind: "unreachable" }));
  await renderStories(memory);
  await screen.findByText(textOf(FIRST));
  expect(memory.count(`GET /profiles/by-account/${B}`)).toBe(2);
  expect(screen.queryByTestId("story-mention")).toBeNull();
  await fireEvent.press(screen.getByRole("button", { name: en["stories.next"] }));
  expect(await screen.findByTestId("story-mention")).toHaveTextContent(/^With /);
  expect(within(screen.getByTestId("story-mention")).queryByRole("link")).toBeNull();
  await fireEvent.press(screen.getByRole("button", { name: en["stories.previous"] }));
  await fireEvent.press(await screen.findByRole("link", { name: `With ${inSentence("Aurelia")}` }));
  expect(screen).toHavePathname("/u/aurelia");
});

it("takes the reader's name out of a story after the question, keeps it when that fails, and leaves the story", async () => {
  const memory = memoryApi(world([{ ...FIRST, mentioned: OWN }]));
  memory.queue("endStoryMention", refused({ kind: "unreachable" }));
  await renderStories(memory);
  expect(await screen.findByText(en["stories.mention.own"])).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["stories.mention.end"] }));
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    en["stories.mention.endConfirm"],
  );
  expect(screen.getByRole("button", { name: en["stories.play"] })).toBeOnTheScreen();
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", { name: en["stories.mention.end"] }),
  );
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  expect(screen.getByText(en["stories.mention.own"])).toBeOnTheScreen();
  const focused = jest.spyOn(AccessibilityInfo, "sendAccessibilityEvent").mockClear();
  await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
  await waitFor(() => expect(screen.queryByText(en["stories.mention.own"])).toBeNull());
  expect(focused).toHaveBeenCalledWith(expect.anything(), "focus");
  expect(screen.getByText(textOf(FIRST))).toBeOnTheScreen();
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["stories.mention.ended"]);
  expect(memory.world.stories.get(B)).toMatchObject([{ mentioned: null }]);
});

it("begins a report of a story that mentions the reader with words about it, and has what they wrote when they come back, until it is sent", async () => {
  const memory = memoryApi(world([{ ...FIRST, mentioned: OWN }]));
  mockApi = memory.api;
  await renderStories(memory, B, { "report/story/[story]": ReportStoryRoute });
  const open = async () => {
    await openMore();
    await fireEvent.press(
      screen.getByRole("button", { name: `Report the story by ${inSentence("Aurelia")}` }),
    );
    await fireEvent.press(screen.getByRole("button", { name: en["report.open"] }));
    return screen.findByLabelText(en["report.explanation"]);
  };
  const press = (name: string) => fireEvent.press(screen.getByRole("button", { name }));
  const begun = `${en["report.mentionBegins"]} `;
  const field = await open();
  expect(field).toHaveDisplayValue(begun);
  await fireEvent.changeText(field, `${begun}I never met them.`);
  await press(en["report.category.child_sexual_abuse"]);
  await press(en["report.ground.illegal"]);
  await fireEvent.press(screen.getByTestId("report-good-faith"));
  await press(en["common.cancel"]);
  expect(await open()).toHaveDisplayValue(`${begun}I never met them.`);
  // They say again that it is true.
  expect(screen.getByRole("button", { name: en["report.send"] })).toBeDisabled();
  await fireEvent.press(screen.getByTestId("report-good-faith"));
  await press(en["report.send"]);
  await screen.findByTestId("report-result");
  await press(en["common.back"]);
  expect(await open()).toHaveDisplayValue(begun);
});

it.each(["closed", "covered"])(
  "leaves the screen the person went to alone when the last story is deleted after the viewer was %s",
  async (how) => {
    const memory = memoryApi(world());
    const answer = deferred<Outcome<null>>();
    memory.queue("deleteStory", answer.promise);
    await renderStories(memory, OWN, {
      profile: () => <Text>profile</Text>,
    });
    await fireEvent.press(await screen.findByRole("button", { name: en["stories.delete"] }));
    await fireEvent.press(
      within(screen.getByTestId("confirm")).getByRole("button", { name: en["stories.delete"] }),
    );
    if (how === "closed") {
      await fireEvent.press(screen.getByRole("button", { name: en["stories.close"] }));
    }
    await act(() => router.push("/"));
    await act(async () => answer.resolve({ ok: true, value: null }));
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["stories.deleted"]);
    expect(screen).toHavePathname("/");
  },
);

// --- Image stories ---

const STORY_IMAGE = photo("img1", 9 / 16, "A sunset over the city.");

/** An image story the hub published `ago` seconds before `NOW`. */
function imageStory(
  id: string,
  image: PostImage,
  ago: number,
  words: Extract<StoryContent, { kind: "image" }>["words"] = null,
): Story {
  const publishedAt = NOW - ago;
  return {
    id,
    account: B,
    content: { kind: "image", image, words },
    language: "en",
    cameBackAt: null,
    paidPartnership: false,
    mentioned: null,
    publishedAt,
    expiresAt: publishedAt + 86400,
  };
}

it("lays the words of a story over its picture until the person hides them", async () => {
  const memory = memoryApi(world());
  const words = { place: "top", text: "We left @anna at six." } as const;
  memory.world.stories.set(B, [imageStory("img-1", STORY_IMAGE, 600, words)]);
  await renderStories(memory);
  await screen.findByTestId("story-image-bytes");
  const over = screen.getByTestId("story-words");
  expect(over).toHaveTextContent(words.text);
  expect(over).toHaveStyle({ justifyContent: "flex-start" });
  // A screen reader comes to them after the picture's description.
  const drawn = JSON.stringify(screen.toJSON());
  expect(drawn.indexOf("A sunset over the city.")).toBeLessThan(drawn.indexOf(words.text));
  expect(within(over).queryByRole("link")).toBeNull();
  await openMore();
  // The story waits while the person looks at what else there is.
  expect(screen.getByRole("button", { name: en["stories.play"] })).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["stories.words.hide"] }));
  expect(screen.getByRole("button", { name: en["stories.pause"] })).toBeOnTheScreen();
  expect(screen.queryByText(words.text)).toBeNull();
  expect(screen.getByTestId("story-image-bytes")).toBeOnTheScreen();
  await openMore();
  await fireEvent.press(screen.getByRole("button", { name: en["stories.words.show"] }));
  expect(screen.getByText(words.text)).toBeOnTheScreen();
});

it("shortens words too tall for half of the picture to whole lines, and pauses while the person reads them whole", async () => {
  const memory = memoryApi(world());
  const words = { place: "bottom", text: "a".repeat(120) } as const;
  memory.world.stories.set(B, [imageStory("img-1", STORY_IMAGE, 600, words)]);
  await renderStories(memory);
  await screen.findByTestId("story-image-bytes");
  const layout = (height: number) => ({ nativeEvent: { layout: { width: 300, height } } });
  const whole = () => screen.queryByRole("button", { name: en["stories.words.whole"] });
  const shortened = () =>
    within(screen.getByTestId("story-words")).queryByText("…", { includeHiddenElements: true });
  await fireEvent(screen.getByTestId("story-words"), "layout", layout(533));
  await fireEvent(screen.getByText(words.text), "layout", layout(120));
  expect(whole()).toBeNull();
  expect(shortened()).toBeNull();
  await fireEvent(screen.getByText(words.text), "layout", layout(480));
  expect(shortened()).toBeOnTheScreen();
  const { maxHeight } = StyleSheet.flatten(screen.getByText(words.text).parent?.props["style"]);
  expect(maxHeight).toBeGreaterThan(0);
  expect(maxHeight).toBeLessThanOrEqual(533 / 2);
  expect(maxHeight % typeScale.body.lineHeight).toBe(0);
  expect(screen.getByRole("button", { name: en["stories.pause"] })).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["stories.words.whole"] }));
  expect(shortened()).toBeNull();
  expect(whole()).toBeExpanded();
  expect(screen.getByRole("button", { name: en["stories.play"] })).toBeOnTheScreen();
  // The words scroll now, so a swipe down does not close the viewer.
  await swipe(screen.getByTestId("story-swipe"), 0, 60);
  expect(screen.getByText(words.text)).toBeOnTheScreen();
});

it("scrolls where the story does not fit above the bar, and then takes a swipe down as that", async () => {
  const memory = memoryApi(world());
  const words = { place: "bottom", text: "Up here." } as const;
  memory.world.stories.set(B, [imageStory("img-1", STORY_IMAGE, 600, words)]);
  await renderStories(memory);
  await screen.findByTestId("story-image-bytes");
  const page = screen.getByTestId("stories-page");
  const holds = (height: number) => fireEvent(page, "contentSizeChange", 179, height);
  await fireEvent(page, "layout", { nativeEvent: { layout: { width: 179, height: 300 } } });
  await holds(700);
  // A finger that moves down scrolls and closes nothing.
  await swipe(screen.getByTestId("story-swipe"), 0, 60);
  expect(screen.getByText(words.text)).toBeOnTheScreen();
});

it("ends the frame with the photo where the screen is narrow, so that the words lie on it", async () => {
  const memory = memoryApi(world());
  const words = { place: "bottom", text: "Up here." } as const;
  memory.world.stories.set(B, [imageStory("img-1", STORY_IMAGE, 600, words)]);
  await renderStories(memory);
  await screen.findByTestId("story-image-bytes");
  const frame = screen.getByTestId("story");
  const room = (width: number) => ({ nativeEvent: { layout: { width, height: 408 } } });
  if (frame.parent === null) throw new Error("no room around the frame");
  await fireEvent(frame.parent, "layout", room(90));
  expect(frame).toHaveStyle({ height: 160 });
  await fireEvent(frame.parent, "layout", room(900));
  expect(frame).toHaveStyle({ height: 408 - space.sm });
});

it("leaves the sentence of a failed picture uncovered by the words", async () => {
  const memory = memoryApi(world());
  memory.world.images.set("img1", { kind: "failed", failure: "unreachable" });
  const words = { place: "middle", text: "Look at this." } as const;
  memory.world.stories.set(B, [imageStory("img-1", STORY_IMAGE, 600, words)]);
  await renderStories(memory);
  expect(await screen.findByText(en["image.failed.unreachable"])).toBeOnTheScreen();
  expect(screen.queryByText(words.text)).toBeNull();
});

it("steps through mixed text and image stories in order and marks each opened", async () => {
  const memory = memoryApi(world());
  const text = story("s1", "Morning fog.", 3 * 3600);
  const img = imageStory("s2", STORY_IMAGE, 600);
  memory.world.stories.set(B, [text, img]);
  await renderStories(memory);
  expect(await screen.findByText("Morning fog.")).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["stories.next"] }));
  expect(screen.getByRole("img", { name: "A sunset over the city." })).toBeOnTheScreen();
  // Both are opened.
  const opened = memory.api.openedStorage().read();
  expect(opened.has("s1")).toBe(true);
  expect(opened.has("s2")).toBe(true);
});

it("does not advance an image story while its picture loads, and advances once it shows", async () => {
  jest.useFakeTimers({ doNotFake: ["Date"] });
  try {
    const memory = memoryApi(world());
    const arrival = deferred<{
      kind: "shown";
      image: { uri: string; width: number; height: number; bytes: number; release: () => void };
      hintsFit: boolean;
    }>();
    memory.world.images.set("img1", (signal) => {
      return new Promise((resolve) => {
        signal.addEventListener("abort", () => resolve({ kind: "aborted" }), { once: true });
        void arrival.promise.then(resolve);
      });
    });
    const img = imageStory("img-1", STORY_IMAGE, 600);
    const text = story("s2", "After the sunset.", 300);
    memory.world.stories.set(B, [img, text]);
    await renderStories(memory);
    // The image is loading; advance should not fire even after a long time.
    await act(async () => {
      jest.advanceTimersByTime(IMAGE_STORY_MS + 10_000);
    });
    // Still on the image story (no text of the next one on screen).
    expect(screen.queryByText("After the sunset.")).toBeNull();
    // The image arrives.
    await act(async () => {
      arrival.resolve({
        kind: "shown",
        image: { uri: "memory:img1", width: 900, height: 1600, bytes: 4096, release: () => {} },
        hintsFit: true,
      });
    });
    // Now the timer starts; just before it fires, still on this story.
    await act(async () => {
      jest.advanceTimersByTime(IMAGE_STORY_MS - 1);
    });
    expect(screen.queryByText("After the sunset.")).toBeNull();
    // Timer fires, moves to the next story.
    await act(async () => {
      jest.advanceTimersByTime(1);
    });
    expect(screen.getByText("After the sunset.")).toBeOnTheScreen();
  } finally {
    jest.useRealTimers();
  }
});

it("shows a picture with words as long as they take to read", async () => {
  jest.useFakeTimers({ doNotFake: ["Date"] });
  try {
    const memory = memoryApi(world());
    const words = { place: "bottom", text: "a".repeat(120) } as const;
    const text = story("s2", "After the sunset.", 300);
    memory.world.stories.set(B, [imageStory("img-1", STORY_IMAGE, 600, words), text]);
    await renderStories(memory);
    await screen.findByTestId("story-image-bytes");
    await act(async () => jest.advanceTimersByTime(7_199));
    expect(screen.queryByText("After the sunset.")).toBeNull();
    await act(async () => jest.advanceTimersByTime(1));
    expect(screen.getByText("After the sunset.")).toBeOnTheScreen();
  } finally {
    jest.useRealTimers();
  }
});

it("shows a failure sentence and Try again for a failed image, does not advance, and a retry shows it", async () => {
  jest.useFakeTimers({ doNotFake: ["Date"] });
  try {
    const memory = memoryApi(world());
    let calls = 0;
    memory.world.images.set("img1", () => {
      calls += 1;
      if (calls === 1) return Promise.resolve({ kind: "failed", failure: "unreachable" });
      return Promise.resolve({
        kind: "shown",
        image: { uri: "memory:img1", width: 900, height: 1600, bytes: 4096, release: () => {} },
        hintsFit: true,
      });
    });
    const img = imageStory("img-1", STORY_IMAGE, 600);
    memory.world.stories.set(B, [img]);
    await renderStories(memory);
    const sentence = await screen.findByText(en["image.failed.unreachable"]);
    // The viewer is a dark room in both themes.
    expect(sentence).toHaveStyle({ color: palettes.dark.onPanelMuted });
    // Does not advance by itself while failed.
    await act(async () => {
      jest.advanceTimersByTime(IMAGE_STORY_MS + 30_000);
    });
    expect(screen.getByText(en["image.failed.unreachable"])).toBeOnTheScreen();
    // Try again fetches the image successfully.
    await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
    await act(async () => {});
    expect(screen.queryByText(en["image.failed.unreachable"])).toBeNull();
    expect(screen.getByTestId("story-image-bytes")).toBeOnTheScreen();
  } finally {
    jest.useRealTimers();
  }
});

it("gives an image story its time when the person comes back to it", async () => {
  jest.useFakeTimers({ doNotFake: ["Date"] });
  try {
    const memory = memoryApi(world());
    memory.world.stories.set(B, [
      imageStory("img-1", STORY_IMAGE, 600),
      imageStory("img-2", photo("img2", 9 / 16, "The harbour."), 300),
    ]);
    await renderStories(memory);
    expect(await screen.findByTestId("story-image-bytes")).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["stories.next"] }));
    expect(screen.getByRole("img", { name: "The harbour." })).toBeOnTheScreen();
    await act(async () => {});
    // The store still holds the first picture, so nothing arrives anew.
    await fireEvent.press(screen.getByRole("button", { name: en["stories.previous"] }));
    await act(async () => {
      jest.advanceTimersByTime(IMAGE_STORY_MS - 1);
    });
    expect(screen.getByRole("img", { name: "A sunset over the city." })).toBeOnTheScreen();
    await act(async () => {
      jest.advanceTimersByTime(1);
    });
    expect(screen.getByRole("img", { name: "The harbour." })).toBeOnTheScreen();
  } finally {
    jest.useRealTimers();
  }
});

it("stops the download when an image story leaves the screen", async () => {
  const memory = memoryApi(world());
  let download: AbortSignal | undefined;
  memory.world.images.set("img1", (signal) => {
    download = signal;
    return new Promise((resolve) => {
      signal.addEventListener("abort", () => resolve({ kind: "aborted" }), { once: true });
    });
  });
  memory.world.stories.set(B, [imageStory("img-1", STORY_IMAGE, 600), SECOND]);
  await renderStories(memory);
  expect(await screen.findByTestId("story-image")).toBeOnTheScreen();
  expect(download?.aborted).toBe(false);
  await fireEvent.press(screen.getByRole("button", { name: en["stories.next"] }));
  expect(download?.aborted).toBe(true);
});
