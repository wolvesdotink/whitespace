// Working together as an organisation: whom its admin asks and answers for,
// and what the other side reads of it.

import { type TermsRead, type TermsVersion, unixSecondsFromMillis } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { useLocalSearchParams } from "expo-router";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import OrganisationReportsRoute from "../app/organisation-reports/[organisation]";
import ReportRequestRoute from "../app/report/request/[request]";
import { AskOrganisationScreen, AskScreen } from "../collaborations/AskScreen";
import type { CollaborationRequest } from "../collaborations/api";
import { RequestsScreen } from "../collaborations/RequestsScreen";
import { organisationIn } from "../collaborations/routes";
import { TermsScreen } from "../collaborations/TermsScreen";
import type { Role } from "../organisations/api";
import { OrganisationScreen } from "../organisations/OrganisationScreen";
import { PublicPageScreen } from "../organisations/PublicPageScreen";
import type { AccountApi } from "../session/controller";
import { inSentence } from "../testing/fixtures";
import { memoryApi, NOT_ASKED, OWN, profileOf, type World } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";
import type { VoiceApi } from "../voice/api";

jest.mock("../collaborations/offered", () => ({ COLLABORATIONS_OFFERED: true }));
jest.mock("../members/offered", () => ({ VOICES_OFFERED: true }));
jest.mock("../messages/offered", () => ({ MESSAGES_OFFERED: true }));

let mockApi: AccountApi | null = null;
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => mockApi }));

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const NOA = "c".repeat(32);
const HARBOUR = "d".repeat(32);
const LANTERN = "e".repeat(32);
const REQUEST = "1".repeat(32);
const SENT = Date.UTC(2027, 0, 15) / 1000;

// The last day of the terms is the day after, and new terms do not take one that is over.
beforeEach(() => {
  jest.spyOn(Date, "now").mockReturnValue(SENT * 1000);
});
afterAll(() => jest.restoreAllMocks());

/** The own account has `role` in the Harbour Museum. Lantern Film is somebody else's. */
function hub(role: Role = "admin", world: Partial<World> = {}, pageSize = 20) {
  const page = (name: string, member: string, role: Role) => ({
    name,
    description: "",
    legalNotice: { entity: name, address: "Quay 1", contact: "hello" },
    website: "https://harbour.example",
    verifiedAt: SENT,
    members: [{ account: member, role }],
    invitations: [],
  });
  const memory = memoryApi(
    {
      profiles: new Map([
        [OWN, profileOf(OWN, "quill", "Quill")],
        [MIRA, profileOf(MIRA, "mira", "Mira")],
        [NOA, profileOf(NOA, "noa", "Noa")],
      ]),
      organisations: new Map([
        [HARBOUR, page("Harbour Museum", OWN, role)],
        [LANTERN, page("Lantern Film", NOA, "owner")],
      ]),
      ...world,
    },
    { pageSize },
  );
  // The organisation has an account of its own, and this device can post as it.
  const exists = { ...NOT_ASKED, damaged: [], exists: true };
  const voice: VoiceApi = {
    ...memory.api.voice,
    read: async () => ({ ok: true, value: { ...exists, held: ["voice"] } }),
    readMembers: async () => ({ ok: true, value: [] }),
    readDueSince: async () => ({ ok: true, value: null }),
  };
  return { ...memory, api: { ...memory.api, voice } };
}

const request = (account: string, title: string): CollaborationRequest => ({
  id: REQUEST,
  account,
  title,
  brief: "",
  state: "open",
  sent_at: SENT,
  expires_at: SENT + 30 * 86_400,
});

