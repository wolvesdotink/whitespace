// The create tab with text: writing a post, the room left, the refusals at
// the field, a lost answer and the wait before the next try, giving a kept
// post up to edit it, the language, and the draft when the person leaves.
// Photos are in compose-photos.test.tsx.

import { MESSAGES } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { ComposeScreen } from "../compose/ComposeScreen";
import { POST_MAX } from "../compose/rules";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import type { AccountApi } from "../session/controller";
import { endStores, storesFor } from "../state/accountStores";
import { LONGEST_POST, RTL_TEXT } from "../testing/fixtures";
import { type AbandonStep, deferred, memoryApi, OWN, type PublishStep } from "../testing/memoryApi";
import { type Look, renderScreens } from "../testing/screens";

let mockLanguageTags = ["en-US", "de-DE"];
jest.mock("expo-localization", () => ({
  ...jest.requireActual("expo-localization"),
  useLocales: () => mockLanguageTags.map((languageTag) => ({ languageTag })),
}));

const en = MESSAGES.en;
const de = MESSAGES.de;

/** The APIs of this test: their stores end after it, timers included. */
const rendered: AccountApi[] = [];

async function renderCompose(api: AccountApi, look: Look = {}) {
  rendered.push(api);
  return renderScreens(api, { index: () => <ComposeScreen api={api} /> }, "/", look);
}

const field = () => screen.getByLabelText(en["compose.label"]);
const post = () => screen.getByRole("button", { name: en["compose.post"] });
const button = (name: string) => screen.getByRole("button", { name });
/** What the hub published as the post's text. */
const sent = (memory: ReturnType<typeof memoryApi>) =>
  (memory.world.posts.get(OWN) ?? []).map((p) =>
    p.kind === "text"
      ? { text: p.parts.map((part) => (part.kind === "text" ? part.text : "")).join("") }
      : { kind: p.kind },
  );

beforeEach(() => {
  mockLanguageTags = ["en-US", "de-DE"];
});

afterEach(() => {
  for (const api of rendered.splice(0)) endStores(api);
});

it("posts the text and opens the profile, where it is the newest post", async () => {
  const memory = memoryApi();
  await renderCompose(memory.api);
  expect(post()).toBeDisabled();
  await fireEvent.changeText(field(), "  Hello\r\n\r\n\r\nthere  ");
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.requests).toEqual(["PUT /posts/post-1"]);
  expect(sent(memory)).toEqual([{ text: "Hello\n\nthere" }]);
});

it("says that the post is published", async () => {
  const memory = memoryApi();
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Hello");
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["compose.published"]);
});

it("keeps the person where they went while the post was in flight", async () => {
  const memory = memoryApi();
  const answer = deferred<PublishStep>();
  memory.publishSteps(answer.promise);
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Hello");
  await fireEvent.press(post());
  await act(() => router.navigate("/explore"));
  expect(await screen.findByText("explore screen")).toBeOnTheScreen();
  await act(async () => answer.resolve({ kind: "published" }));
  expect(screen).toHavePathname("/explore");
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["compose.published"]);
  await act(() => router.navigate("/"));
  const composer = await screen.findByTestId("compose");
  expect(within(composer).getByText(en["compose.published"])).toBeOnTheScreen();
  expect(field()).toHaveDisplayValue("");
});

it("sends the device's language unless the person changes it", async () => {
  const memory = memoryApi();
  await renderCompose(memory.api);
  expect(screen.getByText("Language: English")).toBeOnTheScreen();
  await fireEvent.press(button(en["compose.changeLanguage"]));
  await fireEvent.press(button("German"));
  expect(screen.getByText("Language: German")).toBeOnTheScreen();
  await fireEvent.changeText(field(), RTL_TEXT);
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.prepared).toEqual([{ blocks: [{ kind: "text", text: RTL_TEXT }], language: "de" }]);
});

it("marks the post as advertising once the person says so", async () => {
  const memory = memoryApi();
  await renderCompose(memory.api);
  const choice = screen.getByRole("checkbox", { name: en["compose.advertising"] });
  expect(choice).not.toBeChecked();
  await fireEvent.press(choice);
  await fireEvent.changeText(field(), "New shoes.");
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.world.posts.get(OWN)).toMatchObject([{ paidPartnership: true }]);
});

it("can leave the language out", async () => {
  const memory = memoryApi();
  await renderCompose(memory.api);
  await fireEvent.press(button(en["compose.changeLanguage"]));
  await fireEvent.press(button(en["compose.languageNone"]));
  await fireEvent.changeText(field(), "No language");
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.prepared[0]?.language).toBeNull();
});

it("says nothing about room until fewer than 500 characters are left, then how much", async () => {
  await renderCompose(memoryApi().api);
  await fireEvent.changeText(field(), "a".repeat(POST_MAX - 500));
  expect(screen.queryByText(/Room for/)).toBeNull();
  await fireEvent.changeText(field(), "a".repeat(POST_MAX - 499));
  expect(screen.getByText("Room for 499 more characters")).toBeOnTheScreen();
  await fireEvent.changeText(field(), "a".repeat(POST_MAX - 1));
  expect(screen.getByText("Room for 1 more character")).toBeOnTheScreen();
  await fireEvent.changeText(field(), LONGEST_POST);
  expect(screen.getByText("Room for 0 more characters")).toBeOnTheScreen();
  expect(post()).toBeEnabled();
});

