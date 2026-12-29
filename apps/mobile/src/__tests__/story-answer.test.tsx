// Answering a story from the viewer, on made-up messages. The browser test
// answers one over a real hub.

import type { Conversation, MessageLine } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { Text } from "react-native";
import type { AccountApi, Story } from "../session/controller";
import { StoriesScreen } from "../stories/StoriesScreen";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, profileOf } from "../testing/memoryApi";
import { noMessages } from "../testing/noMessages";
import { renderScreens } from "../testing/screens";

jest.mock("../messages/offered", () => ({ MESSAGES_OFFERED: true }));
jest.mock("../members/offered", () => ({ VOICES_OFFERED: true }));

const en = MESSAGES.en;
const B = "b".repeat(32);
const NOW = 1_800_000_000;
const ANSWER = `Answer the story by ${inSentence("Aurelia")}`;
const LABEL = `Your answer to ${inSentence("Aurelia")}`;

function story(id: string, text: string, ago: number): Story {
  const publishedAt = NOW - ago;
  return {
    id,
    account: B,
    content: { kind: "text", text },
    language: "en",
    cameBackAt: null,
    paidPartnership: false,
    mentioned: null,
    publishedAt,
    expiresAt: publishedAt + 86_400,
  };
}
const FIRST = story("s1", "Fog over the bay.", 3 * 3600);
const SECOND = story("s2", "The fog lifted.", 600);

/** The viewer over one open conversation whose lines `sent` holds. The author is an `organisation` of that name, or a person. */
async function viewer(account = B, organisation: string | null = null) {
  const memory = memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      ...(organisation === null ? [[B, profileOf(B, "aurelia", "Aurelia")] as const] : []),
    ]),
    stories: new Map([
      [B, [FIRST, SECOND]],
      [OWN, [{ ...FIRST, account: OWN }]],
    ]),
    time: NOW,
  });
  const sent: MessageLine[] = [];
  const open: Conversation = {
    id: "1",
    with: B,
    group: null,
    state: "open",
    lines: 0,
    at: null,
    unread: false,
  };
  const messages: Awaited<ReturnType<AccountApi["openMessages"]>> = {
    ...noMessages,
    conversations: [open],
    start: async () => ({ ok: true, id: "1" }),
    send: async (_, text, replyTo = null, words) => {
      words?.onWritten();
      const made = { kind: "message", id: "1", account: OWN, at: NOW } as const;
      return sent.push({ ...made, text, replyTo, state: "sent" });
    },
    lines: async (_, from, to) => sent.slice(from - 1, to),
  };
  const organisations = {
    ...memory.api.organisations,
    readFound: async () => ({ ok: true, value: { name: organisation } }) as never,
  };
  const api: AccountApi = { ...memory.api, organisations, openMessages: async () => messages };
  await renderScreens(
    api,
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <Text>home screen</Text>,
      "account-stories/[account]": () => <StoriesScreen api={api} account={account} />,
    },
    `/account-stories/${account}`,
  );
  await screen.findByTestId("story");
  return { memory, sent, messages };
}

const button = (name: string) => screen.getByRole("button", { name });

it("keeps the field and its story when the story ends meanwhile, and then goes on to the next", async () => {
  jest.useFakeTimers({ doNotFake: ["Date"] });
  try {
    const { memory, sent } = await viewer();
    await fireEvent.press(button(ANSWER));
    // The viewer stands still.
    expect(screen.queryByRole("button", { name: en["stories.next"] })).toBeNull();
    await fireEvent.changeText(screen.getByLabelText(LABEL), "Where was that?");
    memory.world.time = FIRST.expiresAt - 300;
    await act(async () => {
      jest.advanceTimersByTime(60_000);
    });
    const ended = `You can still send your answer. ${inSentence("Aurelia")} then sees`;
    expect(screen.getByRole("alert")).toHaveTextContent(ended, { exact: false });
    expect(screen.queryByTestId("story")).toBeNull();
    expect(memory.api.openedStorage().read().has(SECOND.id)).toBe(false);
    await fireEvent.press(button(en["messages.send"]));
    expect(sent).toMatchObject([{ text: "Where was that?", replyTo: { story: FIRST.id } }]);
    expect(await screen.findByTestId("story-answered")).toHaveTextContent("Sent.", {
      exact: false,
    });
    await fireEvent.press(button(en["stories.answerDone"]));
    expect(screen.getByText("The fog lifted.")).toBeOnTheScreen();
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["stories.endedNext"]);
  } finally {
    jest.useRealTimers();
  }
});

it("gives back what did not go to the field that is open by then", async () => {
  const { messages } = await viewer();
  let refuse = () => {};
  messages.start = () =>
    new Promise((resolve) => {
      refuse = () => resolve({ ok: false, error: "not_reachable" });
    });
  await fireEvent.press(button(ANSWER));
  await fireEvent.changeText(screen.getByLabelText(LABEL), "Where was that?");
  await fireEvent.press(button(en["messages.send"]));
  // It would stop nothing.
  expect(button(en["common.cancel"])).toBeDisabled();
  await fireEvent.press(button(en["stories.close"]));
  await screen.findByText("home screen");
  await act(async () => router.push(`/account-stories/${B}`));
  await fireEvent.press(await screen.findByRole("button", { name: ANSWER }));
  expect(screen.getByLabelText(LABEL)).toHaveDisplayValue("");
  await act(async () => refuse());
  expect(screen.getByLabelText(LABEL)).toHaveDisplayValue("Where was that?");
});

it("offers no answer to the story of an organisation", async () => {
  const name = "Fern and Moss";
  await viewer(B, name);
  expect(screen.getByRole("heading", { name })).toBeOnTheScreen();
  expect(screen.queryByText(en["stories.answer"])).toBeNull();
});

it("offers no answer to the own story", async () => {
  await viewer(OWN);
  expect(button(en["stories.delete"])).toBeOnTheScreen();
  expect(screen.queryByText(en["stories.answer"])).toBeNull();
});

it("says that a blocked author gets no message, in the place of the field", async () => {
  const { memory } = await viewer();
  memory.world.blocked.push(B);
  await fireEvent.press(button(ANSWER));
  expect(await screen.findByTestId("story-answered")).toHaveTextContent("You blocked", {
    exact: false,
  });
  expect(screen.queryByLabelText(LABEL)).toBeNull();
});
