// The public page of a project: what everyone with an account reads of it,
// its posts by several people, and following it.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { projectsApi } from "../projects/api";
import { ProjectPageScreen } from "../projects/ProjectPageScreen";
import { storesFor } from "../state/accountStores";
import { answering } from "../testing/answering";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, profileOf, refused, textPost } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const ID = "1".repeat(32);
const MIRA = "b".repeat(32);
const NOA = "c".repeat(32);

/** A public project of Mira's, in which the own account is no member and Mira and Noa posted. */
function hub() {
  return memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, profileOf(MIRA, "mira", "Mira")],
      [NOA, profileOf(NOA, "noa", "Noa")],
    ]),
    posts: new Map([
      [
        ID,
        [
          textPost("2".repeat(64), NOA, "The last night", 2),
          textPost("1".repeat(64), MIRA, "Dusk", 1),
        ],
      ],
    ]),
    projects: new Map([
      [
        ID,
        {
          name: "Night Shift",
          description: "A film shot between dusk and dawn.",
          links: ["https://example.org/"],
          members: [
            { account: NOA, role: "contributor" as const },
            { account: MIRA, role: "owner" as const },
          ],
          invitations: [],
          isPublic: true,
        },
      ],
    ]),
  });
}

const open = async ({ api }: ReturnType<typeof memoryApi>) =>
  renderScreens(api, {
    index: () => <ProjectPageScreen api={api} id={ID} />,
    "report/project/[project]": () => null,
  });
const press = (name: string) => fireEvent.press(screen.getByRole("button", { name }));

it("shows a stranger the words, the owner, the posts with their authors, and the members when asked", async () => {
  const memory = hub();
  await open(memory);
  expect(await screen.findByRole("heading", { name: "Night Shift" })).toBeOnTheScreen();
  expect(screen.getByText("A film shot between dusk and dawn.")).toBeOnTheScreen();
  expect(screen.getByRole("link", { name: "example.org" })).toBeOnTheScreen();
  expect(await screen.findByText(`Owner: ${inSentence("Mira")}`)).toBeOnTheScreen();
  expect(await screen.findByText("The last night")).toBeOnTheScreen();
  expect(screen.getAllByText("Noa")).toHaveLength(1);
  await press(en["projectPage.showMembers"]);
  const members = screen.getAllByTestId("member");
  expect(members.map((member) => within(member).queryByText("Noa") !== null)).toEqual([
    true,
    false,
  ]);
  expect(screen.getByText("Role: Contributor")).toBeOnTheScreen();
});

it("lets an admin take somebody's post off the page, after a question, and tells who may not", async () => {
  const memory = hub();
  const members = memory.world.projects.get(ID)?.members ?? [];
  members.push({ account: OWN, role: "admin" });
  // One of the page's own voice is not attached to it.
  memory.world.posts.get(ID)?.push(textPost("3".repeat(64), ID, "In our voice", 0));
  memory.queue("takeOffPage", refused({ kind: "not_taken_off" }));
  await open(memory);
  await screen.findByText("The last night");
  const [first, , voice] = screen.getAllByRole("button", { name: en["postMenu.label"] });
  if (first === undefined || voice === undefined) throw new Error("three posts show");
  await fireEvent.press(voice);
  expect(screen.queryByRole("button", { name: en["pagePost.takeOff"] })).toBeNull();
  await fireEvent.press(voice);
  await fireEvent.press(first);
  await press(en["pagePost.takeOff"]);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    /off the page of .*Night Shift.*Only the author can put it back/,
  );
  await press(en["pagePost.takeOff"]);
  expect(await screen.findByText(en["pagePost.notAllowed"])).toBeOnTheScreen();
  await press(en["common.tryAgain"]);
  await waitFor(() => expect(screen.queryByText("The last night")).toBeNull());
  expect(screen.getByText("Dusk")).toBeOnTheScreen();
  expect(memory.requests).toContain(`DELETE /posts/${"2".repeat(64)}/pages/${ID}`);
});

