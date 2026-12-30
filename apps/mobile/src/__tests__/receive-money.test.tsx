// Setting up to receive money: what a person has to state first, the way to
// the payment provider and back, and what each answer of the hub leads to.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { AppState, Linking } from "react-native";
import FromProviderRoute from "../app/from-provider/receiving";
import { moneyApi, storedPayment } from "../money/api";
import { MoneySection, ReceiveScreen } from "../money/ReceiveScreen";
import { storesFor } from "../state/accountStores";
import { clientAnswering, problem } from "../testing/fakeHub";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

// The browser that a phone opened: nobody is signed in there.
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => null }));

let mockOffered = false;
jest.mock("../collaborations/offered", () => ({
  get COLLABORATIONS_OFFERED() {
    return mockOffered;
  },
}));

const en = MESSAGES.en;
const PAGE = "https://provider.example/setup/1";
const START = "POST /payments/onboarding DE";
const LINK = "POST /payments/onboarding/link";

/** The 15th, or the 16th in the time zones furthest east. */
const NOON = Date.UTC(2027, 0, 15, 12) / 1000;
const answer = <T,>(value: T) => ({ ok: true, value }) as const;
const receiving = (state: string) => answer({ state, countries: ["FR", "DE"], supporters: null });
const own = (legal_notice: string | null, removed = false) => {
  const field = { field: "legal_notice", case_id: "1d".repeat(16) } as const;
  const removed_fields = removed ? [field] : [];
  return answer({ ...profileOf(OWN, "quill", "Quill"), legal_notice, removed_fields });
};
const button = (name: string) => screen.findByRole("button", { name });
const saying = (words: string) =>
  waitFor(() => expect(screen.getByTestId("receiving")).toHaveTextContent(words));

const opened = jest.spyOn(Linking, "openURL");
beforeEach(() => {
  opened.mockReset().mockResolvedValue(undefined);
});

async function open(...states: string[]) {
  const memory = memoryApi();
  memory.queue("readReceiving", ...states.map(receiving));
  await renderScreens(memory.api, { index: () => <ReceiveScreen api={memory.api} /> });
  await screen.findByTestId("receiving");
  return memory;
}

async function state() {
  await fireEvent.press(await button(en["money.receive.chooseCountry"]));
  await fireEvent.press(await button("Germany"));
  await fireEvent.press(screen.getByRole("checkbox", { name: en["money.adult"] }));
  await fireEvent.press(screen.getByRole("checkbox", { name: en["money.receive.notice"] }));
}

it("opens the provider's page once the country and both statements are there", async () => {
  const memory = await open("not_begun", "pending");
  memory.queue("startReceiving", answer(PAGE));
  await fireEvent.press(await button(en["money.receive.chooseCountry"]));
  await fireEvent.press(await button("Germany"));
  await fireEvent.press(screen.getByRole("checkbox", { name: en["money.adult"] }));
  expect(await button(en["money.toProvider"])).toBeDisabled();
  await fireEvent.press(screen.getByRole("checkbox", { name: en["money.receive.notice"] }));
  await fireEvent.press(await button(en["money.toProvider"]));
  await saying(en["money.receive.pending"]);
  expect(memory.requests).toEqual([START]);
  expect(opened.mock.calls).toEqual([[PAGE]]);
});

it("says that pay for agreed work is no gift, only where agreed work is offered", async () => {
  await open("not_begun");
  expect(screen.getByText(en["money.receive.meansGift"])).toBeOnTheScreen();
  expect(screen.queryByText(en["money.receive.meansWork"])).toBeNull();
  await screen.unmount();
  mockOffered = true;
  await open("not_begun");
  mockOffered = false;
  expect(screen.getByText(en["money.receive.meansWork"])).toBeOnTheScreen();
});

