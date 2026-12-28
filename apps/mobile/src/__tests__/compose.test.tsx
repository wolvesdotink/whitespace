// The create tab with text: writing a post, the room left, the refusals at
// the field, a lost answer and the wait before the next try, giving a kept
// post up to edit it, the language, and the draft when the person leaves.
// Photos are in compose-photos.test.tsx.

import { MESSAGES } from "@whitespace/i18n";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { ComposeScreen } from "../compose/ComposeScreen";
import { POST_MAX } from "../compose/rules";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import type { AccountApi, Statement } from "../session/controller";
import { endStores, storesFor } from "../state/accountStores";
import { LONGEST_POST, RTL_TEXT } from "../testing/fixtures";
import {
  type AbandonStep,
  deferred,
  memoryApi,
  OWN,
  type PublishStep,
  refused,
} from "../testing/memoryApi";
import { type Look, renderScreens, turnApp } from "../testing/screens";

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
  expect(memory.requests).toEqual(["GET /moderation/statements", "PUT /posts/post-1"]);
  expect(sent(memory)).toEqual([{ text: "Hello\n\nthere" }]);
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

it("publishes the post for the comments the person chose, and starts the next for everyone's", async () => {
  const memory = memoryApi();
  await renderCompose(memory.api);
  expect(screen.getByText("Who can comment: everyone")).toBeOnTheScreen();
  await fireEvent.press(button(en["compose.changeComments"]));
  await fireEvent.press(button(en["comments.fromFollowers"]));
  expect(screen.getByText("Who can comment: your followers")).toBeOnTheScreen();
  await fireEvent.changeText(field(), "Soft moss.");
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect([...memory.world.commentsFrom.values()]).toEqual(["followers"]);
  expect(storesFor(memory.api).draft.getSnapshot().commentsFrom).toBe("everyone");
});

it("publishes the post with the topic the person chose, and starts the next without one", async () => {
  const named = (id: "topic.none" | "topic.music") => en["topic.is"].replace("{topic}", en[id]);
  const memory = memoryApi();
  await renderCompose(memory.api);
  expect(screen.getByText(named("topic.none"))).toBeOnTheScreen();
  // What it costs to choose none stands there without a press.
  expect(screen.getByText(en["topic.why"])).toBeOnTheScreen();
  await fireEvent.press(button(en["topic.change"]));
  await fireEvent.press(button(en["topic.music"]));
  expect(screen.getByText(named("topic.music"))).toBeOnTheScreen();
  await fireEvent.changeText(screen.getByLabelText(en["compose.label"]), "Soft moss.");
  await fireEvent.press(button(en["compose.post"]));
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.world.posts.get(OWN)).toMatchObject([{ topic: "music" }]);
  expect(storesFor(memory.api).draft.getSnapshot().topic).toBeNull();
});

async function choosePlace(search: string, name: string) {
  await fireEvent.press(button(en["area.change"]));
  await fireEvent.changeText(await screen.findByTestId("area-search"), search);
  await fireEvent.press(button(name));
}

it("tells the hub the place the person found, right after the post, and starts the next without one", async () => {
  const memory = memoryApi();
  await renderCompose(memory.api);
  expect(screen.getByText("Place: None")).toBeOnTheScreen();
  expect(screen.getByText(en["area.why"])).toBeOnTheScreen();
  await choosePlace("leip", "Leipzig, Germany");
  expect(screen.queryByTestId("area-search")).toBeNull();
  expect(screen.getByText("Place: Leipzig")).toBeOnTheScreen();
  await fireEvent.changeText(field(), "The harbour.");
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.requests).toEqual([
    "GET /moderation/statements",
    "GET /posts/areas",
    "PUT /posts/post-1",
    "PUT /posts/post-1/area q2079",
  ]);
  await act(() => router.navigate("/"));
  expect(await screen.findByText("Place: None")).toBeOnTheScreen();
});

