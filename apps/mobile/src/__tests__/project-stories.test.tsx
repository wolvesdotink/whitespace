// The stories in a project, of several authors: how a reader gets there, whose
// each one is, and what its author, a member and the project's owner can do.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { Share, Text } from "react-native";
import StoriesRoute from "../app/account-stories/[account]";
import { FeedScreen } from "../feed/FeedScreen";
import type { Role } from "../projects/api";
import { ProjectPageScreen } from "../projects/ProjectPageScreen";
import { ProjectScreen } from "../projects/ProjectScreen";
import type { AccountApi, Story } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { StoriesScreen } from "../stories/StoriesScreen";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

let mockOffered = true;
jest.mock("../members/offered", () => ({
  get PROJECTS_OFFERED() {
    return mockOffered;
  },
}));
let mockApi: AccountApi;
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => mockApi }));
beforeEach(() => {
  mockOffered = true;
  Object.assign(process.env, { EXPO_PUBLIC_WEB_APP_URL: "https://app.example" });
});

const en = MESSAGES.en;
const ID = "1".repeat(32);
const [MIRA, NOA, NORTH] = ["b".repeat(32), "c".repeat(32), "9".repeat(32)] as const;
const NOW = 1_800_000_000;
/** The project went public an hour ago. */
const PUBLIC_AT = NOW - 3600;

const story = (id: string, account: string, ago: number): Story => ({
  ...{ id, account, content: { kind: "text", text: `Text of ${id}.` }, language: "en" },
  ...{ paidPartnership: false, cameBackAt: null, mentioned: null },
  publishedAt: NOW - ago,
  expiresAt: NOW - ago + 86_400,
});

/** Three stories, the oldest from before the project was public. `role` is the reader's, if they are in it. */
function hub(role: Role | null, isPublic = true) {
  return memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, profileOf(MIRA, "mira", "Mira")],
      [NOA, profileOf(NOA, "noa", "Noa")],
    ]),
    projects: new Map([
      [
        ID,
        {
          ...{ name: "Night Atlas", description: "", invitations: [] },
          ...(isPublic && { isPublic, publicAt: PUBLIC_AT }),
          members: role === null ? [] : [{ account: OWN, role }],
        },
      ],
    ]),
    stories: new Map([
      [ID, [story("s1", MIRA, 7200), story("s2", OWN, 600), story("s3", NOA, 60)]],
    ]),
    time: NOW,
  });
}
/** Opens the stories from an address that claims a role the reader does not have. */
const view = async (memory: ReturnType<typeof hub>) => {
  mockApi = memory.api;
  const address = `/account-stories/${ID}?of=project&role=owner`;
  await renderScreens(mockApi, { "account-stories/[account]": StoriesRoute }, address);
  await screen.findByTestId("story-author");
};
const button = (name: string) => screen.queryByRole("button", { name });
const press = async (name: string) => fireEvent.press(screen.getByRole("button", { name }));
const by = (name: string) =>
  `Story by ${inSentence(name)}, in the project ${inSentence("Night Atlas")}.`;
const takeOff = en["stories.project.takeOff"];
const more = en["stories.more"];

it("says whose each story is, and offers what goes with its author", async () => {
  const memory = hub("contributor");
  await view(memory);
  expect(memory.requests).toContain(`GET /stories/by-project/${ID}`);
  const { announcer, seen } = storesFor(memory.api);
  const said = jest.spyOn(announcer, "say");
  const saw = jest.spyOn(seen, "saw");
  const counted = jest.spyOn(memory.api, "readOwnViews");
  expect(screen.getByTestId("story-author")).toHaveTextContent(by("Mira"));
  // From before the project was public: only its members read it.
  expect(screen.queryByTestId("share")).toBeNull();
  expect(button(en["stories.delete"])).toBeNull();
  await press(more);
  expect(button(takeOff)).toBeNull();
  expect(button(`Report the story by ${inSentence("Mira")}`)).toBeOnTheScreen();

  await press(en["stories.next"]);
  expect(screen.getByTestId("story-author")).toHaveTextContent(by("Quill"));
  expect(said).toHaveBeenCalledWith("stories.project.shown", {
    name: inSentence("Quill"),
    ago: "10 minutes ago",
  });
  expect(button(en["stories.delete"])).toBeOnTheScreen();
  expect(screen.getByTestId("share")).toBeOnTheScreen();
  expect(counted).toHaveBeenCalledWith("stories", "s2", undefined);
  await press(en["stories.next"]);
  expect(screen.getByTestId("story-author")).toHaveTextContent(by("Noa"));
  expect(button(en["stories.delete"])).toBeNull();
  expect(saw.mock.calls).toEqual([["stories", "s3"]]);
});

