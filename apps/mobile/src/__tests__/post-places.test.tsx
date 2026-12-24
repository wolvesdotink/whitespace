// Where one's own post shows: the choice of the pages, what stands there
// before anything is sent, what the hub is asked to keep, and the own posts
// in one project.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { PostPlacesScreen } from "../places/PostPlacesScreen";
import { ProjectPostsScreen } from "../places/ProjectPostsScreen";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import type { AccountApi, PostPlaces } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { deferred, memoryApi, OWN, refused, textPost } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

jest.mock("../members/offered", () => ({ PROJECTS_OFFERED: true, VOICES_OFFERED: true }));

const en = MESSAGES.en;
const POST = "1".repeat(64);
const STUDIO = "a1".repeat(16);
const SHIFT = "b1".repeat(16);
const PROFILE: PostPlaces = { organisation: null, project: null, onTimeline: true };

/** An own post at `places`, a verified organisation and a private project the account is in. */
function hub(places = PROFILE) {
  const memory = memoryApi({
    posts: new Map([[OWN, [{ ...textPost(POST, OWN, "Dusk", 1), places }]]]),
  });
  const shared = { description: "", invitations: [] };
  const studio = {
    ...shared,
    name: "Studio North",
    members: [{ account: OWN, role: "member" as const }],
    legalNotice: { entity: "Mira North", address: "1 Quay Street", contact: "421 555" },
    website: "https://studio.north.example",
    verifiedAt: 1,
  };
  const shift = {
    ...shared,
    name: "Night Shift",
    members: [{ account: OWN, role: "contributor" as const }],
    publicAt: 1_800_000_000,
    isPublic: false,
  };
  memory.world.organisations.set(STUDIO, studio);
  memory.world.projects.set(SHIFT, shift);
  return { memory, studio, shift };
}

async function open({ memory }: ReturnType<typeof hub>) {
  await renderScreens(memory.api, { index: () => <PostPlacesScreen api={memory.api} id={POST} /> });
  await screen.findByRole("checkbox", { name: en["places.profile"] });
}
const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const save = () => press(en["places.save"]);
const meaning = (kind: "organisation" | "project") => screen.findByTestId(`meaning-${kind}`);
const sent = ({ memory }: ReturnType<typeof hub>) =>
  memory.requests.filter((request) => request.startsWith("PUT"));
const put = (places: PostPlaces) => `PUT /posts/${POST}/pages ${JSON.stringify(places)}`;

it.each([
  [PROFILE, null],
  [{ ...PROFILE, organisation: STUDIO }, "Attached to an organisation's page and on your profile."],
  // A private project hides the post on the profile, and the list does not know which one is private.
  [{ ...PROFILE, project: SHIFT }, /^In a project\.$/],
  [{ ...PROFILE, onTimeline: false }, en["places.nowhere"]],
])(
  "says on the profile tab where a post at %j shows, and leads to the choice",
  async (at, said) => {
    const { api } = hub(at).memory;
    await renderScreens(api, { index: () => <OwnProfileScreen api={api} /> });
    await press(en["postMenu.label"]);
    expect(screen.getByRole("link", { name: en["places.title"] })).toBeOnTheScreen();
    const line = screen.queryByTestId("post-places");
    if (said === null) expect(line).toBeNull();
    else expect(line).toHaveTextContent(said);
    // The hub serves nothing under a post that nobody else reads.
    for (const under of ["likers.open", "comments.open"] as const)
      expect(screen.queryAllByRole("link", { name: en[under] })).toHaveLength(
        said === en["places.nowhere"] ? 0 : 1,
      );
  },
);

it("puts a post on the page of an organisation, after saying who sees it and who takes it off", async () => {
  const world = hub();
  await storesFor(world.memory.api).ownPosts.load();
  await open(world);
  expect(screen.getByRole("button", { name: en["places.save"] })).toBeDisabled();
  await press(en["places.changeOrganisation"]);
  await press("Studio North");
  expect(await meaning("organisation")).toHaveTextContent(/Everyone sees.*owners and admins of/);
  expect(sent(world)).toEqual([]);
  await save();
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  const places = { ...PROFILE, organisation: STUDIO };
  expect(sent(world)).toEqual([put(places)]);
  expect(storesFor(world.memory.api).ownPosts.getSnapshot().items[0]).toMatchObject({ places });
});

it("warns that a post on the page of an organisation tells a membership the person hides", async () => {
  const world = hub();
  world.memory.world.organisations.set(STUDIO, {
    ...world.studio,
    members: [{ account: OWN, role: "member", hidden: true }],
  });
  await open(world);
  await press(en["places.changeOrganisation"]);
  await press("Studio North");
  expect(await meaning("organisation")).toHaveTextContent(new RegExp(en["places.hiddenMember"]));
});

