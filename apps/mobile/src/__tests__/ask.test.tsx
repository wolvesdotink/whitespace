// Asking somebody to work together: the button on their page, and the form.

import { MESSAGES } from "@whitespace/i18n";
import { router, useLocalSearchParams } from "expo-router";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { Alert } from "react-native";
import { AskScreen } from "../collaborations/AskScreen";
import { inSentence } from "../testing/fixtures";
import {
  deferred,
  memoryApi,
  OWN,
  profileOf,
  refused,
  textPost,
  type World,
} from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

jest.mock("../collaborations/offered", () => ({ COLLABORATIONS_OFFERED: true }));

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const REACH = `GET /collaborations/reach/${MIRA}`;
const SEND = "POST /collaborations/requests";

const hub = (world: Partial<World> = {}) =>
  memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, profileOf(MIRA, "mira", "Mira")],
    ]),
    ...world,
  });

async function open(memory: ReturnType<typeof hub>, url: string) {
  const screens = {
    "ask/[handle]": () => (
      <AskScreen api={memory.api} handle={useLocalSearchParams<{ handle: string }>().handle} />
    ),
    "working-together": () => null,
  };
  await renderScreens(memory.api, screens, url);
}

const button = (name: string) => screen.getByRole("button", { name });
const type = (field: "title" | "brief", text: string) =>
  fireEvent.changeText(screen.getByTestId(`ask-${field}`), text);

/** Opens the form and fills it. */
async function write(memory: ReturnType<typeof hub>) {
  await open(memory, "/ask/mira");
  await screen.findByTestId("ask-title");
  await type("title", "Night Shift");
  await type("brief", "A series about the harbour.");
}

it("leads from the page of somebody whom the account can ask to the form", async () => {
  const memory = hub();
  memory.queue("readMayAsk", { ok: true, value: true });
  await open(memory, "/u/mira");
  await fireEvent.press(await screen.findByRole("link", { name: en["collaborations.ask.open"] }));
  expect(screen).toHavePathname("/ask/mira");
  const heading = `Ask ${inSentence("Mira")} to work together`;
  expect(await screen.findByRole("heading", { name: heading })).toBeOnTheScreen();
});

it("offers nothing on the page of somebody whom the account cannot ask", async () => {
  const memory = hub();
  await open(memory, "/u/mira");
  await waitFor(() => expect(memory.count(REACH)).toBe(1));
  expect(screen.queryByText(en["collaborations.ask.open"])).toBeNull();
});

it("does not even ask the hub about somebody whom the account blocks", async () => {
  const memory = hub({ blocked: [MIRA] });
  await open(memory, "/u/mira");
  await screen.findByRole("button", { name: /Unblock/ });
  expect(memory.count(REACH)).toBe(0);
});

it("says who reads the request before it sends, and then opens the list it stands in", async () => {
  const memory = hub();
  await write(memory);
  expect(screen.getByTestId("ask-readers")).toHaveTextContent(/Mira.*Whitespace can read it too/);
  await fireEvent.press(button(en["collaborations.ask.send"]));
  await waitFor(() => expect(screen).toHavePathname("/working-together"));
  expect(memory.world.collaborations.sent).toMatchObject([
    { account: MIRA, title: "Night Shift", brief: "A series about the harbour." },
  ]);
});

it("sends the numbers that the person chose, of up to three posts that everyone reads", async () => {
  const words = ["Moss", "Fern", "Bark", "Clay", "Dune"];
  const posts = words.map((word, index) => textPost(`${index}`, OWN, word, 1_800_000_000 - index));
  const [moss, ...others] = posts;
  if (moss === undefined) throw new Error("the first post is there");
  const memory = hub({ posts: new Map([[OWN, [{ ...moss, readers: "project" }, ...others]]]) });
  await write(memory);
  expect(memory.count("GET /posts")).toBe(0);
  await fireEvent.press(button(en["collaborations.figures.open"]));
  await fireEvent.press(button(en["collaborations.figures.followers"]));
  const post = (word: string) => screen.queryByRole("button", { name: new RegExp(word) });
  expect(await screen.findByRole("button", { name: /Fern/ })).toBeEnabled();
  expect(post("Moss")).toBeNull();
  for (const word of ["Fern", "Bark", "Clay", "Bark"])
    await fireEvent.press(await screen.findByRole("button", { name: new RegExp(word) }));
  expect(post("Dune")).toBeEnabled();
  await fireEvent.press(await screen.findByRole("button", { name: /Dune/ }));
  expect(post("Bark")).toBeDisabled();
  expect(post("Clay")).toBeSelected();
  await fireEvent.press(button(en["collaborations.ask.send"]));
  await waitFor(() => expect(screen).toHavePathname("/working-together"));
  const zero = { likes: 0, views: 0 };
  const chosen = ["1", "3", "4"].map((post_id) => ({ post_id, ...zero }));
  expect(memory.world.collaborations.sent[0]?.figures).toEqual({ followers: 2, posts: chosen });
});