it("reports and shows no view of a story that only the members read", async () => {
  const memory = hub("contributor", false);
  const saw = jest.spyOn(storesFor(memory.api).seen, "saw");
  const counted = jest.spyOn(memory.api, "readOwnViews");
  await view(memory);
  await press(en["stories.next"]);
  expect(screen.getByTestId("story-author")).toHaveTextContent(by("Quill"));
  await press(en["stories.next"]);
  expect(screen.getByTestId("story-author")).toHaveTextContent(by("Noa"));
  expect(saw).not.toHaveBeenCalled();
  expect(counted).not.toHaveBeenCalled();
});

it("leaves out the stories of who the reader blocks, and the way to them if no other is there", async () => {
  const memory = hub("contributor");
  const { api, world } = memory;
  world.blocked = [MIRA, NOA];
  await view(memory);
  expect(screen.getByTestId("story-author")).toHaveTextContent(by("Quill"));
  expect(button(en["stories.previous"])).toBeNull();
  expect(memory.count(`GET /profiles/by-account/${MIRA}`)).toBe(0);

  await screen.unmount();
  world.stories.set(ID, [story("s1", MIRA, 7200)]);
  await renderScreens(api, { index: () => <ProjectScreen api={api} id={ID} /> });
  await waitFor(() => expect(memory.count(`GET /stories/by-project/${ID}`)).toBe(2));
  await screen.findByRole("link", { name: en["projectPosts.title"] });
  expect(screen.queryByRole("link", { name: en["stories.open"] })).toBeNull();
});

it("takes the way to them away once the only author is blocked on another page", async () => {
  const { api, world } = hub("contributor");
  world.stories.set(ID, [story("s1", MIRA, 7200), story("s3", NOA, 60)]);
  await renderScreens(api, { index: () => <ProjectScreen api={api} id={ID} /> });
  const way = { name: en["stories.open"] };
  expect(await screen.findByRole("link", way)).toBeOnTheScreen();
  const { blockStore } = storesFor(api);
  await act(async () => void (await blockStore.change(NOA, true)));
  expect(screen.getByRole("link", way)).toBeOnTheScreen();
  await act(async () => void (await blockStore.change(MIRA, true)));
  expect(screen.queryByRole("link", way)).toBeNull();
});

it("lets an admin take somebody's story off, after a question that names both", async () => {
  const memory = hub("admin", false);
  await view(memory);
  await press(more);
  await press(takeOff);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    `Take the story by ${inSentence("Mira")} off the project ${inSentence("Night Atlas")}?`,
    { exact: false },
  );
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", { name: takeOff }),
  );
  await waitFor(() => expect(screen.getByTestId("story-author")).toHaveTextContent(by("Quill")));
  expect(memory.requests).toContain(`DELETE /stories/s1/pages/${ID}`);
  expect(memory.requests.filter((sent) => /^DELETE \/stories\/\w+$/.test(sent))).toEqual([]);
  // Their own they delete. In a private project no story is to share.
  expect(button(takeOff)).toBeNull();
  expect(screen.queryByTestId("share")).toBeNull();
});

it("lets who acts for an organisation there read them and take one off in its name", async () => {
  const memory = hub(null, false);
  const { api, world } = memory;
  const project = world.projects.get(ID);
  if (project === undefined) throw new Error("no project");
  project.members = [{ account: NORTH, role: "owner" }];
  world.stories.get(ID)?.push(story("s4", NORTH, 30));
  world.organisations.set(NORTH, {
    ...{ name: "North", description: "", invitations: [] },
    members: [{ account: OWN, role: "owner" }],
  });
  await renderScreens(api, {
    index: () => <ProjectScreen api={api} id={ID} organisation={NORTH} />,
    "account-stories/[account]": () => (
      <StoriesScreen api={api} account={ID} inProject organisation={NORTH} />
    ),
  });
  await fireEvent.press(await screen.findByRole("link", { name: en["stories.open"] }));
  expect(screen).toHavePathnameWithParams(
    `/account-stories/${ID}?of=project&organisation=${NORTH}`,
  );
  expect(await screen.findByTestId("story-author")).toHaveTextContent(by("Mira"));
  await press(more);
  await press(takeOff);
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", { name: takeOff }),
  );
  await waitFor(() => expect(screen.getByTestId("story-author")).toHaveTextContent(by("Quill")));
  expect(memory.requests).toContain(`DELETE /stories/s1/pages/${ID}?organisation=${NORTH}`);
  // The organisation's own they delete, as from its page.
  await press(en["stories.next"]);
  await press(en["stories.next"]);
  await press(more);
  expect(button(takeOff)).toBeNull();
  await press(en["stories.delete"]);
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", { name: en["stories.delete"] }),
  );
  await waitFor(() =>
    expect(memory.requests).toContain(`DELETE /stories/s4?organisation=${NORTH}`),
  );
});

