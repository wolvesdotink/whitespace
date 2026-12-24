// A post by an organisation: who may choose it, what the composer says before
// anything is sent, and that no other post goes out in its name.

import type { KeyKind } from "@whitespace/crypto";
import { png } from "@whitespace/crypto/test-png";
import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { Text } from "react-native";
import { ComposeScreen } from "../compose/ComposeScreen";
import type { Role } from "../organisations/api";
import type { AccountValue } from "../session/deviceValue";
import type { Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { type Kept, NO_WORDS, storedWords } from "../state/keptWords";
import { inSentence } from "../testing/fixtures";
import { imagePost, memoryApi, OWN, photo, textPost } from "../testing/memoryApi";
import type { StoredOrganisation } from "../testing/memoryPages";
import { memoryPhotos } from "../testing/memoryPhotos";
import { memoryStorage } from "../testing/memoryStorage";
import { renderScreens } from "../testing/screens";

jest.mock("../members/offered", () => ({ PROJECTS_OFFERED: true, VOICES_OFFERED: true }));
jest.mock("expo-localization", () => ({
  ...jest.requireActual("expo-localization"),
  useLocales: () => [{ languageTag: "de-DE" }],
}));

const en = MESSAGES.en;
const NORTH = "a1".repeat(16);
const NAME = inSentence("Studio North");
const POST_AS = en["compose.postAs"].replace("{name}", NAME);

/** The composer of an editor of a verified organisation whose device holds the voice key. */
async function open({
  role = "editor",
  kept,
  problem = null,
}: {
  role?: Role;
  kept?: AccountValue<Kept>;
  problem?: Problem | null;
} = {}) {
  const photos = memoryPhotos();
  const newest = { ...textPost("1".repeat(64), NORTH, "Dusk", 1), language: "fr" };
  const studio: StoredOrganisation = {
    name: "Studio North",
    description: "",
    invitations: [],
    members: [{ account: OWN, role }],
    legalNotice: { entity: "Mira North", address: "1 Quay Street", contact: "421 555" },
    website: "https://studio.north.example",
    verifiedAt: 1,
  };
  const memory = memoryApi(
    { posts: new Map([[NORTH, [newest]]]), organisations: new Map([[NORTH, studio]]) },
    { photos: photos.kit, ...(kept && { kept }) },
  );
  const held: readonly KeyKind[] = ["voice"];
  const world = { studio, held, problem };
  const rest = { damaged: [], unfinished: false, replacing: false, exists: true };
  const read = async () =>
    world.problem === null
      ? ({ ok: true, value: { ...rest, held: world.held } } as const)
      : ({ ok: false, problem: world.problem } as const);
  const api = { ...memory.api, voice: { ...memory.api.voice, read } };
  await renderScreens(api, {
    index: () => <ComposeScreen api={api} />,
    "organisation-page/[organisation]": () => <Text>page of the organisation</Text>,
  });
  await act(async () => {});
  return { api, memory, photos, world, draft: storesFor(api).draft };
}

const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const write = () => fireEvent.changeText(screen.getByTestId("compose-text"), "Dawn");
const choose = async (name: string) => {
  await press(en["compose.changeVoice"]);
  await press(name);
};
const sent = ({ memory }: Awaited<ReturnType<typeof open>>) =>
  memory.requests.filter((request) => request.startsWith("PUT"));

it("is by the organisation, on its page alone and in its language, once the composer said who sees who published it", async () => {
  const opened = await open();
  await write();
  opened.draft.setLanguage("de");
  expect(screen.getByRole("button", { name: en["places.changeOrganisation"] })).toBeOnTheScreen();
  await choose("Studio North");
  expect(await screen.findByTestId("meaning-voice")).toHaveTextContent(
    /not that you wrote it\. The owners and admins of .*Studio North.* see that you published it/,
  );
  expect(screen.queryByRole("button", { name: en["places.changeOrganisation"] })).toBeNull();
  expect(screen.getByText(/Language: French/)).toBeOnTheScreen();
  expect(sent(opened)).toEqual([]);
  expect(opened.memory.count(`GET /organisations/${NORTH}`)).toBe(1);
  await press(POST_AS);
  expect(await screen.findByText("page of the organisation")).toBeOnTheScreen();
  expect(sent(opened)).toEqual([`PUT /posts/post-1 by ${NORTH}`]);
  expect(opened.memory.prepared.at(-1)?.language).toBe("fr");
  // The next one is the person's own again, in the language of their device.
  expect(opened.draft.getSnapshot()).toMatchObject({ voice: null, language: undefined });
});

it("takes the comments of the organisation's followers and members, by those words", async () => {
  const { memory } = await open();
  await write();
  await press(en["compose.changeComments"]);
  await press(en["comments.fromFollowers"]);
  expect(screen.getByText("Who can comment: your followers")).toBeOnTheScreen();
  await choose("Studio North");
  const chosen = "Who can comment: followers and members of the organisation";
  expect(await screen.findByText(chosen)).toBeOnTheScreen();
  await press(en["compose.changeComments"]);
  await press(en["comments.fromVoiceFollowers"]);
  await press(POST_AS);
  expect(await screen.findByText("page of the organisation")).toBeOnTheScreen();
  expect([...memory.world.commentsFrom.values()]).toEqual(["followers"]);
});

it("takes the place of the pages chosen for a post of one's own", async () => {
  const { draft } = await open();
  await press(en["places.changeOrganisation"]);
  await press("Studio North");
  await screen.findByTestId("meaning-organisation");
  await choose("Studio North");
  await screen.findByTestId("meaning-voice");
  await choose(en["compose.voiceYou"]);
  expect(draft.getSnapshot().pages.organisation).toBeNull();
  expect(screen.queryByTestId("meaning-voice")).toBeNull();
});

it("is not offered to somebody who may not publish for any organisation", async () => {
  await open({ role: "member" });
  await screen.findByRole("button", { name: en["places.changeOrganisation"] });
  expect(screen.queryByRole("button", { name: en["compose.changeVoice"] })).toBeNull();
});

type Opened = Awaited<ReturnType<typeof open>>;
const CHANGES = {
  role: ({ world: { studio } }: Opened) => {
    studio.members = [{ account: OWN, role: "member" }];
  },
  key: ({ world }: Opened) => {
    world.held = [];
  },
  not_public: ({ world: { studio } }: Opened) => {
    delete studio.verifiedAt;
  },
};

it.each(["role", "key", "not_public"] as const)(
  "says why it cannot be by the organisation (%s), and goes out for nobody else meanwhile",
  async (why) => {
    const opened = await open();
    await write();
    await press(en["compose.changeVoice"]);
    CHANGES[why](opened);
    await press("Studio North");
    expect(await screen.findByText(en[`compose.error.voice.${why}`])).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: en["compose.post"] })).toBeDisabled();
    expect(screen.getByText(en["compose.blocked.voice"])).toBeOnTheScreen();
    await choose(en["compose.voiceYou"]);
    expect(screen.getByRole("button", { name: en["compose.post"] })).toBeEnabled();
  },
);

