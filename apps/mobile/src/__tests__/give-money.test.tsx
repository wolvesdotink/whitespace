// Giving money: who can be supported, what the form asks and sends, and what
// a person learns of a payment, at once, later, or after a lost answer.

import { MESSAGES } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { Linking, Platform } from "react-native";
import CostsRoute from "../app/platform-costs";
import { centsOf } from "../money/amount";
import {
  type GivenPayment,
  type MonthlySupport,
  moneyApi,
  storedPayment,
  type Terms,
} from "../money/api";
import { PaymentScreen } from "../money/PaymentPart";
import { supportHref } from "../money/routes";
import { SupportLink, SupportScreen } from "../money/SupportScreen";
import type { AccountApi, Outcome } from "../session/controller";
import { clientAnswering, problem } from "../testing/fakeHub";
import { deferred, memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const ID = "1".repeat(32);
const PAGE = "https://provider.example/pay/1";
const TERMS = {
  ...{ minimum: 200, maximum: 25_000, commission: 825 },
  ...{ monthly: true, supporters: false },
};

const answer = <T,>(value: T) => ({ ok: true, value }) as const;
const PAID = { amount: 1050, visibility: "unnamed", terms: "t1" } as const;
const view = (state: GivenPayment["state"], expires_at = 4_000_000_000) =>
  answer<GivenPayment>({
    ...PAID,
    platform: false,
    recipient: MIRA,
    id: ID,
    state,
    expires_at,
    opened_at: 1,
  });
const TEXT = { applies_from: "2027-01-01", language: "en", blocks: [] } as const;
const device = { versionOf: () => "" };

const mockLegal = jest.fn();
jest.mock("../legal/useLegalText", () => ({
  readLegalText: (...asked: unknown[]) => mockLegal(...asked),
}));
let mockApi: AccountApi | null = null;
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => mockApi }));

const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const type = (text: string) => fireEvent.changeText(screen.getByTestId("amount"), text);

type Memory = ReturnType<typeof memoryApi>;
const posts = ({ requests }: Memory) => requests.filter((sent) => sent.startsWith("POST"));
const kept = () => storedPayment(memoryStorage()).of(OWN);

const opened = jest.spyOn(Linking, "openURL");
beforeEach(() => {
  opened.mockReset().mockResolvedValue(undefined);
  mockLegal.mockReset().mockResolvedValue({ kind: "ready", text: TEXT });
});

/** A hub on which Mira can receive money, and, with `id`, the payment this device has under way. */
function hub(id?: string, storage = memoryStorage(), terms: Outcome<Terms | null> = answer(TERMS)) {
  if (id !== undefined) storedPayment(storage).of(OWN).write(id);
  const profiles = new Map([[MIRA, profileOf(MIRA, "mira", "Mira")]]);
  const memory = memoryApi({ profiles }, { storage });
  memory.queue("readTerms", terms);
  return memory;
}

const sayAdult = async () =>
  fireEvent.press(await screen.findByRole("checkbox", { name: en["money.adult"] }));

async function open(memory: Memory) {
  await renderScreens(memory.api, {
    index: () => <SupportScreen api={memory.api} kind="person" of="mira" />,
  });
  await sayAdult();
}

it("offers support where the hub says that this account can give it, and nowhere else", async () => {
  const memory = hub();
  await renderScreens(memory.api, {
    index: () =>
      ["1", "2"].map((key) => (
        <SupportLink key={key} api={memory.api} of={MIRA} href={supportHref("mira")} />
      )),
  });
  expect(await screen.findAllByRole("link", { name: en["money.support"] })).toHaveLength(1);
  const refusing = clientAnswering({ status: 200, body: { can_receive: false } });
  expect(await moneyApi(refusing, kept(), device).readTerms(MIRA)).toEqual(answer(null));
});