it("stays and says so when the hub did not take the place, until it took it or the person leaves it", async () => {
  const memory = memoryApi();
  const limited = refused({ kind: "rate_limited" });
  memory.queue("setArea", limited, limited);
  await renderCompose(memory.api);
  await choosePlace("leip", "Leipzig, Germany");
  await fireEvent.changeText(field(), "The harbour.");
  await fireEvent.press(post());
  const notice = await screen.findByTestId("unplaced");
  expect(notice).toHaveTextContent(/published, but without its place, Leipzig/);
  expect(screen.queryByText("profile screen")).toBeNull();
  // The next post can be written meanwhile.
  await fireEvent.changeText(field(), "Another");
  await fireEvent.press(button(`${en["area.placeAgain"]}: Leipzig`));
  await fireEvent.press(
    await screen.findByRole("button", { name: `${en["area.placeAgain"]}: Leipzig` }),
  );
  await waitFor(() => expect(screen.queryByTestId("unplaced")).toBeNull());
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["area.changed"]);
  expect(field()).toHaveDisplayValue("Another");
  expect(memory.world.posts.get(OWN)).toMatchObject([{ area: { id: "q2079" } }]);
  expect(memory.publications).toEqual(["post-1"]);
  // A place that arrived although its answer was lost is no place that is off.
  const lost = jest.spyOn(memory.api, "setArea").mockImplementationOnce(async (...sent) => {
    await memory.api.setArea(...sent);
    return refused({ kind: "unreachable" });
  });
  await choosePlace("jap", "Japan");
  await fireEvent.press(post());
  expect(await screen.findByTestId("unplaced")).toHaveTextContent(/does not know .*Japan/);
  expect(memory.world.posts.get(OWN)?.[0]).toMatchObject({ area: { id: "jp" } });
  memory.queue("setArea", limited);
  await fireEvent.press(button(`${en["area.leaveUnplaced"]}: Japan`));
  expect(await screen.findByTestId("unplaced")).toHaveTextContent(/does not know .*Japan/);
  await fireEvent.press(button(`${en["area.leaveUnplaced"]}: Japan`));
  await waitFor(() => expect(screen.queryByTestId("unplaced")).toBeNull());
  expect(memory.world.posts.get(OWN)?.[0]).toMatchObject({ area: null });
  lost.mockRestore();
});

it("says of each post whose place the hub did not take, and settles one without the other", async () => {
  const memory = memoryApi();
  // Whether the second place arrived is not known, so leaving it tells the hub.
  memory.queue("setArea", refused({ kind: "rate_limited" }), refused({ kind: "unreachable" }));
  await renderCompose(memory.api);
  for (const [found, name] of [
    ["leip", "Leipzig, Germany"],
    ["jap", "Japan"],
  ] as const) {
    await choosePlace(found, name);
    await fireEvent.changeText(field(), name);
    await fireEvent.press(post());
    await screen.findByText(new RegExp(`its place, ${name.split(",")[0]}`));
  }
  const both = screen.getAllByTestId("unplaced");
  expect(both.map((one) => within(one).queryByText(/Leipzig/) !== null)).toEqual([true, false]);
  await fireEvent.press(button(`${en["area.leaveUnplaced"]}: Japan`));
  await waitFor(() => expect(screen.getAllByTestId("unplaced")).toHaveLength(1));
  expect(screen.getByTestId("unplaced")).toHaveTextContent(/Leipzig/);
  await fireEvent.press(button(`${en["area.placeAgain"]}: Leipzig`));
  await waitFor(() => expect(screen.queryByTestId("unplaced")).toBeNull());
  const places = memory.world.posts.get(OWN)?.map((one) => one.kind === "text" && one.area?.id);
  expect(places).toEqual([undefined, "q2079"]);
});