function open(api: AccountApi, url: string) {
  mockApi = api;
  const param = (name: string) => useLocalSearchParams<Record<string, string>>()[name] ?? "";
  const organisation = () => organisationIn(useLocalSearchParams());
  const routes = {
    "organisation/[organisation]": () => <OrganisationScreen api={api} id={HARBOUR} />,
    "organisation-page/[organisation]": () => (
      <PublicPageScreen api={api} id={param("organisation")} />
    ),
    "ask/[handle]": () => <AskScreen api={api} handle={param("handle")} />,
    "ask-organisation/[organisation]": () => (
      <AskOrganisationScreen api={api} id={param("organisation")} />
    ),
    "report/request/[request]": ReportRequestRoute,
    "organisation-reports/[organisation]": OrganisationReportsRoute,
    "organisation-paid/[organisation]": () => null,
    "working-together": () => <RequestsScreen api={api} organisation={organisation()} />,
    "request-terms/[request]": () => (
      <TermsScreen api={api} request={param("request")} organisation={organisation()} />
    ),
  };
  return renderScreens(api, routes, url);
}

const yes = { ok: true, value: true } as const;
const no = { ok: true, value: false } as const;
const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const follow = async (name: string) => fireEvent.press(await screen.findByRole("link", { name }));
const type = (field: "title" | "brief", text: string) =>
  fireEvent.changeText(screen.getByTestId(`ask-${field}`), text);

it("leads an owner to what the organisation paid", async () => {
  await open(hub("owner").api, `/organisation/${HARBOUR}`);
  await follow(en["money.paid.title"]);
  expect(screen).toHavePathname(`/organisation-paid/${HARBOUR}`);
});

it("answers for the organisation from its page, and not for the person", async () => {
  const received = [request(MIRA, "Night Shift")];
  const memory = hub("admin", {
    collaborations: {
      received: [],
      sent: [],
      organisations: { [HARBOUR]: { received, sent: [] } },
    },
  });
  await open(memory.api, `/organisation/${HARBOUR}`);
  await screen.findByRole("link", { name: en["collaborations.linkFor"] });
  // Money stays with the owners.
  expect(screen.queryByRole("link", { name: en["money.paid.title"] })).toBeNull();
  await follow(en["collaborations.linkFor"]);
  expect(await screen.findByTestId("acts-for")).toHaveTextContent(/You act for .*Harbour Museum/);
  await press(`Accept the request ${inSentence("Night Shift")}`);
  await follow(`Read the terms: ${inSentence("Night Shift")}`);
  expect(screen).toHavePathnameWithParams(`/request-terms/${REQUEST}?organisation=${HARBOUR}`);
  const asked = memory.requests.filter((asked) => asked.includes("/collaborations/"));
  expect(asked.length).toBeGreaterThan(3);
  for (const one of asked) expect(one).toMatch(new RegExp(` for ${HARBOUR}$`));
});

it("lets an organisation choose who may ask it, but not accounts it follows, for it follows nobody", async () => {
  const memory = hub();
  await open(memory.api, `/working-together?organisation=${HARBOUR}`);
  await press(en["collaborations.from.open"]);
  await screen.findByTestId("requests-from-now");
  expect(screen.queryByRole("button", { name: en["collaborations.from.following"] })).toBeNull();
  await press(en["collaborations.from.everyone"]);
  await waitFor(() => expect(memory.count("PUT")).toBe(1));
  const asked = memory.requests.filter((one) => one.includes("/collaborations/requests-from"));
  for (const one of asked) expect(one).toMatch(new RegExp(` for ${HARBOUR}$`));
});

it("leads only owners and admins to the requests of their organisation", async () => {
  await open(hub("editor").api, `/organisation/${HARBOUR}`);
  await screen.findByRole("link", { name: en["notifications.voice.title"] });
  expect(screen.queryByRole("link", { name: en["collaborations.linkFor"] })).toBeNull();
});