it("takes an amount within the limits, says who keeps what, and leaves for the provider", async () => {
  const memory = hub();
  await open(memory);
  for (const text of ["1.99", "250.01", "ten"]) {
    await type(text);
    expect(screen.getByText(/^Write an amount from €2\.00 to €250\.00/)).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: en["money.toProvider"] })).toBeDisabled();
  }
  await type("10,50");
  // 8.25 percent of 10.50 euros are 86.6 cents; the hub rounds down too.
  expect(screen.getByTestId("shares")).toHaveTextContent(
    /keeps €0\.86.*8\.25%, any VAT included.*€9\.64/,
  );
  await press(en["money.give.unnamed"]);
  expect(screen.getByText(en["money.give.operator"])).toBeOnTheScreen();
  memory.queue("pay", answer(PAGE));
  memory.queue("readPayment", view("open"));
  await press(en["money.toProvider"]);
  expect(await screen.findByText(/not confirmed/)).toBeOnTheScreen();
  expect(opened.mock.calls).toEqual([[PAGE]]);
  expect(posts(memory)).toEqual([
    expect.stringMatching(
      `^POST /payments/support [0-9a-f]{32} ${MIRA} 1050 unnamed once .*2027-01-01`,
    ),
  ]);
});

it("gives every month only once chosen, after it said what, when again, and how to stop", async () => {
  // The day the next month does not have.
  const now = jest.spyOn(Date, "now").mockReturnValue(new Date(2027, 0, 31, 12).getTime());
  const memory = hub();
  await open(memory);
  await type("10");
  expect(screen.getByRole("button", { name: en["money.give.once"] })).toBeSelected();
  expect(screen.queryByText(/every month until you stop/)).toBeNull();
  await press(en["money.give.monthly"]);
  const means = screen.getByText(/€10\.00 again every month until you stop/);
  expect(means).toHaveTextContent(/on about February 28, 2027\. .*stop at any time under/);
  await press(en["money.toProvider"]);
  await screen.findByTestId("money-problem");
  expect(posts(memory)).toEqual([expect.stringContaining(" 1000 recipient monthly ")]);
  now.mockRestore();
});

it("says what the person gives the same one every month already, before a second comes on top", async () => {
  const memory = hub();
  const of = { ...PAID, id: ID, recipient: MIRA, platform: false };
  const row = { ...of, opened_at: 1, commission_basis_points: 825 };
  const rows = (...changes: Partial<MonthlySupport>[]) =>
    changes.map((change): MonthlySupport => ({ ...row, state: "active", ...change }));
  const none = { state: "ended" } as const;
  memory.queue(
    "readMonthly",
    answer({ items: rows(none, { recipient: "c".repeat(32) }), nextCursor: "2" }),
    answer({ items: rows({}, { state: "charge_failed", amount: 500 }), nextCursor: null }),
  );
  await open(memory);
  expect(screen.queryByTestId("runs-already")).toBeNull();
  await press(en["money.give.monthly"]);
  expect(await screen.findByTestId("runs-already")).toHaveTextContent(
    /give .?Mira.? €15\.50 every/,
  );
  expect(screen.getByRole("link", { name: en["money.monthly.title"] })).toBeOnTheScreen();
  await press(en["money.give.once"]);
  expect(screen.queryByTestId("runs-already")).toBeNull();
  // Those ended, or are for somebody else.
  memory.queue("readMonthly", answer({ items: rows(none, { recipient: null }), nextCursor: null }));
  await press(en["money.give.monthly"]);
  expect(screen.queryByTestId("runs-already")).toBeNull();
});

it("offers no monthly support on a hub that is not open for it", async () => {
  const body = { can_receive: true, minimum: 200, maximum: 25_000, commission_basis_points: 825 };
  const closed = clientAnswering({ status: 200, body: { ...body, monthly: false } });
  const terms = await moneyApi(closed, kept(), device).readTerms(MIRA);
  await open(hub(undefined, undefined, terms));
  expect(screen.queryByTestId("rhythm")).toBeNull();
});

