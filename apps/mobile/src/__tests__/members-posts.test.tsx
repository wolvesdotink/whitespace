// The posts of a project that only its members read: the way to them from the
// project's page, the post on its own page, and what a former member reads; and
// the comments they wrote there once everybody reads the post.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import MembersPostsRoute from "../app/members-posts/[project]";
import PostCommentsRoute from "../app/post-comments/[post]";
import ProjectRoute from "../app/project/[project]";
import ProjectPageRoute from "../app/project-page/[project]";
import YourProjectsRoute from "../app/your-projects";
import type { AccountApi } from "../session/controller";
import { comment } from "../testing/comments";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, profileOf, textPost } from "../testing/memoryApi";
import { renderScreens, turnApp } from "../testing/screens";

let mockApi: AccountApi;
jest.mock("../session/SessionProvider", () => ({
  useAccountApi: () => mockApi,
  useReaderApi: () => mockApi,
}));
jest.mock("../members/offered", () => ({ PROJECTS_OFFERED: true, VOICES_OFFERED: true }));
// Without the web app's address no post has a share button.
jest.mock("../session/config", () => ({
  ...jest.requireActual("../session/config"),
  buildWebUrl: () => "https://app.example",
}));

const en = MESSAGES.en;
const ID = "1".repeat(32);
const MIRA = "b".repeat(32);
const postId = (n: number) => `01${"0".repeat(63)}${n}`;

/** A private project of Mira's, who posted in it, as did the own account, a member unless `left`. */
function hub(left = false) {
  const inside = (n: number, author: string, words: string) => ({
    ...textPost(postId(n), author, words, n),
    readers: "project" as const,
  });
  const member = { account: OWN, role: "contributor" as const };
  const project = {
    name: "Night Shift",
    description: "",
    links: [],
    members: [{ account: MIRA, role: "owner" as const }, ...(left ? [] : [member])],
    invitations: [],
    isPublic: false,
  };
  const memory = memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, profileOf(MIRA, "mira", "Mira")],
    ]),
    posts: new Map([[ID, [inside(2, MIRA, "The last night"), inside(1, OWN, "Dusk")]]]),
    projects: new Map([[ID, project]]),
  });
  mockApi = memory.api;
  return { memory, project };
}

const open = ({ memory }: ReturnType<typeof hub>, url: string) =>
  renderScreens(
    memory.api,
    {
      "project/[project]": ProjectRoute,
      "project-page/[project]": ProjectPageRoute,
      "members-posts/[project]": MembersPostsRoute,
      "post-comments/[post]": PostCommentsRoute,
      "your-projects": YourProjectsRoute,
    },
    url,
  );
const press = async (name: string) => {
  const [link] = await screen.findAllByRole("link", { name });
  if (link === undefined) throw new Error(`no link ${name}`);
  await fireEvent.press(link);
};
const noShare = () => expect(screen.queryByRole("button", { name: en["share.post"] })).toBeNull();

it("shows a member the posts, newest first, and each with its comments on its own page", async () => {
  const world = hub();
  await open(world, `/project/${ID}`);
  await press(en["membersPosts.title"]);
  await screen.findByText("Dusk");
  const shown = screen.getAllByText(/^(The last night|Dusk)$/);
  expect(shown[0]).toHaveTextContent("The last night");
  expect(shown[1]).toHaveTextContent("Dusk");
  const means = en["membersPosts.means"].replace("{name}", inSentence("Night Shift"));
  expect(screen.getByText(means)).toBeOnTheScreen();
  // Mira's alone can be liked.
  expect(screen.getAllByTestId("like-control")).toHaveLength(1);
  noShare();

  await press(en["comments.open"]);
  expect(await screen.findByText(en["comments.membersOnly"])).toBeOnTheScreen();
  expect(screen.getByLabelText(en["comments.label"])).toBeOnTheScreen();
  noShare();
  // The hub counts no view of it, so the app names it in no report.
  await turnApp("background");
  expect(world.memory.count("POST /posts/views")).toBe(0);
});

it("shows them to whom an organisation named for the project, who is no member", async () => {
  const world = hub(true);
  const north = "9".repeat(32);
  world.project.members.push({ account: north, role: "contributor" });
  Object.assign(world.project, { named: { [north]: [OWN] } });
  const member = { account: OWN, role: "member" as const };
  world.memory.world.organisations.set(north, {
    name: "North",
    description: "",
    members: [member],
    invitations: [],
  });
  await open(world, "/your-projects");
  const line = `You act for ${inSentence("North")} here. Role: Contributor`;
  await press(`${inSentence("Night Shift")}, ${line}, open the project`);
  await press(en["membersPosts.title"]);
  expect(await screen.findByText("The last night")).toBeOnTheScreen();
  expect(world.memory.count(`GET /projects/${ID}?organisation=${north}`)).toBe(2);
});

it("tells a former member that the project is gone or no longer theirs, and reads no post", async () => {
  const world = hub(true);
  await open(world, `/members-posts/${ID}`);
  expect(await screen.findByText(en["projects.error.gone"])).toBeOnTheScreen();
  expect(world.memory.count("GET /posts/by-project")).toBe(0);
});

