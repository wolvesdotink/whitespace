// A report without an account: what an address names, the code after a lost
// answer, what the code shows, and the way to the normal report, with the
// hub's answers in place of the hub.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen } from "expo-router/testing-library";
import ReportRoute from "../app/report/[post]";
import OpenReportRoute from "../app/report-content";
import { namedBy } from "../report/openReport";
import type { AccountApi } from "../session/controller";
import { problem } from "../testing/fakeHub";
import { memoryApi } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

let mockApi: AccountApi | null = null;
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => mockApi }));
jest.mock("../session/config", () => ({
  ...jest.requireActual("../session/config"),
  buildHubSettings: () => ({ url: "https://hub.example", rootKey: "AAAA" }),
}));

const { en } = MESSAGES;
const POST = `01${"ab".repeat(32)}`;
const COMMENT = `01${"cd".repeat(32)}`;
const AT = "https://app.example";
const CODE = "0123456789abcdef".repeat(2);
const RECEIVED = { report_id: "3".repeat(32), received_at: 1_800_000_000 };

const globals = globalThis as { fetch?: unknown };
const original = globals.fetch;
afterEach(() => {
  globals.fetch = original;
  mockApi = null;
});

type Answer = { status: number; body: unknown } | "lost";

/** Answers the requests in order and records them. */
function hub(...answers: Answer[]) {
  const sent: { url: string; body: Record<string, unknown>; signed: boolean }[] = [];
  globals.fetch = async (url: string, init: RequestInit) => {
    // The client sends a body as bytes.
    const body =
      init.body instanceof Uint8Array ? JSON.parse(new TextDecoder().decode(init.body)) : {};
    sent.push({ url, body, signed: new Headers(init.headers).has("Signature") });
    const answer = answers.shift();
    if (answer === undefined || answer === "lost") throw new TypeError("connection reset");
    const type = `application/${answer.status < 300 ? "" : "problem+"}json`;
    const headers = { "Content-Type": type };
    return new Response(JSON.stringify(answer.body), { status: answer.status, headers });
  };
  return sent;
}

const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));

async function open() {
  await renderScreens(
    memoryApi().api,
    { "report-content": OpenReportRoute, "report/[post]": ReportRoute },
    "/report-content",
  );
  // A real answer's body needs real timers to arrive.
  jest.useRealTimers();
}

async function name(address: string, button = en["openReport.next"]) {
  await fireEvent.changeText(screen.getByLabelText(en["openReport.address"]), address);
  await press(button);
}

it.each([
  [` ${AT}/post-comments/${POST}?author=x `, { kind: "post", post: POST }],
  [`${AT}/report/${POST}?comment=${COMMENT}`, { kind: "comment", post: POST, comment: COMMENT }],
  [`${AT}/report/${POST}?comment=x`, null],
  [`${AT}/u/@Ada`, { kind: "handle", handle: "ada" }],
  [`${AT}/post-comments/${COMMENT.slice(1)}`, null],
  [`${AT}/explore/${POST}`, null],
  ["ada", null],
])("%s names %j", (address, named) => {
  expect(namedBy(address)).toEqual(named);
});

it("gives the code only from the hub's answer, and repeats a lost report as the same one", async () => {
  const sent = hub(
    { status: 200, body: { account: "5".repeat(32) } },
    "lost",
    { status: 201, body: RECEIVED },
    { status: 200, body: { ...RECEIVED, code: CODE } },
  );
  await open();
  await name(`${AT}/u/ada`);
  await press(en["report.category.spam"]);
  await press(en["report.ground.guideline"]);
  await fireEvent.changeText(screen.getByLabelText(en["report.explanation"]), "Sells followers.");
  await press(en["report.send"]);
  expect(await screen.findByText(en["report.lost"])).toBeOnTheScreen();
  await press(en["common.tryAgain"]);
  expect(await screen.findByText(en["problem.server"])).toBeOnTheScreen();
  await press(en["common.tryAgain"]);
  expect(await screen.findByText("0123 4567 89ab cdef 0123 4567 89ab cdef")).toBeOnTheScreen();
  expect(screen.getByText(en["openReport.keep"])).toBeOnTheScreen();
  const [, first, ...repeats] = sent;
  expect(first?.url).toBe("https://hub.example/moderation/open-reports");
  const account = "5".repeat(32);
  const request_id = expect.stringMatching(/^[0-9a-f]{64}$/);
  expect(first?.body).toMatchObject({ account, category: "spam", request_id });
  expect(repeats).toEqual([first, first]);
  expect(sent.some(({ signed }) => signed)).toBe(false);
});

it("shows what became of the report of a code, however it is typed, and says when there is none", async () => {
  const complaint = { state: "possible" };
  const decision = { decided_at: 1, outcome: "removed", ground: "illegal", complaint };
  const lists = { reports: [], comment_reports: [], story_reports: [] };
  const body = { ...lists, profile_reports: [{ ...RECEIVED, account: null, decision }] };
  const sent = hub({ status: 200, body }, problem(404, "report_not_found"));
  await open();
  const field = screen.getByLabelText(en["openReport.code"]);
  await fireEvent.changeText(field, " 0123 4567-89AB CDEF 0123456789abcdef");
  await press(en["openReport.read"]);
  expect(await screen.findByText(/^Whitespace removed the profile on/)).toBeOnTheScreen();
  expect(screen.getByRole("link", { name: en["legal.contact"] })).toBeOnTheScreen();
  expect(sent[0]?.body).toEqual({ code: CODE });
  await fireEvent.changeText(field, "f".repeat(32));
  await press(en["openReport.read"]);
  expect(await screen.findByText(en["openReport.codeNothing"])).toBeOnTheScreen();
  expect(screen.queryByText(/^Whitespace removed the profile on/)).toBeNull();
});

it("offers a signed-in person the report with their account", async () => {
  mockApi = memoryApi().api;
  hub({ status: 200, body: {} });
  await open();
  await name(`${AT}/likes/${POST}`, en["openReport.signed"]);
  expect(await screen.findByText(en["report.intro"])).toBeOnTheScreen();
  expect(screen).toHavePathname(`/report/${POST}`);
});
