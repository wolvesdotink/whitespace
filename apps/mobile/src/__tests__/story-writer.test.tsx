// Writing a story, a text or a photo: one press makes one story, a lost answer sends the
// same signed story again, each refusal keeps the text and says why, the
// story stays while the person is elsewhere and ends with the session, and
// the sentences about expiry show until this device published once. The
// states of a photo story's runs are in story-draft.test.ts.

import { png } from "@whitespace/crypto/test-png";
import { MESSAGES } from "@whitespace/i18n";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen, within } from "expo-router/testing-library";
import { createIntl } from "react-intl";
import { Text } from "react-native";
import type { AccountApi, Outcome, PublicProfile } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { endStores } from "../state/accountStores";
import { storedFlag } from "../stories/publishedHere";
import { StoryWriter } from "../stories/StoryWriter";
import { deferred, memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { memoryPhotos } from "../testing/memoryPhotos";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const intl = createIntl({ locale: "en", messages: en });
const WORDS = "Fog over the bay.";
const NOW = 1_800_000_000;

const rendered: AccountApi[] = [];

afterEach(() => {
  jest.restoreAllMocks();
  for (const api of rendered.splice(0)) endStores(api);
});

async function renderWriter(memory = memoryApi(), published = storedFlag(undefined)) {
  rendered.push(memory.api);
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
const field = () => screen.getByLabelText(en["storyWriter.label"]);
const advertising = () => screen.getByRole("checkbox", { name: en["storyWriter.advertising"] });

/** Leaves the writer for another screen, which unmounts it, and comes back. */
async function leave() {
  await act(() => router.replace("/profile"));
  expect(screen.getByText("profile screen")).toBeOnTheScreen();
}
async function comeBack() {
  await act(() => router.replace("/new-story"));
}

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

it.each<[string, Problem, boolean]>([
  ["the text", { kind: "story_text", code: "invalid_characters" }, false],
  ["a story signed too long ago", { kind: "story_stale" }, false],
  ["a device the hub no longer accepts", { kind: "device_not_accepted" }, false],
  ["a deleted account", { kind: "account_deleted" }, false],
  ["a person it cannot mention", { kind: "mention_refused" }, false],
  ["a lost answer", { kind: "unreachable" }, true],
  ["the clock of the request", { kind: "clock" }, true],
  ["the rate limit", { kind: "rate_limited", retryAt: NOW + 120 }, true],
  ["a failing hub", { kind: "server" }, true],
  ["a refusal the app has no words for", { kind: "refused" }, true],
])(
  "after a refusal for %s, keeps the text, says why, and signs anew only where the hub never publishes those bytes",
  async (_, problem, keeps) => {
    // The wait of the rate limit counts from the device clock.
    jest.spyOn(Date, "now").mockReturnValue(NOW * 1000);
    const memory = memoryApi();
    memory.queue("publishStory", refused(problem));
    await renderWriter(memory);
    await write();
    await fireEvent.press(publishButton(en["storyWriter.publish"]));
    const { id, values } = messageOf(problem);
    // Once: the alert on the screen says it, and the announcements stay out.
    expect(await screen.findAllByText(intl.formatMessage({ id }, values))).toHaveLength(1);
    expect(screen.getByLabelText(en["storyWriter.label"])).toHaveDisplayValue(WORDS);
    await fireEvent.press(publishButton(en[keeps ? "common.tryAgain" : "storyWriter.publish"]));
    expect(await screen.findByText("stories screen")).toBeOnTheScreen();
    expect(memory.requests).toEqual([
      "PUT /stories/story-1",
      `PUT /stories/${keeps ? "story-1" : "story-2"}`,
    ]);
  },
);

it("sends nothing for an empty text or one over the limit, and shows no frame for an empty one", async () => {
  const memory = await renderWriter();
  expect(publishButton(en["storyWriter.publish"])).toBeDisabled();
  expect(screen.queryByTestId("story-preview")).toBeNull();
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

it("keeps the text, the language and the label while the person is elsewhere, and empties once the hub took the story, also when it answers after the person left", async () => {
  const memory = memoryApi();
  const answer = deferred<Outcome<null>>();
  memory.queue("publishStory", answer.promise);
  await renderWriter(memory);
  await write();
  await fireEvent.press(publishButton(en["compose.changeLanguage"]));
  await fireEvent.press(publishButton(en["compose.languageNone"]));
  await fireEvent.press(advertising());
  await leave();
  await comeBack();
  expect(field()).toHaveDisplayValue(WORDS);
  expect(advertising()).toBeChecked();
  expect(screen.getByTestId("story-preview-advertising")).toBeOnTheScreen();
  await fireEvent.press(publishButton(en["storyWriter.publish"]));
  await leave();
  await act(async () => answer.resolve({ ok: true, value: null }));
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["storyWriter.published"]);
  expect(screen).toHavePathname("/profile");
  expect(
    memory.world.stories.get(OWN)?.map(({ content, language, paidPartnership }) => ({
      text: content.kind === "text" ? content.text : null,
      language,
      paidPartnership,
    })),
  ).toEqual([{ text: WORDS, language: null, paidPartnership: true }]);
  await comeBack();
  expect(field()).toHaveDisplayValue("");
  expect(advertising()).not.toBeChecked();
});

it("after a lost answer, says the story may be published also after leaving, sends the same story on Try again, and warns before a changed story is signed anew", async () => {
  const memory = memoryApi();
  memory.queue("publishStory", refused({ kind: "unreachable" }));
  memory.queue("publishStory", refused({ kind: "unreachable" }));
  memory.queue("publishStory", refused({ kind: "rate_limited" }));
  await renderWriter(memory);
  await write();
  await fireEvent.press(publishButton(en["storyWriter.publish"]));
  await leave();
  await comeBack();
  expect(screen.getByTestId("story-unanswered")).toHaveTextContent(
    en["storyWriter.mayBePublished"],
  );
  // A refusal of the request alone after a lost answer leaves it open.
  await fireEvent.press(publishButton(en["common.tryAgain"]));
  await fireEvent.press(publishButton(en["common.tryAgain"]));
  expect(screen.getByTestId("story-unanswered")).toHaveTextContent(
    en["storyWriter.mayBePublished"],
  );
  await write(`${WORDS} Again.`);
  expect(screen.getByTestId("story-unanswered")).toHaveTextContent(en["storyWriter.secondStory"]);
  // The new story's own refusal says nothing about the first one.
  memory.queue("publishStory", refused({ kind: "rate_limited" }));
  await fireEvent.press(publishButton(en["storyWriter.publish"]));
  expect(screen.queryByTestId("story-unanswered")).toBeNull();
  await fireEvent.press(publishButton(en["common.tryAgain"]));
  expect(await screen.findByText("stories screen")).toBeOnTheScreen();
  expect(memory.requests).toEqual([
    "PUT /stories/story-1",
    "PUT /stories/story-1",
    "PUT /stories/story-1",
    "PUT /stories/story-2",
    "PUT /stories/story-2",
  ]);
});

it.each<[string, (memory: ReturnType<typeof memoryApi>) => Promise<void>]>([
  [
    "a retry the hub refuses as too old, which it never does for a story it published",
    async (memory) => {
      memory.queue("publishStory", refused({ kind: "story_stale" }));
      await fireEvent.press(publishButton(en["common.tryAgain"]));
    },
  ],
  [
    "the end of the session",
    async (memory) => {
      endStores(memory.api);
      await leave();
      await comeBack();
      expect(field()).toHaveDisplayValue("");
    },
  ],
])("after a lost answer, stops saying the story may be published after %s", async (_, end) => {
  const memory = memoryApi();
  memory.queue("publishStory", refused({ kind: "unreachable" }));
  await renderWriter(memory);
  await write();
  await fireEvent.press(publishButton(en["storyWriter.publish"]));
  expect(screen.getByTestId("story-unanswered")).toBeOnTheScreen();
  await end(memory);
  expect(screen.queryByTestId("story-unanswered")).toBeNull();
});

it("shows another account none of the story the last one wrote", async () => {
  const first = await renderWriter();
  await write();
  endStores(first.api);
  await renderWriter();
  expect(field()).toHaveDisplayValue("");
});

describe("a mention", () => {
  const B = "b".repeat(32);
  const people = () =>
    memoryApi({
      profiles: new Map([
        [OWN, profileOf(OWN, "quill", "Quill")],
        [B, profileOf(B, "aurelia", "Aurelia")],
      ]),
    });
  const handleField = () => screen.getByLabelText(en["storyWriter.mention.label"]);
  const name = async (handle: string) => {
    await fireEvent.changeText(handleField(), handle);
    await fireEvent.press(publishButton(en["storyWriter.mention.add"]));
  };

  it("names the person whose handle the hub knows, and publishes nothing while a handle waits", async () => {
    const memory = await renderWriter(people());
    await write();
    await name("nobody");
    expect(await screen.findByText(en["organisations.error.unknownHandle"])).toBeOnTheScreen();
    expect(publishButton(en["storyWriter.publish"])).toBeDisabled();
    expect(screen.getByText(en["storyWriter.mention.open"])).toBeOnTheScreen();
    await name("quill");
    expect(await screen.findByText(en["storyWriter.mention.own"])).toBeOnTheScreen();
    await name(" @Aurelia");
    expect(await screen.findByTestId("story-mention")).toHaveTextContent(/Aurelia.*@aurelia/);
    expect(screen.queryByText(en["storyWriter.mention.open"])).toBeNull();
    await fireEvent.press(publishButton(en["storyWriter.publish"]));
    expect(await screen.findByText("stories screen")).toBeOnTheScreen();
    expect(memory.world.stories.get(OWN)).toMatchObject([{ mentioned: B }]);
    await comeBack();
    expect(handleField()).toHaveDisplayValue("");
  });

  it("names nobody by an answer for a handle that was changed meanwhile", async () => {
    const memory = people();
    const answer = deferred<Outcome<PublicProfile | null>>();
    memory.queue("readProfileByHandle", answer.promise);
    await renderWriter(memory);
    await name("aurelia");
    await fireEvent.changeText(handleField(), "aurelia2");
    await act(async () => answer.resolve({ ok: true, value: profileOf(B, "aurelia", "Aurelia") }));
    expect(screen.queryByTestId("story-mention")).toBeNull();
    expect(handleField()).toHaveDisplayValue("aurelia2");
  });

  it("says that the story cannot mention the person, and signs it anew once the mention is gone", async () => {
    const memory = people();
    memory.queue("publishStory", refused({ kind: "mention_refused" }));
    await renderWriter(memory);
    await write();
    await name("aurelia");
    await screen.findByTestId("story-mention");
    await fireEvent.press(publishButton(en["storyWriter.publish"]));
    expect(await screen.findByText(en["storyWriter.mention.refused"])).toBeOnTheScreen();
    await fireEvent.press(publishButton(en["storyWriter.mention.remove"]));
    expect(handleField()).toBeOnTheScreen();
    await fireEvent.press(publishButton(en["storyWriter.publish"]));
    expect(await screen.findByText("stories screen")).toBeOnTheScreen();
    expect(memory.world.stories.get(OWN)).toMatchObject([{ id: "story-2", mentioned: null }]);
  });
});

describe("a photo", () => {
  const DESCRIPTION = "Description of Photo 1 of 1";
  const hill = { name: "hill.png", blob: new Blob([png(160, 120, 1)]) };

  async function renderWithPhotos() {
    const photos = memoryPhotos();
    const memory = await renderWriter(memoryApi({}, { photos: photos.kit }));
    return { memory, photos };
  }

  const add = () => fireEvent.press(publishButton(en["storyWriter.addPhoto"]));

  it("shows the copy in the viewer's frame, takes its description, and publishes it without the text", async () => {
    const { memory, photos } = await renderWithPhotos();
    await write();
    photos.pick(hill);
    await add();
    const describe = await screen.findByLabelText(DESCRIPTION);
    expect(screen.queryByLabelText(en["storyWriter.label"])).toBeNull();
    expect(screen.getByText(/One photo has no description yet/)).toBeOnTheScreen();
    await fireEvent.changeText(describe, "a".repeat(1501));
    expect(publishButton(en["storyWriter.publish"])).toBeDisabled();
    await fireEvent.changeText(describe, " A green hill. ");
    expect(screen.queryByText(/no description yet/)).toBeNull();
    const shown = within(screen.getByTestId("story-preview")).getByLabelText("A green hill.");
    expect(JSON.stringify(shown)).toContain(photos.made[0]);
    await fireEvent.press(publishButton(en["storyWriter.publish"]));
    expect(await screen.findByText("stories screen")).toBeOnTheScreen();
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["storyWriter.published"]);
    // The whole height of a photo 160 by 120, in the 9:16 frame.
    expect(memory.imageStoryRuns[0]?.photo).toMatchObject({ aspect: 4, width: 68, height: 120 });
    expect(memory.world.stories.get(OWN)).toMatchObject([
      { content: { kind: "image", image: { altText: "A green hill." } } },
    ]);
  });

  it("lays words over the photo at the place the person picks, and says what is wrong with them at their field", async () => {
    const { memory, photos } = await renderWithPhotos();
    photos.pick(hill);
    await add();
    const field = await screen.findByLabelText(en["storyWriter.words.label"]);
    expect(screen.queryByTestId("story-preview-words")).toBeNull();
    expect(screen.queryByRole("button", { name: en["storyWriter.words.change"] })).toBeNull();
    await fireEvent.changeText(field, "a".repeat(121));
    expect(screen.getByText(/^1 character too many/)).toBeOnTheScreen();
    expect(publishButton(en["storyWriter.publish"])).toBeDisabled();
    await fireEvent.changeText(field, " Up here. ");
    await fireEvent.press(publishButton(en["storyWriter.words.change"]));
    await fireEvent.press(publishButton(en["storyWriter.words.top"]));
    expect(screen.getByText("Place of the text: top")).toBeOnTheScreen();
    const laid = screen.getByTestId("story-preview-words");
    expect(laid).toHaveTextContent("Up here.");
    expect(laid).toHaveStyle({ justifyContent: "flex-start" });
    memory.imageStorySteps({
      kind: "refused",
      problem: { kind: "story_words", code: "invalid_characters" },
      signed: true,
    });
    await fireEvent.press(publishButton(en["storyWriter.publish"]));
    expect(await screen.findByText(en["storyWriter.error.characters"])).toBeOnTheScreen();
    expect(screen.queryByTestId("story-problem")).toBeNull();
    await fireEvent.press(publishButton(en["storyWriter.publish"]));
    expect(await screen.findByText("stories screen")).toBeOnTheScreen();
    // Signed anew: the hub never takes the words it refused.
    expect(memory.world.stories.get(OWN)).toMatchObject([
      { id: "story-2", content: { words: { place: "top", text: "Up here." } } },
    ]);
  });

  it("says why it did not take a file, and brings the text back when the photo goes", async () => {
    const { photos } = await renderWithPhotos();
    await write();
    photos.pick({ name: "notes.txt", blob: new Blob(["A list"]) });
    await add();
    expect(await screen.findByTestId("story-refused")).toHaveTextContent(
      "notes.txt is not a photo the app can read. Choose a JPEG, PNG or WebP photo.",
    );
    expect(field()).toHaveDisplayValue(WORDS);
    photos.pick(hill);
    await add();
    await fireEvent.press(
      await screen.findByRole("button", { name: en["storyWriter.removePhoto"] }),
    );
    expect(field()).toHaveDisplayValue(WORDS);
    expect(screen.queryByTestId("story-refused")).toBeNull();
  });

  it("says why it waits, and opens the own stories after Try now", async () => {
    const { memory, photos } = await renderWithPhotos();
    photos.pick(hill);
    await add();
    await screen.findByLabelText(DESCRIPTION);
    memory.imageStorySteps({ kind: "retry", reason: "unavailable", after: 60, signed: false });
    await fireEvent.press(publishButton(en["storyWriter.publish"]));
    expect(screen.getByText(en["compose.wait.unavailable"])).toBeOnTheScreen();
    expect(screen.getByText(/The app tries again at/)).toBeOnTheScreen();
    await fireEvent.press(publishButton(en["compose.tryNow"]));
    expect(await screen.findByText("stories screen")).toBeOnTheScreen();
  });

  it("has no button where the platform cannot pick", async () => {
    await renderWriter();
    expect(screen.queryByRole("button", { name: en["storyWriter.addPhoto"] })).toBeNull();
  });
});
