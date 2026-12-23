// Setting up to receive money: what a person has to state first, the way to
// the payment provider and back, and what each answer of the hub leads to.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { AppState, Linking } from "react-native";
import FromProviderRoute from "../app/from-provider/receiving";
import { moneyApi, storedPayment } from "../money/api";
import { MoneyPanel, ReceiveScreen } from "../money/ReceiveScreen";
import { clientAnswering, problem } from "../testing/fakeHub";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

// The browser that a phone opened: nobody is signed in there.
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => null }));

const en = MESSAGES.en;
const PAGE = "https://provider.example/setup/1";
const START = "POST /payments/onboarding DE";
const LINK = "POST /payments/onboarding/link";

const answer = <T,>(value: T) => ({ ok: true, value }) as const;
const receiving = (state: string) => answer({ state, countries: ["FR", "DE"] });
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
  memory.queue("readProfile", answer(null), answer(profileOf(OWN, "quill", "Quill")));
  await fireEvent.press(await button(en["money.toProvider"]));
  expect(await screen.findByTestId("money-problem")).toBeOnTheScreen();
  await act(async () => {
    for (const [event, listener] of listen.mock.calls) if (event === "change") listener("active");
  });
  await saying(en["money.receive.enabled"]);
  expect(screen.queryByTestId("money-problem")).toBeNull();
  expect(screen.getByText("@quill")).toBeOnTheScreen();
});

it.each(["in_review", "enabled", "disabled", "closed"] as const)(
  "says what %s means and leads nowhere",
  async (state) => {
    await open(state);
    await saying(en[`money.receive.${state}`]);
    expect(screen.queryByText(en["money.toProvider"])).toBeNull();
  },
);

it("shows no way to money on the account screen of a hub that takes no payments", async () => {
  const [closed, open] = [memoryApi(), memoryApi()];
  closed.queue("readReceiving", receiving("closed"));
  open.queue("readReceiving", receiving("not_begun"));
  await renderScreens(closed.api, {
    index: () => (
      <>
        <MoneyPanel api={closed.api} disabled={false} />
        <MoneyPanel api={open.api} disabled={false} />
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
    answer({ state: "not_begun", countries: ["DE"] }),
  );
  expect(await asked(problem(503, "payments_off")).readReceiving()).toEqual(
    answer({ state: "closed", countries: [] }),
  );
  expect(await asked({ status: 200, body: { url: PAGE } }).startReceiving("DE")).toEqual(
    answer(PAGE),
  );
  const script = { status: 200, body: { url: "javascript:alert(1)" } };
  expect(await asked(script).continueReceiving()).toEqual(refused({ kind: "unexpected" }));
});
