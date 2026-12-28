// What a person collects money for: how they set, change and end a goal and
// decide what others see, and what others read of it on the person's page.

import { MESSAGES, type MessageId } from "@whitespace/i18n";
import { palettes } from "@whitespace/ui";
import { fireEvent, screen, waitFor } from "expo-router/testing-library";
import { createIntl } from "react-intl";
import { moneyApi, type Raised, type Raising, storedPayment } from "../money/api";
import { GoalPanel } from "../money/GoalPanel";
import type { Outcome } from "../session/controller";
import { clientAnswering, problem } from "../testing/fakeHub";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
/** What the panel says to a person of their own goal. */
const own = (id: MessageId) =>
  createIntl({ locale: "en", messages: en }).formatMessage({ id }, { of: "person" });
const MIRA = "b".repeat(32);
const ID = "9".repeat(32);
const answer = <T,>(value: T) => ({ ok: true, value }) as const;
const goal = { id: ID, amount: 50_000, words: "A saddle.", public: true, removed: false };
const kept = { ...goal, raised: 21_234 };
const nothing: Raising = {
  goal: null,
  goals_open: true,
  total: 0,
  total_public: null,
  shown: null,
};
const raising: Raising = { ...nothing, goal: kept, total: 30_000, total_public: false };
const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const type = (into: string, text: string) => fireEvent.changeText(screen.getByTestId(into), text);

/** The panel for what `answers` say one after the other, and what it asked the hub to keep. */
async function open(able: boolean, ...answers: Raising[]) {
  const { api, queue, requests } = memoryApi();
  queue("readRaising", ...answers.map(answer));
  await renderScreens(api, {
    index: () => <GoalPanel api={api.money} of="person" able={able} />,
    decisions: () => null,
  });
  const wishes = () =>
    requests
      .filter((sent) => sent.startsWith("PUT /payments/goal"))
      .map((sent) => JSON.parse(sent.slice("PUT /payments/goal".length)));
  return { queue, wishes };
}

it("sets a goal once the person read what becomes public, and a repeat sets no second one", async () => {
  const { queue, wishes } = await open(true, nothing, nothing, nothing, raising);
  await press(en["money.goal.set"]);
  expect(screen.getByText(own("money.goal.means"))).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("checkbox", { name: own("money.goal.public") }));
  expect(screen.queryByText(own("money.goal.means"))).toBeNull();
  await fireEvent.press(screen.getByRole("checkbox", { name: own("money.goal.public") }));
  const save = () => screen.getByRole("button", { name: en["money.goal.save"] });
  await type("goal-words", "A saddle.");
  await type("goal-amount", "99.99");
  expect(screen.getByText(/^Write an amount from €100\.00/)).toBeOnTheScreen();
  expect(save()).toBeDisabled();
  await type("goal-amount", "500");
  await type("goal-words", "\n".repeat(3) + "a".repeat(301));
  expect(screen.getByText(en["money.error.goalWords"])).toBeOnTheScreen();
  expect(save()).toBeDisabled();
  await type("goal-words", "A saddle.");
  queue("raise", refused({ kind: "unreachable" }), answer(raising));
  await fireEvent.press(save());
  expect(await screen.findByTestId("goal-problem")).toBeOnTheScreen();
  await fireEvent.press(save());
  expect(await screen.findByText("People have paid €212.34 of €500.00.")).toBeOnTheScreen();
  const [first, second] = wishes();
  expect(first).toEqual({
    goal: {
      id: expect.stringMatching(/^[0-9a-f]{32}$/),
      amount: 50_000,
      public: true,
      words: "A saddle.",
    },
    total_public: false,
  });
  expect(second).toEqual(first);
});

it("hides the total until the person says yes to it, and leaves the goal as it is", async () => {
  const { queue, wishes } = await open(
    true,
    ...[null, null, false].map((total_public) => ({ ...raising, total_public })),
  );
  const choice = (name: string) => screen.findByRole("button", { name });
  expect(await choice(en["money.yes"])).not.toBeSelected();
  expect(await choice(en["money.no"])).not.toBeSelected();
  queue("raise", answer(raising));
  await press(en["money.yes"]);
  await waitFor(async () => expect(await choice(en["money.no"])).toBeSelected());
  expect(wishes()).toEqual([
    { goal: { id: ID, amount: 50_000, public: true }, total_public: true },
  ]);
});

it("changes only what the person changed, and ends the goal after a question", async () => {
  const removed = { ...raising, goal: { ...kept, removed: true } };
  const { queue, wishes } = await open(true, removed, removed, raising, raising, nothing);
  expect(await screen.findByText(en["money.goal.removed"])).toBeOnTheScreen();
  queue("raise", answer(raising), answer(nothing));
  await press(en["money.goal.change"]);
  expect(screen.queryByTestId("goal-amount")).toBeNull();
  await fireEvent.press(screen.getByRole("checkbox", { name: own("money.goal.public") }));
  await press(en["money.goal.save"]);
  await waitFor(() => expect(screen.queryByText(en["money.goal.removed"])).toBeNull());
  await press(en["money.goal.end"]);
  expect(wishes()).toHaveLength(1);
  await press(en["money.goal.end"]);
  expect(await screen.findByText(own("money.goal.none"))).toBeOnTheScreen();
  expect(wishes()).toEqual([
    { goal: { id: ID, amount: 50_000, public: false }, total_public: false },
    { goal: null, total_public: false },
  ]);
});

