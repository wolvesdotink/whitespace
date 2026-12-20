// Writing a text story: one press makes one story, a lost answer sends the
// same signed story again, each refusal keeps the text and says why, and
// the sentences about expiry show until this device published once.

import { MESSAGES } from "@whitespace/i18n";
import { Stack } from "expo-router";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { createIntl } from "react-intl";
import { Text } from "react-native";
import type { Outcome } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { storedFlag } from "../stories/publishedHere";
import { StoryWriter } from "../stories/StoryWriter";
import { deferred, memoryApi, OWN, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const intl = createIntl({ locale: "en", messages: en });
const WORDS = "Fog over the bay.";

async function renderWriter(memory = memoryApi(), published = storedFlag(undefined)) {
  await renderScreens(
    memory.api,
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      "new-story": () => <StoryWriter api={memory.api} published={published} />,
      "account-stories/[account]": () => <Text>stories screen</Text>,
    },
    "/new-story",
  );
  return memory;
}

async function write(words = WORDS) {
  await fireEvent.changeText(await screen.findByLabelText(en["storyWriter.label"]), words);
}

const publishButton = (name: string) => screen.getByRole("button", { name });

it("signs once on a double press, says it is publishing, and opens the own stories after the hub took it", async () => {
  const memory = memoryApi();
  const answer = deferred<Outcome<null>>();
  memory.queue("publishStory", answer.promise);
  await renderWriter(memory);
  await write();
  expect(screen.getByTestId("story-preview")).toHaveTextContent(
    `${en["storyWriter.previewCaption"]}${WORDS}`,
  );
  const button = publishButton(en["storyWriter.publish"]);
  await act(async () => {
    fireEvent.press(button);
    fireEvent.press(button);
  });
  expect(publishButton(en["storyWriter.publishing"])).toBeDisabled();
  await act(async () => answer.resolve({ ok: true, value: null }));
  expect(await screen.findByText("stories screen")).toBeOnTheScreen();
  expect(screen).toHavePathname(`/account-stories/${OWN}`);
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["storyWriter.published"]);
  expect(memory.requests).toEqual(["PUT /stories/story-1"]);
});

it("sends the same signed story again after a lost answer", async () => {
  const memory = memoryApi();
  memory.queue("publishStory", refused({ kind: "unreachable" }));
  await renderWriter(memory);
  await write();
  await fireEvent.press(publishButton(en["storyWriter.publish"]));
  expect(await screen.findByTestId("story-problem")).toHaveTextContent(en["problem.unreachable"]);
  expect(screen.getByLabelText(en["storyWriter.label"])).toHaveDisplayValue(WORDS);
  await fireEvent.press(publishButton(en["common.tryAgain"]));
  expect(await screen.findByText("stories screen")).toBeOnTheScreen();
  expect(memory.requests).toEqual(["PUT /stories/story-1", "PUT /stories/story-1"]);
});

it.each<[string, Problem, boolean]>([
  ["the text", { kind: "story_text", code: "invalid_characters" }, false],
  ["a story signed too long ago", { kind: "story_stale" }, false],
  ["a device the hub no longer accepts", { kind: "device_not_accepted" }, false],
  ["a deleted account", { kind: "account_deleted" }, false],
  ["the clock of the request", { kind: "clock" }, true],
  ["the rate limit", { kind: "rate_limited", retryAt: Date.now() / 1000 + 120 }, true],
  ["a failing hub", { kind: "server" }, true],
  ["a refusal the app has no words for", { kind: "refused" }, true],
])(
  "after a refusal for %s, keeps the text, says why, and signs anew only where the hub never publishes those bytes",
  async (_, problem, keeps) => {
    const memory = memoryApi();
    memory.queue("publishStory", refused(problem));
    await renderWriter(memory);
    await write();
    await fireEvent.press(publishButton(en["storyWriter.publish"]));
    const { id, values } = messageOf(problem);
    expect(await screen.findByTestId("announcements")).toHaveTextContent(
      intl.formatMessage({ id }, values),
    );
    expect(screen.getByLabelText(en["storyWriter.label"])).toHaveDisplayValue(WORDS);
    await fireEvent.press(publishButton(en[keeps ? "common.tryAgain" : "storyWriter.publish"]));
    expect(await screen.findByText("stories screen")).toBeOnTheScreen();
    expect(memory.requests).toEqual([
      "PUT /stories/story-1",
      `PUT /stories/${keeps ? "story-1" : "story-2"}`,
    ]);
  },
);

it("sends nothing for an empty text or one over the limit", async () => {
  const memory = await renderWriter();
  expect(publishButton(en["storyWriter.publish"])).toBeDisabled();
  await write("x".repeat(5001));
  expect(screen.getByText("1 character too many. Make the story shorter.")).toBeOnTheScreen();
  expect(publishButton(en["storyWriter.publish"])).toBeDisabled();
  expect(memory.requests).toEqual([]);
});

it("says what expiry cannot promise until this device published a story", async () => {
  const published = storedFlag(undefined);
  await renderWriter(memoryApi(), published);
  expect(screen.getByText(en["storyWriter.expiry.screenshot"])).toBeOnTheScreen();
  expect(screen.queryByText(en["storyWriter.expiry.short"])).toBeNull();
  await write();
  await fireEvent.press(publishButton(en["storyWriter.publish"]));
  await screen.findByText("stories screen");
  expect(published.get()).toBe(true);
});

it("says it short once this device published a story, and in full on request", async () => {
  const published = storedFlag(undefined);
  published.set();
  await renderWriter(memoryApi(), published);
  expect(await screen.findByText(en["storyWriter.expiry.short"])).toBeOnTheScreen();
  expect(screen.queryByText(en["storyWriter.expiry.screenshot"])).toBeNull();
  await fireEvent.press(screen.getByRole("button", { name: en["storyWriter.expiry.read"] }));
  expect(screen.getByText(en["storyWriter.expiry.screenshot"])).toBeOnTheScreen();
});
