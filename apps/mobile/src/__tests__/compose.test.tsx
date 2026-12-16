// The create tab: writing a post, the room left, the hub's refusals at the
// field, a lost answer, the language, and the draft when the person leaves.

import { MESSAGES } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { ComposeScreen } from "../compose/ComposeScreen";
import { POST_MAX } from "../compose/rules";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import type { AccountApi } from "../session/controller";
import { LONGEST_POST, RTL_TEXT } from "../testing/fixtures";
import { deferred, memoryApi, OWN, refused, STORED_THEN_LOST } from "../testing/memoryApi";
import { type Look, renderScreens } from "../testing/screens";

let mockLanguageTags = ["en-US", "de-DE"];
jest.mock("expo-localization", () => ({
  ...jest.requireActual("expo-localization"),
  useLocales: () => mockLanguageTags.map((languageTag) => ({ languageTag })),
}));

const en = MESSAGES.en;
const de = MESSAGES.de;

async function renderCompose(api: AccountApi, look: Look = {}) {
  return renderScreens(api, { index: () => <ComposeScreen api={api} /> }, "/", look);
}

const field = () => screen.getByLabelText(en["compose.label"]);
const post = () => screen.getByRole("button", { name: en["compose.post"] });
/** What the hub received as the post's text and language. */
const sent = (memory: ReturnType<typeof memoryApi>) =>
  (memory.world.posts.get(OWN) ?? []).map((p) =>
    p.kind === "text"
      ? { text: p.parts.map((part) => (part.kind === "text" ? part.text : "")).join("") }
      : { kind: p.kind },
  );

beforeEach(() => {
  mockLanguageTags = ["en-US", "de-DE"];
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
  const answer = deferred<{ ok: true; value: null }>();
  memory.queue("publish", answer.promise);
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Hello");
  await fireEvent.press(post());
  await act(() => router.navigate("/explore"));
  expect(await screen.findByText("explore screen")).toBeOnTheScreen();
  await act(async () => answer.resolve({ ok: true, value: null }));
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
  await fireEvent.press(screen.getByRole("button", { name: en["compose.changeLanguage"] }));
  await fireEvent.press(screen.getByRole("button", { name: "German" }));
  expect(screen.getByText("Language: German")).toBeOnTheScreen();
  await fireEvent.changeText(field(), RTL_TEXT);
  const signText = jest.spyOn(memory.api, "signText");
  await fireEvent.press(post());
  expect(signText).toHaveBeenCalledWith(RTL_TEXT, "de");
});

it("can leave the language out", async () => {
  const memory = memoryApi();
  await renderCompose(memory.api);
  await fireEvent.press(screen.getByRole("button", { name: en["compose.changeLanguage"] }));
  await fireEvent.press(screen.getByRole("button", { name: en["compose.languageNone"] }));
  await fireEvent.changeText(field(), "No language");
  const signText = jest.spyOn(memory.api, "signText");
  await fireEvent.press(post());
  expect(signText).toHaveBeenCalledWith("No language", null);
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
  memory.queue("publish", refused({ kind: "post_text", code }));
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Text");
  await fireEvent.press(post());
  expect(await screen.findByText(en[id])).toBeOnTheScreen();
  expect(field()).toHaveDisplayValue("Text");
  expect(screen.queryByText("profile screen")).toBeNull();
});

it("shows a refusal before signing at the field, and sends nothing", async () => {
  const memory = memoryApi();
  memory.queue("signText", refused({ kind: "post_text", code: "invalid_characters" }));
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Tab\there");
  await fireEvent.press(post());
  expect(await screen.findByText(en["compose.error.characters"])).toBeOnTheScreen();
  expect(memory.requests).toEqual([]);
});

it("after a lost answer says so, locks the text, and sends the same post again", async () => {
  const memory = memoryApi();
  memory.queue("publish", refused({ kind: "unreachable" }));
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Only once");
  await fireEvent.press(post());
  expect(await screen.findByText(en["compose.unknown"])).toBeOnTheScreen();
  expect(field()).toBeDisabled();
  await fireEvent.press(screen.getByRole("button", { name: en["compose.sendAgain"] }));
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.publications).toEqual(["post-1", "post-1"]);
  expect(sent(memory)).toEqual([{ text: "Only once" }]);
});

it("publishes once when sending again is refused after a lost answer", async () => {
  const memory = memoryApi();
  memory.queue("publish", STORED_THEN_LOST, refused({ kind: "rate_limited" }));
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Only once");
  await fireEvent.press(post());
  await fireEvent.press(await screen.findByRole("button", { name: en["compose.sendAgain"] }));
  expect(await screen.findByText(en["problem.rateLimited"])).toBeOnTheScreen();
  // The warning stays, the text stays locked, and the next taps send the
  // same signed post.
  expect(screen.getByText(en["compose.unknown"])).toBeOnTheScreen();
  expect(field()).toBeDisabled();
  const again = screen.getByRole("button", { name: en["compose.sendAgain"] });
  await fireEvent.press(again);
  await fireEvent.press(again);
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(new Set(memory.publications)).toEqual(new Set(["post-1"]));
  expect(sent(memory)).toEqual([{ text: "Only once" }]);
});

