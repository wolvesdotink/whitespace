// What can harm a person in the organisation screens: an answer that is
// lost, a refusal, and a control their role does not have.

import { createApiClient } from "@whitespace/api-client";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { organisationsApi, type Role } from "../organisations/api";
import { NewOrganisationScreen } from "../organisations/NewOrganisationScreen";
import { OrganisationScreen } from "../organisations/OrganisationScreen";
import { OrganisationsScreen } from "../organisations/OrganisationsScreen";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const ID = "1".repeat(32);
const MIRA = "b".repeat(32);
const NOA = "c".repeat(32);
const LOST = { ok: false, problem: { kind: "unreachable" } } as const;

/** A hub with one organisation, in which the own account has `role` and Mira is a member. */
function hubWith(role: Role, mira: Role = "member") {
  return memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, profileOf(MIRA, "mira", "Mira")],
      [NOA, profileOf(NOA, "noa", "Noa")],
    ]),
    organisations: new Map([
      [
        ID,
        {
          name: "Studio North",
          description: "",
          members: [
            { account: MIRA, role: mira },
            { account: OWN, role },
          ],
          invitations: [],
        },
      ],
    ]),
  });
}

/** The organisation as the hub holds it. */
function stored(memory: ReturnType<typeof memoryApi>) {
  const organisation = memory.world.organisations.get(ID);
  if (organisation === undefined) throw new Error("the test's organisation is gone");
  return organisation;
}

async function openOrganisation(memory: ReturnType<typeof memoryApi>) {
  await renderScreens(memory.api, { index: () => <OrganisationScreen api={memory.api} id={ID} /> });
  await screen.findByText("Mira");
}

const button = (name: string) => screen.getByRole("button", { name });
const press = async (name: string) => fireEvent.press(button(name));
const menuOf = (name: string) => `Change the membership of ${inSentence(name)}`;
/** Answers the open question with `label`. */
const confirm = async (label: string) =>
  fireEvent.press(within(screen.getByTestId("confirm")).getByRole("button", { name: label }));
async function leave() {
  await press(en["organisation.leave"]);
  await confirm(en["organisation.leave"]);
}
async function remove() {
  await press(menuOf("Mira"));
  await press(en["organisation.remove"]);
  await confirm(en["organisation.remove"]);
}
async function makeEditor() {
  await press(menuOf("Mira"));
  await press(en["organisations.role.editor"]);
  await confirm(en["organisation.changeRole"]);
}
async function inviteNoa() {
  await press(en["organisation.invite"]);
  await fireEvent.changeText(screen.getByTestId("invite-handle"), "@noa");
  await press(en["organisation.sendInvitation"]);
}

it("makes one organisation when the answer is lost and the person tries again", async () => {
  const memory = memoryApi();
  memory.queue("createOrganisation", LOST);
  await renderScreens(memory.api, {
    index: () => <NewOrganisationScreen api={memory.api} />,
    "organisation/[organisation]": () => <OrganisationsScreen api={memory.api} />,
  });
  await fireEvent.changeText(screen.getByTestId("organisation-name"), "Studio North");
  await press(en["newOrganisation.create"]);
  expect(await screen.findByText(en["newOrganisation.lost"])).toBeOnTheScreen();
  // The hub would keep the first name, so another one cannot be typed.
  expect(screen.getByTestId("organisation-name")).toBeDisabled();
  expect(memory.count("POST /organisations")).toBe(1);
  // Too many requests says nothing about the first one.
  memory.queue("createOrganisation", refused({ kind: "rate_limited" }));
  await press(en["common.tryAgain"]);
  await waitFor(() => expect(screen.queryByText(en["problem.unreachable"])).toBeNull());
  expect(screen.getByTestId("organisation-name")).toBeDisabled();
  await press(en["common.tryAgain"]);
  expect(await screen.findByText("Studio North")).toBeOnTheScreen();
  expect(memory.count("POST /organisations")).toBe(3);
  expect(memory.world.organisations.size).toBe(1);
});

describe("after a lost answer, the page shows what the hub holds and sends nothing twice", () => {
  it.each([
    [
      "invite",
      "invite",
      inviteNoa,
      () => within(screen.getByTestId("sent-invitation")).getByText("Noa"),
      `POST /organisations/${ID}/invitations`,
    ],
    [
      "role change",
      "setMemberRole",
      makeEditor,
      () => screen.getByText("Role: Editor"),
      `PUT /organisations/${ID}/members/`,
    ],
    [
      "remove",
      "removeMember",
      remove,
      () => expect(screen.queryByText("Mira")).toBeNull(),
      `DELETE /organisations/${ID}/members/`,
    ],
    [
      "leave",
      "leaveOrganisation",
      leave,
      () => screen.getByText(en["organisations.error.gone"]),
      `POST /organisations/${ID}/leave`,
    ],
  ] as const)("%s", async (_name, method, act, truth, request) => {
    const memory = hubWith("owner", "owner");
    memory.queue(method, LOST);
    await openOrganisation(memory);
    await act();
    await waitFor(() => void truth());
    expect(memory.count(request)).toBe(1);
  });

  it("sends a change again only when the person asks, and then says that it went through", async () => {
    const memory = hubWith("owner");
    memory.queue("removeMember", LOST);
    await openOrganisation(memory);
    await remove();
    await waitFor(() => expect(screen.queryByText("Mira")).toBeNull());
    await press(en["common.tryAgain"]);
    expect(await screen.findByText(`${inSentence("Mira")} is not a member any more.`)).toBeTruthy();
    expect(screen.queryByTestId("change-failed")).toBeNull();
  });
});