it("asks for the organisation where the person cannot ask, and says so before it sends", async () => {
  const memory = hub();
  for (const answer of [no, yes, no, yes]) memory.queue("readMayAsk", answer);
  await open(memory.api, "/u/mira");
  await follow(en["collaborations.ask.open"]);
  expect(await screen.findByTestId("acts-for")).toHaveTextContent(/Harbour Museum/);
  await type("title", "Night Shift");
  await type("brief", "A series about the harbour.");
  await press(en["collaborations.ask.send"]);
  await waitFor(() =>
    expect(screen).toHavePathnameWithParams(`/working-together?organisation=${HARBOUR}`),
  );
  expect(memory.requests).toContain(`GET /collaborations/reach/${MIRA} for ${HARBOUR}`);
  expect(memory.requests).toContainEqual(
    expect.stringMatching(new RegExp(`^POST /collaborations/requests ${MIRA} .* for ${HARBOUR}$`)),
  );
});

it("lets the person choose who asks an organisation, beginning with themselves", async () => {
  const memory = hub();
  for (const answer of [yes, yes, yes, yes]) memory.queue("readMayAsk", answer);
  await open(memory.api, `/organisation-page/${LANTERN}`);
  await follow(en["collaborations.ask.open"]);
  const who = within(await screen.findByTestId("ask-who"));
  expect(who.getByRole("button", { name: en["collaborations.write.you"] })).toBeSelected();
  // The numbers of the person do not go with a request of the museum.
  await press(en["collaborations.figures.open"]);
  await press(en["collaborations.figures.followers"]);
  await fireEvent.press(who.getByRole("button", { name: "Harbour Museum" }));
  const followers = { name: en["collaborations.figures.followers"] };
  expect(await screen.findByRole("button", followers)).not.toBeSelected();
  expect(memory.count(`GET /posts/own?organisation=${HARBOUR}`)).toBe(1);
  await type("title", "Night Shift");
  await type("brief", "A film about the harbour.");
  await press(en["collaborations.ask.send"]);
  await waitFor(() => expect(memory.count("POST")).toBe(1));
  expect(memory.requests).toContainEqual(
    expect.stringMatching(new RegExp(`^POST .* ${LANTERN} .* for ${HARBOUR}$`)),
  );
});

it("finds an organisation on a later page of the person's organisations", async () => {
  const world = hub().world.organisations;
  const harbour = world.get(HARBOUR);
  if (harbour === undefined) throw new Error("the museum is there");
  const first = { ...harbour, name: "Attic Press" };
  const memory = hub(
    "admin",
    {
      organisations: new Map([
        [LANTERN, first],
        [HARBOUR, harbour],
      ]),
    },
    1,
  );
  for (const answer of [no, no, yes]) memory.queue("readMayAsk", answer);
  await open(memory.api, "/ask/mira");
  expect(await screen.findByTestId("acts-for")).toHaveTextContent(/Harbour Museum/);
});

it("says so where no organisation has the address of the form", async () => {
  await open(hub().api, `/ask-organisation/${"f".repeat(32)}`);
  expect(await screen.findByText(en["organisationPage.missing"])).toBeOnTheScreen();
});

it("asks nothing for an organisation in which the person is no admin", async () => {
  const memory = hub("editor");
  await open(memory.api, "/u/mira");
  await waitFor(() => expect(memory.count("GET /collaborations/reach")).toBe(1));
  expect(memory.requests.join()).not.toContain(` for ${HARBOUR}`);
});

it("names an organisation that asks, and leads to its page", async () => {
  const received = [{ ...request(LANTERN, "Slow Radio"), is_organisation: true }];
  await open(hub("admin", { collaborations: { received, sent: [] } }).api, "/working-together");
  const panel = await screen.findByTestId("request");
  expect(panel).toHaveTextContent(/Lantern Film .*Organisation/);
  await fireEvent.press(within(panel).getByRole("link", { name: /Lantern Film/ }));
  expect(screen).toHavePathname(`/organisation-page/${LANTERN}`);
});

