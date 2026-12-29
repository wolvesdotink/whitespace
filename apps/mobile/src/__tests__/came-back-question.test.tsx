// What a conversation asks and says about somebody who came back by mail
// (docs/protocol/directory.md, section 8.8), on made-up messages. That nobody
// reads anything before a yes is tested in packages/crypto against the hub.

import type { CameBack, Conversation } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { Stack } from "expo-router";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { ConversationScreen } from "../messages/ConversationScreen";
import { ConversationsScreen } from "../messages/ConversationsScreen";
import { GroupScreen } from "../messages/GroupScreen";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, profileOf } from "../testing/memoryApi";
import { noMessages } from "../testing/noMessages";
import { renderScreens } from "../testing/screens";

const mockRefocus = jest.fn();
jest.mock("../components/focus", () => ({
  ...jest.requireActual("../components/focus"),
  refocus: () => mockRefocus(),
}));

const en = MESSAGES.en;
const ADA = "e".repeat(32);
const BEN = "b".repeat(32);
const GROUP = "7".repeat(64);
/** 3 March 2027, at noon. */
const at = Date.UTC(2027, 2, 3, 12) / 1000;
const ada = inSentence("Ada Example");
const ASKS = `${ada} got a new key by email on March 3, 2027. Ask them in another way`;
const MARK = `${ada} got a new key by email on Mar 3, 2027.`;

const common = { state: "open", lines: 1, at: 7, unread: false } as const;
const chat: Conversation = { ...common, id: "1".repeat(64), with: ADA, group: null };
const choir: Conversation = {
  ...{ ...common, id: GROUP, with: null },
  group: { founder: OWN, name: "Choir", full: false },
};

type Messages = Awaited<ReturnType<AccountApi["openMessages"]>>;

/** Opens `path`, where `back` is what the client core says of Ada, until a yes. */
async function open(
  path: string,
  conversations: Conversation[],
  back: CameBack | null,
  more: Partial<Messages> = {},
) {
  const memory = memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [ADA, profileOf(ADA, "ada", "Ada Example")],
      [BEN, profileOf(BEN, "ben.example", "Ben Example")],
    ]),
  });
  let now = back;
  const change = (next: CameBack | null) => {
    now = next;
    Object.assign(messages, { conversations: [...messages.conversations] });
  };
  const isThem = jest.fn(async (_account: string) => change({ at, asks: false }));
  const messages: Messages = {
    ...noMessages,
    conversations,
    members: () => [BEN],
    missing: () => [ADA],
    cameBack: (account) => (account === ADA ? now : null),
    asksAbout: () => (now?.asks ? [ADA] : []),
    isThem,
    ...more,
  };
  const api: AccountApi = { ...memory.api, openMessages: async () => messages };
  const screens = {
    _layout: () => <Stack screenOptions={{ headerShown: false }} />,
    messages: () => <ConversationsScreen api={api} />,
    conversation: () => <ConversationScreen api={api} account={ADA} />,
    group: () => <GroupScreen api={api} id={GROUP} />,
  };
  await renderScreens(api, screens, path);
  const look = () => act(() => storesFor(api).conversations.look());
  return { isThem, change, look };
}

const button = (name: string) => screen.getByRole("button", { name });
const asked = () => screen.findByTestId("came-back-asks");