describe("a refusal", () => {
  it("tells the last owner why they cannot leave, and they stay", async () => {
    const memory = hubWith("owner");
    memory.queue("leaveOrganisation", refused({ kind: "organisation", code: "last_owner" }));
    await openOrganisation(memory);
    await leave();
    expect(await screen.findByText(en["organisations.error.lastOwner"])).toBeOnTheScreen();
    expect(screen.queryByTestId("organisation-ended")).toBeNull();
    expect(button(en["organisation.leave"])).toBeEnabled();
  });

  it("takes away the controls of a role that was lost meanwhile", async () => {
    const memory = hubWith("admin");
    memory.queue("removeMember", refused({ kind: "organisation", code: "forbidden" }));
    await openOrganisation(memory);
    stored(memory).members = [
      { account: MIRA, role: "member" },
      { account: OWN, role: "member" },
    ];
    await remove();
    expect(await screen.findByText(en["organisations.error.role"])).toBeOnTheScreen();
    await waitFor(() => expect(screen.queryByRole("button", { name: menuOf("Mira") })).toBeNull());
    expect(screen.queryByRole("button", { name: en["organisation.invite"] })).toBeNull();
  });

  it("closes an open question about a member when the person's own role goes down", async () => {
    const memory = hubWith("owner", "owner");
    await openOrganisation(memory);
    await press(menuOf("Mira"));
    await press(en["organisation.remove"]);
    await press(menuOf("Quill"));
    const roles = within(screen.getByTestId("member-roles"));
    await fireEvent.press(roles.getByRole("button", { name: en["organisations.role.member"] }));
    await press(en["organisation.changeRole"]);
    await waitFor(() => expect(screen.queryByTestId("confirm")).toBeNull());
    expect(stored(memory).members).toContainEqual({ account: MIRA, role: "owner" });
  });

  it("says that an invitation is gone, and takes it off the page", async () => {
    const memory = hubWith("owner");
    const organisation = stored(memory);
    organisation.members = [{ account: MIRA, role: "owner" }];
    organisation.invitations = [{ id: "i", account: OWN, role: "member", invitedBy: MIRA }];
    memory.queue(
      "acceptInvitation",
      refused({ kind: "organisation", code: "invitation_not_found" }),
    );
    await renderScreens(memory.api, { index: () => <OrganisationsScreen api={memory.api} /> });
    const accept = `Accept the invitation to ${inSentence("Studio North")}`;
    await screen.findByRole("button", { name: accept });
    organisation.invitations = [];
    await press(accept);
    expect(await screen.findByText(en["organisations.error.invitationGone"])).toBeOnTheScreen();
    await waitFor(() => expect(screen.queryByTestId("invitation")).toBeNull());
    expect(screen.queryByText("Studio North")).toBeNull();
  });
});

it("reads the public page of a verified organisation as gone for a person who is no member", async () => {
  const page = { id: ID, name: "Studio North", description: "", verified: true };
  const hub = createApiClient({
    baseUrl: "https://hub.test",
    fetch: async () =>
      new Response(JSON.stringify(page), { headers: { "Content-Type": "application/json" } }),
    signer: () => "AAAA",
  });
  const gone = { kind: "organisation", code: "not_found" };
  expect(await organisationsApi(hub).read(ID)).toEqual({ ok: false, problem: gone });
});

describe("what a role is offered", () => {
  const { member, editor, admin, owner } = {
    member: en["organisations.role.member"],
    editor: en["organisations.role.editor"],
    admin: en["organisations.role.admin"],
    owner: en["organisations.role.owner"],
  };
  const labels = (testID: string) =>
    within(screen.getByTestId(testID))
      .getAllByRole("button")
      .map((node) => node.props["accessibilityLabel"]);

  it.each<Role>(["member", "editor"])("%s: nothing about others", async (role) => {
    const memory = hubWith(role);
    await openOrganisation(memory);
    expect(screen.queryByRole("button", { name: en["organisation.invite"] })).toBeNull();
    expect(screen.queryByRole("button", { name: menuOf("Mira") })).toBeNull();
    expect(memory.count(`GET /organisations/${ID}/invitations`)).toBe(0);
  });

  it("admin: roles up to their own, and nothing about an owner", async () => {
    await openOrganisation(hubWith("admin"));
    await press(menuOf("Mira"));
    expect(labels("member-roles")).toEqual([editor, admin]);
    await press(en["organisation.invite"]);
    expect(labels("invite-role")).toEqual([member, editor, admin]);
  });

  it("admin: no menu for an owner", async () => {
    await openOrganisation(hubWith("admin", "owner"));
    expect(screen.queryByRole("button", { name: menuOf("Mira") })).toBeNull();
  });

  it("owner: every role, also of another owner", async () => {
    await openOrganisation(hubWith("owner", "owner"));
    await press(menuOf("Mira"));
    expect(labels("member-roles")).toEqual([member, editor, admin]);
    await press(en["organisation.invite"]);
    expect(labels("invite-role")).toEqual([member, editor, admin, owner]);
  });
});