it("says of a private project that nobody else sees the post, and from which day everyone does", async () => {
  await open(hub());
  await press(en["places.changeProject"]);
  await press("Night Shift");
  expect(await meaning("project")).toHaveTextContent(
    /Only the members.*nobody sees it anywhere else.*From January 15, 2027/,
  );
  expect(screen.getByText(en["places.hidden"])).toBeOnTheScreen();
  expect(screen.queryByText(en["places.profileMeans"])).toBeNull();
});

it.each([
  [
    "the project that stood there at first",
    async () => {
      await press(en["places.changeProject"]);
      await press("Night Shift");
      await meaning("project");
    },
    { ...PROFILE, project: SHIFT },
  ],
  [
    "the profile",
    () => fireEvent.press(screen.getByRole("checkbox", { name: en["places.profile"] })),
    { ...PROFILE, onTimeline: false },
  ],
])(
  "sends after a lost answer only what the form shows once %s was pressed",
  async (_, choose, at) => {
    const world = hub({ ...PROFILE, project: SHIFT });
    world.memory.queue("placePost", refused({ kind: "unreachable" }));
    await open(world);
    await press(en["places.changeProject"]);
    await press(en["places.none"]);
    await save();
    expect(await screen.findByRole("button", { name: en["common.tryAgain"] })).toBeOnTheScreen();
    await choose();
    expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
    await save();
    await waitFor(() => expect(sent(world)).toEqual([put(PROFILE), put(at)]));
  },
);

it("offers no repeat once the hub refused what was sent again after a lost answer", async () => {
  const world = hub({ ...PROFILE, project: SHIFT });
  world.memory.queue("placePost", refused({ kind: "unreachable" }));
  world.memory.queue("placePost", refused({ kind: "not_placed", why: "not_public" }));
  await open(world);
  await press(en["places.changeProject"]);
  await press(en["places.none"]);
  await save();
  await screen.findByText(en["problem.unreachable"]);
  await press(en["common.tryAgain"]);
  expect(await screen.findByText(en["places.error.public"])).toBeOnTheScreen();
  expect(await meaning("project")).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
});

it("saves nothing while a picked page is still being read", async () => {
  const world = hub({ ...PROFILE, onTimeline: false });
  await open(world);
  await fireEvent.press(screen.getByRole("checkbox", { name: en["places.profile"] }));
  expect(screen.getByTestId("becomes-public")).toHaveTextContent(en["places.after.author"]);
  const read = deferred<Awaited<ReturnType<AccountApi["projects"]["read"]>>>();
  world.memory.queue("projects.read", read.promise);
  await press(en["places.changeProject"]);
  await press("Night Shift");
  expect(screen.getByRole("button", { name: en["places.save"] })).toBeDisabled();
  await act(async () => read.resolve(refused({ kind: "unreachable" })));
  expect(screen.getByRole("button", { name: en["places.save"] })).toBeEnabled();
});

it("warns before a post leaves a private project for places everyone sees", async () => {
  const world = hub({ ...PROFILE, project: SHIFT });
  await open(world);
  expect(screen.queryByTestId("becomes-public")).toBeNull();
  await press(en["places.changeProject"]);
  await press(en["places.none"]);
  expect(screen.getByTestId("becomes-public")).toHaveTextContent(/everyone sees it/);
  await fireEvent.press(screen.getByRole("checkbox", { name: en["places.profile"] }));
  expect(screen.queryByTestId("becomes-public")).toBeNull();
  expect(screen.getByText(en["places.nowhere"])).toBeOnTheScreen();
  await save();
  await waitFor(() => expect(sent(world)).toEqual([put({ ...PROFILE, onTimeline: false })]));
});

it("does not choose an organisation whose page is not public, and says why", async () => {
  const world = hub();
  Object.assign(world.studio, { verifiedAt: undefined });
  await open(world);
  await press(en["places.changeOrganisation"]);
  await press("Studio North");
  expect(await screen.findByText(en["places.error.public"])).toBeOnTheScreen();
  expect(screen.queryByTestId("meaning-organisation")).toBeNull();
});

it("offers no archived project", async () => {
  const world = hub();
  Object.assign(world.shift, { archived: true });
  await open(world);
  await screen.findByRole("button", { name: en["places.changeOrganisation"] });
  expect(screen.queryByRole("button", { name: en["places.changeProject"] })).toBeNull();
});

it("takes a post off a page the account left and cannot see", async () => {
  const world = hub({ ...PROFILE, organisation: STUDIO, project: SHIFT });
  world.shift.members = [];
  await open(world);
  expect(await meaning("project")).toHaveTextContent(en["places.left"]);
  await press(en["places.changeProject"]);
  await press(en["places.none"]);
  // It may have been a private one, which hid the post everywhere else.
  expect(screen.getByTestId("becomes-public")).toHaveTextContent(en["places.after.unknown"]);
  expect(screen.getByRole("button", { name: en["places.changeProject"] })).toBeOnTheScreen();
  await save();
  await waitFor(() => expect(sent(world)).toEqual([put({ ...PROFILE, organisation: STUDIO })]));
});