it("stays a draft for the organisation after the hub refused the key of this device", async () => {
  const kept = storedWords(memoryStorage()).of(OWN);
  const { memory, draft } = await open({ kept });
  await write();
  await choose("Studio North");
  memory.publishSteps({ kind: "refused", code: "voice_key_ended" });
  await press(POST_AS);
  expect(await screen.findByText(en["compose.error.voice.key"])).toBeOnTheScreen();
  expect(draft.getSnapshot()).toMatchObject({ text: "Dawn", voice: { id: NORTH } });
  // Also on the disk, or the next start would make it a post of the person's own.
  expect(kept.read()?.["post"]).toMatchObject({ text: "Dawn", voice: NORTH });
});

it("comes back after the phone ended the app for the same organisation, and goes out only once that is read", async () => {
  const kept = storedWords(memoryStorage()).of(OWN);
  kept.write({ post: { ...NO_WORDS, text: "Dusk", language: "de", voice: NORTH } });
  const opened = await open({ kept, problem: { kind: "unreachable" } });
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  expect(screen.getByRole("button", { name: en["compose.post"] })).toBeDisabled();
  expect(await opened.draft.publish("en")).toBe(false);
  opened.world.problem = null;
  await press(en["common.tryAgain"]);
  await press(POST_AS);
  expect(await screen.findByText("page of the organisation")).toBeOnTheScreen();
  expect(sent(opened)).toEqual([`PUT /posts/post-1 by ${NORTH}`]);
  // The language they chose, not that of the organisation's posts.
  expect(opened.memory.prepared.at(-1)?.language).toBe("de");
});

it("is kept for the organisation that was picked and could not be read, not as the person's own", async () => {
  const kept = storedWords(memoryStorage()).of(OWN);
  await open({ kept, problem: { kind: "unreachable" } });
  await write();
  await choose("Studio North");
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  expect(kept.read()?.["post"]).toMatchObject({ text: "Dawn", voice: NORTH });
});

it("names the photo that the person already posted as themselves", async () => {
  const { memory, photos, draft } = await open();
  for (const seed of [1, 2]) {
    photos.pick({ name: `${seed}.png`, blob: new Blob([png(160, 120, seed)]) });
    await fireEvent.press(screen.getByTestId("compose-add-photos"));
    await waitFor(() => expect(draft.getSnapshot().photos[seed - 1]?.copy.kind).toBe("ready"));
  }
  const copy = draft.getSnapshot().photos[1]?.copy;
  const original = copy?.kind === "ready" ? copy.contentId : "";
  memory.world.posts.set(OWN, [imagePost("2".repeat(64), OWN, [photo(original)], 2)]);
  await choose("Studio North");
  expect(await screen.findByText(/already posted this yourself: photo 2\./)).toBeOnTheScreen();
});
