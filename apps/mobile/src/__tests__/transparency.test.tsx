// The page of the published transparency numbers, with the hub's answer in
// place of the hub.

import type { components } from "@whitespace/api-client";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, within } from "expo-router/testing-library";
import TransparencyRoute from "../app/transparency-report";
import { TRANSPARENCY_PATH } from "../legal/routes";
import { memoryApi } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

jest.mock("../session/config", () => ({
  ...jest.requireActual("../session/config"),
  buildHubSettings: () => ({ url: "https://hub.example", rootKey: "AAAA" }),
}));

const tally = (total: number | null, kinds: Record<string, number> = {}, median?: number) => ({
  total,
  kinds,
  median_seconds: median ?? null,
});

const NUMBERS: components["schemas"]["TransparencyNumbers"] = {
  reports: tally(1258, {
    guideline_hate: 58,
    guideline_other: 1100,
    illegal_from_a_newer_hub: 100,
  }),
  decisions: tally(
    51,
    {
      warned_guideline_harassment: 31,
      warned_illegal: 15,
      marked_as_ad_guideline_unlabelled_ad: 5,
    },
    10_800,
  ),
  known_images: tally(12, { confirmed: 7, refuted: 5 }),
  measures: tally(null),
  complaints: tally(12, { author: 7, reporter: 5 }),
  complaint_decisions: tally(28, { author_stands: 11, author_reversed: 9, reporter_stands: 8 }),
  appeals: tally(40, { comment: 40 }),
  appeal_decisions: tally(40, { stands: 30, reversed: 10 }, 176_400),
  reviewer: tally(0),
  reviewer_counted_from: "2028-01-01",
  not_counted: ["monthly_users"],
};
const LATER = { year: 2028, published_at: 1_862_640_000, numbers: NUMBERS };
const HIDDEN = {
  ...NUMBERS,
  reports: tally(0),
  decisions: tally(51, {}, 10_800),
  appeal_decisions: tally(9),
  reviewer_counted_from: "2027-03-01",
};
const EARLIER = { year: 2027, published_at: 1_831_104_000, numbers: HIDDEN };

const globals = globalThis as { fetch?: unknown };
const original = globals.fetch;
afterEach(() => {
  globals.fetch = original;
});

/** Opens the page. Each read gets the next answer, and `null` is none. */
async function open(...answers: (readonly unknown[] | null)[]) {
  globals.fetch = async () => {
    const years = answers.shift() ?? null;
    if (years === null) throw new TypeError("connection reset");
    return new Response(JSON.stringify({ years }), {
      headers: { "Content-Type": "application/json" },
    });
  };
  const routes = { [TRANSPARENCY_PATH.slice(1)]: TransparencyRoute };
  await renderScreens(memoryApi().api, routes, TRANSPARENCY_PATH);
  // A real answer's body needs real timers to arrive.
  jest.useRealTimers();
}

const part = async (name: string) => within(await screen.findByTestId(`transparency-${name}`));

it("tells the newest year in words, and another one a press away", async () => {
  await open([LATER, EARLIER]);
  const reports = await part("reports");
  expect(reports.getByText("1,258 reports came in.")).toBeOnTheScreen();
  const names = reports.getAllByTestId("cost-name").map((name) => name.props["children"]);
  expect(names).toEqual([
    "Something else (against the guidelines)",
    "something this version of the app cannot name (against the law)",
    "Hate (against the guidelines)",
  ]);
  expect(reports.getAllByTestId("cost-amount")[0]).toHaveTextContent("1,100");
  const decisions = await part("decisions");
  expect(decisions.getByText(/^12 cases were decided after a match with a list/)).toBeOnTheScreen();
  expect(decisions.getByText("The match was wrong")).toBeOnTheScreen();
  for (const outcome of [
    "Warned for messages against the guidelines: Harassment",
    "Warned for messages against the law",
    "Marked as advertising",
  ])
    expect(decisions.getByText(outcome)).toBeOnTheScreen();
  const complaints = await part("complaints");
  expect(complaints.getByText(/ 9 of these 28 complaints changed the/)).toBeOnTheScreen();
  // A complaint can be about the ground of a removal, so its outcome says nothing of what is up.
  for (const outcome of [
    "Published by the person who complained: the decision stands",
    "Published by the person who complained: the decision was reversed",
    "Reported by the person who complained: the decision stands",
  ])
    expect(complaints.getByText(outcome)).toBeOnTheScreen();
  const reviewer = await part("reviewer");
  expect(reviewer.getByText("It judged no comments.")).toBeOnTheScreen();
  expect(
    reviewer.getByText(/ 40 comments\. .* within 3 days\. In 10 of these 40 cases they overturned/),
  ).toBeOnTheScreen();
  expect(screen.getByText(/ to its end, in UTC\.$/)).toBeOnTheScreen();
  expect(screen.getByText("How many people use Whitespace each month")).toBeOnTheScreen();

  await fireEvent.press(screen.getByRole("button", { name: "2027" }));
  expect(screen.getByRole("heading", { name: "The year 2027" })).toBeOnTheScreen();
  expect(screen.getByText("No reports came in.")).toBeOnTheScreen();
  expect(screen.getByText(/ UTC, except .* that counts from March 1, 2027\.$/)).toBeOnTheScreen();
  const from = "It judged no comments. This counts from March 1, 2027 only.";
  expect(screen.getByText(from)).toBeOnTheScreen();
});

it("says fewer than 5 of a hidden total only, and of hidden kinds that they are left out", async () => {
  await open([EARLIER]);
  const decisions = await part("decisions");
  expect(
    decisions.getByText(/^51 cases .* within 3 hours of the first report\. How they divide up is/),
  ).toBeOnTheScreen();
  expect(decisions.getAllByText(/ewer than 5/)).toHaveLength(1);
  const reviewer = await part("reviewer");
  expect(reviewer.getByText(/ How often they overturned the reviewer is left/)).toBeOnTheScreen();
});

it("says that no year is published yet, once the read worked", async () => {
  await open(null, []);
  await fireEvent.press(
    await screen.findByRole("button", { name: MESSAGES.en["common.tryAgain"] }),
  );
  expect(await screen.findByText(MESSAGES.en["transparency.none"])).toBeOnTheScreen();
  expect(screen.queryByText(/^The year/)).toBeNull();
});
