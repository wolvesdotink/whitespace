// What differs for a project from an organisation (organisations.test.tsx
// has what they share): one owner, who hands it over, and archiving.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { Text } from "react-native";
import type { Role } from "../projects/api";
import { NewProjectScreen } from "../projects/NewProjectScreen";
import { OrganisationProjects } from "../projects/OrganisationProjects";
import { ProjectScreen } from "../projects/ProjectScreen";
import { ProjectsScreen } from "../projects/ProjectsScreen";
import { storesFor } from "../state/accountStores";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import type { StoredProject } from "../testing/memoryPages";
import { renderScreens } from "../testing/screens";

let mockOffered = true;
let mockVoices = false;
jest.mock("../members/offered", () => ({
  get PROJECTS_OFFERED() {
    return mockOffered;
  },
  get VOICES_OFFERED() {
    return mockVoices;
  },
}));
beforeEach(() => {
  mockOffered = true;
  mockVoices = false;
});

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
  await fireEvent.press(within(screen.getByTestId("confirm")).getByRole("button", { name: label }));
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

it("says from which day a new device can remove a member, only of one with a share of the money", async () => {
  const hub = hubWith("owner");
  const newUntil = Date.UTC(2027, 0, 15, 12) / 1000;
  const own = { id: "own", own: true, signedInAt: 0, newUntil, pausedUntil: null, endedAt: null };
  hub.memory.world.devices.push(own);
  await storesFor(hub.memory.api).devices.load();
  await openProject(hub);
  await press(menuOf("Mira"));
  for (const accepted of [true, false]) {
    const split = {
      ...{ fund: 1, of: 2, hidden: false, held: false, purpose_missing: false },
      fund_record: { purpose: "", entries: [] },
      shares: [{ member: MIRA, share: 1, accepted }],
    };
    hub.memory.queue("readSplit", { ok: true, value: split });
    await press(en["organisation.remove"]);
    const question = await screen.findByTestId("confirm-question");
    const says = /accepted a share.* only from January 1[56], 2027/;
    if (accepted) expect(question).toHaveTextContent(says);
    else expect(question).not.toHaveTextContent(says);
    await confirm(en["common.cancel"]);
  }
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

describe("going public", () => {
  const publication = `/projects/${ID}/publication`;
  const note = () => screen.getByTestId("project-note");

  it("is announced after a question that says what it means, and called off by the owner", async () => {
    const hub = hubWith("owner");
    await openProject(hub);
    await press(en["project.announce"]);
    const question = screen.getByTestId("confirm-question");
    for (const said of [
      /7 days/,
      /all members with their roles/,
      /posts.*without an account/,
      /nobody can undo it/,
    ])
      expect(question).toHaveTextContent(said);
    expect(hub.memory.count("PUT")).toBe(0);
    await confirm(en["project.announce"]);
    await waitFor(() => expect(note()).toHaveTextContent(/^From January 15, 2027 on/));
    expect(button(en["project.announce"])).toBeNull();
    await press(en["project.callOff"]);
    await confirm(en["project.callOff"]);
    await waitFor(() => expect(note()).toHaveTextContent(en["project.private"]));
    expect(hub.memory.count(`PUT ${publication}`)).toBe(1);
    expect(hub.memory.count(`DELETE ${publication}`)).toBe(1);
  });

  it("is not offered while the hub refuses it, but an announced one can be called off", async () => {
    mockOffered = false;
    const hub = hubWith("owner");
    await openProject(hub);
    expect(button(en["project.announce"])).toBeNull();
    await screen.unmount();
    hub.project.publicAt = 1_800_000_000;
    await openProject(hub);
    expect(button(en["project.callOff"])).toBeEnabled();
  });

  it("stands with its day for every member, who may leave before, and for whom somebody invites", async () => {
    const hub = hubWith("admin");
    hub.project.publicAt = 1_800_000_000;
    await openProject(hub);
    expect(note()).toHaveTextContent(
      /^From January 15, 2027 on.*leave the project before that day.*take your posts out/,
    );
    expect(screen.getByRole("link", { name: en["projectPosts.title"] })).toBeOnTheScreen();
    expect(button(en["project.callOff"])).toBeNull();
    await screen.unmount();
    hub.project.members = [{ account: MIRA, role: "owner" }];
    hub.project.invitations = [{ id: "i", account: OWN, role: "contributor", invitedBy: MIRA }];
    await renderScreens(hub.memory.api, { index: () => <ProjectsScreen api={hub.memory.api} /> });
    expect(await screen.findByTestId("invitation")).toHaveTextContent(/From January 15, 2027 on/);
  });

  it("still comes with the first paid part after the owner called it off, and the question says so", async () => {
    const hub = hubWith("owner");
    Object.assign(hub.project, { publicAt: 1_800_000_000, publicWithPart: true });
    await openProject(hub);
    await press(en["project.callOff"]);
    expect(screen.getByTestId("confirm-question")).toHaveTextContent(/still makes it public/);
  });

  it("comes at once with the first paid part, and members and whoever is invited read that before", async () => {
    const hub = hubWith("admin");
    hub.project.publicWithPart = true;
    await openProject(hub);
    expect(note()).toHaveTextContent(`${en["project.private"]} ${en["project.withPart"]}`);
    await screen.unmount();
    hub.project.members = [{ account: MIRA, role: "owner" }];
    hub.project.invitations = [{ id: "i", account: OWN, role: "contributor", invitedBy: MIRA }];
    await renderScreens(hub.memory.api, { index: () => <ProjectsScreen api={hub.memory.api} /> });
    const invitation = await screen.findByTestId("invitation");
    expect(invitation).toHaveTextContent(/first paid part.*a post you place there/);
    expect(invitation).toHaveTextContent(en["projects.roleDoes.contributor"], { exact: false });
  });

  it("waits for a day after the price, which nobody calls off once a part is live", async () => {
    const hub = hubWith("owner");
    Object.assign(hub.project, { publicWithPart: true, partFrom: 1_800_000_000 });
    await openProject(hub);
    expect(note()).toHaveTextContent(/first paid part.*on January 15, 2027 at the earliest/);
    await screen.unmount();
    Object.assign(hub.project, {
      ...{ publicWithPart: false, publicAt: 1_800_000_000, publicIsFinal: true },
    });
    await openProject(hub);
    expect(note()).toHaveTextContent(/^From January 15, 2027 on.*Nobody can call this off/);
    expect(button(en["project.callOff"])).toBeNull();
    expect(button(en["project.announce"])).toBeNull();
    await press(en["project.archive"]);
    expect(screen.getByTestId("confirm-question")).toHaveTextContent(/still becomes public/);
  });

  it("ends with archiving, unless the project went public while the screen was open", async () => {
    const hub = hubWith("owner");
    hub.project.publicAt = 1_800_000_000;
    await openProject(hub);
    await press(en["project.archive"]);
    expect(screen.getByTestId("confirm-question")).toHaveTextContent(/never becomes public/);
    hub.project.isPublic = true;
    await confirm(en["project.archive"]);
    const both = `${en["project.isPublic"]} ${en["project.archived"]}`;
    await waitFor(() => expect(note()).toHaveTextContent(both));
  });

  it("stays when the owner of a public one archives it, and the question says so", async () => {
    const hub = hubWith("owner");
    Object.assign(hub.project, { isPublic: true, publicAt: 1 });
    await openProject(hub);
    await press(en["project.archive"]);
    expect(screen.getByTestId("confirm-question")).toHaveTextContent(/stays public/);
  });

  it("shows members of a public one the way to its page and how many follow it", async () => {
    const hub = hubWith("contributor");
    Object.assign(hub.project, { isPublic: true, publicAt: 1 });
    hub.memory.queue("readPageFollowers", LOST);
    await openProject(hub);
    expect(note()).toHaveTextContent(en["project.isPublic"]);
    expect(screen.getByRole("link", { name: en["organisation.seePublicPage"] })).toBeOnTheScreen();
    await press(en["common.tryAgain"]);
    expect(await screen.findByTestId("page-followers")).toHaveTextContent(/^Nobody follows/);
    await press(en["project.leave"]);
    expect(screen.getByTestId("confirm-question")).toHaveTextContent(/does not name you/);
  });

  it("says nothing of followers the hub does not count for the reader", async () => {
    const hub = hubWith("contributor");
    Object.assign(hub.project, { isPublic: true, publicAt: 1 });
    hub.memory.queue("readPageFollowers", refused({ kind: "page_gone" }));
    await openProject(hub);
    expect(screen.queryByText(en["follow.pageGone"])).toBeNull();
  });

  it.each(["pageRemoved", "pageDown"] as const)(
    "offers nothing with %s, and says so",
    async (state) => {
      const hub = hubWith("owner");
      Object.assign(hub.project, { [state]: true, publicAt: 1 });
      await openProject(hub);
      expect(note()).toHaveTextContent(en[`project.${state}`]);
      for (const name of [en["project.announce"], en["project.callOff"]])
        expect(button(name)).toBeNull();
      expect(screen.queryByRole("link", { name: en["organisation.seePublicPage"] })).toBeNull();
    },
  );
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

it("lets an admin change the name, the description and the links, and says who sees them", async () => {
  const hub = hubWith("admin");
  await openProject(hub);
  await press(en["organisation.changeWords"]);
  expect(screen.getByTestId("words-warning")).toHaveTextContent(en["project.wordsShow"]);
  await fireEvent.changeText(screen.getByTestId("project-name"), "Day Shift");
  await fireEvent.changeText(screen.getByTestId("project-description"), "From dawn.");
  const lines = " example.org/dawn\n\nhttps://example.org/dusk";
  await fireEvent.changeText(screen.getByTestId("project-links"), lines);
  await press(en["organisation.saveWords"]);
  expect(await screen.findByRole("heading", { name: "Day Shift" })).toBeOnTheScreen();
  expect(screen.getByText("From dawn.")).toBeOnTheScreen();
  expect(screen.getByRole("link", { name: "example.org/dawn" })).toBeOnTheScreen();
  expect(screen.getByRole("link", { name: "example.org/dusk" })).toBeOnTheScreen();
  expect(screen.queryByTestId("project-words")).toBeNull();
});

describe("for an organisation", () => {
  const NORTH = "9".repeat(32);
  const asked = (verb: string, path = "") => `${verb} /projects${path}?organisation=${NORTH}`;
  /** A hub with the project, which the organisation is in as `role`, or invited to. */
  async function openFor(role: Role | null, archived = false) {
    const hub = hubWith("contributor", archived);
    const { memory, project } = hub;
    if (role !== null) project.members.push({ account: NORTH, role });
    else project.invitations = [{ id: "i", account: NORTH, role: "admin", invitedBy: NOA }];
    northOf(hub);
    await renderScreens(memory.api, {
      index: () => <OrganisationProjects api={memory.api} organisation={NORTH} />,
    });
    await screen.findByText(en["projects.voice.memberships"]);
    return hub;
  }
  const northOf = ({ memory }: ReturnType<typeof hubWith>) =>
    memory.world.organisations.set(NORTH, {
      name: "North",
      description: "",
      members: [{ account: OWN, role: "owner" }],
      invitations: [],
    });
  const leave = `Leave project ${inSentence("Night Shift")}`;
  const shares = `Shares of the project: ${inSentence("Night Shift")}`;

  it("leads its owners to the shares of a project, but no admins and nobody where it can only pay", async () => {
    const hub = hubWith("contributor");
    const { memory, project } = hub;
    project.members.push({ account: NORTH, role: "owner" });
    northOf(hub);
    const index = () => <OrganisationProjects api={memory.api} organisation={NORTH} />;
    const receiving = { state: "not_begun", countries: [], supporters: null } as const;
    memory.queue(
      "readReceiving",
      refused({ kind: "organisation", code: "not_found" }),
      { ok: true, value: { ...receiving, onlyPays: true } },
      { ok: true, value: receiving },
    );
    for (let without = 0; without < 2; without += 1) {
      await renderScreens(memory.api, { index });
      await screen.findByText("Role of the organisation: Owner");
      expect(screen.queryByRole("link", { name: shares })).toBeNull();
      await screen.unmount();
    }
    await renderScreens(memory.api, { index });
    expect(await screen.findByRole("link", { name: shares })).toBeOnTheScreen();
  });

  it("shows its invitation, which the person accepts for it", async () => {
    const { memory } = await openFor(null);
    expect(screen.getByText("Role offered: Admin")).toBeOnTheScreen();
    expect(
      await screen.findByText(
        `This invitation is for ${inSentence("North")}. Any of its owners and admins can accept or decline it.`,
      ),
    ).toBeOnTheScreen();
    expect(await screen.findByText(en["projects.voice.empty"])).toBeOnTheScreen();
    await press(`Accept the invitation to ${inSentence("Night Shift")}`);
    expect(await screen.findByText("Role of the organisation: Admin")).toBeOnTheScreen();
    expect(screen.queryByTestId("invitation")).toBeNull();
    expect(memory.count(asked("POST", `/${ID}/invitations/i/accept`))).toBe(1);
  });

  it("leaves after a question that speaks of it", async () => {
    const { memory, project } = await openFor("contributor");
    project.named = { [NORTH]: [OWN] };
    const { named } = storesFor(memory.api).projects;
    await act(() => named.load());
    expect(named.getSnapshot().items).toHaveLength(1);
    await press(leave);
    expect(screen.getByTestId("confirm-question")).toHaveTextContent(
      /the organisation needs a new/,
    );
    await confirm(en["project.leave"]);
    expect(await screen.findByText(en["projects.voice.empty"])).toBeOnTheScreen();
    // Nor does anybody act for it there any more.
    expect(named.getSnapshot().items).toEqual([]);
    expect(memory.count(asked("POST", `/${ID}/leave`))).toBe(1);
  });

  it("gets a new project, which its list then holds", async () => {
    const hub = hubWith("contributor");
    const { memory } = hub;
    northOf(hub);
    await renderScreens(memory.api, {
      index: () => <OrganisationProjects api={memory.api} organisation={NORTH} />,
      "new-project": () => <NewProjectScreen api={memory.api} organisation={NORTH} />,
      "project/[project]": () => <Text>project screen</Text>,
    });
    await screen.findByText(en["projects.voice.empty"]);
    await fireEvent.press(screen.getByRole("link", { name: en["newProject.title"] }));
    expect(screen).toHaveSearchParams({ organisation: NORTH });
    const whose = `The project will belong to the organisation ${inSentence("North")}, and the owners and admins`;
    expect(await screen.findByText(whose, { exact: false })).toBeOnTheScreen();
    await fireEvent.changeText(screen.getByTestId("project-name"), "Day Shift");
    await press(en["newProject.create"]);
    expect(await screen.findByText("project screen")).toBeOnTheScreen();
    expect(screen).toHaveSearchParams(expect.objectContaining({ organisation: NORTH }));
    const made = [...memory.world.projects.values()].find(({ name }) => name === "Day Shift");
    expect(made?.members).toEqual([expect.objectContaining({ account: NORTH, role: "owner" })]);
    const { items } = storesFor(memory.api).projects.of(NORTH).getSnapshot();
    expect(items.map(({ name }) => name)).toEqual(["Day Shift"]);
  });

  it("shows whom an invitation is for as soon as it shows", async () => {
    const hub = hubWith("contributor");
    const { api } = hub.memory;
    hub.project.invitations = [{ id: "i", account: NORTH, role: "admin", invitedBy: NOA }];
    northOf(hub);
    const read = api.organisations.read;
    let answer = () => {};
    const held = new Promise<void>((resolve) => {
      answer = resolve;
    });
    jest.spyOn(api.organisations, "read").mockImplementation(async (id) => {
      await held;
      return read(id);
    });
    await renderScreens(api, {
      index: () => <OrganisationProjects api={api} organisation={NORTH} />,
    });
    await act(async () => {});
    expect(screen.queryByTestId("invitation")).toBeNull();
    await act(async () => answer());
    expect(await screen.findByTestId("invitation")).toHaveTextContent(/This invitation is for/);
  });

  it("offers its editors neither the list nor a new project, and says whose they are", async () => {
    const hub = hubWith("contributor");
    const { api, world } = hub.memory;
    northOf(hub);
    for (const organisation of world.organisations.values())
      organisation.members = [{ account: OWN, role: "editor" }];
    const said = en["projects.voice.managersOnly"].replace("{organisation}", inSentence("North"));
    for (const Screen of [OrganisationProjects, NewProjectScreen]) {
      await renderScreens(api, { index: () => <Screen api={api} organisation={NORTH} /> });
      expect(await screen.findByText(said)).toBeOnTheScreen();
      expect(screen.queryByRole("link", { name: en["newProject.title"] })).toBeNull();
      expect(button(en["newProject.create"])).toBeNull();
      await screen.unmount();
    }
    expect(hub.memory.count(asked("GET"))).toBe(0);
  });

  it("stays in a project it owns until that is archived", async () => {
    await openFor("owner");
    expect(screen.getByText(en["projects.voice.ownerStays"])).toBeOnTheScreen();
    expect(button(leave)).toBeNull();
    // The hub takes no payments.
    expect(screen.queryByRole("link", { name: shares })).toBeNull();
    await screen.unmount();
    await openFor("owner", true);
    await press(leave);
    expect(screen.getByTestId("confirm-question")).toHaveTextContent(/It cannot come back/);
  });
});

describe("acting for an organisation in a project", () => {
  const NORTH = "9".repeat(32);
  const asked = (verb: string, path = "") => `${verb} /projects/${ID}${path}?organisation=${NORTH}`;
  /** The organisation is an owner of the project and the own account has `role` in it. */
  function actingAs(role: "owner" | "member", named: readonly string[]) {
    const hub = hubWith("contributor");
    const { memory, project } = hub;
    project.members = [
      { account: MIRA, role: "contributor" },
      { account: NORTH, role: "owner" },
    ];
    project.named = { [NORTH]: named };
    memory.world.organisations.set(NORTH, {
      name: "North",
      description: "",
      members: [
        { account: NOA, role: "member" },
        { account: OWN, role },
      ],
      invitations: [],
    });
    return hub;
  }
  const openFor = async ({ memory }: ReturnType<typeof hubWith>) => {
    await renderScreens(memory.api, {
      index: () => <ProjectScreen api={memory.api} id={ID} organisation={NORTH} />,
    });
    await screen.findByText("Mira");
  };
  const north = inSentence("North");
  const noa = inSentence("Noa");

  it("lets an owner name a member, and take that back", async () => {
    const hub = actingAs("owner", []);
    await openFor(hub);
    expect(screen.getByText(`You act for ${north} here. Role: Owner`)).toBeOnTheScreen();
    const own = (await screen.findAllByTestId("colleague")).filter((row) =>
      within(row).queryByText("Quill"),
    );
    expect(own).toHaveLength(1);
    for (const row of own) expect(row).toHaveTextContent(/owner or admin/);
    await press(`Name ${noa} for this project`);
    expect(await screen.findByText(en["projects.named.acts"])).toBeOnTheScreen();
    expect(hub.project.named).toEqual({ [NORTH]: [NOA] });
    await press(`Take back that ${noa} acts in this project`);
    expect(
      await screen.findByRole("button", { name: `Name ${noa} for this project` }),
    ).toBeEnabled();
    expect(hub.memory.count(asked("DELETE", `/named/${NOA}`))).toBe(1);
  });

  it("does not name somebody again to read who acts", async () => {
    const hub = actingAs("owner", []);
    await openFor(hub);
    await screen.findByRole("button", { name: `Name ${noa} for this project` });
    hub.memory.queue("projects.readNamed", refused({ kind: "unreachable" }));
    await press(`Name ${noa} for this project`);
    await waitFor(() => expect(hub.project.named).toEqual({ [NORTH]: [NOA] }));
    hub.project.named = { [NORTH]: [] };
    await press(en["common.tryAgain"]);
    expect(
      await screen.findByRole("button", { name: `Name ${noa} for this project` }),
    ).toBeEnabled();
    expect(hub.memory.count(asked("PUT", `/named/${NOA}`))).toBe(1);
  });

  it("takes a name back from who became an admin, also in an archived project", async () => {
    const hub = actingAs("owner", [OWN]);
    hub.project.archived = true;
    const { named } = storesFor(hub.memory.api).projects;
    await named.load();
    expect(named.getSnapshot().items).toHaveLength(1);
    await openFor(hub);
    await press(`Take back that ${inSentence("Quill")} acts in this project`);
    await waitFor(() => expect(hub.project.named).toEqual({ [NORTH]: [] }));
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: /acts in this project/ })).toBeNull(),
    );
    expect(named.getSnapshot().items).toEqual([]);
  });

  it("hands over what the organisation owns, which is then an admin there", async () => {
    const hub = actingAs("owner", []);
    await openFor(hub);
    expect(button(menuOf("North"))).toBeNull();
    expect(button(en["project.leave"])).toBeNull();
    await press(menuOf("Mira"));
    expect(offered()).toEqual([admin, owner]);
    await press(owner);
    expect(screen.getByTestId("confirm-question")).toHaveTextContent(
      /The organisation for which you act becomes an admin/,
    );
    await confirm(en["project.handOver"]);
    expect(await screen.findByText(`You act for ${north} here. Role: Admin`)).toBeOnTheScreen();
    expect(hub.memory.count(asked("PUT", `/members/${MIRA} owner`))).toBe(1);
    expect(button(en["project.archive"])).toBeNull();
  });

  it("announces that it goes public, calls that off and archives it, for the organisation", async () => {
    const hub = actingAs("owner", []);
    await openFor(hub);
    for (const [label, done] of [
      ["project.announce", "project.callOff"],
      ["project.callOff", "project.announce"],
    ] as const) {
      await press(en[label]);
      await confirm(en[label]);
      expect(await screen.findByRole("button", { name: en[done] })).toBeOnTheScreen();
    }
    await press(en["project.archive"]);
    await confirm(en["project.archive"]);
    expect(await screen.findByText(en["project.archived"])).toBeOnTheScreen();
    for (const [verb, path] of [
      ["PUT", "/publication"],
      ["DELETE", "/publication"],
      ["POST", "/archive"],
    ] as const)
      expect(hub.memory.count(asked(verb, path))).toBe(1);
  });

  it("offers a named member what an admin does, and not to name others", async () => {
    await openFor(actingAs("member", [OWN]));
    // The role of the organisation, which is not the person's.
    expect(screen.getByText("Role: Owner")).toBeOnTheScreen();
    expect(screen.queryByText(/^Your role/)).toBeNull();
    expect(button(en["organisation.invite"])).toBeOnTheScreen();
    expect(screen.queryByTestId("colleague")).toBeNull();
    for (const label of ["project.archive", "project.announce"] as const)
      expect(button(en[label])).toBeNull();
    await press(menuOf("Mira"));
    expect(offered()).toEqual([admin]);
  });

  it("changes nothing for the organisation when a person lowers a role of their own there", async () => {
    const hub = actingAs("owner", []);
    hub.project.members.push({ account: OWN, role: "admin" });
    const { own } = storesFor(hub.memory.api).projects;
    await own.load();
    await openFor(hub);
    await press(menuOf("Quill"));
    await press(contributor);
    await confirm(en["organisation.changeRole"]);
    await waitFor(() =>
      expect(hub.memory.count(asked("PUT", `/members/${OWN} contributor`))).toBe(1),
    );
    expect(screen.getByText(`You act for ${north} here. Role: Owner`)).toBeOnTheScreen();
    expect(own.getSnapshot().items).toMatchObject([{ id: ID, role: "contributor" }]);
  });

  it("changes in each list of this tab with what a member does on the project's own page", async () => {
    const hub = hubWith("owner");
    const { api, world } = hub.memory;
    hub.project.members.push({ account: NORTH, role: "contributor" });
    hub.project.named = { [NORTH]: [OWN] };
    world.organisations.set(NORTH, {
      ...{ name: "North", description: "", invitations: [], website: "north.example" },
      legalNotice: { entity: "North", address: "1 Quay Street", contact: "421 555" },
      members: [{ account: OWN, role: "owner" }],
      verifiedAt: 1,
    });
    mockVoices = true;
    const { projects } = storesFor(api);
    const lists = [projects.own, projects.of(NORTH), projects.named];
    for (const list of lists) await list.load();
    const shown = () =>
      lists.map((list) => list.getSnapshot().items.map(({ name, role }) => [name, role]));
    expect(shown()).toEqual([
      [["Night Shift", "owner"]],
      [["Night Shift", "contributor"]],
      [["Night Shift", "contributor"]],
    ]);
    await openProject(hub);
    await press(en["organisation.changeWords"]);
    await fireEvent.changeText(screen.getByTestId("project-name"), "Day Shift");
    await press(en["organisation.saveWords"]);
    await waitFor(() => expect(shown().flat(2)).not.toContain("Night Shift"));
    await press(menuOf("North"));
    await press(owner);
    // Another organisation can have the same name.
    expect(screen.getByTestId("confirm-question")).toHaveTextContent(
      `Make ${north} (${inSentence("north.example")}) the owner of`,
      { exact: false },
    );
    await confirm(en["project.handOver"]);
    await waitFor(() =>
      expect(shown()).toEqual([
        [["Day Shift", "admin"]],
        [["Day Shift", "owner"]],
        // Whoever is named does at most what an admin does.
        [["Day Shift", "admin"]],
      ]),
    );
  });

  it("leaves each list of the organisation that was removed from it", async () => {
    const hub = hubWith("owner");
    const { api, world } = hub.memory;
    hub.project.members.push({ account: NORTH, role: "contributor" });
    hub.project.named = { [NORTH]: [OWN] };
    world.organisations.set(NORTH, {
      ...{ name: "North", description: "", invitations: [] },
      members: [{ account: OWN, role: "owner" }],
    });
    const { projects } = storesFor(api);
    const lists = [projects.own, projects.of(NORTH), projects.named];
    for (const list of lists) await list.load();
    await openProject(hub);
    await press(menuOf(en["people.noProfile"]));
    await press(en["organisation.remove"]);
    await confirm(en["organisation.remove"]);
    await waitFor(() =>
      expect(lists.map((list) => list.getSnapshot().items.length)).toEqual([1, 0, 0]),
    );
  });

  it("stands under the own projects of whoever was named, who can stop there", async () => {
    const hub = actingAs("member", [OWN]);
    const { memory } = hub;
    await renderScreens(memory.api, { index: () => <ProjectsScreen api={memory.api} /> });
    const line = `You act for ${north} here. Role: Admin`;
    const open = `${inSentence("Night Shift")}, ${line}, open the project`;
    expect(await screen.findByRole("link", { name: open })).toBeOnTheScreen();
    await press(`Stop acting for the organisation in ${inSentence("Night Shift")}`);
    expect(hub.project.named).toEqual({ [NORTH]: [OWN] });
    await confirm(en["projects.acting.stop"]);
    expect(await screen.findByText(en["projects.acting.none"])).toBeOnTheScreen();
    expect(hub.project.named).toEqual({ [NORTH]: [] });
  });

  it("shows each organisation that named the account in one project", async () => {
    const SOUTH = "8".repeat(32);
    const hub = actingAs("member", [OWN]);
    hub.project.members.push({ account: SOUTH, role: "contributor" });
    hub.project.named = { [NORTH]: [OWN], [SOUTH]: [OWN] };
    await renderScreens(hub.memory.api, {
      index: () => <ProjectsScreen api={hub.memory.api} />,
    });
    expect(await screen.findAllByTestId("acting-project")).toHaveLength(2);
  });

  it("says nothing of it to whom nobody named", async () => {
    const { memory } = hubWith("contributor");
    await renderScreens(memory.api, { index: () => <ProjectsScreen api={memory.api} /> });
    await screen.findByText("Your role: Contributor");
    expect(screen.queryByText(en["projects.acting.title"])).toBeNull();
  });
});