it("says how much is too much at the field and keeps the button off", async () => {
  const memory = memoryApi();
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), `${LONGEST_POST}ü`);
  expect(screen.getByText("1 character too many. Make the post shorter.")).toBeOnTheScreen();
  expect(post()).toBeDisabled();
  expect(memory.requests).toEqual([]);
});

it.each([
  ["invalid_characters", "compose.error.characters"],
  ["not_normalized", "compose.error.format"],
  ["cluster_too_long", "compose.error.cluster"],
  ["too_long", "compose.error.tooLong"],
] as const)("shows the hub's %s refusal at the field and keeps the text", async (code, id) => {
  const memory = memoryApi();
  memory.publishSteps({ kind: "refused", code, block: 0 });
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Text");
  await fireEvent.press(post());
  expect(await screen.findByText(en[id])).toBeOnTheScreen();
  expect(field()).toHaveDisplayValue("Text");
  expect(field()).toBeEnabled();
  expect(screen.queryByText("profile screen")).toBeNull();
});

it("shows the client core's refusal at the field, and sends nothing", async () => {
  const memory = memoryApi();
  memory.prepareAnswer({ ok: false, fault: { code: "invalid_characters", block: 0 } });
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Tab\there");
  await fireEvent.press(post());
  expect(await screen.findByText(en["compose.error.characters"])).toBeOnTheScreen();
  expect(memory.requests).toEqual([]);
});

it("after a lost answer says so once, locks the text, and sends the same post again", async () => {
  const memory = memoryApi();
  memory.publishSteps({ kind: "stored_then_lost" });
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Only once");
  await fireEvent.press(post());
  expect(await screen.findByText(en["compose.wait.network"])).toBeOnTheScreen();
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["compose.paused"]);
  expect(field()).toBeDisabled();
  // A signed post may be at the hub: no Stop, only Edit or sending it now.
  expect(screen.queryByRole("button", { name: en["compose.stop"] })).toBeNull();
  await fireEvent.press(button(en["compose.tryNow"]));
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.publications).toEqual(["post-1", "post-1"]);
  expect(sent(memory)).toEqual([{ text: "Only once" }]);
});

it("stops trying by itself after a wait longer than it keeps, and offers to try again", async () => {
  const memory = memoryApi();
  memory.publishSteps({ kind: "retry", reason: "rate_limited", after: 3600 });
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Later");
  await fireEvent.press(post());
  expect(await screen.findByText(en["compose.wait.rateLimited"])).toBeOnTheScreen();
  expect(screen.getByText(en["compose.wait.stopped"])).toBeOnTheScreen();
  await fireEvent.press(button(en["compose.tryAgain"]));
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.calls().runs).toBe(2);
});

it("lets the person stop while nothing is signed, and edit the text again", async () => {
  const memory = memoryApi();
  memory.publishSteps({ kind: "hang" });
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Text");
  await fireEvent.press(post());
  expect(button(en["compose.posting"])).toBeDisabled();
  expect(field()).toBeDisabled();
  await fireEvent.press(button(en["compose.stop"]));
  await waitFor(() => expect(field()).toBeEnabled());
  expect(memory.publications).toEqual([]);
  await fireEvent.changeText(field(), "Text, changed");
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(sent(memory)).toEqual([{ text: "Text, changed" }]);
});

it("says that a post was published and deleted since, and empties the draft", async () => {
  const memory = memoryApi();
  memory.publishSteps({ kind: "stored_then_lost" });
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Gone");
  await fireEvent.press(post());
  await memory.api.deletePost("post-1");
  await fireEvent.press(await screen.findByRole("button", { name: en["compose.tryNow"] }));
  expect(await screen.findByText(en["problem.postDeleted"])).toBeOnTheScreen();
  expect(field()).toHaveDisplayValue("");
  expect(field()).toBeEnabled();
});

it("keeps a post the hub refused while it may hold it, and gives it up before an edit", async () => {
  const memory = memoryApi();
  memory.publishSteps({ kind: "refused", code: "unexpected", signed: true });
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "First try");
  await fireEvent.press(post());
  expect(await screen.findByText(en["compose.unknown"])).toBeOnTheScreen();
  expect(field()).toBeDisabled();
  await fireEvent.press(button(en["compose.edit"]));
  await waitFor(() => expect(field()).toBeEnabled());
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["compose.absent"]);
  expect(memory.calls().abandons).toBe(1);
  await fireEvent.changeText(field(), "Second try");
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.publications).toEqual(["post-1", "post-2"]);
  expect(sent(memory)).toEqual([{ text: "Second try" }]);
});