it("goes on without a second statement after the provider gave no page", async () => {
  const memory = await open("not_begun", "pending", "pending");
  memory.queue("startReceiving", refused({ kind: "payment", code: "provider_unavailable" }));
  memory.queue("continueReceiving", answer(PAGE));
  await state();
  await fireEvent.press(await button(en["money.toProvider"]));
  await saying(en["money.receive.pending"]);
  expect(screen.getByTestId("money-problem")).toHaveTextContent(en["money.error.provider"]);
  await fireEvent.press(await button(en["money.toProvider"]));
  await waitFor(() => expect(opened.mock.calls).toEqual([[PAGE]]));
  expect(memory.requests).toEqual([START, LINK]);
});

it.each([
  ["not_begun", null],
  ["pending", null],
  ["enabled", "bank"],
])(
  "says from which day a new device can go to the provider instead of leading there: %s",
  async (state, wait) => {
    const recent = { id: "own", own: true, signedInAt: 0, newUntil: NOON };
    const memory = memoryApi({ devices: [{ ...recent, pausedUntil: null, endedAt: null }] });
    await storesFor(memory.api).devices.load();
    memory.queue("readReceiving", receiving(state));
    if (wait !== null)
      memory.queue(
        "readPayouts",
        answer({ next: { wait, at: null }, enough: 100, bank: null, payouts: [] }),
      );
    await renderScreens(memory.api, { index: () => <ReceiveScreen api={memory.api} /> });
    expect(await screen.findByTestId("new-device")).toHaveTextContent(
      /only from January 1[56], 2027.* A device you signed in on earlier may be able to do it now\.$/,
    );
    expect(screen.queryByRole("button", { name: en["money.toProvider"] })).toBeNull();
    expect(screen.queryByRole("checkbox", { name: en["money.adult"] })).toBeNull();
  },
);

it("asks again for somebody who is back before the hub heard from the provider", async () => {
  await open("pending", "in_review", "enabled");
  await fireEvent.press(await button(en["money.payment.check"]));
  await saying(en["money.receive.in_review"]);
  expect(screen.queryByRole("button", { name: en["money.toProvider"] })).toBeNull();
  await fireEvent.press(await button(en["money.payment.check"]));
  await saying(en["money.receive.enabled"]);
  expect(screen.queryByRole("button", { name: en["money.payment.check"] })).toBeNull();
});

it("reads how far the account is again when the person comes back, and drops an error about before", async () => {
  const listen = jest.mocked(AppState.addEventListener);
  listen.mockClear();
  const memory = await open("pending", "pending", "enabled");
  memory.queue("continueReceiving", refused({ kind: "unreachable" }));
  memory.queue("readProfile", answer(null), own(null));
  await fireEvent.press(await button(en["money.toProvider"]));
  expect(await screen.findByTestId("money-problem")).toBeOnTheScreen();
  await act(async () => {
    for (const [event, listener] of listen.mock.calls) if (event === "change") listener("active");
  });
  await saying(en["money.receive.enabled"]);
  expect(screen.queryByTestId("money-problem")).toBeNull();
  expect(screen.getByText("@quill")).toBeOnTheScreen();
});

it.each(["enabled", "disabled", "closed"] as const)(
  "says what %s means and leads nowhere",
  async (state) => {
    await open(state);
    await saying(en[`money.receive.${state}`]);
    expect(screen.queryByText(en["money.toProvider"])).toBeNull();
  },
);

