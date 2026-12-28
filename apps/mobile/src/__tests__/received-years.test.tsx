// What came in each year, and the table of a year for a tax return.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen } from "expo-router/testing-library";
import type { ReceivedYear } from "../money/api";
import { ReceiveScreen } from "../money/ReceiveScreen";
import { memoryApi, OWN, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const { de } = MESSAGES;
const answer = <T,>(value: T) => ({ ok: true, value }) as const;
const january = {
  received: 0,
  work: 0,
  fees: -55,
  commission: -100,
  given_back: 1000,
  transferred: 0,
};
const march = {
  received: 123_456,
  work: 0,
  fees: 1905,
  commission: 12_345,
  given_back: 0,
  transferred: 9,
};
const total = {
  received: 123_456,
  work: 0,
  fees: 1850,
  commission: 12_245,
  given_back: 1000,
  transferred: 9,
};
const YEAR: ReceivedYear = {
  year: 2027,
  total,
  months: [
    { month: 1, moved: january },
    { month: 3, moved: march },
  ],
};

async function open(
  locale: "en" | "de",
  ...answers: Parameters<ReturnType<typeof memoryApi>["queue"]>[1][]
) {
  const { api, queue } = memoryApi();
  queue("readReceiving", answer({ state: "enabled", countries: ["DE"], supporters: null }));
  const nothing = { goal: null, goals_open: true, total: 0, total_public: null, shown: null };
  queue("readRaising", answer(nothing));
  queue("readYears", ...answers);
  const saveFile = jest.fn();
  const money = { ...api.money, saveFile };
  await renderScreens(api, { index: () => <ReceiveScreen api={{ ...api, money }} /> }, "/", {
    locale,
  });
  return saveFile;
}

it.each([
  ["en", "€1,234.56", ",", ["0.00", "-0.55", "-1.00", "10.00", "0.00"], "1234.56"],
  ["de", "1.234,56 €", ";", ["0,00", "-0,55", "-1,00", "10,00", "0,00"], "1234,56"],
] as const)(
  "shows a year in %s and saves its months as a table",
  async (locale, sum, mark, first, large) => {
    const saveFile = await open(locale, answer([YEAR]));
    const words = MESSAGES[locale];
    const paid = await screen.findByText(new RegExp(`^${words["money.years.received"]}: `));
    expect(paid).toHaveTextContent(`${words["money.years.received"]}: ${sum}`);
    await fireEvent.press(
      screen.getByRole("button", { name: words["money.years.save"].replace("{year}", "2027") }),
    );
    const [{ name, bytes }] = saveFile.mock.calls[0] ?? [];
    expect(name).toBe("whitespace-2027.csv");
    const text = new TextDecoder("utf-8", { ignoreBOM: true }).decode(bytes);
    expect(text.startsWith("\uFEFF")).toBe(true);
    const row = (cells: readonly string[]) => cells.map((cell) => `"${cell}"`).join(mark);
    const rows = text.slice(1).split("\r\n");
    expect(rows[0]).toBe(
      row([
        words["money.years.month"],
        words["money.years.received"],
        words["money.years.fees"],
        words["money.years.commission"],
        words["money.years.given_back"],
        words["money.years.transferred"],
        words["money.years.currency"],
      ]),
    );
    expect(rows[1]).toBe(row(["2027-01", ...first, "EUR"]));
    expect(rows[2]?.startsWith(row(["2027-03", large]))).toBe(true);
    expect(rows[3]?.startsWith(row([words["money.years.whole"], large]))).toBe(true);
    expect(rows).toContain(row([words["money.years.account"], OWN]));
    // A refund can still wait for what the payment provider sent on.
    expect(screen.getByTestId("years")).toHaveTextContent(new RegExp(words["money.years.later"]));
    expect(rows).toContain(row([words["money.years.later"]]));
  },
);

it("has a line and a column for agreed work in a year with some, and in no other", async () => {
  const work = { ...march, work: 45_000 };
  const later = { year: 2028, total: work, months: [{ month: 3, moved: work }] };
  const saveFile = await open("de", answer([later, YEAR]));
  const line = `${de["money.years.work"]}: 450,00\\s€`;
  expect(await screen.findByTestId("year-2028")).toHaveTextContent(new RegExp(line));
  expect(screen.getByTestId("year-2027")).not.toHaveTextContent(de["money.years.work"]);
  for (const year of ["2028", "2027"])
    await fireEvent.press(
      screen.getByRole("button", { name: de["money.years.save"].replace("{year}", year) }),
    );
  const [paid, other] = saveFile.mock.calls.map(([{ bytes }]) => new TextDecoder().decode(bytes));
  expect(paid).toContain(`"${de["money.years.received"]}";"${de["money.years.work"]}";`);
  expect(paid).toContain(`"2028-03";"1234,56";"450,00";`);
  expect(other).not.toContain(de["money.years.work"]);
  expect(paid).not.toContain(de["money.years.later"]);
});

it("stands nowhere before money came, and says when the hub did not answer", async () => {
  await open("en", answer([]));
  await screen.findByTestId("goal");
  expect(screen.queryByTestId("years")).toBeNull();
  await screen.unmount();
  await open("de", refused({ kind: "unreachable" }), answer([YEAR]));
  await fireEvent.press(await screen.findByRole("button", { name: de["common.tryAgain"] }));
  expect(await screen.findByText(de["money.years.title"])).toBeOnTheScreen();
});
