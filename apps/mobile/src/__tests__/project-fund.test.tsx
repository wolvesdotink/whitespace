// What the owner of a project says its fund is for and was spent on: what every
// member reads, and how the owner says it, adds to it and takes an entry back.

import { createApiClient } from "@whitespace/api-client";
import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { type FundRecord, moneyApi, type ProjectSplit, storedPayment } from "../money/api";
import { dayIn, isAhead } from "../money/Fund";
import { SharesScreen } from "../money/SharesScreen";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const ID = "1".repeat(32);
type Entry = FundRecord["entries"][number];

const entry = (n: number, words: string | null = `Thing ${n}`): Entry => ({
  ...{ id: `${n}`.padStart(32, "0"), spent_on: `2026-05-0${n}`, amount: n * 1050, words },
});
const split = (purpose: string, ...entries: Entry[]): ProjectSplit => ({
  ...{ fund: 1, of: 1, hidden: false, held: false, shares: [] },
  purpose_missing: purpose === "",
  fund_record: { purpose, entries },
});
const answer = <T,>(value: T) => ({ ok: true, value }) as const;
const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const type = (id: string, text: string) => fireEvent.changeText(screen.getByTestId(id), text);

async function open(role: "owner" | "contributor", ...splits: ProjectSplit[]) {
  const memory = memoryApi({
    profiles: new Map([[OWN, profileOf(OWN, "quill", "Quill")]]),
    projects: new Map([
      [
        ID,
        {
          ...{ name: "Night Atlas", description: "", invitations: [] },
          members: [{ account: OWN, role }],
        },
      ],
    ]),
  });
  const raising = { goal: null, goals_open: true, total: 0, total_public: null, shown: null };
  memory.queue("readRaising", answer(raising));
  memory.queue("readSplit", ...splits.map(answer));
  await renderScreens(memory.api, {
    index: () => <SharesScreen api={memory.api} project={ID} />,
  });
  await screen.findByTestId("fund");
  return memory;
}

it("shows a member what the fund is for and what it was spent on, and changes nothing", async () => {
  await open(
    "contributor",
    split("Paint", entry(7), entry(6, null), entry(5), entry(4), entry(3), entry(2)),
  );
  const fund = screen.getByTestId("fund");
  expect(fund).toHaveTextContent(/fund is forPaint.*spent on.*May 7, 2026, €73\.50: .?Thing 7/);
  expect(fund).toHaveTextContent(/May 6, 2026, €63\.00: the owner took back/);
  expect(fund).toHaveTextContent(en["money.fund.unchecked"], { exact: false });
  expect(fund).not.toHaveTextContent(/Thing 2/);
  await press(en["money.fund.all"]);
  expect(fund).toHaveTextContent(/Thing 2/);
  expect(screen.queryByTestId("fund-purpose")).toBeNull();
  expect(within(fund).queryAllByRole("button")).toEqual([]);
  expect(screen.queryByText(en["money.fund.missing"])).toBeNull();
});

it("saves what the fund is for over what the owner read, and nothing else", async () => {
  const memory = await open("owner", split(""));
  expect(screen.getByText(en["money.fund.missing"])).toBeOnTheScreen();
  const save = () => screen.getByRole("button", { name: en["money.fund.save"] });
  expect(save()).toBeDisabled();
  await type("purpose", "a\n".repeat(7));
  expect(screen.getByText(en["money.fund.purposeWrong"])).toBeOnTheScreen();
  await type("purpose", "Paint");

  // Another device says something else, which the page reads with an entry.
  memory.queue("addSpent", answer(split("Tea").fund_record));
  memory.queue("readSplit", answer(split("Tea", entry(1))), answer(split("Tea", entry(1))));
  await type("spent-on", "2026-05-01");
  await type("spent-amount", "10");
  await type("spent-words", "Thing 1");
  await press(en["money.fund.add"]);
  await waitFor(() => expect(screen.getByTestId("fund")).toHaveTextContent(/fund is forTea/));
  expect(screen.getByTestId("purpose")).toHaveDisplayValue("Paint");
  memory.queue("sayPurpose", refused({ kind: "project", code: "words_changed" }));
  await press(en["money.fund.save"]);
  const told = await screen.findByTestId("fund-problem");
  expect(told).toHaveTextContent(en["money.fund.changed"]);

  // What was saved stands there, also when the page cannot be read again.
  memory.queue("sayPurpose", answer(split("Paint").fund_record));
  memory.queue("readSplit", refused({ kind: "unreachable" }), answer(split("Paint")));
  await press(en["money.fund.save"]);
  expect(await screen.findByTestId("unread")).toBeOnTheScreen();
  expect(screen.getByTestId("fund")).toHaveTextContent(/fund is forPaint/);
  await type("purpose", " Paint ");
  expect(save()).toBeDisabled();
  await press(en["common.tryAgain"]);
  await waitFor(() => expect(screen.queryByTestId("unread")).toBeNull());
  expect(screen.queryByText(en["money.fund.missing"])).toBeNull();
  const said = memory.requests.filter((sent) => sent.startsWith("PUT fund Paint"));
  expect(said).toEqual(["PUT fund Paint for ", "PUT fund Paint for Tea"]);
});

