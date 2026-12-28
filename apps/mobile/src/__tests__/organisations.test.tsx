// What can harm a person in the organisation screens: an answer that is
// lost, a refusal, and a control their role does not have.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { Linking, Share } from "react-native";
import { organisationsApi, type Role } from "../organisations/api";
import { NewOrganisationScreen } from "../organisations/NewOrganisationScreen";
import { OrganisationScreen } from "../organisations/OrganisationScreen";
import { OrganisationsScreen } from "../organisations/OrganisationsScreen";
import { PublicPageScreen } from "../organisations/PublicPageScreen";
import { storesFor } from "../state/accountStores";
import { answering } from "../testing/answering";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import type { StoredOrganisation } from "../testing/memoryPages";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const ID = "1".repeat(32);
const MIRA = "b".repeat(32);
const NOA = "c".repeat(32);
const SITE = "https://north.example";
const NOTICE = { entity: "Mira North", address: "1 Quay Street\nBremen", contact: "+49 421 555" };
const LOST = { ok: false, problem: { kind: "unreachable" } } as const;

/** A hub with one organisation, in which the own account has `role` and Mira is a member. */
function hubWith(role: Role, mira: Role = "member", more: Partial<StoredOrganisation> = {}) {
  return memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, { ...profileOf(MIRA, "mira", "Mira"), title: "Photographer" }],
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
          ...more,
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
async function setNotice() {
  await press(en["organisation.setNotice"]);
  await fireEvent.changeText(screen.getByTestId("notice-entity"), NOTICE.entity);
  await fireEvent.changeText(screen.getByTestId("notice-address"), NOTICE.address);
  await fireEvent.changeText(screen.getByTestId("notice-contact"), NOTICE.contact);
  await press(en["organisation.saveNotice"]);
}
async function nameWebsite(website: string, open: string = en["organisation.nameWebsite"]) {
  await press(open);
  await fireEvent.changeText(screen.getByTestId("website-address"), website);
  await press(en["organisation.nameWebsite"]);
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
      "leave",
      "leaveOrganisation",
      leave,
      () => screen.getByText(en["organisations.error.gone"]),
      `POST /organisations/${ID}/leave`,
    ],
    [
      "check of the website",
      "checkWebsite",
      () => press(en["organisation.check"]),
      () => screen.getByText(en["organisation.isPublic"]),
      `POST /organisations/${ID}/website/check`,
    ],
  ] as const)("%s", async (_name, method, act, truth, request) => {
    const memory = hubWith("owner", "owner", { legalNotice: NOTICE, website: SITE });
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

it.each([
  [
    "words",
    "setWords",
    async () => {
      await press(en["organisation.changeWords"]);
      await press(en["organisation.saveWords"]);
    },
    () => fireEvent.changeText(screen.getByTestId("organisation-description"), "Films."),
  ],
  [
    "legal notice",
    "setLegalNotice",
    setNotice,
    () => fireEvent.changeText(screen.getByTestId("notice-contact"), "+49 421 556"),
  ],
  [
    "website",
    "setWebsite",
    () => nameWebsite(SITE),
    // The hub has the first one, so the form closed when the page was read again.
    async () => {
      await fireEvent.press(
        await screen.findByRole("button", { name: en["organisation.changeWebsite"] }),
      );
      await fireEvent.changeText(screen.getByTestId("website-address"), "https://south.example");
    },
  ],
  [
    "handle of an invitation",
    "invite",
    inviteNoa,
    () => fireEvent.changeText(screen.getByTestId("invite-handle"), "@noah"),
  ],
  ["role of an invitation", "invite", inviteNoa, () => press(en["organisations.role.admin"])],
] as const)(
  "offers no repeat that would send the %s from before an edit",
  async (_name, method, send, edit) => {
    const memory = hubWith("owner");
    memory.queue(method, LOST);
    await openOrganisation(memory);
    await send();
    expect(await screen.findByRole("button", { name: en["common.tryAgain"] })).toBeEnabled();
    await edit();
    expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
  },
);

it("deletes only after its name was typed, and then says so", async () => {
  const memory = hubWith("owner");
  await openOrganisation(memory);
  await press(en["organisation.delete"]);
  await fireEvent.changeText(screen.getByTestId("type-name"), "Studio Nort");
  await confirm(en["organisation.delete"]);
  expect(memory.count(`DELETE /organisations/${ID}`)).toBe(0);
  await fireEvent.changeText(screen.getByTestId("type-name"), " studio north");
  await confirm(en["organisation.delete"]);
  expect(await screen.findByText(`You deleted ${inSentence("Studio North")}.`)).toBeOnTheScreen();
});

describe("a refusal", () => {
  it("of a new name stands at its field and keeps what was typed", async () => {
    const memory = hubWith("owner", "member", { verifiedAt: 1 });
    memory.queue("setWords", refused({ kind: "organisation", code: "name_too_long" }));
    await openOrganisation(memory);
    await press(en["organisation.changeWords"]);
    await fireEvent.changeText(screen.getByTestId("organisation-name"), "Studio South");
    await press(en["organisation.saveWords"]);
    expect(await screen.findByText(en["profileForm.error.nameTooLong"])).toBeOnTheScreen();
    expect(screen.getByTestId("words-warning")).toHaveTextContent(en["organisation.wordsShow"]);
    expect(screen.getByTestId("organisation-name").props["value"]).toBe("Studio South");
    await press(en["organisation.saveWords"]);
    expect(await screen.findByRole("heading", { name: "Studio South" })).toBeOnTheScreen();
  });

  it.each(["Studio South", "Studio East"])(
    "of a name that would replace another owner's shows theirs before %s does",
    async (name) => {
      const memory = hubWith("owner");
      await openOrganisation(memory);
      await press(en["organisation.changeWords"]);
      await fireEvent.changeText(screen.getByTestId("organisation-name"), "Studio South");
      stored(memory).name = "Studio West";
      // The screen reads the page again when another change fails, and the person may miss it.
      memory.queue("invite", LOST);
      await inviteNoa();
      expect(await screen.findByRole("heading", { name: "Studio West" })).toBeOnTheScreen();
      await press(en["organisation.saveWords"]);
      expect(await screen.findByText(en["organisations.error.wordsChanged"])).toBeOnTheScreen();
      if (name !== "Studio South")
        await fireEvent.changeText(screen.getByTestId("organisation-name"), name);
      await press(en["organisation.saveWords"]);
      expect(await screen.findByRole("heading", { name })).toBeOnTheScreen();
    },
  );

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
  const page = { id: ID, name: "Studio North", description: "", verified: true, verified_at: 1 };
  const gone = { kind: "organisation", code: "not_found" };
  expect(await organisationsApi(answering(page)).read(ID)).toEqual({ ok: false, problem: gone });
});

describe("making the page public", () => {
  const missing = () => within(screen.getByTestId("organisation-missing"));

  it("leads an owner from the notice over the code to the check, and says what is missing", async () => {
    const memory = hubWith("owner");
    const shared = jest
      .spyOn(Share, "share")
      .mockResolvedValue({ action: Share.sharedAction, activityType: undefined });
    await openOrganisation(memory);
    missing().getByText(en["organisation.missingNotice"]);
    missing().getByText(en["organisation.missingWebsite"]);
    await press(en["organisation.setNotice"]);
    expect(screen.getByTestId("notice-warning")).toHaveTextContent(
      en["organisation.noticeWillShow"],
    );
    await press(en["common.cancel"]);
    await setNotice();
    expect(await screen.findByText(NOTICE.address)).toBeOnTheScreen();
    expect(missing().queryByText(en["organisation.missingNotice"])).toBeNull();

    await nameWebsite(SITE);
    const proof = within(await screen.findByTestId("website-code"));
    proof.getByText(`${SITE}/.well-known/file.txt`);
    proof.getByText(SITE.replace("https://", "_code."));
    await press(en["organisation.shareCode"]);
    expect(shared).toHaveBeenCalledWith({ message: "c0de".repeat(8) });
    expect(missing().queryByText(en["organisation.missingWebsite"])).toBeNull();

    memory.queue("checkWebsite", refused({ kind: "organisation", code: "website_file_missing" }));
    await press(en["organisation.check"]);
    expect(await screen.findByText(en["organisations.error.fileMissing"])).toBeOnTheScreen();
    missing().getByText(en["organisation.missingCheck"]);
    // Trying again needs no new code.
    screen.getByTestId("website-code");
    await press(en["organisation.check"]);
    expect(await screen.findByText(en["organisation.isPublic"])).toBeOnTheScreen();
    expect(screen.queryByTestId("change-failed")).toBeNull();
    expect(screen.queryByTestId("organisation-missing")).toBeNull();
  });

  it("warns an owner of a public page before a notice shows and before another website takes it down", async () => {
    const memory = hubWith("owner", "member", {
      legalNotice: NOTICE,
      website: SITE,
      verifiedAt: 1,
    });
    await openOrganisation(memory);
    await press(en["organisation.changeNotice"]);
    expect(screen.getByTestId("notice-warning")).toHaveTextContent(en["organisation.noticeShows"]);
    await press(en["common.cancel"]);
    await press(en["organisation.changeWebsite"]);
    expect(screen.getByText(en["organisation.websiteTakesDown"])).toBeOnTheScreen();
    await press(en["common.cancel"]);
    // Its code can be read again, to put it back.
    await press(en["organisation.showCode"]);
    expect(await screen.findByTestId("website-code")).toBeOnTheScreen();
    // The same website with the port it has anyway stays verified.
    await nameWebsite(`${SITE}:443`, en["organisation.changeWebsite"]);
    expect(await screen.findByText(en["organisation.isPublic"])).toBeOnTheScreen();
    await nameWebsite("https://new.example", en["organisation.changeWebsite"]);
    expect(await screen.findByTestId("organisation-missing")).toBeOnTheScreen();
    expect(screen.queryByText(en["organisation.isPublic"])).toBeNull();
    // What naming a website reads also says that a moderator removed the page since.
    Object.assign(stored(memory), { pageRemoved: true });
    await nameWebsite("https://third.example", en["organisation.changeWebsite"]);
    expect(
      await screen.findByText(new RegExp(en["organisation.pageRemovedWhy"])),
    ).toBeOnTheScreen();
  });

  it("takes down no page that another owner made public since it was read", async () => {
    const memory = hubWith("owner", "owner", { legalNotice: NOTICE, website: SITE });
    await openOrganisation(memory);
    Object.assign(stored(memory), { website: "https://new.example", verifiedAt: 1 });
    // To show the code, the app names the website the page had.
    await press(en["organisation.showCode"]);
    expect(await screen.findByText(en["organisations.error.websiteChanged"])).toBeOnTheScreen();
    expect(await screen.findByText(en["organisation.isPublic"])).toBeOnTheScreen();
    expect(memory.count(`PUT /organisations/${ID}/website`)).toBe(0);
  });

  it("offers an admin the words of a public page and the way to it, and nothing that only owners do", async () => {
    const memory = hubWith("admin", "owner", { legalNotice: NOTICE, website: SITE, verifiedAt: 1 });
    await openOrganisation(memory);
    expect(screen.getByRole("link", { name: en["organisation.seePublicPage"] })).toBeOnTheScreen();
    expect(screen.queryByTestId("legal-notice")).toBeNull();
    expect(screen.queryByTestId("organisation-website")).toBeNull();
    expect(screen.queryByRole("button", { name: en["organisation.delete"] })).toBeNull();
    await press(en["organisation.changeWords"]);
    await fireEvent.changeText(screen.getByTestId("organisation-name"), "Studio South");
    await press(en["organisation.saveWords"]);
    await waitFor(() => expect(stored(memory)).toMatchObject({ name: "Studio South" }));
  });

  it.each<[Role, "pageRemoved" | "pageDown"]>([
    ["owner", "pageRemoved"],
    ["member", "pageRemoved"],
    ["owner", "pageDown"],
    ["member", "pageDown"],
  ])(
    "tells a member with the role %s what the hub says of a page with %s, and never that it is public",
    async (role, state) => {
      const page = { legalNotice: NOTICE, website: SITE, verifiedAt: 1, [state]: true };
      await openOrganisation(hubWith(role, "owner", page));
      expect(screen.getByText(en[`organisation.${state}`], { exact: false })).toBeOnTheScreen();
      expect(screen.getByTestId("organisation-note")).toHaveTextContent(
        en["organisation.private"],
        {
          exact: false,
        },
      );
      expect(screen.queryByText(en["organisation.isPublic"])).toBeNull();
      expect(screen.queryByRole("link", { name: en["organisation.seePublicPage"] })).toBeNull();
      if (role !== "owner") return;
      await press(en["organisation.changeWebsite"]);
      expect(screen.queryByTestId("website-warning")).toBeNull();
    },
  );
});

it("changes the person's own list with what they do on its page", async () => {
  const memory = hubWith("owner", "owner");
  const { organisations } = storesFor(memory.api);
  await organisations.load();
  const shown = () => organisations.getSnapshot().items.map(({ name, role }) => [name, role]);
  await openOrganisation(memory);
  await press(en["organisation.changeWords"]);
  await fireEvent.changeText(screen.getByTestId("organisation-name"), "Studio South");
  await press(en["organisation.saveWords"]);
  await waitFor(() => expect(shown()).toEqual([["Studio South", "owner"]]));
  await press(menuOf("Quill"));
  await press(en["organisations.role.admin"]);
  await confirm(en["organisation.changeRole"]);
  await waitFor(() => expect(shown()).toEqual([["Studio South", "admin"]]));
  await leave();
  await waitFor(() => expect(shown()).toEqual([]));
});

it("lets a member hide the membership after a question that says who still sees it, and show it again", async () => {
  const memory = hubWith("member", "owner", { legalNotice: NOTICE, website: SITE, verifiedAt: 1 });
  await openOrganisation(memory);
  const note = screen.getByTestId("organisation-note");
  expect(note).toHaveTextContent(en["organisation.shown"]);
  await press(en["organisation.hide"]);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    /owners and admins still see you/,
  );
  // This build offers no requests to work together.
  expect(screen.getByTestId("confirm-question")).not.toHaveTextContent(/work together/);
  expect(memory.count("PUT")).toBe(0);
  await confirm(en["organisation.hide"]);
  await waitFor(() => expect(note).toHaveTextContent(en["organisation.hidden"]));
  await press(en["organisation.show"]);
  await confirm(en["organisation.show"]);
  await waitFor(() => expect(note).toHaveTextContent(en["organisation.shown"]));
  expect(memory.requests.filter((request) => request.startsWith("PUT"))).toEqual([
    `PUT /organisations/${ID}/membership true`,
    `PUT /organisations/${ID}/membership false`,
  ]);
});

it("says before an invitation is accepted that the membership will show", async () => {
  const memory = hubWith("member");
  const invitation = { id: "9".repeat(32), account: OWN, role: "member" as const, invitedBy: MIRA };
  const organisation = stored(memory);
  organisation.members = organisation.members.filter(({ account }) => account !== OWN);
  organisation.invitations.push(invitation);
  await renderScreens(memory.api, { index: () => <OrganisationsScreen api={memory.api} /> });
  expect(await screen.findByText(en["organisations.joining"])).toBeOnTheScreen();
});

describe("the public page", () => {
  const open = (memory: ReturnType<typeof memoryApi>) =>
    renderScreens(memory.api, {
      index: () => <PublicPageScreen api={memory.api} id={ID} />,
      "report/organisation/[organisation]": () => null,
    });

  it("shows a member what others see, and opens the website only when it is pressed", async () => {
    const opened = jest.spyOn(Linking, "openURL").mockResolvedValue();
    await open(hubWith("owner", "member", { legalNotice: NOTICE, website: SITE, verifiedAt: 1 }));
    for (const line of Object.values(NOTICE)) await screen.findByText(line);
    screen.getByText(en["organisationPage.verified"]);
    expect(screen.queryByText("Mira")).toBeNull();
    expect(screen.queryByText(/role/i)).toBeNull();
    // The hub lets nobody follow an organisation yet.
    expect(screen.queryByTestId("follow-control")).toBeNull();
    expect(opened).not.toHaveBeenCalled();
    await fireEvent.press(
      screen.getByRole("link", { name: `Open ${inSentence(SITE)} in the browser` }),
    );
    expect(opened).toHaveBeenCalledWith(SITE);
    await fireEvent.press(
      screen.getByRole("link", { name: `Report the page of ${inSentence("Studio North")}` }),
    );
    expect(screen).toHavePathname(`/report/organisation/${ID}`);
  });

  it("names the members when asked, with their title as their own word, without a role, and none who hides", async () => {
    const members = [
      { account: NOA, role: "editor" as const, hidden: true },
      { account: MIRA, role: "owner" as const },
    ];
    await open(
      hubWith("owner", "owner", { legalNotice: NOTICE, website: SITE, verifiedAt: 1, members }),
    );
    await fireEvent.press(
      await screen.findByRole("button", { name: en["projectPage.showMembers"] }),
    );
    expect(await screen.findByText("Mira")).toBeOnTheScreen();
    expect(screen.getByTestId("member")).toHaveTextContent(
      `Says about themselves: ${inSentence("Photographer")}`,
      { exact: false },
    );
    expect(screen.queryByText(/role/i)).toBeNull();
  });

  const verified = {
    id: ID,
    name: "Studio North",
    description: "",
    verified: true,
    verified_at: 1,
    website: SITE,
    legal_notice: NOTICE,
  };
  const gone = { kind: "organisation", code: "not_found" };
  it.each([
    ["not verified, also for a member", { ...verified, verified_at: null, role: "owner" }, gone],
    [
      "a removal, also for a member",
      { ...verified, role: "member", removed_by_cases: ["c".repeat(32)] },
      gone,
    ],
    [
      "a website in letters that can pass for others",
      { ...verified, website: "https://nоrth.example" },
      { kind: "unexpected" },
    ],
    [
      "a website that is no address of a host",
      { ...verified, website: "javascript://north.example" },
      { kind: "unexpected" },
    ],
  ])("shows nothing of one with: %s", async (_name, sent, problem) => {
    expect(await organisationsApi(answering(sent)).readPublicPage(ID)).toEqual({
      ok: false,
      problem,
    });
  });

  it.each([
    ["editor", "editor"],
    [null, null],
  ])("says what the account is there: %s", async (role, expected) => {
    const page = await organisationsApi(answering({ ...verified, role })).readPublicPage(ID);
    expect(page).toMatchObject({ ok: true, value: { role: expected } });
  });
});

it("shows its members an organisation without a website that it cannot read", async () => {
  const sent = {
    id: ID,
    name: "Studio North",
    description: "",
    role: "owner",
    website: "https://",
  };
  const page = await organisationsApi(answering(sent)).read(ID);
  expect(page).toMatchObject({ ok: true, value: { website: null } });
});

it("shows no match of a search whose website it cannot read", async () => {
  const hub = answering({ organisations: [{ id: ID, name: "Studio North", website: null }] });
  const found = await organisationsApi(hub).search("studio", null, new AbortController().signal);
  expect(found).toEqual({ ok: false, problem: { kind: "unexpected" } });
});

it.each([
  ["of another organisation", { id: "0".repeat(32), website: "https://north.example" }],
  ["whose website it cannot read", { id: ID, website: "javascript://north.example" }],
])("names no author by an answer %s", async (_name, sent) => {
  const hub = answering({ name: "Studio North", ...sent });
  expect(await organisationsApi(hub).readFound(ID)).toEqual({
    ok: false,
    problem: { kind: "unexpected" },
  });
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

  it("editor: nothing about others", async () => {
    const memory = hubWith("editor");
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

  it.each([true, false])("admin: what an invitation tells, hidden: %s", async (hidden) => {
    const members = [
      { account: MIRA, role: "member" as const },
      { account: OWN, role: "admin" as const, hidden },
    ];
    await openOrganisation(hubWith("admin", "member", { members }));
    await press(en["organisation.invite"]);
    expect(screen.queryAllByText(en["organisation.inviteTells"])).toHaveLength(hidden ? 1 : 0);
  });

  it("admin: which member hides the membership", async () => {
    const members = [
      { account: MIRA, role: "member" as const, hidden: true },
      { account: OWN, role: "admin" as const },
    ];
    await openOrganisation(hubWith("admin", "member", { members }));
    expect(screen.getAllByText(en["organisation.memberHidden"])).toHaveLength(1);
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