/** Terms between Lantern Film and `second`, with these signatures. */
function terms(second: string, of: Partial<TermsVersion>, read: Partial<TermsRead> = {}) {
  const version: TermsVersion = {
    number: 1,
    writtenBy: "first",
    writtenAt: SENT,
    note: "",
    bytes: new Uint8Array(),
    terms: {
      termsIdText: "",
      requestText: REQUEST,
      number: 1,
      accounts: { first: LANTERN, second },
      owner: "first",
      answerDays: 3,
      changeRounds: 2,
      publicDays: 30,
      sharesFigures: false,
      title: "Night Shift",
      agreed: "",
      parts: [{ kind: "post", by: "second", lastDay: 20_834, shows: "The loft.", price: null }],
      payment: null,
      monthly: null,
    },
    signatures: { first: "verified", second: "missing" },
    signers: { first: NOA, second: null },
    cameBackAt: { first: null, second: null },
    ...of,
  };
  const shown: TermsRead = {
    side: "second",
    versions: [version],
    holds: null,
    project: null,
    removed: false,
    organisations: { first: true, second: second === HARBOUR },
    ...read,
  };
  return new Map([[REQUEST, shown]]);
}

it("says who signed for an organisation, and that only the hub says that they may", async () => {
  const cameBackAt = { first: unixSecondsFromMillis(Date.UTC(2027, 2, 3, 12)), second: null };
  const memory = hub("admin", { terms: terms(OWN, { cameBackAt }) });
  await open(memory.api, `/request-terms/${REQUEST}`);
  const state = await screen.findByTestId("terms-state");
  expect(state).toHaveTextContent(/Lantern Film.*\(organisation\) signed this version\./);
  expect(state).toHaveTextContent(/Noa.*@.*noa.* signed for the organisation\..*only from/);
  // Below that line, and of the person: no organisation comes back by mail.
  expect(state).toHaveTextContent(
    /only from Whitespace\.[^.]*Noa[^.]*, who signed for [^.]*Lantern Film[^.]*, got a new key by email on March 3, 2027\./,
  );
  expect(screen.queryByTestId("acts-for")).toBeNull();
});

it("names nobody as the signer of a signature that the device could not confirm", async () => {
  const signatures = { first: "failed", second: "missing" } as const;
  await open(hub("admin", { terms: terms(OWN, { signatures }) }).api, `/request-terms/${REQUEST}`);
  const state = await screen.findByTestId("terms-state");
  expect(state).toHaveTextContent(/Do not rely on it/);
  expect(state).not.toHaveTextContent(/signed for the organisation/);
});

it("signs for the organisation after a question that says so", async () => {
  const memory = hub("admin", { terms: terms(HARBOUR, {}) });
  await open(memory.api, `/request-terms/${REQUEST}?organisation=${HARBOUR}`);
  expect(await screen.findByTestId("acts-for")).toHaveTextContent(/Harbour Museum/);
  await press("Sign version 1");
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    /You sign for .*Harbour Museum.*, not for yourself\. The other side reads your name\..*Sign version 1\?/,
  );
  await press(en["collaborations.sign.sign"]);
  await waitFor(() => expect(memory.count("POST")).toBe(1));
  expect(memory.requests).toContain(
    `POST /collaborations/requests/${REQUEST}/signatures 1 for ${HARBOUR}`,
  );
});

it("writes terms for the organisation", async () => {
  const memory = hub("admin", { terms: terms(HARBOUR, {}) });
  await open(memory.api, `/request-terms/${REQUEST}?organisation=${HARBOUR}`);
  await press(en["collaborations.write.new"]);
  fireEvent.changeText(await screen.findByTestId("terms-title"), "Day Shift");
  await press("Send version 2");
  await waitFor(() => expect(memory.count("POST")).toBe(1));
  expect(memory.requests).toContainEqual(
    expect.stringMatching(new RegExp(`^POST .*/${REQUEST}/terms.* for ${HARBOUR}$`)),
  );
});

