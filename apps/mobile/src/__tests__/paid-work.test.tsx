// What an organisation paid for agreed work, and the receipt of each payment.

import { createApiClient } from "@whitespace/api-client";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, within } from "expo-router/testing-library";
import { moneyApi, type PartPayment, storedPayment } from "../money/api";
import { PaidScreen } from "../money/PaidScreen";
import { memoryApi, OWN, profileOf } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

jest.mock("../legal/useLegalText", () => ({
  useLegalText: () => ({ state: { kind: "none" }, retry: () => {} }),
}));

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const NORTH = "1".repeat(32);
const REQUEST = "7".repeat(32);
/** Noon in UTC, so the day is the same in the time zone of any test. */
const NOON = 1_800_014_400;

const paid = (at: number, more: Partial<PartPayment> = {}): PartPayment => ({
  ...{ id: String(at).repeat(32), request: REQUEST, part: "c".repeat(64), is_month: false },
  ...{ pays: true, other: MIRA, amount: 10_000, commission: 1000, state: "paid" },
  ...{ opened_at: NOON - 60, expires_at: NOON + 60, paid_at: NOON, given_back: 0 },
  work: { title: "A walk", shows: "The pier." },
  ...more,
});

it("saves a receipt that says who paid whom, for what, when, how much and what went back", async () => {
  const { api, queue } = memoryApi({
    profiles: new Map([[MIRA, profileOf(MIRA, "mira", "Mira")]]),
    organisations: new Map([
      [
        NORTH,
        {
          ...{ name: "Studio North", description: "", invitations: [] },
          members: [{ account: OWN, role: "owner" }],
        },
      ],
    ]),
  });
  const old = paid(5, { state: "partly_given_back" });
  delete old.work;
  delete old.given_back;
  const rows = [
    paid(0, { state: "partly_given_back", given_back: 400 }),
    paid(1, { is_month: true, work: { title: "Walks", shows: null } }),
    paid(2, { work: null, state: "disputed", given_back: null }),
    paid(3, { other: null, state: "given_back", given_back: 10_000 }),
    old,
  ];
  queue("paidBy", { ok: true, value: { items: rows, nextCursor: null } });
  jest.spyOn(Date, "now").mockReturnValue((NOON + 3 * 86_400) * 1000);
  const saveFile = jest.fn();
  const money = { ...api.money, saveFile };
  await renderScreens(api, {
    index: () => <PaidScreen api={{ ...api, money }} organisation={NORTH} />,
    "request-parts/[request]": () => null,
  });
  const shown = await screen.findAllByTestId("payment");
  const row = (at: number) => {
    const payment = shown[at];
    if (payment === undefined) throw new Error(`no payment ${at}`);
    return payment;
  };
  for (const [at, words] of [
    [0, /€100\.00 on January 15, 2027.*Mira.*For a part of “.?A walk.?”: “.?The pier\..?”/],
    [0, /€4\.00 went back to the side that paid/],
    [1, /For a month of the partnership “.?Walks.?”.*Nothing of it went back/],
    [2, /The words that both sides signed for it are not here any more\. ?The bank/],
    [3, /An account that is deleted now.*All of it went back/],
    // An older hub names neither the work nor the sum.
    [4, /For a part of agreed work\. ?A part of it went back/],
  ] as const) {
    expect(row(at)).toHaveTextContent(words);
  }

  const receipt = { name: /^Receipt: €100\.00, January 15, 2027/ };
  await fireEvent.press(within(row(0)).getByRole("button", receipt));
  await fireEvent.press(screen.getByRole("button", { name: en["money.receipt.save"] }));
  const [{ name, bytes }] = saveFile.mock.calls[0] ?? [];
  expect(name).toBe(`whitespace-${"0".repeat(32)}.txt`);
  const saved: string[] = new TextDecoder().decode(bytes).trim().split("\n\n");
  for (const said of [
    /January 15, 2027/,
    /^Amount: €100\.00$/,
    new RegExp(`^Paid by .?Studio North \\(${NORTH}\\).? to .?Mira \\(@mira\\).?\\.$`),
    /The pier\./,
    /^As of January 18, 2027, .*: €4\.00 went back/,
    new RegExp("0".repeat(32)),
    /^This is a record of the payment, not an invoice\.$/,
  ]) {
    expect(saved).toContainEqual(expect.stringMatching(said));
  }
  expect(saved.join(" ")).not.toMatch(/\btax|\bgift|donation/i);
  await fireEvent.press(within(row(3)).getByRole("button", receipt));
  expect(row(3)).toHaveTextContent(/Paid by .* to an account that is deleted now\./);

  const parts = { name: /^Open the parts: €100\.00, January 15, 2027/ };
  await fireEvent.press(within(row(1)).getByRole("link", parts));
  expect(screen).toHavePathnameWithParams(`/request-parts/${REQUEST}?organisation=${NORTH}`);
});

it("asks on until a page has something that the organisation paid", async () => {
  const pages = [
    { payments: [paid(0, { pays: false }), paid(1, { paid_at: null })], next_cursor: "w2" },
    { payments: [paid(2)], next_cursor: "w3" },
    { payments: [paid(3, { pays: false })], next_cursor: null },
  ];
  const asked: string[] = [];
  const client = createApiClient({
    baseUrl: "https://hub.test",
    fetch: async (url) => {
      asked.push(new URL(`${url}`).search);
      return new Response(JSON.stringify(pages.shift()), {
        headers: { "Content-Type": "application/json" },
      });
    },
    signer: () => "AAAA",
  });
  const device = { versionOf: () => "" };
  const read = moneyApi(client, storedPayment(undefined).of(OWN), device).paidBy(NORTH);
  const first = await read(null);
  expect(first).toEqual({ ok: true, value: { items: [paid(2)], nextCursor: "w3" } });
  expect(await read("w3")).toEqual({ ok: true, value: { items: [], nextCursor: null } });
  expect(asked).toEqual([
    `?organisation=${NORTH}`,
    expect.stringMatching(/cursor=w2/),
    expect.stringMatching(/cursor=w3/),
  ]);
});