it("offers the platform itself on the web alone, once the operator opened it", async () => {
  const limits = { minimum: 200, maximum: 25_000 };
  const client = clientAnswering(
    { status: 200, body: { ...limits, monthly: true } },
    { status: 200, body: limits },
    problem(409, "payments_off"),
  );
  const asked = jest.spyOn(client, "get");
  const read = () => moneyApi(client, kept(), device).readTerms(null);
  expect(await read()).toEqual(answer(null));
  expect(asked).not.toHaveBeenCalled();
  const platform = jest.replaceProperty(Platform, "OS", "web");
  const terms = await read();
  expect(terms).toEqual(answer({ ...TERMS, commission: 0, monthly: true }));
  // An older hub takes one gift at a time.
  expect(await read()).toMatchObject({ value: { monthly: false } });
  expect(await read()).toEqual(answer(null));
  platform.restore();

  const memory = hub(undefined, undefined, terms);
  mockApi = memory.api;
  await renderScreens(memory.api, {
    index: CostsRoute,
    "support-platform": () => null,
  });
  await fireEvent.press(await screen.findByRole("link", { name: en["money.platform.title"] }));
  expect(screen).toHavePathname("/support-platform");
});

it("gives to the platform unnamed, says that nobody learns who it was, and what goes there every month already", async () => {
  const memory = hub(undefined, undefined, answer({ ...TERMS, commission: 0 }));
  const row = { ...PAID, recipient: null, opened_at: 1, commission_basis_points: 0 };
  const items: MonthlySupport[] = [
    { ...row, id: ID, state: "active", platform: true },
    { ...row, id: MIRA, state: "active", platform: false, amount: 700 },
  ];
  memory.queue("readMonthly", answer({ items, nextCursor: null }));
  await renderScreens(memory.api, {
    index: () => <SupportScreen api={memory.api} kind="platform" />,
  });
  await sayAdult();
  expect(screen.getByRole("heading", { name: en["money.platform.title"] })).toBeOnTheScreen();
  expect(screen.getByText(en["money.platform.unnamed"])).toBeOnTheScreen();
  expect(screen.queryByTestId("visibility")).toBeNull();
  await press(en["money.give.monthly"]);
  expect(await screen.findByTestId("runs-already")).toHaveTextContent(
    /give Whitespace €10\.50 every/,
  );
  await type("10,50");
  expect(screen.getByTestId("shares")).toHaveTextContent(/takes no commission.*€10\.50/);
  // The answer is lost, and later the payment is still open.
  const open = view("open").value;
  const paying = { ...open, recipient: null, platform: true, monthly: ID };
  memory.queue("readPayment", answer(paying));
  memory.queue("pay", answer(PAGE));
  await press(en["money.toProvider"]);
  await press(en["money.payment.goOn"]);
  const sent = " platform 1050 unnamed monthly ";
  expect(posts(memory)).toEqual([expect.stringContaining(sent), expect.stringContaining(sent)]);

  const client = clientAnswering({ status: 200, body: { url: PAGE } });
  const post = jest.spyOn(client, "post");
  const gift = { ...PAID, id: ID, monthly: false, goal: null };
  await moneyApi(client, kept(), device).pay({ ...gift, to: { platform: true } });
  const body = { ...gift, platform: true, adult: true, words: 1 };
  expect(post).toHaveBeenCalledWith("/payments/support", { body });
});

it("repeats a lost request as the same payment, and another amount or rhythm as a new one", async () => {
  const [memory, lost] = [hub(), refused({ kind: "unreachable" })];
  memory.queue("pay", lost, lost, lost, lost);
  await open(memory);
  for (const text of ["10", "10", "20", "20"]) {
    if (posts(memory).length === 3) await press(en["money.give.monthly"]);
    await type(text);
    await press(en["money.toProvider"]);
    await screen.findByTestId("money-problem");
  }
  const [first, second, ...others] = posts(memory).map((request) => request.split(" ")[2]);
  expect(second).toBe(first);
  expect(new Set([first, ...others]).size).toBe(3);
});

