// What differs for a project from an organisation (organisations.test.tsx
// has what they share): one owner, who hands it over, and archiving.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import type { Role } from "../projects/api";
import { ProjectScreen } from "../projects/ProjectScreen";
import { ProjectsScreen } from "../projects/ProjectsScreen";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import type { StoredProject } from "../testing/memoryPages";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const ID = "1".repeat(32);
const MIRA = "b".repeat(32);
const NOA = "c".repeat(32);
const LOST = { ok: false, problem: { kind: "unreachable" } } as const;

/** A hub with one project, in which the own account has `role`, Mira is a contributor and Noa an admin. */
function hubWith(role: Role, archived = false) {
  const memory = memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, profileOf(MIRA, "mira", "Mira")],
      [NOA, profileOf(NOA, "noa", "Noa")],
    ]),
  });
  const project: StoredProject = {
    name: "Night Shift",
    description: "",
    archived,
    members: [
      { account: MIRA, role: "contributor" },
      { account: NOA, role: "admin" },
      { account: OWN, role },
    ],
    invitations: [],
  };
  memory.world.projects.set(ID, project);
  return { memory, project };
}

async function openProject({ memory }: ReturnType<typeof hubWith>) {
  await renderScreens(memory.api, { index: () => <ProjectScreen api={memory.api} id={ID} /> });
  await screen.findByText("Mira");
}

const button = (name: string) => screen.queryByRole("button", { name });
const press = async (name: string) => fireEvent.press(screen.getByRole("button", { name }));
const menuOf = (name: string) => `Change the membership of ${inSentence(name)}`;
const confirm = async (label: string) =>
  fireEvent.press(within(screen.getByTestId("confirm")).getByRole("button", { name: label }));
/** The roles the open menu offers. */
const offered = () =>
  within(screen.getByTestId("member-roles"))
    .getAllByRole("button")
    .map((node) => node.props["accessibilityLabel"]);
const contributor = en["projects.role.contributor"];
const admin = en["projects.role.admin"];
const owner = en["projects.role.owner"];
async function handOver() {
  await press(menuOf("Mira"));
  await press(owner);
  await confirm(en["project.handOver"]);
}

it("hands the project over: the member is the owner, the person an admin who may leave", async () => {
  const hub = hubWith("owner");
  await openProject(hub);
  await press(menuOf("Mira"));
  expect(offered()).toEqual([admin, owner]);
  await press(owner);
  const question = screen.getByTestId("confirm-question");
  expect(question).toHaveTextContent(/You become an admin/);
  expect(question).toHaveTextContent(/not asked first/);
  await confirm(en["project.handOver"]);
  expect(await screen.findByText("Role: Owner")).toBeOnTheScreen();
  expect(screen.getAllByText("Your role: Admin")).not.toHaveLength(0);
  expect(button(menuOf("Mira"))).toBeNull();
  expect(button(en["project.archive"])).toBeNull();
  await press(en["project.leave"]);
  await confirm(en["project.leave"]);
  expect(await screen.findByTestId("project-ended")).toBeOnTheScreen();
  expect(hub.memory.count(`POST /projects/${ID}/leave`)).toBe(1);
});

it("shows who the owner is after the answer to a hand-over was lost", async () => {
  const hub = hubWith("owner");
  hub.memory.queue("projects.setMemberRole", LOST);
  await openProject(hub);
  await handOver();
  expect(await screen.findByText("Role: Owner")).toBeOnTheScreen();
  expect(button(en["project.archive"])).toBeNull();
});

it("tells the owner who wants to leave to hand over or archive, and sends nothing", async () => {
  const hub = hubWith("owner");
  await openProject(hub);
  await press(en["project.leave"]);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(/archive the project or hand/);
  expect(button(en["project.archive"])).toBeOnTheScreen();
  await confirm(en["project.toMembers"]);
  expect(screen.queryByTestId("confirm")).toBeNull();
  expect(hub.memory.count("POST")).toBe(0);
});

/** What an archived project shows: that it is, and no control but the one to leave. */
async function expectArchived() {
  expect(await screen.findByText(en["project.archived"])).toBeOnTheScreen();
  for (const name of [
    en["project.archive"],
    en["organisation.changeWords"],
    en["organisation.invite"],
    menuOf("Mira"),
  ])
    expect(button(name)).toBeNull();
  expect(button(en["project.leave"])).toBeEnabled();
}

