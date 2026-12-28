// A report without an account: what an address names, the code after a lost
// answer, what the code shows and the complaint with it, with the hub's answers
// in place of the hub.

import { MESSAGES } from "@whitespace/i18n";
import { type Href, router } from "expo-router";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { Alert, Share } from "react-native";
import OpenReportRoute from "../app/report-content";
import { namedBy } from "../report/openReport";
import { problem } from "../testing/fakeHub";
import { memoryApi } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

jest.mock("../session/config", () => ({
  ...jest.requireActual("../session/config"),
  buildHubSettings: () => ({ url: "https://hub.example", rootKey: "AAAA" }),
}));

const { en } = MESSAGES;
const POST = `01${"ab".repeat(32)}`;
const GROUP = "0f".repeat(16);
const COMMENT = `01${"cd".repeat(32)}`;
const AT = "https://app.example";
const CODE = "0123456789abcdef".repeat(2);
const RECEIVED = { report_id: "3".repeat(32), received_at: 1_800_000_000 };

const globals = globalThis as { fetch?: unknown };
const original = globals.fetch;
afterEach(() => {
  globals.fetch = original;
});

type Answer = { status: number; body: unknown } | "lost";

/** Answers the requests in order, one given as a promise once it resolves, and records them. */
function hub(...answers: (Answer | Promise<Answer>)[]) {
  const sent: { url: string; body: Record<string, unknown>; signed: boolean }[] = [];
  globals.fetch = async (url: string, init: RequestInit) => {
    // The client sends a body as bytes.
    const body =
      init.body instanceof Uint8Array ? JSON.parse(new TextDecoder().decode(init.body)) : {};
    sent.push({ url, body, signed: new Headers(init.headers).has("Signature") });
    const answer = await answers.shift();
    if (answer === undefined || answer === "lost") throw new TypeError("connection reset");
    const type = `application/${answer.status < 300 ? "" : "problem+"}json`;
    const headers = { "Content-Type": type };
    return new Response(JSON.stringify(answer.body), { status: answer.status, headers });
  };
  return sent;
}

const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));

async function open(url: Href = "/report-content") {
  await renderScreens(memoryApi().api, { "report-content": OpenReportRoute }, "/explore");
  await act(async () => router.push(url));
  // A real answer's body needs real timers to arrive.
  jest.useRealTimers();
}

async function name(address: string) {
  await fireEvent.changeText(screen.getByLabelText(en["openReport.address"]), address);
  await press(en["openReport.addressSend"]);
}

it.each([
  [` ${AT}/post-comments/${POST}?author=x `, { kind: "post", post: POST }],
  [`${AT}/report/${POST}?comment=${COMMENT}`, { kind: "comment", post: POST, comment: COMMENT }],
  [`${AT}/report/${POST}?comment=x`, null],
  [`${AT}/report/${POST}?comment=${COMMENT}&comment=${POST}`, null],
  [`${AT}/report/${POST}/x`, null],
  [`ftp://app.example/report/${POST}`, null],
  [`${AT}/u/@Ada`, { kind: "handle", handle: "ada" }],
  [`${AT}/post-comments/${COMMENT.slice(1)}`, null],
  [`${AT}/explore/${POST}`, null],
  [`${AT}/organisation-page/${GROUP}`, { kind: "organisation", organisation: GROUP }],
  [`${AT}/project-page/${GROUP}`, { kind: "project", project: GROUP }],
  [`${AT}/account-stories/${GROUP}?role=editor&story=${POST}`, { kind: "story", story: POST }],
  // Without the story it names an account's stories, and not which one.
  [`${AT}/account-stories/${GROUP}`, null],
  [`${AT}/project-page/${POST}`, null],
  ["ada", null],
])("%s names %j", (address, named) => {
  expect(namedBy(address)).toEqual(named);
});

it("says how long the hub keeps a name and an email address where it asks for them", async () => {
  hub({ status: 200, body: { account: "5".repeat(32) } });
  await open();
  await name(`${AT}/u/ada`);
  await press(en["report.category.hate"]);
  await press(en["report.ground.illegal"]);
  expect(await screen.findByLabelText(en["report.email"])).toBeOnTheScreen();
  expect(screen.getByText(en["report.identityHowLong"])).toBeOnTheScreen();
});