it("asks on the page of the two, waits after a no, and says after a yes what counts from then on", async () => {
  const { isThem, change, look } = await open("/conversation", [chat], null);
  await screen.findByRole("button", { name: en["messages.send"] });
  expect(screen.queryByTestId("came-back-asks")).toBeNull();
  expect(screen.queryByTestId("came-back")).toBeNull();
  change({ at, asks: true });
  await look();
  expect(await asked()).toHaveTextContent(ASKS, { exact: false });
  expect(screen.getByTestId("announcements")).toHaveTextContent(ASKS, { exact: false });
  // What the person writes meanwhile waits.
  expect(button(en["messages.send"])).toBeOnTheScreen();

  await fireEvent.press(button(en["messages.cameBack.notNow"]));
  expect(await asked()).toHaveTextContent(`You have not said yet whether this is still ${ada}.`, {
    exact: false,
  });
  expect(isThem).not.toHaveBeenCalled();
  await fireEvent.press(button(en["messages.cameBack.again"]));
  await fireEvent.press(button(en["messages.cameBack.yes"]));
  expect(isThem).toHaveBeenCalledWith(ADA);
  expect(await screen.findByRole("link", { name: MARK })).toBeOnTheScreen();
  expect(screen.queryByTestId("came-back-asks")).toBeNull();
  expect(screen.getByTestId("announcements")).toHaveTextContent(
    `${ada} can read what is written here from now on.`,
  );
});

it("asks before a new conversation, once the start found out, and offers none until then", async () => {
  const start = jest.fn<ReturnType<Messages["start"]>, [string]>();
  const { change } = await open("/conversation", [], null, { start });
  start.mockImplementationOnce(async () => {
    change({ at, asks: true });
    return { ok: false, error: "came_back" };
  });
  await fireEvent.press(await screen.findByRole("button", { name: en["messages.start"] }));
  expect(await asked()).toHaveTextContent(ASKS, { exact: false });
  expect(screen.queryByRole("button", { name: en["messages.start"] })).toBeNull();
  await fireEvent.press(button(en["messages.cameBack.yes"]));
  expect(await screen.findByRole("button", { name: en["messages.start"] })).toBeOnTheScreen();
  // What the first try said is over.
  expect(screen.queryByText(en["messages.cameBack.first"])).toBeNull();
});

it.each([
  ["one yes counts for all", false, "One yes from this group is enough to let "],
  ["that they are in there", true, `${ada} is in this group and got a new key by email on `],
])("says first in a group %s", async (_, inside, first) => {
  const isInside = () => inside;
  await open("/group", [choir], { at, asks: true }, { isInside });
  expect(await asked()).toHaveTextContent(new RegExp(`^${first}`));
  await fireEvent.press(button(en["messages.cameBack.yes"]));
  expect(await screen.findByRole("link", { name: MARK })).toBeOnTheScreen();
});

it.each([
  ["/conversation", chat],
  ["/group", choir],
])("moves the focus on %s only once the question is gone", async (path, one) => {
  await open(path, [one], { at, asks: true });
  await asked();
  const asks: boolean[] = [];
  mockRefocus.mockImplementation(() => asks.push(screen.queryByTestId("came-back-asks") !== null));
  await fireEvent.press(button(en["messages.cameBack.yes"]));
  await screen.findByRole("link", { name: MARK });
  mockRefocus.mockReset();
  expect(asks.at(-1)).toBe(false);
});

it("says one question at a time", async () => {
  const asking = { ...chat, state: "asking" } as const;
  const { change, look } = await open("/conversation", [asking], null);
  await screen.findByTestId("conversation");
  change({ at, asks: true });
  await look();
  expect(screen.queryByTestId("came-back-asks")).toBeNull();
  expect(screen.getByTestId("announcements")).not.toHaveTextContent(ASKS, { exact: false });
});

it("only tells in a group into which somebody else let them", async () => {
  await open("/group", [choir], { at, asks: true }, { asksAbout: () => [] });
  expect(await screen.findByRole("link", { name: MARK })).toBeOnTheScreen();
  expect(screen.queryByTestId("came-back-asks")).toBeNull();
});

it("names in the list the conversation that asks", async () => {
  const { change, look } = await open("/messages", [chat], { at, asks: true });
  expect(await screen.findByText(en["messages.cameBack.waits"])).toBeOnTheScreen();
  change({ at, asks: false });
  await look();
  expect(screen.queryByText(en["messages.cameBack.waits"])).toBeNull();
});