it("archives the project after a question that says it is final", async () => {
  const hub = hubWith("owner");
  await openProject(hub);
  await press(en["project.archive"]);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(/This is final/);
  await confirm(en["project.archive"]);
  await expectArchived();
  expect(hub.project.archived).toBe(true);
});

it("lets the owner of an archived project leave it, and do nothing else", async () => {
  const hub = hubWith("owner", true);
  await openProject(hub);
  await expectArchived();
  expect(hub.memory.count(`GET /projects/${ID}/invitations`)).toBe(0);
  await press(en["project.leave"]);
  await confirm(en["project.leave"]);
  expect(await screen.findByTestId("project-ended")).toBeOnTheScreen();
});

it("marks an archived project in the list", async () => {
  const { memory } = hubWith("admin", true);
  await renderScreens(memory.api, { index: () => <ProjectsScreen api={memory.api} /> });
  expect(await screen.findByText("Archived. Your role: Admin")).toBeOnTheScreen();
});

it("lets an admin change the name and the description, and says who sees them", async () => {
  const hub = hubWith("admin");
  await openProject(hub);
  await press(en["organisation.changeWords"]);
  expect(screen.getByTestId("words-warning")).toHaveTextContent(en["project.wordsShow"]);
  await fireEvent.changeText(screen.getByTestId("project-name"), "Day Shift");
  await fireEvent.changeText(screen.getByTestId("project-description"), "From dawn.");
  await press(en["organisation.saveWords"]);
  expect(await screen.findByRole("heading", { name: "Day Shift" })).toBeOnTheScreen();
  expect(screen.getByText("From dawn.")).toBeOnTheScreen();
  expect(screen.queryByTestId("project-words")).toBeNull();
});

describe("a refusal", () => {
  it("to an owner who lost the role meanwhile takes away what only the owner may do", async () => {
    const hub = hubWith("owner");
    hub.memory.queue("projects.archive", refused({ kind: "project", code: "forbidden" }));
    await openProject(hub);
    hub.project.members = [
      { account: MIRA, role: "contributor" },
      { account: NOA, role: "owner" },
      { account: OWN, role: "admin" },
    ];
    await press(en["project.archive"]);
    await confirm(en["project.archive"]);
    expect(await screen.findByText(en["organisations.error.role"])).toBeOnTheScreen();
    await waitFor(() => expect(button(en["project.archive"])).toBeNull());
    expect(button(menuOf("Noa"))).toBeNull();
  });

  it("of a new owner who is still a member does not only say that they are none", async () => {
    const hub = hubWith("owner");
    const code = "member_not_found" as const;
    hub.memory.queue("projects.setMemberRole", refused({ kind: "project", code }));
    await openProject(hub);
    await handOver();
    expect(await screen.findByText(/cannot become the owner now/)).toBeOnTheScreen();
    expect(button(menuOf("Mira"))).toBeOnTheScreen();
  });

  it("because the project was archived meanwhile says so and shows it as archived", async () => {
    const hub = hubWith("admin");
    const code = "project_archived" as const;
    hub.memory.queue("projects.removeMember", refused({ kind: "project", code }));
    await openProject(hub);
    hub.project.archived = true;
    await press(menuOf("Mira"));
    await press(en["organisation.remove"]);
    await confirm(en["organisation.remove"]);
    expect(await screen.findByText(en["projects.error.archived"])).toBeOnTheScreen();
    expect(await screen.findByText(en["project.archived"])).toBeOnTheScreen();
    expect(button(menuOf("Mira"))).toBeNull();
  });
});

describe("what a role is offered", () => {
  it("contributor: nothing about others", async () => {
    const hub = hubWith("contributor");
    await openProject(hub);
    expect(button(en["organisation.changeWords"])).toBeNull();
    expect(button(en["organisation.invite"])).toBeNull();
    expect(button(menuOf("Mira"))).toBeNull();
    expect(button(menuOf("Quill"))).toBeNull();
    expect(hub.memory.count(`GET /projects/${ID}/invitations`)).toBe(0);
  });

  it("admin: every role but the owner's, and to lower their own", async () => {
    const hub = hubWith("admin");
    await openProject(hub);
    await press(menuOf("Mira"));
    expect(offered()).toEqual([admin]);
    await press(menuOf("Mira"));
    await press(menuOf("Quill"));
    expect(offered()).toEqual([contributor]);
  });
});