it("gives the code only from the hub's answer, and repeats a lost report as the same one", async () => {
  const sent = hub(
    { status: 200, body: { account: "5".repeat(32) } },
    "lost",
    { status: 201, body: RECEIVED },
    problem(429, "rate_limited"),
    { status: 200, body: { ...RECEIVED, code: CODE } },
  );
  await open();
  await name(`${AT}/u/ada`);
  // Only a post and a story can lack the label.
  expect(screen.queryByRole("button", { name: en["report.category.unlabelled_ad"] })).toBeNull();
  await press(en["report.category.spam"]);
  await press(en["report.ground.guideline"]);
  await fireEvent.changeText(screen.getByLabelText(en["report.explanation"]), "Sells followers.");
  await press(en["report.send"]);
  expect(await screen.findByText(en["openReport.lost"])).toBeOnTheScreen();
  await press(en["common.tryAgain"]);
  expect(await screen.findByText(en["problem.server"])).toBeOnTheScreen();
  await press(en["common.tryAgain"]);
  expect(await screen.findByText(en["problem.rateLimited"])).toBeOnTheScreen();
  // A refusal of the repeat says nothing of the first request.
  expect(screen.getByText(en["openReport.lost"])).toBeOnTheScreen();
  await press(en["common.tryAgain"]);
  expect(await screen.findByText("0123 4567 89ab cdef 0123 4567 89ab cdef")).toBeOnTheScreen();
  expect(screen.getByText(en["openReport.keep"])).toBeOnTheScreen();
  // Until the code went somewhere else, "Back" asks first.
  const share = jest.spyOn(Share, "share").mockResolvedValueOnce({
    action: Share.dismissedAction,
    activityType: undefined,
  });
  await press(en["openReport.shareCode"]);
  await press(en["common.back"]);
  expect(await screen.findByText(en["openReport.leave"])).toBeOnTheScreen();
  await press(en["form.leave.stay"]);
  // So does a phone's own way back, which leaves the page.
  const alert = jest.spyOn(Alert, "alert").mockImplementation(() => {});
  await act(async () => router.back());
  expect(alert.mock.lastCall?.[1]).toBe(en["openReport.leave"]);
  share.mockResolvedValueOnce({
    action: Share.sharedAction,
    activityType: undefined,
  });
  await press(en["openReport.shareCode"]);
  expect(share).toHaveBeenCalledWith({ message: "0123 4567 89ab cdef 0123 4567 89ab cdef" });
  await press(en["common.back"]);
  expect(await screen.findByLabelText(en["openReport.address"])).toBeOnTheScreen();
  const [, first, ...repeats] = sent;
  expect(first?.url).toBe("https://hub.example/moderation/open-reports");
  const account = "5".repeat(32);
  const request_id = expect.stringMatching(/^[0-9a-f]{64}$/);
  expect(first?.body).toMatchObject({ account, category: "spam", request_id });
  expect(repeats).toEqual([first, first, first]);
  expect(sent.some(({ signed }) => signed)).toBe(false);
});

it("opens the form for a post shown to signed-in people only, from the address a link filled in", async () => {
  const address = `${AT}/post-comments/${POST}`;
  const sent = hub(problem(401, "sign_in_required"));
  await open(`/report-content?address=${encodeURIComponent(address)}`);
  const field = screen.getByLabelText(en["openReport.address"]);
  expect(field).toHaveDisplayValue(address);
  expect(field).toHaveProp("inputMode", "url");
  await press(en["openReport.addressSend"]);
  expect(
    await screen.findByRole("button", { name: en["report.category.unlabelled_ad"] }),
  ).toBeOnTheScreen();
  expect(sent.map(({ url }) => url)).toEqual([`https://hub.example/posts/${POST}`]);
});

it("says that a profile is for signed-in people only, and opens no form for it", async () => {
  hub(problem(401, "sign_in_required"));
  await open(`/report-content?address=${encodeURIComponent(`${AT}/u/quill.fern`)}`);
  await press(en["openReport.addressSend"]);
  expect(await screen.findByText(en["visitor.signedInOnly"])).toBeOnTheScreen();
  expect(screen.getByLabelText(en["openReport.address"])).toBeOnTheScreen();
});

it("asks the hub about a page a stranger cannot read only with the report", async () => {
  const sent = hub(problem(404, "project_not_found"));
  await open(`/report-content?address=${encodeURIComponent(`${AT}/project-page/${GROUP}`)}`);
  await press(en["openReport.addressSend"]);
  expect(await screen.findByText(en["report.projectTitle"])).toBeOnTheScreen();
  expect(sent).toEqual([]);
  await press(en["report.category.spam"]);
  await press(en["report.ground.guideline"]);
  await fireEvent.changeText(screen.getByLabelText(en["report.explanation"]), "Sells followers.");
  await press(en["report.send"]);
  expect(await screen.findByText(en["report.organisationGone"])).toBeOnTheScreen();
  expect(sent[0]?.body).toMatchObject({ project_id: GROUP, category: "spam" });
});