it("no longer says that the purpose is missing once it is saved, also when the read after it fails", async () => {
  const memory = await open("owner", split(""));
  memory.queue("sayPurpose", answer(split("Paint").fund_record));
  memory.queue("readSplit", refused({ kind: "unreachable" }));
  await type("purpose", "Paint");
  await press(en["money.fund.save"]);
  expect(await screen.findByTestId("unread")).toBeOnTheScreen();
  expect(screen.queryByText(en["money.fund.missing"])).toBeNull();
});

it("keeps shares that were saved meanwhile when the page cannot be read after the purpose", async () => {
  const memory = await open("owner", split(""));
  let say = (_: ReturnType<typeof answer<FundRecord>>) => {};
  memory.queue(
    "sayPurpose",
    new Promise((resolve) => {
      say = resolve;
    }),
  );
  await type("purpose", "Paint");
  await press(en["money.fund.save"]);
  // The owner divides the money before the hub answered.
  const hidden = { ...split(""), hidden: true };
  memory.queue("declareSplit", answer(hidden));
  memory.queue("readSplit", answer(hidden), refused({ kind: "unreachable" }));
  await press(en["money.shares.save"]);
  expect(await screen.findByText(en["money.shares.isHidden"])).toBeOnTheScreen();
  await act(async () => say(answer(split("Paint").fund_record)));
  expect(await screen.findByTestId("unread")).toBeOnTheScreen();
  expect(screen.getByTestId("fund")).toHaveTextContent(/fund is forPaint/);
  expect(screen.getByText(en["money.shares.isHidden"])).toBeOnTheScreen();
});