it("asks again under the new terms once the hub says that they changed", async () => {
  const storage = memoryStorage();
  const memory = hub(undefined, storage);
  memory.queue("readTerms", answer(TERMS));
  memory.queue("pay", refused({ kind: "payment", code: "terms_not_current" }), answer(PAGE));
  await open(memory);
  await type("10");
  mockLegal.mockResolvedValue({ kind: "ready", text: { ...TEXT, applies_from: "2027-02-02" } });
  await press(en["money.toProvider"]);
  expect(await screen.findByText(en["money.error.terms"])).toBeOnTheScreen();
  // As `moneyApi` does for a payment that the hub refused.
  storedPayment(storage).of(OWN).clear();
  await press(en["money.toProvider"]);
  await waitFor(() => expect(opened).toHaveBeenCalled());
  const [first, second] = posts(memory);
  expect(second).toContain("2027-02-02");
  expect(second?.split(" ")[2]).not.toBe(first?.split(" ")[2]);
});

it("counts for the goal unless the person says no, and asks again once the goal ended", async () => {
  const storage = memoryStorage();
  const memory = hub(undefined, storage);
  const goal = { id: "9".repeat(32), amount: 50_000, words: "A saddle.", percent: 40 };
  memory.queue("readRaised", answer({ goal }), answer(null));
  memory.queue("readTerms", answer(TERMS));
  const lost = refused({ kind: "unreachable" });
  memory.queue("pay", lost, refused({ kind: "payment", code: "goal_ended" }), lost);
  await open(memory);
  await type("10");
  const asked = screen.getByTestId("towards");
  expect(asked).toHaveTextContent(
    /€500\.00 for this:A saddle\.The money goes to .?Mira.? either way/,
  );
  expect(asked).not.toHaveTextContent(/every month/);
  const who = screen.getByTestId("visibility");
  await fireEvent.press(within(who).getByRole("button", { name: en["money.give.unnamed"] }));
  expect(who).toHaveTextContent(/the time and whether it counts towards the goal, but not/);
  await press(en["money.give.monthly"]);
  expect(asked).toHaveTextContent(/ends the goal, you go on giving every month without a goal/);
  const go = async () => {
    await press(en["money.toProvider"]);
    await screen.findByTestId("money-problem");
    storedPayment(storage).of(OWN).clear();
  };
  await fireEvent.press(within(asked).getByRole("button", { name: en["money.no"] }));
  await go();
  await fireEvent.press(within(asked).getByRole("button", { name: en["money.yes"] }));
  await go();
  expect(await screen.findByText(en["money.error.goalEnded"])).toBeOnTheScreen();
  expect(screen.queryByTestId("towards")).toBeNull();
  await go();
  const sent = posts(memory).map((request) => request.split(" "));
  expect(sent.map((words) => (words[7] === "for" ? words[8] : null))).toEqual([
    null,
    goal.id,
    null,
  ]);
  expect(new Set(sent.map((words) => words[2])).size).toBe(3);
});

it("keeps the form back until the goal could be read, and no payment under way", async () => {
  const memory = hub(ID);
  memory.queue("readPayment", view("paid"));
  memory.queue("readRaised", refused({ kind: "unreachable" }));
  memory.queue("readTerms", answer(TERMS));
  await renderScreens(memory.api, {
    index: () => <SupportScreen api={memory.api} kind="person" of="mira" />,
  });
  expect(await screen.findByText(en["money.payment.paid"])).toBeOnTheScreen();
  await press(en["money.give.another"]);
  expect(screen.queryByTestId("amount")).toBeNull();
  await press(en["common.tryAgain"]);
  expect(await screen.findByTestId("amount")).toBeOnTheScreen();
});

it("takes no money on a hub without terms for supporters", async () => {
  const memory = hub();
  mockLegal.mockResolvedValue({ kind: "none" });
  await renderScreens(memory.api, {
    index: () => <SupportScreen api={memory.api} kind="person" of="mira" />,
  });
  expect(await screen.findByText(en["money.error.cannotReceive"])).toBeOnTheScreen();
});