it("sends only what the hub takes: both texts, neither too long", async () => {
  await write(hub());
  expect(button(en["collaborations.ask.send"])).toBeEnabled();
  await type("brief", " \n ");
  expect(button(en["collaborations.ask.send"])).toBeDisabled();
  await type("brief", "ü".repeat(2000));
  expect(button(en["collaborations.ask.send"])).toBeEnabled();
  await type("title", "ü".repeat(101));
  expect(button(en["collaborations.ask.send"])).toBeDisabled();
});

it("sends nothing until it knows who can ask", async () => {
  const memory = hub();
  memory.queue("readMayAsk", refused({ kind: "unreachable" }));
  await write(memory);
  expect(button(en["collaborations.ask.send"])).toBeDisabled();
  await fireEvent.press(button(en["common.tryAgain"]));
  await waitFor(() => expect(button(en["collaborations.ask.send"])).toBeEnabled());
});

it("sends the same request again after a lost answer, and lets nobody change it before", async () => {
  const memory = hub();
  memory.queue("sendRequest", refused({ kind: "unreachable" }));
  await write(memory);
  await fireEvent.press(button(en["collaborations.ask.send"]));
  expect(await screen.findByText(en["collaborations.ask.lost"])).toBeOnTheScreen();
  expect(screen.getByTestId("ask-title")).toBeDisabled();
  expect(screen.queryByRole("button", { name: en["collaborations.ask.send"] })).toBeNull();
  await fireEvent.press(button(en["common.tryAgain"]));
  await waitFor(() => expect(screen).toHavePathname("/working-together"));
  expect(memory.count(SEND)).toBe(2);
  expect(memory.world.collaborations.sent).toHaveLength(1);
});

it("keeps the words after a refusal, and says why", async () => {
  const memory = hub();
  memory.queue("sendRequest", refused({ kind: "collaboration", code: "request_open" }));
  await write(memory);
  await fireEvent.press(button(en["collaborations.ask.send"]));
  expect(await screen.findByText(en["collaborations.error.requestOpen"])).toBeOnTheScreen();
  expect(screen.getByTestId("ask-title")).toHaveDisplayValue("Night Shift");
  expect(button(en["collaborations.ask.send"])).toBeEnabled();
});

it("opens nothing when the answer comes after the person went back", async () => {
  const memory = hub();
  memory.queue("readMayAsk", { ok: true, value: true });
  const late = deferred<{ ok: true; value: null }>();
  memory.queue("sendRequest", late.promise);
  await open(memory, "/u/mira");
  await fireEvent.press(await screen.findByRole("link", { name: en["collaborations.ask.open"] }));
  await screen.findByTestId("ask-title");
  await type("title", "Night Shift");
  await type("brief", "A series about the harbour.");
  await fireEvent.press(button(en["collaborations.ask.send"]));
  const question = jest.spyOn(Alert, "alert").mockImplementation(() => {});
  await act(async () => router.back());
  await act(async () => question.mock.lastCall?.[2]?.at(-1)?.onPress?.());
  expect(screen).toHavePathname("/u/mira");
  await act(async () => late.resolve({ ok: true, value: null }));
  expect(await screen.findByText(`You asked ${inSentence("Mira")} to work together.`)).toBeTruthy();
  expect(screen).toHavePathname("/u/mira");
});
