// Where one's own post shows: the choice of the pages, what stands there
// before anything is sent, what the hub is asked to keep, and the own posts
// in one project.

import { MESSAGES } from "@whitespace/i18n";
import { Stack } from "expo-router";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { ComposeScreen } from "../compose/ComposeScreen";
import { OrganisationPosts } from "../organisations/OrganisationPosts";
import { PostPlacesScreen } from "../places/PostPlacesScreen";
import { ProjectPostsScreen } from "../places/ProjectPostsScreen";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import type { AccountApi, AskedPlaces, Post, PostPlaces } from "../session/controller";
import type { AccountValue } from "../session/deviceValue";
import { storesFor } from "../state/accountStores";
import { type Kept, NO_WORDS, storedWords } from "../state/keptWords";
import { AREAS, deferred, memoryApi, OWN, refused, textPost } from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";
import { renderScreens } from "../testing/screens";

jest.mock("../members/offered", () => ({ PROJECTS_OFFERED: true, VOICES_OFFERED: true }));

const en = MESSAGES.en;
const POST = "1".repeat(64);
const STUDIO = "a1".repeat(16);
const SHIFT = "b1".repeat(16);
const PROFILE: PostPlaces = { organisation: null, project: null, onTimeline: true };

/** An own post at `places`, a verified organisation and a private project the account is in. */
function hub(
  places = PROFILE,
  readers: Extract<Post, { kind: "text" }>["readers"] = null,
  kept?: AccountValue<Kept>,
) {
  const memory = memoryApi(
    { posts: new Map([[OWN, [{ ...textPost(POST, OWN, "Dusk", 1), places, readers }]]]) },
    kept && { kept },
  );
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
const put = (places: AskedPlaces) => `PUT /posts/${POST}/pages ${JSON.stringify(places)}`;

it.each([
  [PROFILE, "everyone", null, { comments: 1, likers: 1 }],
  [
    { ...PROFILE, organisation: STUDIO },
    "everyone",
    "Attached to an organisation's page and on your profile.",
    { comments: 1, likers: 1 },
  ],
  // A private project hides the post on the profile. Its members can like it.
  [
    { ...PROFILE, project: SHIFT },
    "project",
    "In a project. Only its members see the post.",
    { comments: 0, likers: 1 },
  ],
  [{ ...PROFILE, onTimeline: false }, null, en["places.nowhere"], { comments: 0, likers: 0 }],
] as const)(
  "says on the profile tab where a post at %j shows and that %s reads it, and leads to the choice",
  async (at, readers, said, under) => {
    const { api } = hub(at, readers).memory;
    await renderScreens(api, { index: () => <OwnProfileScreen api={api} /> });
    await press(en["postMenu.label"]);
    expect(screen.getByRole("link", { name: en["places.title"] })).toBeOnTheScreen();
    const line = screen.queryByTestId("post-places");
    if (said === null) expect(line).toBeNull();
    else expect(line).toHaveTextContent(said);
    for (const kind of ["comments", "likers"] as const)
      expect(screen.queryAllByRole("link", { name: en[`${kind}.open`] })).toHaveLength(under[kind]);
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

it("changes the topic of a post in a private project at once, and after a lost answer shows the one the hub holds", async () => {
  const world = hub({ ...PROFILE, project: SHIFT }, "project");
  await open(world);
  expect(screen.getByText(en["topic.unset"])).toBeOnTheScreen();
  await press(en["topic.change"]);
  await press(en["topic.film"]);
  expect(await screen.findByText("Topic: Film")).toBeOnTheScreen();
  expect(sent(world)).toEqual([`PUT /posts/${POST}/topic film`]);
  // The hub took the change whose answer is lost.
  world.memory.queue("setTopic", refused({ kind: "unreachable" }));
  const post = { ...textPost(POST, OWN, "Dusk", 1), places: { ...PROFILE, project: SHIFT } };
  world.memory.world.posts.set(OWN, [{ ...post, topic: "music" }]);
  await press(en["topic.change"]);
  await press(en["topic.music"]);
  expect(await screen.findByText("Topic: Music")).toBeOnTheScreen();
});

it("says why the place of a post did not change, and shows the one the hub holds", async () => {
  const world = hub({ ...PROFILE, project: SHIFT }, "project");
  await open(world);
  expect(screen.getByText(en["area.unset"])).toBeOnTheScreen();
  world.memory.queue("setArea", refused({ kind: "area_removed" }));
  const area = AREAS.areas.find(({ id }) => id === "jp") ?? null;
  const post = { ...textPost(POST, OWN, "Dusk", 1), places: { ...PROFILE, project: SHIFT } };
  world.memory.world.posts.set(OWN, [{ ...post, area }]);
  await press(en["area.change"]);
  await fireEvent.changeText(await screen.findByTestId("area-search"), "leip");
  await press("Leipzig, Germany");
  expect(await screen.findByText(en["problem.areaRemoved"])).toBeOnTheScreen();
  expect(await screen.findByText("Place: Japan")).toBeOnTheScreen();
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
    { ...PROFILE, project: SHIFT, membersOnly: true as const },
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
  // Nor what stood there before, once that failed.
  await act(async () => read.resolve(refused({ kind: "unreachable" })));
  expect(screen.getByRole("button", { name: en["places.save"] })).toBeDisabled();
  await press(en["places.changeProject"]);
  await press(en["places.none"]);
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

describe("a post in the voice of an organisation", () => {
  const ATLAS = "c1".repeat(16);
  const putVoice = (places: AskedPlaces) =>
    `PUT /posts/${POST}/pages?organisation=${STUDIO} ${JSON.stringify(places)}`;

  /**
   * A post by the organisation at `places`, for a member of it with `role`. It is in a private
   * project, for which it named them if they are an editor, and in a public one, for which not.
   */
  async function openVoice(role: "admin" | "editor" | "member", places: PostPlaces) {
    const { memory, studio, shift } = hub();
    const { world, api } = memory;
    const post = { ...textPost(POST, STUDIO, "Doors open at eight", 1), places, readers: null };
    world.posts.set(STUDIO, [post]);
    world.organisations.set(STUDIO, { ...studio, members: [{ account: OWN, role }] });
    const members = [{ account: STUDIO, role: "contributor" as const }];
    const named = { [STUDIO]: role === "editor" ? [OWN] : [] };
    world.projects.set(SHIFT, { ...shift, members, named });
    world.projects.set(ATLAS, { ...shift, name: "Atlas", members, isPublic: true });
    await renderScreens(api, {
      // The list stays below the choice, as in the app.
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <OrganisationPosts api={api} organisation={STUDIO} />,
      "post-pages/[post]": () => <PostPlacesScreen api={api} id={POST} organisation={STUDIO} />,
    });
    await press(en["postMenu.label"]);
    return memory;
  }
  const lead = async () =>
    fireEvent.press(await screen.findByRole("link", { name: en["places.title"] }));
  const onPage = () => screen.queryByRole("checkbox", { name: /On the page of.*Studio North/ });

  it("goes to another of its projects by an admin, who reads first who sees it, and its list says so", async () => {
    const memory = await openVoice("admin", { ...PROFILE, project: ATLAS });
    await lead();
    await press(en["places.changeProject"]);
    await press("Night Shift");
    expect(await meaning("project")).toHaveTextContent(/Only the members of.*Night Shift.*as one/);
    expect(onPage()).toBeChecked();
    expect(screen.queryByRole("button", { name: en["places.changeOrganisation"] })).toBeNull();
    await save();
    expect(await screen.findByText("In a project.")).toBeOnTheScreen();
    const places = { ...PROFILE, project: SHIFT, membersOnly: true as const };
    expect(memory.requests.filter((request) => request.startsWith("PUT"))).toEqual([
      putVoice(places),
    ]);
    const lists = memory.requests.filter((request) => request.startsWith("GET /posts/own"));
    // As it opened, for the choice, and after the move.
    expect(lists).toHaveLength(3);
  });

  it("is taken out by an editor of the project it named them for, who decides nothing about its page", async () => {
    const memory = await openVoice("editor", { ...PROFILE, project: SHIFT, onTimeline: false });
    await lead();
    // Read as the organisation: the editor is no member of the project themselves.
    expect(await meaning("project")).toHaveTextContent(/Only the members of.*Night Shift/);
    await press(en["places.changeProject"]);
    expect(screen.queryByRole("button", { name: "Atlas" })).toBeNull();
    await press(en["places.none"]);
    expect(onPage()).toBeNull();
    expect(screen.getByText(en["places.voiceNowhere"])).toBeOnTheScreen();
    await save();
    const places = { ...PROFILE, onTimeline: false };
    await waitFor(() => expect(memory.requests).toContain(putVoice(places)));
  });

  it("stays where it is for an editor whom it did not name for its project, who reads who decides", async () => {
    const memory = await openVoice("editor", { ...PROFILE, project: ATLAS });
    memory.queue("projects.read", refused({ kind: "project", code: "organisation_not_found" }));
    await lead();
    expect(await screen.findByText(en["compose.error.voice.place"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["places.save"] })).toBeNull();
  });

  it("offers a member without a say no way to move it", async () => {
    await openVoice("member", PROFILE);
    expect(screen.queryByRole("link", { name: en["places.title"] })).toBeNull();
  });
});

describe("a new post", () => {
  const compose = async ({ memory }: ReturnType<typeof hub>) => {
    await renderScreens(memory.api, { index: () => <ComposeScreen api={memory.api} /> });
    await fireEvent.changeText(screen.getByTestId("compose-text"), "Dawn");
  };
  const post = () => screen.getByRole("button", { name: en["compose.post"] });
  const published = (id: string, pages: object) => `PUT /posts/${id} ${JSON.stringify(pages)}`;

  it("for a private project says that its members alone see it and what follows if it opens, and names it as it is published", async () => {
    const world = hub();
    Object.assign(world.shift, { publicAt: null });
    await compose(world);
    const read = deferred<Awaited<ReturnType<AccountApi["projects"]["read"]>>>();
    const project = await world.memory.api.projects.read(SHIFT);
    world.memory.queue("projects.read", read.promise);
    await press(en["places.changeProject"]);
    await press("Night Shift");
    expect(post()).toBeDisabled();
    expect(screen.getByText(en["compose.blocked.pages"])).toBeOnTheScreen();
    await act(async () => read.resolve(project));
    expect(await meaning("project")).toHaveTextContent(
      /Only the members.*nobody sees it anywhere else.*you hear of it 7 days before/,
    );
    expect(screen.queryByText(en["compose.alsoProfile"])).toBeNull();
    await fireEvent.press(post());
    const pages = {
      organisation: null,
      project: SHIFT,
      on_timeline: false,
      members_only: true,
    };
    await waitFor(() => expect(sent(world)).toEqual([published("post-1", pages)]));
    // The next one is for everyone again, unless the person says so.
    expect(storesFor(world.memory.api).draft.getSnapshot().pages.project).toBeNull();
  });

  it("for a project that a paid part takes public says that this comes without another notice", async () => {
    const world = hub();
    Object.assign(world.shift, { publicAt: null, publicWithPart: true });
    await compose(world);
    await press(en["places.changeProject"]);
    await press("Night Shift");
    const said = await meaning("project");
    expect(said).toHaveTextContent(/Only the members.*first paid part.*without another notice/);
    expect(said).not.toHaveTextContent(/7 days before/);
  });

  it("does not go out for everyone after the read of a picked project failed, until that is read or none is chosen", async () => {
    const world = hub();
    await compose(world);
    world.memory.queue("projects.read", refused({ kind: "unreachable" }));
    await press(en["places.changeProject"]);
    await press("Night Shift");
    await screen.findByText(en["problem.unreachable"]);
    expect(post()).toBeDisabled();
    expect(screen.getByText(en["compose.blocked.pages"])).toBeOnTheScreen();
    await press(en["places.changeProject"]);
    await press(en["places.none"]);
    expect(post()).toBeEnabled();
    world.memory.queue("projects.read", refused({ kind: "unreachable" }));
    await press(en["places.changeProject"]);
    await press("Night Shift");
    await press(en["common.tryAgain"]);
    await meaning("project");
    expect(post()).toBeEnabled();
  });

  it("does not go out for everyone after a picked project turned out to take no posts, until another choice is made", async () => {
    const world = hub();
    await compose(world);
    await press(en["places.changeProject"]);
    // Meanwhile it was archived, and the list of the projects says so too.
    Object.assign(world.shift, { archived: true });
    await press("Night Shift");
    expect(await screen.findByText(en["places.error.member"])).toBeOnTheScreen();
    expect(post()).toBeDisabled();
    await act(async () => storesFor(world.memory.api).projects.own.refresh());
    await press(en["places.changeProject"]);
    expect(screen.queryByRole("button", { name: "Night Shift" })).toBeNull();
    await press(en["places.none"]);
    expect(post()).toBeEnabled();
  });

  it("for a public page also shows on the profile, says so, and stays a draft if the hub refuses the page", async () => {
    const world = hub();
    await compose(world);
    await press(en["places.changeOrganisation"]);
    await press("Studio North");
    expect(await screen.findByText(en["compose.alsoProfile"])).toBeOnTheScreen();
    world.memory.publishSteps({ kind: "refused", code: "page_not_public" });
    await fireEvent.press(post());
    expect(await screen.findByText(en["compose.error.notPublic"])).toBeOnTheScreen();
    await fireEvent.press(post());
    const pages = { organisation: STUDIO, project: null, on_timeline: true };
    await waitFor(() =>
      expect(sent(world)).toEqual([published("post-1", pages), published("post-2", pages)]),
    );
  });

  it("comes back after the phone ended the app for the same project, and goes out only once that is read", async () => {
    const kept = storedWords(memoryStorage()).of(OWN);
    const pages = { organisation: null, project: SHIFT };
    kept.write({ post: { ...NO_WORDS, text: "Dusk", pages } });
    const world = hub(PROFILE, null, kept);
    world.memory.queue("projects.read", refused({ kind: "unreachable" }));
    await compose(world);
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    expect(post()).toBeDisabled();
    world.shift.members = [];
    await press(en["common.tryAgain"]);
    expect(await screen.findByText(en["places.error.member"])).toBeOnTheScreen();
    expect(post()).toBeDisabled();
    expect(await storesFor(world.memory.api).draft.publish("en")).toBe(false);
    await press(en["places.changeProject"]);
    await press(en["places.none"]);
    expect(post()).toBeEnabled();
  });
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