it("says why the hub refused, and shows where the post stands", async () => {
  const world = hub({ ...PROFILE, project: SHIFT });
  world.memory.queue("placePost", refused({ kind: "not_placed", why: "no_member" }));
  await open(world);
  await press(en["places.changeOrganisation"]);
  await press("Studio North");
  // Its page is not public any more, and the project was archived.
  Object.assign(world.studio, { verifiedAt: undefined });
  Object.assign(world.shift, { archived: true });
  await save();
  expect(await screen.findByText(en["places.error.member"])).toBeOnTheScreen();
  expect(screen.queryByTestId("meaning-organisation")).toBeNull();
  expect(await meaning("project")).toHaveTextContent(/you cannot put it back/);
});

it("does not say that everyone sees a post left only on a page that is not public", async () => {
  const world = hub({ organisation: STUDIO, project: SHIFT, onTimeline: false });
  Object.assign(world.studio, { verifiedAt: undefined });
  await open(world);
  await press(en["places.changeProject"]);
  await press(en["places.none"]);
  expect(screen.queryByTestId("becomes-public")).toBeNull();
  expect(screen.getByText(en["places.nowhere"])).toBeOnTheScreen();
});

it("reads again after a failed read, and says when the post is gone", async () => {
  const world = hub();
  world.memory.queue("readPosts", refused({ kind: "unreachable" }));
  const { api } = world.memory;
  await renderScreens(api, { index: () => <PostPlacesScreen api={api} id={"2".repeat(64)} /> });
  await screen.findByText(en["problem.unreachable"]);
  await press(en["common.tryAgain"]);
  expect(await screen.findByText(en["problem.postGone"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
});

describe("the own posts in a project", () => {
  const openPosts = async ({ memory }: ReturnType<typeof hub>) =>
    renderScreens(memory.api, {
      index: () => <ProjectPostsScreen api={memory.api} id={SHIFT} />,
    });
  const takeOut = async () => {
    await press(en["postMenu.label"]);
    await press(en["projectPosts.takeOut"]);
  };

  it("lists them alone, however far down, and out of a private one they show nowhere", async () => {
    const world = hub({ ...PROFILE, project: SHIFT });
    const found = world.memory.world.posts.get(OWN) ?? [];
    const other = { ...textPost("2".repeat(64), OWN, "Dawn", 2), places: PROFILE };
    const page = (posts: typeof found, nextCursor: string | null) =>
      ({ ok: true, value: { posts, nextCursor } }) as const;
    world.memory.queue("readPosts", page([other], "0"));
    await openPosts(world);
    expect(await screen.findByText("Dusk")).toBeOnTheScreen();
    expect(screen.queryByText("Dawn")).toBeNull();
    await takeOut();
    expect(screen.getByTestId("confirm-question")).toHaveTextContent(/only you see it/);
    await press(en["projectPosts.takeOut"]);
    expect(await screen.findByText(en["projectPosts.none"])).toBeOnTheScreen();
    expect(sent(world)).toEqual([put({ ...PROFILE, onTimeline: false })]);
  });

  it("leaves a post of a public one where else it shows", async () => {
    const world = hub({ ...PROFILE, project: SHIFT });
    Object.assign(world.shift, { isPublic: true });
    await openPosts(world);
    await takeOut();
    expect(screen.getByTestId("confirm-question")).toHaveTextContent(/stays where else/);
    await press(en["projectPosts.takeOut"]);
    await waitFor(() => expect(sent(world)).toEqual([put(PROFILE)]));
  });

  it("offers no post while the list is read again, which may say that it shows elsewhere now", async () => {
    const world = hub({ ...PROFILE, project: SHIFT });
    Object.assign(world.shift, { isPublic: true });
    await storesFor(world.memory.api).ownPosts.load();
    // Meanwhile the author took it off the profile on another device.
    const now = { ...PROFILE, project: SHIFT, onTimeline: false };
    const read = deferred<Awaited<ReturnType<AccountApi["readPosts"]>>>();
    world.memory.queue("readPosts", read.promise);
    await openPosts(world);
    expect(await screen.findByText(en["timeline.loading"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["postMenu.label"] })).toBeNull();
    const posts = [{ ...textPost(POST, OWN, "Dusk", 1), places: now }];
    await act(async () => read.resolve({ ok: true, value: { posts, nextCursor: null } }));
    await takeOut();
    await press(en["projectPosts.takeOut"]);
    await waitFor(() => expect(sent(world)).toEqual([put({ ...now, project: null })]));
  });

  it("does not say that there are none while a page could not be read", async () => {
    const world = hub();
    world.memory.queue("readPosts", {
      ok: true,
      value: { posts: [], nextCursor: "0" },
    });
    world.memory.queue("readPosts", refused({ kind: "unreachable" }));
    await openPosts(world);
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    expect(screen.queryByText(en["projectPosts.none"])).toBeNull();
    await press(en["common.tryAgain"]);
    expect(await screen.findByText(en["projectPosts.none"])).toBeOnTheScreen();
  });
});