it("finds a post the hub stored after a lost answer, on the profile and on edit, and publishes it once", async () => {
  const memory = memoryApi();
  memory.publishSteps({ kind: "stored_then_lost" });
  rendered.push(memory.api);
  await renderScreens(
    memory.api,
    {
      index: () => <ComposeScreen api={memory.api} />,
      profile: () => <OwnProfileScreen api={memory.api} />,
    },
    "/profile",
  );
  expect(await screen.findByText(en["timeline.emptyTitle"])).toBeOnTheScreen();
  await act(() => router.navigate("/"));
  await fireEvent.changeText(await screen.findByLabelText(en["compose.label"]), "Only once please");
  await fireEvent.press(post());
  expect(await screen.findByText(en["compose.wait.network"])).toBeOnTheScreen();
  // The profile does not show the list from before the send.
  await act(() => router.navigate("/profile"));
  expect(await screen.findByText("Only once please")).toBeOnTheScreen();
  await act(() => router.navigate("/"));
  await fireEvent.press(await screen.findByRole("button", { name: en["compose.edit"] }));
  const composer = await screen.findByTestId("compose");
  const published = await within(composer).findByText(en["compose.published"]);
  // Said once, by the announcements, not by the line in the composer too.
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["compose.published"]);
  expect(published.props["aria-live"]).toBeUndefined();
  expect(field()).toHaveDisplayValue("");
  expect(post()).toBeDisabled();
  expect(sent(memory)).toEqual([{ text: "Only once please" }]);
  expect(memory.publications).toEqual(["post-1"]);
});

it("says that it checks while it gives the kept post up, and takes no tap meanwhile", async () => {
  const memory = memoryApi();
  const answer = deferred<AbandonStep>();
  memory.publishSteps({ kind: "refused", code: "unexpected", signed: true });
  memory.abandonSteps(answer.promise);
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Kept");
  await fireEvent.press(post());
  await fireEvent.press(await screen.findByRole("button", { name: en["compose.edit"] }));
  const checking = button(en["compose.checking"]);
  expect(checking).toBeDisabled();
  expect(field()).toBeDisabled();
  expect(screen.getByText(en["compose.withdrawing"])).toBeOnTheScreen();
  await fireEvent.press(checking);
  await act(async () => answer.resolve({ kind: "retry" }));
  // The hub could not be asked: the post stays given up, so only asking
  // again goes on, and the screen says why.
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  expect(screen.getByText(en["compose.notWithdrawnSigned"])).toBeOnTheScreen();
  expect(screen.queryByText(en["compose.unknown"])).toBeNull();
  expect(field()).toBeDisabled();
  expect(screen.queryByRole("button", { name: en["compose.sendAgain"] })).toBeNull();
  await fireEvent.press(button(en["compose.edit"]));
  await waitFor(() => expect(field()).toBeEnabled());
  expect(memory.calls().abandons).toBe(2);
});

it("says that a post nothing signed is not published when a sign-out could not withdraw it", async () => {
  const memory = memoryApi();
  memory.publishSteps({ kind: "hang" });
  memory.abandonSteps({ kind: "retry" });
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Never signed");
  await fireEvent.press(post());
  await fireEvent.press(button(en["compose.stop"]));
  await waitFor(() => expect(field()).toBeEnabled());
  const { draft } = storesFor(memory.api);
  await act(async () => {
    expect(await draft.beforeSignOut()).toEqual({
      ok: false,
      problem: { kind: "unreachable" },
    });
  });
  expect(screen.getByText(en["compose.notWithdrawn"])).toBeOnTheScreen();
  expect(screen.queryByText(en["compose.unknown"])).toBeNull();
  expect(screen.queryByRole("button", { name: en["compose.sendAgain"] })).toBeNull();
  await fireEvent.press(button(en["compose.edit"]));
  await waitFor(() => expect(field()).toBeEnabled());
  expect(memory.publications).toEqual([]);
});

it("says how long to wait when a copy of the post may still arrive", async () => {
  const memory = memoryApi();
  memory.publishSteps({ kind: "refused", code: "unexpected", signed: true });
  memory.abandonSteps({ kind: "in_flight", after: 290 });
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Kept");
  await fireEvent.press(post());
  await fireEvent.press(await screen.findByRole("button", { name: en["compose.edit"] }));
  expect(await screen.findByText(/Try again in 5 minutes\./)).toBeOnTheScreen();
  expect(field()).toBeDisabled();
});

it("shows a refusal that is not about the text below the field", async () => {
  const memory = memoryApi();
  memory.publishSteps({ kind: "refused", code: "device_clock" });
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Text");
  await fireEvent.press(post());
  expect(await screen.findByText(en["problem.clock"])).toBeOnTheScreen();
  expect(field()).toBeEnabled();
});

it("keeps the draft when the person leaves the tab and comes back", async () => {
  const memory = memoryApi();
  const first = await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Half a thought");
  await first.unmount();
  await renderCompose(memory.api);
  expect(field()).toHaveDisplayValue("Half a thought");
});

it("speaks German", async () => {
  mockLanguageTags = ["de-DE"];
  await renderCompose(memoryApi().api, { locale: "de" });
  expect(screen.getByRole("heading", { name: de["compose.title"] })).toBeOnTheScreen();
  expect(screen.getByText("Sprache: Deutsch")).toBeOnTheScreen();
  expect(screen.getByRole("button", { name: de["compose.post"] })).toBeOnTheScreen();
});
