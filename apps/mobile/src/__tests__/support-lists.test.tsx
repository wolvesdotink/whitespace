// The lists of what an account gave and got, and the receipt of a payment.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, within } from "expo-router/testing-library";
import type { GivenPayment, ReceivedPayment } from "../money/api";
import { GivenScreen, ReceivedScreen } from "../money/SupportLists";
import { memoryApi, profileOf } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const ID = "9".repeat(32);
/** Noon in UTC, so the day is the same in the time zone of any test. */
const NOON = 1_800_014_400;

const mockNotice = {
  applies_from: "2027-01-01",
  language: "en",
  blocks: [
    { kind: "heading", text: "Operator" },
    { kind: "paragraph", runs: [{ text: "Example Hub, " }, { text: "Example Street 1" }] },
    { kind: "list", items: [[{ text: "HRB 1" }]] },
  ],
};
jest.mock("../legal/useLegalText", () => ({
  useLegalText: () => ({ state: { kind: "ready", text: mockNotice }, retry: () => {} }),
}));

const memory = () => memoryApi({ profiles: new Map([[MIRA, profileOf(MIRA, "mira", "Mira")]]) });
const pageOf = <T extends object>(base: T, ...rows: Partial<T>[]) => {
  const items = rows.map((row, at) => ({ ...base, id: String(at).repeat(32), ...row }));
  return { ok: true, value: { items, nextCursor: null } } as const;
};
const row = async (at: number) => {
  const payment = (await screen.findAllByTestId("payment"))[at];
  if (payment === undefined) throw new Error(`no payment ${at}`);
  return payment;
};

it("says of each payment what the recipient keeps, from whom, and where the money is", async () => {
  const { api, queue } = memory();
  const got = {
    ...{ id: ID, giver: MIRA, visibility: "recipient", amount: 1000, fee: 50, commission: 100 },
    ...{ share: 850, state: "arriving", due_at: NOON + 7 * 86_400, paid_at: NOON },
  } satisfies ReceivedPayment;
  const back = { share: 0, state: "given_back", gone_back: "bank" } as const;
  queue(
    "readReceived",
    pageOf<ReceivedPayment>(
      got,
      {},
      { giver: null, visibility: "unnamed", goal: "open" },
      { giver: null, ...back },
      { state: "going_back", gone_back: "operator" },
    ),
  );
  await renderScreens(api, { index: () => <ReceivedScreen api={api} /> });
  const first = await row(0);
  expect(first).toHaveTextContent(/€10\.00 on January 15, 2027.*Mira@mira/);
  expect(first).toHaveTextContent(/kept €1\.00 .* €0\.50\. Your share: €8\.50\./);
  expect(first).toHaveTextContent(/on January 22, 2027 or soon after/);
  expect(first).not.toHaveTextContent(/For your goal/);
  expect(await row(1)).toHaveTextContent(new RegExp(en["money.received.unnamed"]));
  expect(await row(1)).toHaveTextContent(/For your goal/);
  const last = await row(2);
  expect(last).toHaveTextContent(new RegExp(en["money.list.deleted"]));
  expect(last).toHaveTextContent(new RegExp(en["money.gone_back.bank"]));
  for (const at of [2, 3]) expect(await row(at)).not.toHaveTextContent(/Your share/);
});

it("saves a receipt with the words it shows, for a payment that arrived and no other", async () => {
  const { api, queue } = memory();
  const saveFile = jest.fn();
  const given = {
    ...{ id: ID, recipient: MIRA, visibility: "recipient", amount: 1000, commission: 100 },
    ...{ state: "paid", terms: "t", opened_at: NOON, expires_at: NOON, paid_at: NOON },
    platform: false,
  } satisfies GivenPayment;
  queue(
    "readGiven",
    pageOf<GivenPayment>(
      given,
      { id: ID, state: "partly_given_back", gone_back: "bank" },
      { state: "ended", paid_at: null, commission: null },
      { state: "given_back", gone_back: "bank", recipient: null },
      { gone_back: "operator", recipient: "c".repeat(32) },
      { platform: true, recipient: null, commission: 0 },
    ),
  );
  jest.spyOn(Date, "now").mockReturnValue((NOON + 3 * 86_400) * 1000);
  const money = { ...api.money, saveFile };
  await renderScreens(api, { index: () => <GivenScreen api={{ ...api, money }} /> });
  // The amount and the time tell one receipt of the list from another.
  const receipt = { name: /^Receipt: €10\.00, January 15, 2027, \d/ };
  expect(within(await row(1)).queryByRole("button", receipt)).toBeNull();
  await fireEvent.press(within(await row(0)).getByRole("button", receipt));
  await fireEvent.press(screen.getByRole("button", { name: en["money.receipt.save"] }));
  const [{ name, bytes }] = saveFile.mock.calls[0] ?? [];
  expect(name).toBe(`whitespace-${ID}.txt`);
  const saved = new TextDecoder().decode(bytes).trim().split("\n\n");
  for (const said of [
    /January 15, 2027/,
    /€10\.00/,
    /commission of €1\.00/,
    /Mira \(@mira\)/,
    /^As of January 18, 2027, .*: A part of the amount went back to you\. The bank/,
    new RegExp(ID),
    en["money.receipt.noInvoice"],
    "Example Hub, Example Street 1",
    "- HRB 1",
  ]) {
    expect(saved).toContainEqual(said instanceof RegExp ? expect.stringMatching(said) : said);
  }
  for (const line of saved.slice(1)) expect(await row(0)).toHaveTextContent(line, { exact: false });
  for (const [at, to] of [
    [2, /A gift to an account that is deleted now\./],
    [3, /A gift to .?Unnamed account \(c{32}\)/],
    [4, /2027Whitespace.*It goes towards what Whitespace costs.*A gift to Whitespace\./],
  ] as const) {
    await fireEvent.press(within(await row(at)).getByRole("button", receipt));
    expect(await row(at)).toHaveTextContent(to);
    expect(await row(at)).not.toHaveTextContent(/commission/);
  }
});
