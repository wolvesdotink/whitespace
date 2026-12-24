// A story by an organisation: who sees who published it, that it goes out as
// the organisation's and the next one does not, and what a key that ended
// costs. How the choice itself works is in post-as.test.tsx.

import type { KeyKind } from "@whitespace/crypto";
import { png } from "@whitespace/crypto/test-png";
import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { Text } from "react-native";
import type { AccountValue } from "../session/deviceValue";
import type { Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { type Kept, NO_WORDS, storedWords } from "../state/keptWords";
import { storedFlag } from "../stories/publishedHere";
import { StoryWriter } from "../stories/StoryWriter";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, refused, textPost } from "../testing/memoryApi";
import { memoryPhotos } from "../testing/memoryPhotos";
import { memoryStorage } from "../testing/memoryStorage";
import { renderScreens } from "../testing/screens";

jest.mock("../members/offered", () => ({ PLACES_OFFERED: true, VOICES_OFFERED: true }));

const en = MESSAGES.en;
const NORTH = "a1".repeat(16);
const PUBLISH_AS = en["storyWriter.publishAs"].replace("{name}", inSentence("Studio North"));

async function open(kept?: AccountValue<Kept>, problem: Problem | null = null) {
  const memory = memoryApi(
    {
      posts: new Map([
        [NORTH, [{ ...textPost("1".repeat(64), NORTH, "Dusk", 1), language: "fr" }]],
      ]),
      organisations: new Map([
        [
          NORTH,
          {
            name: "Studio North",
            description: "",
            invitations: [],
            members: [{ account: OWN, role: "editor" as const }],
            legalNotice: { entity: "Mira North", address: "1 Quay Street", contact: "421 555" },
            website: "https://studio.north.example",
            verifiedAt: 1,
          },
        ],
      ]),
    },
    { photos: memoryPhotos().kit, ...(kept && { kept }) },
  );
  const held: readonly KeyKind[] = ["voice"];
  const value = { held, damaged: [], unfinished: false, replacing: false, exists: true };
  const keys = { problem };
  const read = async () =>
    keys.problem === null ? ({ ok: true, value } as const) : refused(keys.problem);
  const api = { ...memory.api, voice: { ...memory.api.voice, read } };
  await renderScreens(
    api,
    {
      "new-story": () => <StoryWriter api={api} published={storedFlag(undefined)} />,
      "account-stories/[account]": () => <Text>stories screen</Text>,
    },
    "/new-story",
  );
  await act(async () => {});
  return { memory, keys, draft: storesFor(api).storyDraft };
}

const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const write = async (words: string) =>
  fireEvent.changeText(await screen.findByLabelText(en["storyWriter.label"]), words);
const choose = async () => {
  await press(en["compose.changeVoice"]);
  await press("Studio North");
  await screen.findByTestId("meaning-voice");
};

it("is the organisation's, in its language, once the writer said who sees who published it, and the next one is not", async () => {
  const { memory, draft } = await open();
  await write("The ink is dry.");
  await choose();
  expect(screen.getByTestId("meaning-voice")).toHaveTextContent(
    /sees the story as one of .* As long as it is live, the owners and admins of .*Studio North.* see that you published it/,
  );
  expect(memory.requests.filter((request) => request.startsWith("PUT"))).toEqual([]);
  await press(PUBLISH_AS);
  expect(await screen.findByText("stories screen")).toBeOnTheScreen();
  // Where they can delete it, as every editor.
  expect(screen).toHavePathnameWithParams(`/account-stories/${NORTH}?role=editor`);
  expect(memory.world.stories.get(NORTH)).toMatchObject([{ account: NORTH, language: "fr" }]);
  expect(draft.getSnapshot()).toMatchObject({ text: "", voice: null });
});

it("with a photo leaves the text behind as the person's own", async () => {
  const { memory, draft } = await open();
  await write("For tomorrow.");
  await choose();
  await act(async () => draft.addPhoto({ name: "hill.png", blob: new Blob([png(160, 120, 1)]) }));
  await press(PUBLISH_AS);
  expect(await screen.findByText("stories screen")).toBeOnTheScreen();
  expect(memory.imageStoryRuns).toMatchObject([{ organisation: NORTH }]);
  expect(draft.getSnapshot()).toMatchObject({ text: "For tomorrow.", voice: null });
});

it("goes out signed anew if its key ended after an answer was lost", async () => {
  const { memory } = await open();
  await write("The ink is dry.");
  await choose();
  memory.queue("publishStory", refused({ kind: "unreachable" }));
  memory.queue("publishStory", refused({ kind: "voice", why: "key" }));
  await press(PUBLISH_AS);
  await press(en["common.tryAgain"]);
  expect(await screen.findByText("stories screen")).toBeOnTheScreen();
  expect(memory.requests.filter((request) => request.startsWith("PUT"))).toEqual([
    "PUT /stories/story-1",
    "PUT /stories/story-1",
    "PUT /stories/story-2",
  ]);
});

it("is kept for the organisation that was picked and could not be read, not as the person's own", async () => {
  const kept = storedWords(memoryStorage()).of(OWN);
  await open(kept, { kind: "unreachable" });
  await write("The ink is dry.");
  await press(en["compose.changeVoice"]);
  await press("Studio North");
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  expect(kept.read()?.["story"]).toMatchObject({ text: "The ink is dry.", voice: NORTH });
});

it("comes back for the same organisation after the phone ended the app, and does not go out before that is read", async () => {
  const kept = storedWords(memoryStorage()).of(OWN);
  kept.write({ story: { ...NO_WORDS, text: "The ink is dry.", voice: NORTH } });
  const { memory, keys, draft } = await open(kept, { kind: "unreachable" });
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  expect(screen.getByRole("button", { name: en["storyWriter.publish"] })).toBeDisabled();
  expect(await draft.publish("en", storedFlag(undefined))).toBe(false);
  keys.problem = null;
  await press(en["common.tryAgain"]);
  await screen.findByTestId("meaning-voice");
  memory.queue("publishStory", refused({ kind: "server" }));
  await press(PUBLISH_AS);
  await screen.findByRole("button", { name: en["common.tryAgain"] });
  expect(kept.read()?.["story"]).toMatchObject({ voice: NORTH });
  await act(async () => draft.end());
});