it("leads from a removed goal to the reasons", async () => {
  await open(false, { ...raising, goal: { ...kept, removed: true } });
  await fireEvent.press(await screen.findByRole("link", { name: en["money.goal.reasons"] }));
  expect(screen).toHavePathname("/decisions");
});

it.each(["money.goal.save", "money.goal.end", "money.yes"] as const)(
  "%s keeps what changed on another device since the page was read",
  async (id) => {
    const hidden = { ...raising, goal: { ...kept, public: false }, total_public: false };
    const { queue, wishes } = await open(true, { ...raising, total_public: true }, hidden, hidden);
    if (id !== "money.yes") {
      await press(en[id === "money.goal.save" ? "money.goal.change" : id]);
    }
    if (id === "money.goal.save") await type("goal-words", "Two saddles.");
    queue("raise", answer(hidden));
    await press(en[id]);
    expect(await screen.findByText(own("money.goal.hidden"))).toBeOnTheScreen();
    const same = { id: ID, amount: 50_000, public: false };
    const wish = {
      "money.goal.save": { goal: { ...same, words: "Two saddles." }, total_public: false },
      "money.goal.end": { goal: null, total_public: false },
      "money.yes": { goal: same, total_public: true },
    }[id];
    expect(wishes()).toEqual([wish]);
  },
);

it("does not replace words from another device before the person saw them", async () => {
  const theirs = { ...raising, goal: { ...kept, words: "A bridle.", public: false } };
  const { queue, wishes } = await open(true, raising, theirs, theirs, theirs, theirs);
  await press(en["money.goal.change"]);
  await type("goal-words", "Two saddles.");
  await press(en["money.goal.save"]);
  expect(await screen.findByText(en["money.error.goalChanged"])).toBeOnTheScreen();
  expect(screen.getByText("A bridle.")).toBeOnTheScreen();
  expect(screen.getByTestId("goal-words")).toHaveDisplayValue("Two saddles.");
  expect(wishes()).toEqual([]);
  queue("raise", answer(raising));
  await press(en["money.goal.save"]);
  // They never said who sees it, so the other device's answer stands.
  const goal = { id: ID, amount: 50_000, public: false, words: "Two saddles." };
  await waitFor(() => expect(wishes()).toEqual([{ goal, total_public: false }]));
});

it("takes the words whose answer got lost for its own", async () => {
  const sent = { ...raising, goal: { ...kept, words: "Two saddles." } };
  const { queue, wishes } = await open(true, raising, raising, sent, sent);
  await press(en["money.goal.change"]);
  await type("goal-words", "Two saddles.");
  queue("raise", refused({ kind: "unreachable" }), answer(raising));
  await press(en["money.goal.save"]);
  expect(await screen.findByTestId("goal-problem")).toBeOnTheScreen();
  await type("goal-words", "Three saddles.");
  await press(en["money.goal.save"]);
  await waitFor(() => expect(wishes()).toHaveLength(2));
  expect(wishes()[1]).toMatchObject({ goal: { words: "Three saddles." } });
});

it("ends no goal by an answer about the total, although the hub's answer to a new goal got lost", async () => {
  const { queue, wishes } = await open(true, nothing, nothing, raising, raising);
  await press(en["money.goal.set"]);
  await type("goal-words", "A saddle.");
  await type("goal-amount", "500");
  queue("raise", refused({ kind: "unreachable" }), answer(raising));
  await press(en["money.goal.save"]);
  expect(await screen.findByTestId("goal-problem")).toBeOnTheScreen();
  await press(en["money.yes"]);
  await waitFor(() => expect(wishes()).toHaveLength(2));
  const goal = { id: ID, amount: 50_000, public: true };
  expect(wishes()[1]).toEqual({ goal, total_public: true });
});

it("shows a goal whose answer got lost once the person leaves the form", async () => {
  const { queue } = await open(true, nothing, nothing, raising);
  await press(en["money.goal.set"]);
  await type("goal-words", "A saddle.");
  await type("goal-amount", "500");
  queue("raise", refused({ kind: "unreachable" }));
  await press(en["money.goal.save"]);
  await press(en["common.cancel"]);
  expect(await screen.findByText("A saddle.")).toBeOnTheScreen();
});

it("sends nothing without knowing what the hub has, or about a goal the person did not see", async () => {
  const other = { ...raising, goal: { ...kept, id: "8".repeat(32), words: "A roof." } };
  const { queue, wishes } = await open(true, raising);
  queue("readRaising", refused({ kind: "unreachable" }), answer(other), answer(other));
  await press(en["money.yes"]);
  expect(await screen.findByTestId("total-problem")).toBeOnTheScreen();
  await press(en["money.goal.end"]);
  await press(en["money.goal.end"]);
  expect(await screen.findByText("A roof.")).toBeOnTheScreen();
  expect(wishes()).toEqual([]);
});