it("offers a member whom the organisation only named to take off no story of its own", async () => {
  const memory = hub(null, false);
  const { api, world } = memory;
  Object.assign(world.projects.get(ID) ?? {}, {
    members: [{ account: NORTH, role: "admin" }],
    named: { [NORTH]: [OWN] },
  });
  world.stories.set(ID, [story("s1", MIRA, 60), story("s4", NORTH, 30)]);
  world.organisations.set(NORTH, {
    ...{ name: "North", description: "", invitations: [] },
    members: [{ account: OWN, role: "member" }],
  });
  memory.queue("read", refused({ kind: "unreachable" }));
  await renderScreens(api, {
    index: () => <StoriesScreen api={api} account={ID} inProject organisation={NORTH} />,
  });
  // Without the role the screen could not say what may be done.
  await fireEvent.press(await screen.findByRole("button", { name: en["common.tryAgain"] }));
  expect(await screen.findByTestId("story-author")).toHaveTextContent(by("Mira"));
  await press(more);
  expect(button(takeOff)).toBeOnTheScreen();
  await press(en["stories.next"]);
  expect(screen.getByTestId("story-author")).not.toHaveTextContent(by("Mira"));
  await press(more);
  expect(button(takeOff)).toBeNull();
});

it("announces of one that was taken off that it is advertising", async () => {
  const memory = hub("contributor");
  const off = { ...story("s3", OWN, 60), takenOff: true, paidPartnership: true } as const;
  memory.world.stories.set(ID, [story("s2", OWN, 600), off]);
  await view(memory);
  const said = jest.spyOn(storesFor(memory.api).announcer, "say");
  await press(en["stories.next"]);
  expect(said).toHaveBeenCalledWith("stories.project.shownOffAdvertising", {
    ago: "1 minute ago",
    label: en["advertising.label"],
  });
});

it("tells its author that one was taken off, and shares it no more", async () => {
  const memory = hub("contributor");
  memory.world.stories.set(ID, [
    story("s2", OWN, 600),
    { ...story("s3", OWN, 60), takenOff: true },
  ]);
  await view(memory);
  const said = jest.spyOn(storesFor(memory.api).announcer, "say");
  const counted = jest.spyOn(memory.api, "readOwnViews");
  await press(en["stories.next"]);
  expect(screen.getByTestId("story-author")).toHaveTextContent(
    en["stories.project.off"].replace("{project}", inSentence("Night Atlas")),
  );
  expect(said).toHaveBeenCalledWith("stories.project.shownOff", { ago: "1 minute ago" });
  expect(counted).not.toHaveBeenCalled();
  expect(screen.queryByTestId("share")).toBeNull();
  expect(button(en["stories.delete"])).toBeOnTheScreen();
});

it("reads as everybody does for who is not in the project, and shares the way there", async () => {
  const shared = jest
    .spyOn(Share, "share")
    .mockResolvedValue({ action: "sharedAction", activityType: undefined });
  const memory = hub(null);
  await view(memory);
  expect(memory.requests).toContain(`GET /stories/by-account/${ID}`);
  expect(memory.requests).not.toContain(`GET /stories/by-project/${ID}`);
  expect(button(takeOff)).toBeNull();
  // The first press says that only people who are signed in can open it.
  await press(en["share.story"]);
  expect(await screen.findByTestId("share-said")).toBeOnTheScreen();
  await press(en["share.story"]);
  await waitFor(() => expect(shared).toHaveBeenCalledTimes(1));
  const address = `https://app.example/account-stories/${ID}?story=s1&of=project`;
  expect(shared.mock.calls[0]?.[0]).toEqual({ message: address });
});

it.each([
  ["its public page", null, `GET /stories/by-account/${ID}`],
  ["its page for members", "contributor", `GET /stories/by-project/${ID}`],
] as const)("leads to them from %s", async (_, role, request) => {
  const memory = hub(role);
  const { api } = memory;
  const Page = role === null ? ProjectPageScreen : ProjectScreen;
  await renderScreens(api, {
    index: () => <Page api={api} id={ID} />,
    "account-stories/[account]": () => <Text>stories</Text>,
  });
  await fireEvent.press(await screen.findByRole("link", { name: en["stories.open"] }));
  expect(screen).toHavePathnameWithParams(`/account-stories/${ID}?of=project`);
  expect(memory.requests).toContain(request);
});

it.each([true, false])(
  "has a followed project in the row if the build has them: %s",
  async (on) => {
    mockOffered = on;
    const memory = hub(null);
    const { api } = memory;
    memory.queue("readStoryRow", {
      ok: true,
      value: [
        { account: ID, newestStoryId: "s3", isProject: true },
        { account: MIRA, newestStoryId: "s4" },
      ],
    });
    await renderScreens(api, {
      index: () => <FeedScreen api={api} />,
      "account-stories/[account]": () => <Text>stories</Text>,
    });
    await screen.findByTestId(`story-${MIRA}`);
    const name = `${inSentence("Night Atlas")}, new story, open their stories`;
    if (!on) return expect(button(name)).toBeNull();
    await press(name);
    expect(screen).toHavePathnameWithParams(`/account-stories/${ID}?of=project`);
  },
);