it("says that a post was published and deleted since, and empties the draft", async () => {
  const memory = memoryApi();
  memory.queue("publish", STORED_THEN_LOST);
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Gone");
  await fireEvent.press(post());
  await memory.api.deletePost("post-1");
  await fireEvent.press(await screen.findByRole("button", { name: en["compose.sendAgain"] }));
  expect(await screen.findByText(en["problem.postDeleted"])).toBeOnTheScreen();
  expect(field()).toHaveDisplayValue("");
  expect(field()).toBeEnabled();
  expect(screen.queryByText(en["compose.unknown"])).toBeNull();
});

it("lets the person edit after a lost answer once the hub says it has no such post", async () => {
  const memory = memoryApi();
  memory.queue("publish", refused({ kind: "server" }));
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "First try");
  await fireEvent.press(post());
  await fireEvent.press(await screen.findByRole("button", { name: en["compose.edit"] }));
  await waitFor(() => expect(field()).toBeEnabled());
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["compose.absent"]);
  expect(memory.requests).toEqual(["PUT /posts/post-1", "GET /posts/post-1"]);
  await fireEvent.changeText(field(), "Second try");
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.publications).toEqual(["post-1", "post-2"]);
});

it("finds a post the hub stored after a lost answer, on the profile and on edit, and publishes it once", async () => {
  const memory = memoryApi();
  memory.queue("publish", STORED_THEN_LOST);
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
  expect(await screen.findByText(en["compose.unknown"])).toBeOnTheScreen();
  // The profile does not show the list from before the send.
  await act(() => router.navigate("/profile"));
  expect(await screen.findByText("Only once please")).toBeOnTheScreen();
  await act(() => router.navigate("/"));
  await fireEvent.press(await screen.findByRole("button", { name: en["compose.edit"] }));
  const composer = await screen.findByTestId("compose");
  expect(await within(composer).findByText(en["compose.published"])).toBeOnTheScreen();
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["compose.published"]);
  expect(field()).toHaveDisplayValue("");
  expect(post()).toBeDisabled();
  expect(sent(memory)).toEqual([{ text: "Only once please" }]);
  expect(memory.publications).toEqual(["post-1"]);
});

it("says that it checks while it asks the hub for the kept post, and takes no tap meanwhile", async () => {
  const memory = memoryApi();
  const answer = deferred<{ ok: true; value: null }>();
  memory.queue("publish", refused({ kind: "unreachable" }));
  memory.queue("readOwnPost", answer.promise);
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Kept");
  await fireEvent.press(post());
  await fireEvent.press(await screen.findByRole("button", { name: en["compose.edit"] }));
  const checking = screen.getByRole("button", { name: en["compose.checking"] });
  expect(checking).toBeDisabled();
  expect(field()).toBeDisabled();
  await fireEvent.press(checking);
  await act(async () => answer.resolve({ ok: true, value: null }));
  expect(field()).toBeEnabled();
  expect(memory.requests).toEqual(["PUT /posts/post-1", "GET /posts/post-1"]);
});

it("keeps both ways on and says why when the hub cannot be asked about the kept post", async () => {
  const memory = memoryApi();
  memory.queue("publish", refused({ kind: "unreachable" }));
  memory.queue("readOwnPost", refused({ kind: "rate_limited" }));
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Kept");
  await fireEvent.press(post());
  await fireEvent.press(await screen.findByRole("button", { name: en["compose.edit"] }));
  expect(await screen.findByText(en["problem.rateLimited"])).toBeOnTheScreen();
  expect(screen.getByText(en["compose.unknown"])).toBeOnTheScreen();
  expect(field()).toBeDisabled();
  expect(screen.getByRole("button", { name: en["compose.edit"] })).toBeEnabled();
  expect(screen.getByRole("button", { name: en["compose.sendAgain"] })).toBeEnabled();
});

it("shows a refusal that is not about the text below the field", async () => {
  const memory = memoryApi();
  memory.queue("publish", refused({ kind: "rate_limited" }));
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Text");
  await fireEvent.press(post());
  expect(await screen.findByText(en["problem.rateLimited"])).toBeOnTheScreen();
});

it("locks the field and the button while the post is in flight", async () => {
  const memory = memoryApi();
  const answer = deferred<{ ok: true; value: null }>();
  memory.queue("publish", answer.promise);
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Text");
  await fireEvent.press(post());
  expect(screen.getByRole("button", { name: en["compose.posting"] })).toBeDisabled();
  expect(field()).toBeDisabled();
  answer.resolve({ ok: true, value: null });
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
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