it("says before it leaves that a browser which stores nothing cannot tell of the payment", async () => {
  const memory = hub(undefined, memoryStorage(true));
  memory.queue("pay", answer(PAGE), answer(PAGE));
  await open(memory);
  await type("10");
  await press(en["money.toProvider"]);
  expect(await screen.findByText(en["money.give.notKept"])).toBeOnTheScreen();
  expect(opened).not.toHaveBeenCalled();
  await press(en["money.toProvider"]);
  await waitFor(() => expect(opened.mock.calls).toEqual([[PAGE]]));
  const [first, second] = posts(memory);
  expect(second).toBe(first);
});

it("starts no payment beside one that another tab began since", async () => {
  const storage = memoryStorage();
  const memory = hub(undefined, storage);
  memory.queue("readPayment", view("open"));
  await open(memory);
  await type("10");
  storedPayment(storage).of(OWN).write(ID);
  await press(en["money.toProvider"]);
  expect(await screen.findByText(/not confirmed/)).toBeOnTheScreen();
  expect(posts(memory)).toEqual([]);
});

it("leaves for no page once the person left the form", async () => {
  const memory = hub();
  const page = deferred<Outcome<string>>();
  memory.queue("pay", page.promise);
  await open(memory);
  await type("10");
  await press(en["money.toProvider"]);
  await act(async () => router.replace("/profile"));
  await act(async () => page.resolve(answer(PAGE)));
  expect(opened).not.toHaveBeenCalled();
});

it("goes on with a payment as it began, and says once that nobody can pay any more", async () => {
  const memory = hub(ID);
  const goal_id = "9".repeat(32);
  const month = answer({ ...view("open").value, monthly: ID, goal_id });
  memory.queue("readPayment", month, month);
  memory.queue("pay", refused({ kind: "payment", code: "support_closed" }));
  await renderScreens(memory.api, { index: () => <PaymentScreen api={memory.api} /> });
  await press(en["money.payment.goOn"]);
  expect(await screen.findAllByText(en["money.payment.over"])).toHaveLength(1);
  expect(screen.queryByText(en["money.payment.goOn"])).toBeNull();
  expect(posts(memory)).toEqual([expect.stringContaining(` monthly for ${goal_id} `)]);
});

it.each([
  [answer(null), "unknown"],
  [view("open", 1), "over"],
  [view("ended"), "ended"],
] as const)(
  "says what became of a payment, and leads on to pay no other than an open one: %#",
  async (read, words) => {
    const memory = hub(ID);
    memory.queue("readPayment", read);
    await renderScreens(memory.api, { index: () => <PaymentScreen api={memory.api} /> });
    expect(await screen.findByText(en[`money.payment.${words}`])).toBeOnTheScreen();
    expect(screen.queryByText(en["money.payment.goOn"])).toBeNull();
  },
);

it("keeps the id of a payment only from before its request until its end is known", async () => {
  const id = kept();
  const money = (...answers: Parameters<typeof clientAnswering>) =>
    moneyApi(clientAnswering(...answers), id, device);
  const pay = (payment: string, ...answers: Parameters<typeof clientAnswering>) =>
    money(...answers).pay({
      ...PAID,
      id: payment,
      to: { recipient: MIRA },
      monthly: false,
      goal: null,
    });
  const read = (body: object) => money({ status: 200, body }).readPayment(ID);
  await pay(ID, problem(409, "cannot_receive"));
  expect(id.read()).toBeNull();
  await pay(ID);
  expect(await pay(ID, problem(503, "provider_unavailable"))).toEqual(
    refused({ kind: "payment", code: "no_page" }),
  );
  await pay("2".repeat(32), problem(409, "support_limit_reached"));
  await pay(ID, problem(409, "support_limit_reached"));
  await read({ state: "open", recipient: MIRA });
  expect(id.read()).toBe(ID);
  await read({ state: "paid", recipient: MIRA });
  expect(id.read()).toBeNull();
});

it("reads an amount as people type it, and guesses at no thousands", () => {
  const typed = ["10", " 10,5 €", "€10.05", "1.000", "1,2,3", "-5", ""];
  expect(typed.map(centsOf)).toEqual([1000, 1050, 1005, null, null, null, null]);
});