it("adds an entry once, also when the answer got lost", async () => {
  const memory = await open("owner", split("Paint"));
  const add = { name: en["money.fund.add"] };
  await type("spent-on", "31.02.2026");
  await type("spent-amount", "0");
  await type("spent-words", "a".repeat(201));
  for (const wrong of ["dayWrong", "amountWrong", "whatWrong"] as const) {
    expect(screen.getByText(en[`money.fund.${wrong}`])).toBeOnTheScreen();
  }
  await type("spent-words", "a\nb");
  expect(screen.getByText(en["money.fund.whatWrong"])).toBeOnTheScreen();
  await type("spent-on", "31.12.9999");
  expect(screen.getByText(en["money.fund.dayAhead"])).toBeOnTheScreen();
  await type("spent-on", "31.5.2026");
  expect(screen.getByText("May 31, 2026")).toBeOnTheScreen();
  await type("spent-amount", "42");
  expect(screen.getByRole("button", add)).toBeDisabled();
  await type("spent-words", " Two brushes ");
  const lost = refused({ kind: "unreachable" });
  const ids = () => {
    const sent = memory.requests.filter((request) => request.startsWith("PUT fund entry"));
    expect(sent.every((one) => one.endsWith(" 2026-05-31 4200 Two brushes"))).toBe(true);
    return sent.map((one) => one.split(" ")[3] ?? "");
  };
  memory.queue("addSpent", lost);
  memory.queue("readSplit", lost);
  await press(en["money.fund.add"]);
  expect(await screen.findByTestId("fund-problem")).toBeOnTheScreen();
  expect(screen.getByTestId("spent-words")).toHaveDisplayValue(" Two brushes ");

  // The same again has the same id. This time it arrived, and only its answer did not.
  memory.queue("addSpent", lost);
  const [id = ""] = ids();
  memory.queue("readSplit", answer(split("Paint", { ...entry(1, "Two brushes"), id })));
  await press(en["money.fund.add"]);
  await waitFor(() => expect(screen.getByTestId("spent-words")).toHaveDisplayValue(""));
  expect(screen.queryByTestId("fund-problem")).toBeNull();
  expect(ids()).toEqual([id, id]);
  expect(screen.getByTestId("fund")).toHaveTextContent(/Two brushes/);

  // What was written anew is another entry, which the first one cannot swallow.
  await type("spent-on", "2026-05-31");
  await type("spent-amount", "42");
  await type("spent-words", "Two");
  for (const [code, why] of [
    ["description_bad_characters", "whatWrong"],
    ["day_ahead", "dayAhead"],
    ["description_too_long", "whatWrong"],
  ] as const) {
    memory.queue("addSpent", refused({ kind: "project", code }));
    memory.queue("readSplit", answer(split("Paint")));
    await press(en["money.fund.add"]);
    const problem = await screen.findByTestId("fund-problem");
    expect(problem).toHaveTextContent(en[`money.fund.${why}`]);
  }
  memory.queue("readSplit", answer(split("Paint")));
  await type("spent-words", "Two brushes");
  memory.queue("addSpent", answer(split("Paint").fund_record));
  await press(en["money.fund.add"]);
  await waitFor(() => expect(screen.getByTestId("spent-words")).toHaveDisplayValue(""));
  const all = memory.requests.filter((request) => request.startsWith("PUT fund entry"));
  expect(new Set(all.map((one) => one.split(" ")[3])).size).toBe(3);
});

it("knows a day that only the hub takes for one to come, whose clock is behind", async () => {
  const body = JSON.stringify({ status: 400, code: "malformed" });
  const headers = { "Content-Type": "application/problem+json" };
  const client = createApiClient({
    baseUrl: "https://hub.test",
    fetch: async () => new Response(body, { status: 400, headers }),
    signer: () => "AAAA",
  });
  const money = moneyApi(client, storedPayment(undefined).of(OWN), { versionOf: () => "" });
  const { spent_on, amount } = entry(1);
  expect(await money.addSpent(ID, entry(1).id, { spent_on, amount, words: "Paint" })).toEqual(
    refused({ kind: "project", code: "day_ahead" }),
  );
});

it("takes an entry back only after a question", async () => {
  const memory = await open("owner", split("Paint", entry(2), entry(1, null)));
  const one = screen.getAllByRole("button", { name: /^Take back: May 2, 2026/ });
  expect(one).toHaveLength(1);
  expect(screen.queryByRole("button", { name: /May 1, 2026/ })).toBeNull();
  if (one[0]) await fireEvent.press(one[0]);
  expect(screen.getByText(en["money.fund.takeBackConfirm"])).toBeOnTheScreen();
  expect(memory.requests.filter((sent) => sent.startsWith("DELETE"))).toEqual([]);
  memory.queue("takeSpentBack", answer(split("Paint").fund_record));
  memory.queue("readSplit", answer(split("Paint", entry(2, null), entry(1, null))));
  await press(en["money.fund.takeBack"]);
  await waitFor(() => expect(screen.queryByTestId("confirm")).toBeNull());
  expect(memory.requests).toContain(`DELETE fund entry ${entry(2).id}`);
});

it.each([
  ["2026-05-31", "2026-05-31"],
  [" 1. 5. 2026 ", "2026-05-01"],
  ["2026-02-29", null],
  ["2028-02-29", "2028-02-29"],
  ["05/06/2026", null],
  ["31.05.26", null],
  ["0000-01-01", null],
])("reads the day %s", (text, day) => expect(dayIn(text)).toBe(day));

it("takes a day once it has begun somewhere on earth", () => {
  const begun = Date.UTC(2026, 4, 30, 10);
  expect([isAhead("2026-05-31", begun - 1), isAhead("2026-05-31", begun)]).toEqual([true, false]);
});