it("offers a contributor no such thing", async () => {
  const memory = hub();
  memory.world.projects.get(ID)?.members.push({ account: OWN, role: "contributor" });
  await open(memory);
  await screen.findByText("Dusk");
  for (const menu of screen.getAllByRole("button", { name: en["postMenu.label"] }))
    await fireEvent.press(menu);
  // Of the two posts, and of the page itself.
  expect(screen.getAllByRole("link", { name: /^Report/ })).toHaveLength(3);
  expect(screen.queryByRole("button", { name: en["pagePost.takeOff"] })).toBeNull();
});

it("leaves out the posts of somebody the reader blocks", async () => {
  const memory = hub();
  memory.world.blocked.push(NOA);
  await open(memory);
  expect(await screen.findByText("Dusk")).toBeOnTheScreen();
  expect(screen.queryByText("The last night")).toBeNull();
});

it("follows the project, and says why when it is not public any more", async () => {
  const memory = hub();
  memory.queue("setFollow", refused({ kind: "page_gone" }));
  await open(memory);
  await screen.findByTestId("follow-control");
  await press(en["follow.follow"]);
  expect(await screen.findByText(en["follow.pageGone"])).toBeOnTheScreen();
  await press(en["follow.follow"]);
  expect(await screen.findByRole("button", { name: en["follow.unfollow"] })).toBeOnTheScreen();
  expect(memory.world.following).toEqual([ID]);
});

it("has the feed read again after it was unfollowed, and leads to the form that reports it", async () => {
  const memory = hub();
  memory.world.following.push(ID);
  const { feed } = storesFor(memory.api);
  await feed.load();
  await open(memory);
  // The feed may hold posts of members, whom the reader does not follow.
  await fireEvent.press(await screen.findByRole("button", { name: en["follow.unfollow"] }));
  await screen.findByRole("button", { name: en["follow.follow"] });
  await feed.load();
  expect(memory.count("GET /posts/feed")).toBe(2);
  await fireEvent.press(
    screen.getByRole("link", { name: `Report the page of ${inSentence("Night Shift")}` }),
  );
  expect(screen).toHavePathname(`/report/project/${ID}`);
});

it("reads the page again after a read that failed", async () => {
  const memory = hub();
  memory.queue("projects.readPublicPage", refused({ kind: "unreachable" }));
  await open(memory);
  await screen.findByText(en["problem.unreachable"]);
  await press(en["common.tryAgain"]);
  expect(await screen.findByRole("heading", { name: "Night Shift" })).toBeOnTheScreen();
});

it("says that there is no public page, also to a member of a private project", async () => {
  const memory = hub();
  const project = memory.world.projects.get(ID);
  project?.members.push({ account: OWN, role: "contributor" });
  if (project !== undefined) project.isPublic = false;
  await open(memory);
  await waitFor(() =>
    expect(screen.getByTestId("project-page-missing")).toHaveTextContent(en["projectPage.missing"]),
  );
});

it("takes the hub's word for who may read it, not the caller's role", async () => {
  const links = ["https://example.org/"];
  const picture = `01${"ab".repeat(32)}`;
  const sent = {
    id: ID,
    name: "Night Shift",
    description: "",
    created_at: 1,
    archived_at: 2,
    links,
    picture,
  };
  const read = (more: object) => projectsApi(answering({ ...sent, ...more })).readPublicPage(ID);
  expect(await read({ is_private: true, role: "owner" })).toMatchObject({ ok: false });
  expect(await read({ is_private: false, role: "owner" })).toEqual({
    ok: true,
    value: { name: "Night Shift", description: "", links, picture, archived: true, manages: true },
  });
});

it("takes the hub's word that a paid part takes a project public, on its page and in an invitation", async () => {
  const at = { id: ID, name: "Night Shift", public_with_part: true };
  const day = { part_from: 5, public_is_final: true };
  const page = { ...at, ...day, description: "", created_at: 1, is_private: true, role: "admin" };
  expect(await projectsApi(answering(page)).read(ID)).toMatchObject({
    value: { publicWithPart: true, partFrom: 5, publicIsFinal: true },
  });
  const invitation = { ...at, project: ID, account: OWN, role: "contributor", kind: "person" };
  const sent = { invitations: [{ ...invitation, invited_at: 1 }], next_cursor: null };
  expect(await projectsApi(answering(sent)).readReceivedInvitations(null)).toMatchObject({
    value: { items: [{ publicWithPart: true }] },
  });
});
