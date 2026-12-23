// The share button of an installed app: the address its build names, and
// what it says first about content that is not for everybody.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { Share } from "react-native";
import { ShareButton } from "../share/ShareButton";
import { problem } from "../testing/fakeHub";
import { deferred, memoryApi } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

let mockWebUrl: string | undefined;
jest.mock("../session/config", () => ({
  ...jest.requireActual("../session/config"),
  buildHubSettings: () => ({ url: "https://hub.example", rootKey: "AAAA" }),
  buildWebUrl: () => mockWebUrl,
}));

const { en } = MESSAGES;
const POST = `01${"ab".repeat(32)}`;
const globals = globalThis as { fetch?: unknown };
const original = globals.fetch;
const shared = jest
  .spyOn(Share, "share")
  .mockResolvedValue({ action: "sharedAction", activityType: undefined });

afterEach(() => {
  globals.fetch = original;
  mockWebUrl = undefined;
  shared.mockClear();
});

/** The button of a post in a build that knows the web app, whose hub answers with `status`. */
async function open(status: number, code: string) {
  mockWebUrl = "https://app.example";
  globals.fetch = async () => {
    const headers = { "Content-Type": `application/${status < 300 ? "" : "problem+"}json` };
    return new Response(JSON.stringify(problem(status, code).body), { status, headers });
  };
  await renderScreens(memoryApi().api, { index: () => <ShareButton post={POST} /> });
  jest.useRealTimers();
}

const press = () => fireEvent.press(screen.getByRole("button", { name: en["share.post"] }));
const address = { message: `https://app.example/post-comments/${POST}` };

it("shares what everybody can open at the first press", async () => {
  await open(200, "ok");
  await press();
  await waitFor(() => expect(shared).toHaveBeenCalledWith(address));
  expect(screen.queryByTestId("share-said")).toBeNull();
});

it.each([
  ["is for people who are signed in", 401, "sign_in_required", en["share.closed"]],
  ["could not be checked", 503, "unavailable", en["share.unchecked"]],
])("says first when a post %s, and shares it at the next press", async (_, status, code, said) => {
  await open(status, code);
  await press();
  expect(await screen.findByText(said)).toBeOnTheScreen();
  expect(shared).not.toHaveBeenCalled();
  await press();
  await waitFor(() => expect(shared).toHaveBeenCalledWith(address));
});

const PAGE = "0a".repeat(16);
it.each([
  ["organisation", { organisation: PAGE }],
  ["project", { project: PAGE }],
])("says of the %s page that it needs an account, and asks the hub nothing", async (kind, page) => {
  mockWebUrl = "https://app.example";
  const asked = jest.fn();
  globals.fetch = asked;
  await renderScreens(memoryApi().api, { index: () => <ShareButton {...page} /> });
  jest.useRealTimers();
  const pressPage = () => fireEvent.press(screen.getByRole("button", { name: en["share.page"] }));
  await pressPage();
  expect(await screen.findByText(en["share.closed"])).toBeOnTheScreen();
  expect(shared).not.toHaveBeenCalled();
  await pressPage();
  const message = `https://app.example/${kind}-page/${PAGE}`;
  await waitFor(() => expect(shared).toHaveBeenCalledWith({ message }));
  expect(asked).not.toHaveBeenCalled();
});

it("shares nothing once the person left before the hub answered", async () => {
  await open(200, "ok");
  const answer = deferred<Response>();
  let signal: AbortSignal | null | undefined;
  globals.fetch = (_: string, init: RequestInit) => {
    signal = init.signal;
    return answer.promise;
  };
  await press();
  await screen.unmount();
  expect(signal?.aborted).toBe(true);
  const headers = { "Content-Type": "application/json" };
  await act(async () => answer.resolve(new Response("{}", { headers })));
  await act(() => new Promise((resolve) => setImmediate(resolve)));
  expect(shared).not.toHaveBeenCalled();
});

it("shows no button in a build that does not name the web app", async () => {
  await renderScreens(memoryApi().api, { index: () => <ShareButton post={POST} /> });
  expect(screen.queryByTestId("share")).toBeNull();
});