const NEXT_YEAR = Date.UTC(2027, 3, 1) / 1000;
it.each([
  ["sum", "money.payouts.sum", NEXT_YEAR],
  ["month", "money.payouts.month", NEXT_YEAR],
  ["disputed", "money.payouts.disputed", null],
  ["bank", "money.payouts.bank", null],
] as const)("says why money waits as %s, and what left before", async (wait, sentence, at) => {
  const memory = memoryApi();
  memory.queue("readReceiving", receiving("enabled"), receiving("enabled"));
  const payouts = [
    { id: "a", amount: 1234, made_at: Date.UTC(2027, 1, 2) / 1000, status: "failed" },
    { id: "b", amount: 2600, made_at: Date.UTC(2027, 0, 5) / 1000, status: "paid" },
  ];
  memory.queue("readPayouts", answer({ next: { wait, at }, enough: 2500, bank: null, payouts }));
  await renderScreens(memory.api, { index: () => <ReceiveScreen api={memory.api} /> });
  const panel = await screen.findByTestId("payouts");
  expect(panel).toHaveTextContent(en[sentence].replace("{enough}", "€25.00"), { exact: false });
  const latest = "It goes to your bank on April 1, 2027 at the latest.";
  expect(screen.queryAllByText(latest)).toHaveLength(at === null ? 0 : 1);
  expect(panel).toHaveTextContent(/€12\.34 on February 2, 2027.*€26\.00 on January 5, 2027/);
  const correct = screen.queryByRole("button", { name: en["money.toProvider"] });
  if (wait !== "bank") return expect(correct).toBeNull();
  memory.queue("continueReceiving", answer(PAGE));
  await fireEvent.press(await button(en["money.toProvider"]));
  await waitFor(() => expect(opened.mock.calls).toEqual([[PAGE]]));
});

it.each([
  ["and money that waits for it", "new_bank", "enabled", 0],
  ["also while no money is there", null, "enabled", 0],
  ["also while the provider checks the account", null, "in_review", 0],
  ["also by a clock that is weeks ahead", "new_bank", "enabled", 20 * 86_400],
] as const)("says from when on money goes to a new bank, %s", async (_, wait, state, ahead) => {
  jest.spyOn(Date, "now").mockReturnValue((NOON + ahead) * 1000);
  const memory = memoryApi();
  memory.queue("readReceiving", receiving(state), receiving(state));
  const [since, opens_at] = [NOON - 4 * 86_400, NOON + 10 * 86_400];
  const next = wait && { wait, at: opens_at };
  memory.queue(
    "readPayouts",
    answer({ next, enough: 2500, bank: { since, opens_at }, payouts: [] }),
  );
  await renderScreens(memory.api, { index: () => <ReceiveScreen api={memory.api} /> });
  expect(await screen.findByTestId("new-bank")).toHaveTextContent(
    /on January 11, 2027.* No money goes there before January 25, 2027/,
  );
  // That day is no last day.
  expect(screen.queryByText(/at the latest/)).toBeNull();
  // Whoever did not set it needs the way there, and reads what a mistake costs.
  expect(screen.getByText(en["money.receive.checkBank"])).toBeOnTheScreen();
  memory.queue("continueReceiving", answer(PAGE));
  await fireEvent.press(await button(en["money.toProvider"]));
  await waitFor(() => expect(opened.mock.calls).toEqual([[PAGE]]));
});

it("says nothing of a bank that is not new any more", async () => {
  jest.spyOn(Date, "now").mockReturnValue(NOON * 1000);
  const memory = memoryApi();
  memory.queue("readReceiving", receiving("enabled"));
  const bank = { since: 0, opens_at: NOON };
  memory.queue("readPayouts", answer({ next: null, enough: 2500, bank, payouts: [] }));
  await renderScreens(memory.api, { index: () => <ReceiveScreen api={memory.api} /> });
  expect(await screen.findByTestId("payouts")).toBeOnTheScreen();
  expect(screen.queryByTestId("new-bank")).toBeNull();
  expect(screen.queryByRole("button", { name: en["money.toProvider"] })).toBeNull();
});

it("sends nobody to a provider that turned their account off, also with a new bank", async () => {
  jest.spyOn(Date, "now").mockReturnValue(NOON * 1000);
  const memory = memoryApi();
  memory.queue("readReceiving", receiving("disabled"));
  const [next, bank] = [
    { wait: "account", at: null } as const,
    { since: NOON, opens_at: NOON + 14 * 86_400 },
  ];
  memory.queue("readPayouts", answer({ next, enough: 2500, bank, payouts: [] }));
  await renderScreens(memory.api, { index: () => <ReceiveScreen api={memory.api} /> });
  expect(await screen.findByTestId("payouts")).toBeOnTheScreen();
  expect(screen.queryByTestId("new-bank")).toBeNull();
  expect(screen.queryByRole("button", { name: en["money.toProvider"] })).toBeNull();
});