it("keeps whoever writes the next post there, which goes out once the place of the last one is settled", async () => {
  const memory = memoryApi();
  const answers = deferred<Awaited<ReturnType<typeof memory.api.setArea>>>();
  jest.spyOn(memory.api, "setArea").mockReturnValueOnce(answers.promise);
  await renderCompose(memory.api);
  await choosePlace("leip", "Leipzig, Germany");
  await fireEvent.changeText(field(), "The harbour.");
  await fireEvent.press(post());
  expect(await screen.findByText(en["area.placing"])).toBeOnTheScreen();
  await fireEvent.changeText(field(), "Another");
  expect(post()).toBeDisabled();
  await act(async () => answers.resolve({ ok: true, value: null }));
  expect(field()).toHaveDisplayValue("Another");
  expect(screen.queryByText("profile screen")).toBeNull();
  expect(post()).toBeEnabled();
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
  expect(memory.requests).toEqual(["GET /moderation/statements"]);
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

/** The decision to remove a post, with what else it did to the account. */
const decision = (more: Partial<Statement>): Statement => ({
  case_id: "9".repeat(32),
  content: { kind: "post", author: OWN, post_id: `01${"1".repeat(64)}` },
  outcome: "removed",
  reach: "platform",
  decided_at: 1_800_000_000,
  started_by: "report",
  automated: false,
  explanation: "It calls for violence.",
  media_delisted: false,
  complaint: { state: "possible" },
  ...more,
});
/** Later than any clock this test runs on. */
const LATER = 32_000_000_000;

it.each([
  ["account_closed", { account_closed: "grave" }, /^A moderator closed your account/],
  ["account_suspended", { suspended_until: LATER }, /^A moderator suspended your account until/],
  [
    "account_suspended",
    { suspended_until: LATER, outcome: "warned", content: { kind: "messages", author: OWN } },
    /^A moderator suspended your account until/,
  ],
] as const)("says %s once, at the top, and keeps the text", async (code, more, words) => {
  const memory = memoryApi({ statements: [decision({}), decision(more)] });
  const { draft } = storesFor(memory.api);
  draft.setText("Written before");
  memory.publishSteps({ kind: "refused", code });
  await draft.publish(null);
  await renderCompose(memory.api);
  const top = await screen.findByTestId("compose-standing");
  expect(within(top).getByText(words)).toBeOnTheScreen();
  expect(screen.getAllByText(/^A moderator/)).toHaveLength(1);
  expect(field()).toHaveDisplayValue("Written before");
  expect(post()).toBeDisabled();
  expect(screen.getByText(en["compose.blocked.account"])).toBeOnTheScreen();
});

it("says nothing at the top of a suspension that is over or was taken back", async () => {
  const end = { ended_at: 1_800_000_100, reasons: "Enough." };
  const over: Partial<Statement>[] = [
    { suspended_until: 1 },
    { suspended_until: LATER, suspension_end: end },
    { suspended_until: LATER, reversed_at: 1_800_000_100 },
    { account_closed: "grave", reversed_at: 1_800_000_100 },
  ];
  const memory = memoryApi({ statements: over.map(decision) });
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Hello");
  await waitFor(() => expect(memory.requests).toEqual(["GET /moderation/statements"]));
  expect(screen.queryByTestId("compose-standing")).toBeNull();
  expect(post()).toBeEnabled();
});

it("no longer names a suspension once it ended while the tab is open, nor what it refused", async () => {
  jest.useFakeTimers({ now: 1_800_000_000_000 });
  try {
    const memory = memoryApi({ statements: [decision({ suspended_until: 1_800_000_060 })] });
    const { draft } = storesFor(memory.api);
    draft.setText("Hello");
    memory.publishSteps({ kind: "refused", code: "account_suspended" });
    await draft.publish(null);
    await renderCompose(memory.api);
    await screen.findByTestId("compose-standing");
    await act(() => jest.advanceTimersByTimeAsync(59_000));
    expect(post()).toBeDisabled();
    await act(() => jest.advanceTimersByTimeAsync(1000));
    expect(screen.queryByText(/^A moderator suspended/)).toBeNull();
    expect(post()).toBeEnabled();
  } finally {
    jest.useRealTimers();
  }
});

it("reads the decisions again when the app comes back to the front", async () => {
  const memory = memoryApi({ statements: [decision({ suspended_until: LATER })] });
  await renderCompose(memory.api);
  await screen.findByTestId("compose-standing");
  memory.world.statements.length = 0;
  await turnApp("active");
  expect(screen.queryByTestId("compose-standing")).toBeNull();
});

it("lets the person post again when a later read of the decisions fails", async () => {
  const memory = memoryApi({ statements: [decision({ suspended_until: LATER })] });
  const index = () => <ComposeScreen api={memory.api} />;
  rendered.push(memory.api);
  // The tab stays mounted while the person is elsewhere.
  await renderScreens(memory.api, { _layout: () => <Stack />, index });
  await fireEvent.changeText(field(), "Hello");
  await waitFor(() => expect(post()).toBeDisabled());
  memory.queue("readStatements", { ok: false, problem: { kind: "unreachable" } });
  await act(() => router.push("/profile"));
  await act(() => router.back());
  await waitFor(() => expect(post()).toBeEnabled());
  expect(screen.queryByTestId("compose-standing")).toBeNull();
});

it("shows the client core's refusal at the field, and sends nothing", async () => {
  const memory = memoryApi();
  memory.prepareAnswer({ ok: false, fault: { code: "invalid_characters", block: 0 } });
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "Tab\there");
  await fireEvent.press(post());
  expect(await screen.findByText(en["compose.error.characters"])).toBeOnTheScreen();
  expect(memory.requests).toEqual(["GET /moderation/statements"]);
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

it.each([
  ["node_off", "cannot be reached"],
  ["node_full", "may be full"],
  ["node_slow", "is slow"],
] as const)("says of the person's own computer when a post waits for %s", async (reason, words) => {
  const memory = memoryApi();
  memory.publishSteps({ kind: "retry", reason, after: 60 });
  await renderCompose(memory.api);
  await fireEvent.changeText(field(), "At home");
  await fireEvent.press(post());
  expect(
    await screen.findByText(new RegExp(`^The computer you chose for your files.*${words}`)),
  ).toBeOnTheScreen();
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
