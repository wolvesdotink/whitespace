// The page behind the link of a mail about a way back, with the hub's
// answers in place of the hub.

import { act, fireEvent, screen } from "expo-router/testing-library";
import StopRoute from "../app/stop";
import { memoryApi } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

jest.mock("../session/config", () => ({
  ...jest.requireActual("../session/config"),
  buildHubSettings: () => ({ url: "https://hub.example", rootKey: "AAAA" }),
}));
jest.mock("../stop/token", () => ({
  ...jest.requireActual("../stop/token"),
  useStopToken: () => "c3RvcA",
}));

const globals = globalThis as { fetch?: unknown };
const original = globals.fetch;
afterEach(() => {
  globals.fetch = original;
});

const runs = (opens_at: number) => ({
  account: "ab".repeat(16),
  handle: "mira",
  recovery: { started_at: 1_000_000, opens_at, ends_at: opens_at + 2_592_000 },
});
const FAR = 9_000_000_000;
const OVER = {
  type: "about:blank",
  title: "Not Found",
  status: 404,
  code: "recovery_over",
};

/** Opens the page. Each request gets the next answer: a body, `204`, or `null` for none. */
async function open(...answers: (object | 204 | null)[]) {
  const sent: string[] = [];
  globals.fetch = async (input: string) => {
    sent.push(new URL(input).pathname);
    const answer = answers.shift() ?? null;
    if (answer === null) throw new TypeError("connection reset");
    if (answer === 204) return new Response(null, { status: 204 });
    const refused = answer === OVER;
    return new Response(JSON.stringify(answer), {
      status: refused ? 404 : 200,
      headers: { "Content-Type": refused ? "application/problem+json" : "application/json" },
    });
  };
  await renderScreens(memoryApi().api, { "stop/index": StopRoute }, "/stop");
  // A real answer's body needs real timers to arrive.
  jest.useRealTimers();
  return sent;
}

it("stops the request at the press and not before, also after an answer that got lost", async () => {
  const sent = await open(null, runs(FAR), null, 204);
  fireEvent.press(await screen.findByText("Try again"));
  await screen.findByText(/^On January 12, 1970 .* If nobody stops it, they can have the account/);
  expect(screen.getByText(/^This is about the account .*@mira/)).toBeOnTheScreen();
  expect(sent).toEqual(["/identity/recovery-links", "/identity/recovery-links"]);

  fireEvent.press(screen.getByRole("button", { name: "Stop it" }));
  await screen.findByText(/connection/i);
  fireEvent.press(screen.getByRole("button", { name: "Stop it" }));
  await screen.findByText(/^Stopped\./);
  expect(sent.slice(2)).toEqual(Array(2).fill("/identity/recovery-links/stop"));
  expect(screen.getByText(/change the password of your mailbox/)).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: "Stop it" })).toBeNull();
});

it("says that the account can go at any moment once the 14 days are over", async () => {
  await open(runs(2_000_000));
  await screen.findByText(/at any moment/);
});

it("sends one request for two quick presses, so that it says what happened", async () => {
  const sent = await open(runs(FAR), 204, OVER);
  const button = await screen.findByRole("button", { name: "Stop it" });
  await act(async () => {
    void fireEvent.press(button);
    void fireEvent.press(button);
  });
  await screen.findByText(/^Stopped\./);
  expect(sent).toHaveLength(2);
});

it.each([{}, { recovery: {} }])(
  "does not take the answer %j for the end of a request",
  async (answer) => {
    await open(answer);
    expect(await screen.findByRole("button", { name: "Try again" })).toBeOnTheScreen();
    expect(screen.queryByText(/^No request is running/)).toBeNull();
  },
);

it("does not say that it stopped a request that was over", async () => {
  await open(runs(FAR), OVER);
  fireEvent.press(await screen.findByRole("button", { name: "Stop it" }));
  await screen.findByText(/^No request is running for this link\./);
  expect(screen.queryByText(/^Stopped\./)).toBeNull();
  expect(screen.queryByRole("button", { name: "Stop it" })).toBeNull();
});