it.each([
  ["profile", /decided to remove something from the profile/],
  ["organisation", /decided to remove the organisation's page/],
  ["project", /decided to remove the project's page/],
])(
  "shows what became of the report of a code of %s, however it is typed, and says when there is none",
  async (kind, removed) => {
    const complaint = { state: "possible" };
    const decision = { decided_at: 1, outcome: "removed", ground: "illegal", complaint };
    const lists = { reports: [], comment_reports: [], story_reports: [], profile_reports: [] };
    const named = kind === "profile" ? { account: null } : { [`${kind}_id`]: GROUP };
    const body = { ...lists, [`${kind}_reports`]: [{ ...RECEIVED, ...named, decision }] };
    const sent = hub({ status: 200, body }, problem(404, "report_not_found"));
    await open();
    const field = screen.getByLabelText(en["openReport.code"]);
    await fireEvent.changeText(field, " 0123 4567-89AB CDEF 0123456789abcdef");
    await press(en["openReport.codeSend"]);
    expect(await screen.findByText(removed)).toBeOnTheScreen();
    expect(screen.queryByText(/^Reported profile/)).toBeNull();
    expect(sent[0]?.body).toEqual({ code: CODE });
    await fireEvent.changeText(field, "f".repeat(32));
    await press(en["openReport.codeSend"]);
    expect(await screen.findByText(en["openReport.codeNothing"])).toBeOnTheScreen();
    expect(screen.queryByText(removed)).toBeNull();
  },
);

/** The answer to a code whose report `report_id` was decided without an action. */
function noAction(report_id: string): Answer {
  const decision = { decided_at: 1, outcome: "no_action", complaint: { state: "possible" } };
  const lists = { comment_reports: [], story_reports: [], profile_reports: [] };
  const reports = [{ ...RECEIVED, report_id, post_id: POST, decision }];
  return { status: 200, body: { ...lists, reports } };
}

const TAKEN = {
  status: 201,
  body: { complaint_id: "c".repeat(32), received_at: 1_800_000_000 },
};

async function ask(code: string) {
  await fireEvent.changeText(screen.getByLabelText(en["openReport.code"]), code);
  await press(en["openReport.codeSend"]);
}

/** Sends a complaint about the decision that shows. */
async function complain() {
  await fireEvent.press(await screen.findByRole("button", { name: /^Complain about/ }));
  await fireEvent.changeText(screen.getByLabelText(en["complaint.label"]), "It is a call.");
  await press(en["complaint.send"]);
}

it("sends a complaint with the code, repeats a lost one as the same, and shows that it arrived", async () => {
  const sent = hub(noAction(RECEIVED.report_id), "lost", TAKEN);
  await open();
  await ask(CODE);
  await complain();
  expect(await screen.findByText(en["complaint.lost"])).toBeOnTheScreen();
  await press(en["common.tryAgain"]);
  expect(await screen.findByText(/received your complaint .* January 15, 2027/)).toBeOnTheScreen();
  const [, first, second] = sent;
  expect(first).toEqual({
    url: "https://hub.example/moderation/open-reports/complaint",
    body: { code: CODE, explanation: "It is a call." },
    signed: false,
  });
  expect(second).toEqual(first);
});

it("keeps the answer to a complaint off the report of another code asked about since", async () => {
  let answer = (_: Answer) => {};
  const held = new Promise<Answer>((resolve) => {
    answer = resolve;
  });
  const other = "f".repeat(32);
  const sent = hub(noAction("3".repeat(32)), held, noAction("4".repeat(32)), "lost");
  await open();
  await ask(CODE);
  await complain();
  await ask(other);
  expect(await screen.findByText(`Reference: ${"4".repeat(32)}`)).toBeOnTheScreen();
  answer(TAKEN);
  // The other report still takes its own complaint, with its own code.
  await complain();
  expect(await screen.findByText(en["complaint.lost"])).toBeOnTheScreen();
  expect(screen.queryByText(/received your complaint/)).toBeNull();
  expect(sent.map(({ body }) => body["code"])).toEqual([CODE, CODE, other, other]);
});