describe("inviting an organisation", () => {
  const SOUTH = { id: "8".repeat(32), name: "South", website: "south.example", picture: null };
  const choose = `Choose ${inSentence(SOUTH.name)}, ${inSentence(SOUTH.website)}`;
  async function search(hub: ReturnType<typeof hubWith>, name = "south") {
    hub.memory.queue("searchOrganisations", {
      ok: true,
      value: { items: [SOUTH], nextCursor: null },
    });
    await fireEvent.changeText(screen.getByTestId("invite-organisation"), name);
    await press(en["search.go"]);
  }
  async function openForm() {
    mockVoices = true;
    const hub = hubWith("admin");
    hub.memory.world.organisations.set(SOUTH.id, {
      ...{ name: SOUTH.name, description: "", members: [], invitations: [] },
      legalNotice: { entity: "South", address: "1 Quay Street", contact: "421 555" },
      website: SOUTH.website,
      verifiedAt: 1,
    });
    await openProject(hub);
    await press(en["organisation.invite"]);
    await press(en["projects.invite.organisation"]);
    return hub;
  }
  const send = () => button(en["organisation.sendInvitation"]);

  it("finds it by its name and says who answers, before and after", async () => {
    const hub = await openForm();
    expect(send()).toBeDisabled();
    await search(hub);
    await screen.findByText(SOUTH.website);
    expect(send()).toBeDisabled();
    await press(choose);
    const chosen = screen.getByTestId("invite-chosen");
    expect(chosen).toHaveTextContent(new RegExp(en["projects.invite.answers"]));
    await press(en["organisation.sendInvitation"]);
    const row = await screen.findByTestId("sent-invitation");
    expect(within(row).getByText(en["projects.invite.answers"])).toBeOnTheScreen();
    expect(hub.project.invitations).toEqual([
      expect.objectContaining({ account: SOUTH.id, role: "contributor" }),
    ]);
  });

  it("sends none that another search took from the screen", async () => {
    const hub = await openForm();
    await search(hub);
    await screen.findByText(SOUTH.website);
    await press(choose);
    expect(send()).toBeEnabled();
    await search(hub, "s");
    expect(screen.getByText(en["search.error.tooShort"])).toBeOnTheScreen();
    expect(screen.queryByTestId("invite-chosen")).toBeNull();
    expect(send()).toBeDisabled();
  });

  it("is not offered in a build without voices", async () => {
    const hub = hubWith("admin");
    await openProject(hub);
    await press(en["organisation.invite"]);
    expect(screen.queryByTestId("invite-whom")).toBeNull();
    expect(screen.getByTestId("invite-handle")).toBeOnTheScreen();
  });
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
