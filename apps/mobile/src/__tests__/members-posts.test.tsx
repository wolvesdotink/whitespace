// The posts of a project that only its members read: the way to them from the
// project's page, the post on its own page, and what a former member reads.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor } from "expo-router/testing-library";
import MembersPostsRoute from "../app/members-posts/[project]";
import PostCommentsRoute from "../app/post-comments/[post]";
import ProjectRoute from "../app/project/[project]";
import ProjectPageRoute from "../app/project-page/[project]";
import YourProjectsRoute from "../app/your-projects";
import type { AccountApi } from "../session/controller";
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