it("closes the form about a goal that ended on another device", async () => {
  const { queue } = await open(true, raising, raising, nothing);
  queue("raise", refused({ kind: "payment", code: "goal_ended" }));
  await press(en["money.goal.change"]);
  await press(en["money.goal.save"]);
  expect(await screen.findByText(own("money.goal.none"))).toBeOnTheScreen();
  expect(screen.getByTestId("goal-problem")).toHaveTextContent(en["money.error.goalEnded"]);
  expect(screen.queryByTestId("goal-words")).toBeNull();
});

it("lets somebody who can receive no money now take back a yes, and offers them no goal", async () => {
  const shown = { ...nothing, total_public: true };
  const { queue, wishes } = await open(false, shown, shown, { ...raising, total_public: false });
  queue("raise", answer(nothing));
  expect(await screen.findByRole("button", { name: en["money.no"] })).not.toBeSelected();
  expect(screen.queryByText(en["money.goal.set"])).toBeNull();
  await press(en["money.no"]);
  expect(wishes()).toEqual([{ goal: null, total_public: false }]);
  expect(await screen.findByText(own("money.goal.unable"))).toBeOnTheScreen();
});

it("offers no goal on a hub that is not open for them, and says why nobody sees an earlier one", async () => {
  const { queue } = await open(true, { ...raising, goals_open: false });
  expect(await screen.findByText(en["money.goal.closed"])).toBeOnTheScreen();
  await press(en["money.goal.end"]);
  queue("readRaising", answer(raising), answer({ ...nothing, goals_open: false }));
  queue("raise", answer(nothing));
  await press(en["money.goal.end"]);
  await waitFor(() => expect(screen.queryByText(own("money.goal.title"))).toBeNull());
  expect(screen.getByText(en["money.goal.sumQuestion"])).toBeOnTheScreen();
});

const page = async (
  raised: Raised | null,
  blocked: string[] = [],
  ...blocks: Promise<Outcome<boolean>>[]
) => {
  const profiles = new Map([[MIRA, profileOf(MIRA, "mira", "Mira")]]);
  const { api, queue } = memoryApi({ profiles, blocked });
  queue("readRaised", answer(raised));
  queue("readBlock", ...blocks);
  await renderScreens(api, {}, "/u/mira");
  await screen.findByTestId("timeline-start");
};

it.each([
  [0, 0, "Less than 10 percent of €500.00 so far", "Less than 10 euros of support in all"],
  [40, 20_000, "About 40 percent of €500.00", "At least €200.00 of support in all"],
  [100, null, "The goal of €500.00 is reached.", null],
])("says in words what the bar shows at %i percent", async (percent, least, state, sum) => {
  await page({ goal: { ...goal, percent }, total_at_least: least });
  expect(await screen.findByText("A saddle.")).toBeOnTheScreen();
  const bar = screen.getByRole("progressbar", { name: en["money.raised.bar"] });
  expect(bar).toHaveAccessibilityValue({ min: 0, max: 100, now: percent, text: state });
  expect(bar).toHaveStyle({ borderColor: palettes.light.onPanel });
  expect(screen.getByText(state)).toBeOnTheScreen();
  if (sum) expect(screen.getByText(sum)).toBeOnTheScreen();
  else expect(screen.queryByText(/support in all/)).toBeNull();
});

it("shows nothing on the page of somebody who shows nothing, or whom the reader blocks", async () => {
  await page(null);
  expect(screen.queryByTestId("raised")).toBeNull();
  await screen.unmount();
  await page({ goal: { ...goal, percent: 10 }, total_at_least: null }, [MIRA]);
  expect(await screen.findByRole("button", { name: /^Unblock/ })).toBeOnTheScreen();
  await waitFor(() => expect(screen.queryByTestId("raised")).toBeNull());
});

it("shows nothing before the app knows whether the reader blocks the account", async () => {
  let settle = (_: Outcome<boolean>) => {};
  const block = new Promise<Outcome<boolean>>((resolve) => {
    settle = resolve;
  });
  await page({ goal: { ...goal, percent: 10 }, total_at_least: null }, [], block);
  expect(screen.queryByTestId("raised")).toBeNull();
  settle(answer(false));
  expect(await screen.findByTestId("raised")).toBeOnTheScreen();
});

it("reads a hidden goal and a hub without payments as nothing, and says why no goal can be set", async () => {
  const hub = clientAnswering(
    problem(404, "nothing_shown"),
    problem(503, "payments_off"),
    problem(409, "cannot_receive"),
  );
  const api = moneyApi(hub, storedPayment(undefined).of(OWN), { versionOf: () => "" });
  expect(await api.readRaised(MIRA)).toEqual(answer(null));
  expect(await api.readRaised(MIRA)).toEqual(answer(null));
  expect(await api.raise({ goal: null, total_public: false })).toEqual(
    refused({ kind: "payment", code: "no_goal" }),
  );
});
