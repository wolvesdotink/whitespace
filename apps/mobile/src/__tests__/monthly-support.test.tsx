// What an account gives each month: how it stands, the way to stop it, and new terms.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen } from "expo-router/testing-library";
import { AccessibilityInfo } from "react-native";
import type { LegalText } from "../legal/useLegalText";
import type { MonthlySupport } from "../money/api";
import { MonthlyScreen } from "../money/MonthlyScreen";
import { memoryApi, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const ID = "1".repeat(32);
/** Noon in UTC, so the day is the same in the time zone of any test. */
const NOON = 1_800_014_400;
const DAY = 86_400;

const textOf = (
  applies_from: string,
  says: string,
  language: LegalText["language"] = "en",
): LegalText => ({
  applies_from,
  language,
  blocks: [{ kind: "paragraph", runs: [{ text: says }] }],
});
/** What the hub serves, first and once the app asks again. */
const mockTexts = [textOf("2028-01-01", "New words."), textOf("2028-02-02", "Newer words.")];
jest.mock("../legal/useLegalText", () => ({
  useLegalText: () => {
    const { useState } = jest.requireActual<typeof import("react")>("react");
    const [at, setAt] = useState(0);
    return { state: { kind: "ready", text: mockTexts[at] }, retry: () => setAt(1) };
  },
}));

const support = {
  ...{ id: ID, recipient: MIRA, visibility: "recipient", amount: 1050, state: "active" },
  ...{ opened_at: NOON, next_charge_at: NOON + 30 * DAY, commission_basis_points: 825 },
  ...{ terms: "t1", terms_changed_at: null, last_payment: ID, last_paid_at: NOON },
  platform: false,
} satisfies MonthlySupport;
const answer = <T,>(value: T) => ({ ok: true, value }) as const;
const button = (name: string) => screen.findByRole("button", { name });
const press = async (name: string) => fireEvent.press(await button(name));
/** The label shows "Stop"; the name says which support. */
const STOP = /^Stop €10\.50 each month for .?Mira/;

async function open(...rows: Partial<MonthlySupport>[]) {
  const memory = memoryApi({ profiles: new Map([[MIRA, profileOf(MIRA, "mira", "Mira")]]) });
  const items = rows.map((row, at) => ({ ...support, id: String(at + 1).repeat(32), ...row }));
  memory.queue("readMonthly", answer({ items, nextCursor: null }));
  await renderScreens(memory.api, { index: () => <MonthlyScreen api={memory.api} /> });
  await screen.findAllByTestId("monthly-support");
  return memory;
}

const over = { next_charge_at: null, ended_at: NOON + 9 * DAY } as const;
it.each<[Partial<MonthlySupport>, string[], RegExp]>([
  [
    {},
    ["on February 14, 2027.", "keeps €0.86. That is its commission of 8.25%, any VAT included."],
    /stopped|ended/,
  ],
  [{ goal: "ended" }, [en["money.monthly.goalEnded"]], /stopped/],
  [
    { next_charge_at: null },
    ["The first payment is still being confirmed."],
    /1970|next payment comes/,
  ],
  [
    { state: "charge_failed", next_charge_at: null },
    [en["money.monthly.charge_failed"]],
    /next payment comes/,
  ],
  [
    { ...over, state: "ending", end_reason: "giver" },
    [
      "You stopped this support on January 24, 2027",
      "A payment it took before this support ended stays given",
    ],
    /nothing more|last payment reached/,
  ],
  [
    { ...over, state: "ended", end_reason: "giver" },
    [en["money.monthly.ended"], "last payment reached Whitespace on January 15, 2027"],
    /not confirmed/,
  ],
  [
    { ...over, state: "ended", end_reason: "money_back", recipient: null },
    ["This support ended on", en["money.monthly.why.money_back"], en["money.list.deleted"]],
    /You stopped|last payment reached/,
  ],
])(
  "says how a support stands, and offers to stop only one that runs: %#",
  async (row, said, not) => {
    await open(row);
    const panel = screen.getByTestId("monthly-support");
    for (const words of said) expect(panel).toHaveTextContent(words, { exact: false });
    expect(panel).not.toHaveTextContent(not);
    expect(screen.queryAllByRole("button", { name: STOP })).toHaveLength(row.ended_at ? 0 : 1);
  },
);

it("names Whitespace itself, which keeps no commission of what it gets", async () => {
  await open({ platform: true, recipient: null, commission_basis_points: 0 });
  const panel = screen.getByTestId("monthly-support");
  expect(panel).toHaveTextContent(/Whitespace.*The next payment comes on/);
  expect(panel).not.toHaveTextContent(/commission|deleted/);
  expect(
    screen.getByRole("button", { name: "Stop €10.50 each month for Whitespace" }),
  ).toBeOnTheScreen();
});

it("stops after one question, which stays open when the hub does not answer", async () => {
  const { requests, queue } = await open({}, { amount: 200 });
  await fireEvent.press(screen.getByRole("button", { name: STOP }));
  expect(screen.getByText(/^Stop giving €10\.50 each month\?/)).toBeOnTheScreen();
  expect(requests).not.toContain(`DELETE /payments/monthly/${ID}`);
  const ending = { ...support, ...over, state: "ending", end_reason: "giver" } as const;
  queue("stopMonthly", refused({ kind: "unreachable" }), answer(ending));
  await press(en["money.monthly.stop"]);
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  await press(en["money.monthly.stop"]);
  expect(await screen.findByText(/You stopped this support/)).toBeOnTheScreen();
  expect(screen.queryByText(/^Stop giving/)).toBeNull();
  // The other one still runs.
  expect(screen.getByText(/^The next payment comes/)).toBeOnTheScreen();
  expect(requests.filter((sent) => sent.startsWith("DELETE"))).toEqual(
    Array(2).fill(`DELETE /payments/monthly/${ID}`),
  );
});

it("lets a person agree only below the new text, beside which the old one opens", async () => {
  const { api, requests, queue } = await open({ terms_changed_at: NOON });
  expect(screen.getByText(en["money.monthly.terms"])).toBeOnTheScreen();
  expect(screen.getByText("The next payment would come on February 14, 2027.")).toBeOnTheScreen();
  const agree = { name: en["money.monthly.agree"] };
  queue("readAgreed", answer(textOf("2027-01-01", "Old words.", "de")));
  await press(en["money.monthly.readAgreed"]);
  expect(await screen.findByText("Old words.")).toBeOnTheScreen();
  // The new one is there in English too.
  expect(screen.queryByText(/only in German/)).toBeNull();
  expect(screen.queryByRole("button", agree)).toBeNull();
  await press(en["money.monthly.readTerms"]);
  expect(screen.getByText("New words.")).toBeOnTheScreen();
  expect(screen.queryByRole("checkbox")).toBeNull();
  // The hub serves another text by now: it shows before the next yes.
  queue("agreeMonthly", refused({ kind: "payment", code: "terms_not_current" }), answer(support));
  const moved = jest.spyOn(AccessibilityInfo, "sendAccessibilityEvent").mockClear();
  await press(agree.name);
  expect(await screen.findByText(en["money.error.terms"])).toBeOnTheScreen();
  // The button that was pressed is gone.
  expect(moved.mock.lastCall?.[0]).toHaveProperty("props.testID", "refused-yes");
  expect(screen.getByText("Newer words.")).toBeOnTheScreen();
  await press(agree.name);
  expect(await screen.findByText(/^The next payment comes/)).toBeOnTheScreen();
  expect(screen.queryByText(en["money.monthly.terms"])).toBeNull();
  expect(requests.filter((sent) => sent.startsWith("PUT"))).toEqual(
    mockTexts.map((text) => `PUT /payments/monthly/${ID}/terms ${api.money.versionOf(text)}`),
  );
});
