// Writing a story for a project: who will see it stands there before anything
// is sent, it shows in the project alone, and its author learns that it was
// taken off.

import type { KeyKind } from "@whitespace/crypto";
import { png } from "@whitespace/crypto/test-png";
import { MESSAGES } from "@whitespace/i18n";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { createIntl } from "react-intl";
import { Text } from "react-native";
import type { Role } from "../organisations/api";
import { ProjectScreen } from "../projects/ProjectScreen";
import { storesFor } from "../state/accountStores";
import { ProjectStoryWriter } from "../stories/ProjectStoryWriter";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { memoryPhotos } from "../testing/memoryPhotos";
import { renderScreens } from "../testing/screens";

jest.mock("../members/offered", () => ({ PROJECTS_OFFERED: true, VOICES_OFFERED: true }));

const en = MESSAGES.en;
const ID = "1".repeat(32);
const NORTH = "9".repeat(32);
const NOW = 1_800_000_000;
const NAMES = { project: inSentence("Night Atlas"), name: inSentence("North") };
const intl = createIntl({ locale: "en", messages: en });
/** The sentence `id` for an author, the person or an organisation. */
const said = (id: "members" | "everyone" | "nobody" | "off", voice: "none" | "organisation") =>
  intl.formatMessage({ id: `storyWriter.project.${id}` }, { ...NAMES, voice });

type Shape = {
  readonly isPublic?: boolean;
  readonly pageDown?: boolean;
  readonly archived?: boolean;
};

/** The project, with the account in it, or with an organisation in which the account has the role `acting`. */
async function open(shape: Shape = {}, acting: Role | null = null) {
  const memory = memoryApi(
    {
      profiles: new Map([[OWN, profileOf(OWN, "quill", "Quill")]]),
      projects: new Map([
        [
          ID,
          {
            ...{ name: "Night Atlas", description: "", invitations: [], ...shape },
            members: [{ account: acting === null ? OWN : NORTH, role: "contributor" }],
            ...((acting === "member" || acting === "editor") && { named: { [NORTH]: [OWN] } }),
          },
        ],
      ]),
      organisations: new Map([
        [
          NORTH,
          {
            ...{ name: "North", description: "", invitations: [] },
            members: acting === null ? [] : [{ account: OWN, role: acting }],
            legalNotice: { entity: "North", address: "1 Quay Street", contact: "421 555" },
            website: "https://north.example",
            verifiedAt: 1,
          },
        ],
      ]),
      time: NOW,
    },
    { photos: memoryPhotos().kit },
  );
  const held: readonly KeyKind[] = ["voice"];
  const value = { held, damaged: [], unfinished: false, replacing: false, exists: true };
  const read = async () => ({ ok: true, value }) as const;
  const api = { ...memory.api, voice: { ...memory.api.voice, read } };
  const organisation = acting === null ? null : NORTH;
  await renderScreens(api, {
    // As in the app, a page stays mounted below the one that covers it.
    _layout: () => <Stack screenOptions={{ headerShown: false }} />,
    index: () => <ProjectScreen api={api} id={ID} organisation={organisation} />,
    "new-story": () => <ProjectStoryWriter api={api} id={ID} organisation={organisation} />,
    "account-stories/[account]": () => <Text>stories screen</Text>,
  });
  const project = memory.world.projects.get(ID);
  if (project === undefined) throw new Error("no project");
  return { memory, api, project };
}

const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const goToWriter = async () =>
  fireEvent.press(await screen.findByRole("link", { name: en["storyWriter.title"] }));
const write = async (words: string) =>
  fireEvent.changeText(await screen.findByLabelText(en["storyWriter.label"]), words);
const readers = () => screen.findByTestId("story-readers");
const sent = (requests: readonly string[]) => requests.filter((one) => one.startsWith("PUT"));

it("says that only the members will see it, and shows it in the project alone", async () => {
  const { memory, api } = await open();
  await goToWriter();
  expect(await readers()).toHaveTextContent(`${said("members", "none")}${said("off", "none")}`);
  await write("The ink is dry.");
  // The one for everybody is another draft.
  expect(storesFor(api).storyDraft.getSnapshot()).toMatchObject({ text: "", project: null });
  await press(en["storyWriter.publish"]);
  expect(await screen.findByText("stories screen")).toBeOnTheScreen();
  expect(screen).toHavePathnameWithParams(`/account-stories/${ID}?of=project`);
  expect(sent(memory.requests)).toEqual([`PUT /stories/story-1 into ${ID} for members`]);
  // The next one is for the same project.
  const next = storesFor(api).projectStories.all()[0]?.getSnapshot();
  expect(next).toMatchObject({ text: "", project: { id: ID } });
  // The page, which had no story when it opened, now leads to this one.
  await act(() => router.back());
  expect(await screen.findByRole("link", { name: en["stories.open"] })).toBeOnTheScreen();
});

it.each([
  ["everyone", { isPublic: true }],
  ["nobody", { isPublic: true, pageDown: true }],
] as const)("says who will see it in a project that is read by %s", async (who, shape) => {
  await open(shape);
  await goToWriter();
  expect(await readers()).toHaveTextContent(said(who, "none"), { exact: false });
});