it.each([
  ["pageRemoved", "membersPosts.removed"],
  ["pageDown", "membersPosts.down"],
] as const)("does not call the posts private with %s", async (state, id) => {
  const world = hub();
  Object.assign(world.project, { isPublic: true, [state]: true });
  await open(world, `/project/${ID}`);
  await press(en["membersPosts.title"]);
  const means = en[id].replace("{name}", inSentence("Night Shift"));
  expect(await screen.findByText(means)).toBeOnTheScreen();
  // Each can be public elsewhere, so each can be shared.
  expect(await screen.findAllByRole("button", { name: en["share.post"] })).toHaveLength(2);
});

it("leads to the public page once everybody reads the project", async () => {
  const world = hub();
  Object.assign(world.project, { isPublic: true });
  await open(world, `/members-posts/${ID}`);
  await waitFor(() => expect(screen).toHavePathname(`/project-page/${ID}`));
});

/** A post in the project, public by now, with a comment from before and one since. */
function publicHub(left: boolean) {
  const world = hub(left);
  Object.assign(world.project, { isPublic: true });
  const places = { organisation: null, project: ID, onTimeline: true };
  const post = { ...textPost(postId(3), MIRA, "Open to all", 3), readers: null, places };
  const { posts, comments } = world.memory.world;
  posts.set(MIRA, [post]);
  const then = comment("k1", MIRA, "Among us.");
  comments.set(postId(3), [{ ...then, membersOnly: true }, comment("k2", MIRA, "Welcome.")]);
  return world;
}
const NORTH = "9".repeat(32);
const north = (role: "member" | "admin") => ({
  name: "North",
  description: "",
  members: [{ account: OWN, role }],
  invitations: [],
});

it.each([
  ["a member", () => publicHub(false)],
  [
    "an admin of an organisation that is one",
    () => {
      const world = publicHub(true);
      world.project.members.push({ account: NORTH, role: "contributor" });
      world.memory.world.organisations.set(NORTH, north("admin"));
      return world;
    },
  ],
  [
    "whom an organisation named",
    () => {
      const world = publicHub(true);
      world.project.members.push({ account: NORTH, role: "contributor" });
      Object.assign(world.project, { named: { [NORTH]: [OWN] } });
      world.memory.world.organisations.set(NORTH, north("member"));
      return world;
    },
  ],
])(
  "goes on showing %s what was commented before all could read it, and says who can",
  async (_, of) => {
    const world = of();
    await open(world, `/post-comments/${postId(3)}`);
    expect(await screen.findByText("Among us.")).toBeOnTheScreen();
    expect(screen.getByText("Welcome.")).toBeOnTheScreen();
    expect(screen.getAllByText(en["comments.forMembers"])).toHaveLength(1);
  },
);

it("signs no more reads for whoever leaves the project here, whose list they never opened", async () => {
  const world = publicHub(false);
  const comments = `/post-comments/${postId(3)}`;
  await open(world, comments);
  expect(await screen.findByText("Among us.")).toBeOnTheScreen();
  await open(world, `/project/${ID}`);
  await fireEvent.press(await screen.findByRole("button", { name: en["project.leave"] }));
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", { name: en["project.leave"] }),
  );
  await waitFor(() => expect(world.project.members).toHaveLength(1));
  const before = world.memory.count(`GET /comments/by-post/${postId(3)}/in-project`);
  await open(world, comments);
  expect(await screen.findByText("Welcome.")).toBeOnTheScreen();
  expect(screen.queryByText("Among us.")).toBeNull();
  expect(world.memory.count(`GET /comments/by-post/${postId(3)}/in-project`)).toBe(before);
});

it("shows each comment once to whoever left the project on another device", async () => {
  const world = publicHub(false);
  const comments = [comment("k2", MIRA, "Welcome.")];
  const everybodys = { ok: true, value: { comments, failed: false, nextCursor: null } } as const;
  // The hub answers the signed read with what everybody reads.
  world.memory.queue("readComments", everybodys, everybodys);
  await open(world, `/post-comments/${postId(3)}`);
  expect(await screen.findAllByText("Welcome.")).toHaveLength(1);
});

it("does not say of a comment that the project was private while it still is", async () => {
  const world = hub();
  const comments = [{ ...comment("k1", MIRA, "Among us."), membersOnly: true as const }];
  const page = { comments, failed: false, nextCursor: null };
  world.memory.queue("readComments", { ok: true, value: page });
  await open(world, `/post-comments/${postId(2)}`);
  expect(await screen.findByText("Among us.")).toBeOnTheScreen();
  expect(screen.queryByText(en["comments.forMembers"])).toBeNull();
});

it("signs no read of the comments for whoever is not in the project", async () => {
  const world = publicHub(true);
  await open(world, `/post-comments/${postId(3)}`);
  expect(await screen.findByText("Welcome.")).toBeOnTheScreen();
  expect(screen.queryByText("Among us.")).toBeNull();
  expect(world.memory.count(`GET /comments/by-post/${postId(3)}/in-project`)).toBe(0);
});