it("reports for the organisation, and says so before it sends", async () => {
  const received = [request(MIRA, "Night Shift")];
  const memory = hub("admin", {
    collaborations: {
      received: [],
      sent: [],
      organisations: { [HARBOUR]: { received, sent: [] } },
    },
  });
  await open(memory.api, `/working-together?organisation=${HARBOUR}`);
  await follow(`Report the request ${inSentence("Night Shift")}`);
  expect(await screen.findByTestId("acts-for")).toHaveTextContent(/Harbour Museum/);
  expect(screen.getByText(en["report.voice.notice"])).toBeOnTheScreen();
  await press(en["report.category.fraud"]);
  await press(en["report.ground.guideline"]);
  fireEvent.changeText(screen.getByTestId("report-explanation"), "It asks for a fee.");
  await press(en["report.send"]);
  expect(await screen.findByText(en["report.voice.where"])).toBeOnTheScreen();
  expect(memory.requests).toContain(`POST /moderation/reports?organisation=${HARBOUR}`);
});

it("offers to report for the organisation what it can answer no more", async () => {
  const ended = [{ id: NOA, account: MIRA, title: "Old Mill", brief: "", sent_at: SENT }];
  const organisations = { [HARBOUR]: { received: [], sent: [], ended } };
  const memory = hub("admin", { collaborations: { received: [], sent: [], organisations } });
  await open(memory.api, `/working-together?organisation=${HARBOUR}`);
  await press(en["collaborations.ended.open"]);
  await follow(`Report the request ${inSentence("Old Mill")}`);
  expect(screen).toHavePathnameWithParams(`/report/request/${NOA}?organisation=${HARBOUR}`);
});

it("says to a member who hides who of a request still sees them, and what they are taken out of", async () => {
  const { api } = hub("member");
  await renderScreens(api, { index: () => <OrganisationScreen api={api} id={HARBOUR} /> });
  await press(en["organisation.hide"]);
  const question = await screen.findByTestId("confirm-question");
  await waitFor(() =>
    expect(question).toHaveTextContent(new RegExp(en["organisation.hideThreads"])),
  );
  await press(en["organisation.hide"]);
  await waitFor(() =>
    expect(screen.getByTestId("organisation-note")).toHaveTextContent(
      new RegExp(en["organisation.hiddenInRequests"]),
    ),
  );
});

it("offers to report the terms that the other side wrote for the organisation", async () => {
  await open(
    hub("admin", { terms: terms(HARBOUR, {}) }).api,
    `/request-terms/${REQUEST}?organisation=${HARBOUR}`,
  );
  await follow(`Report the request ${inSentence("Night Shift")}`);
  expect(screen).toHavePathnameWithParams(`/report/request/${REQUEST}?organisation=${HARBOUR}`);
});

it("shows owners and admins what became of a report, in words about the organisation", async () => {
  const memory = hub("admin", {
    reports: [
      {
        ...{ report_id: NOA, received_at: SENT, category: "fraud" },
        collaboration_request_id: REQUEST,
        decision: {
          ...{ decided_at: SENT, outcome: "no_action", automated: false },
          unfounded: { measure: "warned" },
          complaint: { state: "possible" },
        },
      },
    ],
  });
  await open(memory.api, `/organisation/${HARBOUR}`);
  await follow(en["reports.voice.title"]);
  const report = await screen.findByTestId("report");
  expect(report).toHaveTextContent(/^Report of the organisation, .*the organisation's report had/);
  await fireEvent.press(within(report).getByRole("button", { name: /^Complain about this/ }));
  fireEvent.changeText(screen.getByLabelText(en["complaint.label"]), "It had a ground.");
  await press(en["complaint.send"]);
  expect(await screen.findByTestId("statement-complaint")).toHaveTextContent(
    /received the organisation's complaint/,
  );
  expect(report).not.toHaveTextContent(/your report|you said/i);
  expect(memory.requests).toContain(`GET /moderation/reports?organisation=${HARBOUR}`);
  expect(memory.requests).toContain(`POST /moderation/complaints?organisation=${HARBOUR}`);
});
