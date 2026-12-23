// Setting up to receive money: what a person has to state first, the way to
// the payment provider and back, and what each answer of the hub leads to.

import { createApiClient } from "@whitespace/api-client";
import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { AppState, Linking } from "react-native";
import FromProviderRoute from "../app/from-provider/receiving";
import { moneyApi } from "../money/api";
import { MoneyPanel, ReceiveScreen } from "../money/ReceiveScreen";
import { problem } from "../testing/fakeHub";
import { memoryApi, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

// The browser that a phone opened: nobody is signed in there.
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => null }));

const en = MESSAGES.en;
const PAGE = "https://provider.example/setup/1";
const START = "POST /payments/onboarding DE";
const LINK = "POST /payments/onboarding/link";

const answer = <T,>(value: T) => ({ ok: true, value }) as const;
const button = (name: string) => screen.findByRole("button", { name });
const saying = (words: string) =>
  waitFor(() => expect(screen.getByTestId("receiving")).toHaveTextContent(words));

const opened = jest.spyOn(Linking, "openURL");
beforeEach(() => {
  opened.mockReset().mockResolvedValue(undefined);
});

async function open(...states: string[]) {
  const memory = memoryApi();
  memory.queue("readReceiving", ...states.map(answer));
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

it("reads how far the account is again when the person comes back from the browser", async () => {
  const listen = jest.mocked(AppState.addEventListener);
  listen.mockClear();
  await open("pending", "enabled");
  await act(async () => {
    for (const [event, listener] of listen.mock.calls) if (event === "change") listener("active");
  });
  await saying(en["money.receive.enabled"]);
});

it.each(["in_review", "enabled", "disabled", "closed"] as const)(
  "says what %s means and leads nowhere",
  async (receiving) => {
    await open(receiving);
    await saying(en[`money.receive.${receiving}`]);
    expect(screen.queryByText(en["money.toProvider"])).toBeNull();
  },
);

it("shows no way to money on the account screen of a hub that takes no payments", async () => {
  const [closed, open] = [memoryApi(), memoryApi()];
  closed.queue("readReceiving", answer("closed"));
  open.queue("readReceiving", answer("not_begun"));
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
  const asked = ({ status, body }: { status: number; body: unknown }) =>
    moneyApi(
      createApiClient({
        baseUrl: "https://hub.test",
        fetch: async () =>
          new Response(JSON.stringify(body), {
            status,
            headers: {
              "Content-Type": status < 400 ? "application/json" : "application/problem+json",
            },
          }),
        signer: () => "AAAA",
      }),
    );
  expect(await asked({ status: 200, body: { state: null } }).readReceiving()).toEqual(
    answer("not_begun"),
  );
  expect(await asked(problem(503, "payments_off")).readReceiving()).toEqual(answer("closed"));
  expect(await asked({ status: 200, body: { url: PAGE } }).startReceiving("DE")).toEqual(
    answer(PAGE),
  );
  const script = { status: 200, body: { url: "javascript:alert(1)" } };
  expect(await asked(script).continueReceiving()).toEqual(refused({ kind: "unexpected" }));
});