it.each(["a text", "a photo"])(
  "says that the project of %s for the members went public, and sends it at the next press alone",
  async (what) => {
    const { memory, api } = await open();
    await goToWriter();
    await write("The ink is dry.");
    const problem = { kind: "story_not_placed", why: "now_public" } as const;
    if (what === "a photo") {
      const store = storesFor(api).projectStories.all()[0];
      const blob = new Blob([png(160, 120, 1)]);
      await act(async () => store?.addPhoto({ name: "hill.png", blob }));
      memory.imageStorySteps({ kind: "refused", problem, signed: true });
    } else memory.queue("publishStory", refused(problem));
    await press(en["storyWriter.publish"]);
    expect(await screen.findByText(en["storyWriter.error.nowPublic"])).toBeOnTheScreen();
    expect(await readers()).toHaveTextContent(said("everyone", "none"), { exact: false });
    expect(sent(memory.requests)).toEqual([`PUT /stories/story-1 into ${ID} for members`]);
    // What the writer read when it opened does not come back with another render.
    await act(() => router.setParams({ again: "1" }));
    expect(await readers()).toHaveTextContent(said("everyone", "none"), { exact: false });
    await press(en["storyWriter.publish"]);
    expect(await screen.findByText("stories screen")).toBeOnTheScreen();
    expect(sent(memory.requests).slice(1)).toEqual([`PUT /stories/story-2 into ${ID}`]);
  },
);

it.each(["a photo that waits to be sent again", "a text that may have arrived"])(
  "sends %s to nobody but the members when the project goes public meanwhile",
  async (what) => {
    const { memory, api, project } = await open();
    const problem = { kind: "story_not_placed", why: "now_public" } as const;
    /** Whether each try was for the members alone. */
    const tries = () =>
      what.startsWith("a photo")
        ? memory.imageStoryRuns.map((run) => run.project?.membersOnly)
        : sent(memory.requests).map((one) => one.endsWith("for members"));
    await goToWriter();
    await write("The ink is dry.");
    if (what.startsWith("a photo")) {
      const store = storesFor(api).projectStories.all()[0];
      const blob = new Blob([png(160, 120, 1)]);
      await act(async () => store?.addPhoto({ name: "hill.png", blob }));
      memory.imageStorySteps(
        { kind: "retry", reason: "network", after: 5, signed: false },
        { kind: "refused", problem, signed: true },
      );
    } else memory.queue("publishStory", refused({ kind: "unreachable" }), refused(problem));
    await press(en["storyWriter.publish"]);
    await waitFor(() => expect(tries()).toEqual([true]));
    await act(() => router.back());
    project.isPublic = true;
    await goToWriter();
    expect(await readers()).toHaveTextContent(said("members", "none"), { exact: false });
    if (what.startsWith("a photo")) await act(() => jest.advanceTimersByTimeAsync(60_000));
    else await press(en["common.tryAgain"]);
    expect(await screen.findByText(en["storyWriter.error.nowPublic"])).toBeOnTheScreen();
    expect(tries()).toEqual([true, true]);
  },
);

it.each(["admin", "editor"] as const)("is by the organisation whose %s writes it", async (role) => {
  const { memory } = await open({}, role);
  await goToWriter();
  expect(await readers()).toHaveTextContent(
    `${said("members", "organisation")}${said("off", "organisation")}`,
  );
  await write("The ink is dry.");
  await press(en["storyWriter.publishAs"].replace("{name}", NAMES.name));
  expect(await screen.findByText("stories screen")).toBeOnTheScreen();
  expect(screen).toHavePathnameWithParams(
    `/account-stories/${ID}?of=project&organisation=${NORTH}`,
  );
  expect(memory.world.stories.get(ID)).toMatchObject([{ account: NORTH }]);
});

it.each([
  ["who is named and no editor of the organisation", {}, "member"],
  ["a member of an archived project", { archived: true }, null],
] as const)("is not offered to %s", async (_, shape, acting) => {
  await open(shape, acting);
  await screen.findByRole("link", { name: en["membersPosts.title"] });
  expect(screen.queryByRole("link", { name: en["storyWriter.title"] })).toBeNull();
});

it("is not begun in an archived project by its address either", async () => {
  await open({ archived: true });
  await act(() => router.replace("/new-story"));
  expect(await screen.findByText(en["storyWriter.error.noMember"])).toBeOnTheScreen();
  expect(screen.queryByLabelText(en["storyWriter.label"])).toBeNull();
});

it("with a photo stays the organisation's for the text left behind", async () => {
  const { memory, api } = await open({}, "admin");
  await goToWriter();
  await write("For tomorrow.");
  const store = storesFor(api).projectStories.all()[0];
  await act(async () => store?.addPhoto({ name: "hill.png", blob: new Blob([png(160, 120, 1)]) }));
  await press(en["storyWriter.publishAs"].replace("{name}", NAMES.name));
  expect(await screen.findByText("stories screen")).toBeOnTheScreen();
  expect(memory.imageStoryRuns).toMatchObject([{ organisation: NORTH, project: { id: ID } }]);
  expect(store?.getSnapshot()).toMatchObject({ text: "For tomorrow.", voice: { id: NORTH } });
});

it("stays with its words where the hub takes no story of its author there any more", async () => {
  const { memory } = await open();
  memory.queue("publishStory", refused({ kind: "unreachable" }));
  memory.queue("publishStory", refused({ kind: "story_not_placed", why: "no_member" }));
  await goToWriter();
  await write("The ink is dry.");
  await press(en["storyWriter.publish"]);
  // It may be in the project, and not on the profile.
  expect(await screen.findByTestId("story-unanswered")).toHaveTextContent(
    en["storyWriter.project.mayBePublished"],
  );
  await press(en["common.tryAgain"]);
  expect(await screen.findByText(en["storyWriter.error.noMember"])).toBeOnTheScreen();
  expect(screen.getByLabelText(en["storyWriter.label"])).toHaveDisplayValue("The ink is dry.");
});