describe("the legal notice", () => {
  const LINES = "Quill Fern\n1 Moss Lane";
  const field = () => screen.getByTestId("own-notice-text");
  async function at(state: string, ...profiles: ReturnType<typeof own>[]) {
    const memory = memoryApi();
    memory.queue("readReceiving", ...profiles.map(() => receiving(state)));
    memory.queue("readProfile", ...profiles);
    await renderScreens(memory.api, { index: () => <ReceiveScreen api={memory.api} /> });
    await screen.findByTestId("receiving");
    return memory;
  }

  it("says who will read it before it is written, and shows what is wrong under the field", async () => {
    const memory = await at("not_begun", own(null), own(null), own(LINES));
    memory.queue(
      "saveProfile",
      refused({ kind: "field", field: "legal_notice", code: "too_long" }),
      own(LINES),
    );
    await fireEvent.press(await button(en["organisation.setNotice"]));
    expect(screen.getByTestId("notice-warning")).toHaveTextContent(en["money.notice.shows"]);
    await fireEvent.changeText(field(), LINES);
    await fireEvent.press(await button(en["organisation.saveNotice"]));
    expect(await screen.findByText(en["money.notice.error"])).toBeOnTheScreen();
    await fireEvent.press(await button(en["organisation.saveNotice"]));
    expect(await screen.findByText(LINES)).toBeOnTheScreen();
    const saved = `PUT /profiles/me ${JSON.stringify({ legal_notice: LINES })}`;
    expect(memory.requests).toEqual([saved, saved]);
  });

  it("can be taken down where no payments are possible, also after a decision removed it", async () => {
    const memory = await at("closed", own(LINES, true), own(null));
    memory.queue("saveProfile", own(null));
    expect(screen.getByText(en["money.notice.removed"])).toBeOnTheScreen();
    await fireEvent.press(await button(en["organisation.changeNotice"]));
    expect(await button(en["organisation.saveNotice"])).toBeDisabled();
    await fireEvent.changeText(field(), " ");
    await fireEvent.press(await button(en["organisation.saveNotice"]));
    await waitFor(() => expect(screen.queryByTestId("own-notice")).toBeNull());
    expect(memory.requests).toEqual([`PUT /profiles/me {"legal_notice":null}`]);
  });
});

it("shows no way to money on the account screen of a hub that takes no payments", async () => {
  const [closed, open] = [memoryApi(), memoryApi()];
  closed.queue("readReceiving", receiving("closed"));
  open.queue("readReceiving", receiving("not_begun"));
  await renderScreens(closed.api, {
    index: () => (
      <>
        <MoneySection api={closed.api} disabled={false} />
        <MoneySection api={open.api} disabled={false} />
      </>
    ),
  });
  expect(await screen.findAllByText(en["money.receive.title"])).toHaveLength(1);
});

it("sends somebody back to the app from a browser that has no account", async () => {
  await renderScreens(memoryApi().api, { index: () => <FromProviderRoute /> });
  expect(await screen.findByText(en["money.back.body"])).toBeOnTheScreen();
});

it("tells a closed hub from no statement, and opens no page but an https one", async () => {
  const asked = (...answers: Parameters<typeof clientAnswering>) =>
    moneyApi(clientAnswering(...answers), storedPayment(undefined).of(OWN), {
      versionOf: () => "",
    });
  const none = { status: 200, body: { state: null, countries: ["DE"] } };
  expect(await asked(none).readReceiving()).toEqual(
    answer({ state: "not_begun", countries: ["DE"], supporters: null, onlyPays: false }),
  );
  expect(await asked(problem(503, "payments_off")).readReceiving()).toEqual(
    answer({ state: "closed", countries: [], supporters: null }),
  );
  expect(await asked({ status: 200, body: { url: PAGE } }).startReceiving("DE")).toEqual(
    answer(PAGE),
  );
  const script = { status: 200, body: { url: "javascript:alert(1)" } };
  expect(await asked(script).continueReceiving()).toEqual(refused({ kind: "unexpected" }));
});
