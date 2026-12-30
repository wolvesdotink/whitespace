// Starting and reading a group, on made-up messages. The browser test runs
// one over a real hub.

import { type ApiError, createApiClient } from "@whitespace/api-client";
import type { Conversation, GroupResult, MessageLine } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen, within } from "expo-router/testing-library";
import { createIntl } from "react-intl";
import { ConversationScreen } from "../messages/ConversationScreen";
import { GroupMembersScreen } from "../messages/GroupMembersScreen";
import { GroupScreen } from "../messages/GroupScreen";
import { namesIn } from "../messages/group";
import { NewGroupScreen } from "../messages/NewGroupScreen";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, profileOf } from "../testing/memoryApi";
import { noMessages } from "../testing/noMessages";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const intl = createIntl({ locale: "en", messages: en });
const ADA = "e".repeat(32);
const BEN = "b".repeat(32);
const CLEO = "c".repeat(32);
const GROUP = "7".repeat(64);
const NOW = 1_800_000_000;

type Messages = Awaited<ReturnType<AccountApi["openMessages"]>>;

const base = { at: null, unread: false, state: "open" } as const;
const group = (
  founder: string | null,
  lines: number,
  name: string | null = null,
): Conversation => ({
  ...base,
  id: GROUP,
  with: null,
  group: { founder, name, full: false },
  lines,
});

async function open(
  path: string,
  conversations: Conversation[],
  lines: MessageLine[] = [],
  {
    members = [ADA, BEN],
    ben = "Ben Example",
    cleo = "Cleo Example",
    ...more
  }: Partial<Omit<Messages, "members">> & {
    members?: string[];
    ben?: string;
    cleo?: string;
  } = {},
) {
  const memory = memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [ADA, profileOf(ADA, "ada", "Ada Example")],
      [BEN, profileOf(BEN, "ben.example", ben)],
      [CLEO, profileOf(CLEO, "cleo.example", cleo)],
    ]),
    time: NOW,
  });
  const startGroup = jest.fn(
    async (_accounts: readonly string[], _name: string | null): Promise<GroupResult> => ({
      ok: true,
      id: GROUP,
      waiting: false,
    }),
  );
  const refused = { ok: false, error: "over", accounts: [] } as const;
  const invite = jest.fn(async (): Promise<GroupResult> => refused);
  const expel = jest.fn(async (): Promise<GroupResult> => refused);
  const end = jest.fn(async (_id: string, _scope?: "whole" | "group") => {});
  const messages: Messages = {
    ...noMessages,
    conversations,
    members: () => members,
    startGroup,
    invite,
    expel,
    end,
    lines: async (_, from, to) => lines.slice(from - 1, to),
    ...more,
  };
  const api: AccountApi = { ...memory.api, openMessages: async () => messages };
  await renderScreens(
    api,
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      "new-group": () => <NewGroupScreen api={api} />,
      conversation: () => <ConversationScreen api={api} account={ADA} />,
      "group/[group]": () => <GroupScreen api={api} id={GROUP} />,
      "group-members/[group]": () => <GroupMembersScreen api={api} id={GROUP} />,
    },
    path,
  );
  /** Tells the pages what changed in `conversations`, in another array as `Messages` does. */
  const look = () => {
    Object.assign(messages, { conversations: [...conversations] });
    return act(() => storesFor(api).conversations.look());
  };
  return { startGroup, invite, expel, end, look };
}

/** What the hub answers to a third request for the same person on one day. */
async function tooOften(): Promise<ApiError> {
  const body = JSON.stringify({ type: "about:blank", status: 429, code: "rate_limited" });
  const headers = { "Content-Type": "application/problem+json", "Retry-After": "7200" };
  const fetch = async () => new Response(body, { status: 429, headers });
  const hub = createApiClient({ baseUrl: "https://hub.example", fetch });
  const answer = await hub.get("/directory/hub-keys");
  if (answer.ok) throw new Error("the stand-in hub took the request");
  return answer.error;
}

const button = (name: string) => screen.getByRole("button", { name });
const confirmButton = (name: string) =>
  within(screen.getByTestId("confirm")).getByRole("button", { name });

/** Lets the next call of `mock` wait for its answer. */
function hold<T, A extends unknown[]>(mock: jest.Mock<Promise<T>, A>) {
  let answer: (value: T) => void = () => {};
  mock.mockReturnValueOnce(
    new Promise<T>((resolve) => {
      answer = resolve;
    }),
  );
  return (value: T) => act(async () => answer(value));
}

it("starts a group with the chosen people, and says whom no message reaches", async () => {
  const { startGroup } = await open("/new-group", []);
  // Organisations are in no group, and this search leaves them out.
  expect(screen.getByRole("heading", { name: en["search.titlePeople"] })).toBeOnTheScreen();
  await fireEvent.changeText(screen.getByLabelText(en["search.label"]), "example");
  await fireEvent.press(button(en["search.go"]));
  const add = (name: string) => screen.findByRole("button", { name: `Add ${inSentence(name)}` });
  await fireEvent.press(await add("Ada Example"));
  await fireEvent.press(await add("Cleo Example"));
  await fireEvent.press(await add("Ben Example"));
  const chosen = within(screen.getByTestId("chosen"));
  const remove = { name: `Remove ${inSentence("Cleo Example")}` };
  await fireEvent.press(chosen.getByRole("button", remove));
  expect(chosen.queryByText("Cleo Example")).toBeNull();
  await fireEvent.changeText(screen.getByTestId("group-name"), "Choir");

  startGroup.mockResolvedValueOnce({ ok: false, error: "not_reachable", accounts: [BEN] });
  await fireEvent.press(button(en["messages.group.start"]));
  expect(startGroup).toHaveBeenLastCalledWith([ADA, BEN], "Choir");
  expect(await screen.findByTestId("group-failed")).toHaveTextContent(
    `these people at the moment: ${inSentence("Ben Example")}.`,
    { exact: false },
  );
  await fireEvent.press(
    chosen.getByRole("button", { name: `Remove ${inSentence("Ben Example")}` }),
  );
  // Two people write to each other in a direct chat.
  expect(button(en["messages.group.start"])).toBeDisabled();
  await fireEvent.press(await add("Cleo Example"));
  startGroup.mockResolvedValueOnce({ ok: false, error: await tooOften(), accounts: [] });
  await fireEvent.press(button(en["messages.group.start"]));
  expect(await screen.findByText(/the same person more than twice in one day/)).toBeOnTheScreen();
  await fireEvent.press(button(en["messages.group.start"]));
  expect(startGroup).toHaveBeenLastCalledWith([ADA, CLEO], "Choir");
  expect(router.canGoBack()).toBe(false);
});

it("says who wrote each message, who came and went, and what a block hides", async () => {
  const device = (account: string) => ({ account, device: "d".repeat(64) });
  const said = { kind: "message", replyTo: null } as const;
  const lines: MessageLine[] = [
    { kind: "name", at: NOW, name: "Choir" },
    { ...said, id: "1", account: ADA, at: NOW, text: "Tomorrow at eight.", state: "received" },
    { ...said, id: "2", account: BEN, at: NOW, text: "I bring cake.", state: "received" },
    {
      kind: "devices",
      at: NOW,
      added: [device(CLEO), device(BEN)],
      removed: [],
      came: [CLEO],
      went: [],
    },
    { kind: "hidden", at: NOW, account: CLEO },
    { kind: "devices", at: NOW, added: [], removed: [device(CLEO)], came: [], went: [CLEO] },
  ];
  await open(`/group/${GROUP}`, [group(ADA, lines.length, "Choir")], lines);
  const [ada, ben, cleo] = ["Ada Example", "Ben Example", "Cleo Example"].map(inSentence);
  const [first, second] = await screen.findAllByTestId("message");
  expect(first).toHaveTextContent(`${ada}Tomorrow at eight.`, { exact: false });
  expect(second).toHaveTextContent(`${ben}I bring cake.`, { exact: false });
  expect(screen.getByTestId("name")).toHaveTextContent(`${ada} named this group`, { exact: false });
  const [came, went] = screen.getAllByTestId("devices");
  expect(came).toHaveTextContent(`${cleo} is in this group now`, { exact: false });
  expect(came).toHaveTextContent(`Another device of ${ben}`, { exact: false });
  expect(went).toHaveTextContent(`${cleo} is no longer in this group.`);
  expect(screen.getByTestId("hidden")).toHaveTextContent(`${cleo} wrote something here`, {
    exact: false,
  });
  expect(screen.getByTestId("group-members")).toHaveTextContent(`: ${ada}, ${ben}`, {
    exact: false,
  });
});

it("offers to report messages of others while the person is in the group", async () => {
  const said = { kind: "message", id: "1", at: NOW, text: "Yes.", replyTo: null } as const;
  const lines: MessageLine[] = [{ ...said, account: ADA, state: "received" }];
  const report = { name: en["report.messagesTitle"] };
  // The device lost the thread, and the hub still has the person in the group.
  await open(`/group/${GROUP}`, [{ ...group(ADA, 1), state: "behind" }], lines);
  await fireEvent.press(await screen.findByRole("button", { name: en["messages.more"] }));
  expect(screen.getByRole("link", report)).toBeOnTheScreen();
  await screen.unmount();
  await open(`/group/${GROUP}`, [{ ...group(ADA, 1), state: "left" }], lines);
  expect(await screen.findByTestId("over")).toBeOnTheScreen();
  expect(screen.queryByRole("link", report)).toBeNull();
});

it("names the people of a small group without a name once, in its title", async () => {
  await open(`/group/${GROUP}`, [group(ADA, 0)]);
  const names = ["Ada Example", "Ben Example"].map(inSentence).join(", ");
  expect(await screen.findByRole("heading", { name: `Group with ${names}` })).toBeOnTheScreen();
  expect(screen.queryByTestId("group-members")).toBeNull();
});

it("says why somebody does not come into a group or stays in it", async () => {
  const { invite, expel } = await open(`/group-members/${GROUP}`, [group(OWN, 0)]);
  const [ben, cleo] = ["Ben Example", "Cleo Example"].map(inSentence);
  await fireEvent.changeText(await screen.findByLabelText(en["search.label"]), "example");
  await fireEvent.press(button(en["search.go"]));
  await screen.findByRole("button", { name: `Add ${cleo}` });
  // Who is in there already is not offered.
  expect(screen.queryByRole("button", { name: `Add ${ben}` })).toBeNull();
  const reasons = [
    ["group_full", `There is no room left for ${cleo}.`],
    ["account_left", `${cleo} left this group.`],
    ["not_reachable", `${cleo} cannot come into this group at the moment.`],
    [await tooOften(), "the same person more than twice in one day."],
  ] as const;
  for (const [error, reason] of reasons) {
    invite.mockResolvedValueOnce({ ok: false, error, accounts: [] });
    await fireEvent.press(button(`Add ${cleo}`));
    const notice = await screen.findByTestId("group-failed");
    expect(notice).toHaveTextContent(reason, { exact: false });
  }
  expect(invite).toHaveBeenLastCalledWith(GROUP, [CLEO]);
  invite.mockResolvedValueOnce({ ok: true, id: GROUP, waiting: true });
  await fireEvent.press(button(`Add ${cleo}`));
  expect(await screen.findByText(en["messages.group.error.waiting"])).toBeOnTheScreen();

  expel.mockResolvedValueOnce({ ok: false, error: "no_device", accounts: [] });
  await fireEvent.press(button(`Remove ${ben}`));
  await fireEvent.press(confirmButton(en["messages.group.remove"]));
  expect(expel).toHaveBeenLastCalledWith(GROUP, BEN);
  expect(await screen.findByTestId("group-failed")).toHaveTextContent(
    `${ben} has no device at the moment`,
    { exact: false },
  );
});

it("offers whoever did not start the group only to leave it, and says that it is full", async () => {
  const one = group(ADA, 0);
  const full = { founder: ADA, name: "Choir", full: true };
  await open(`/group-members/${GROUP}`, [{ ...one, with: null, group: full }]);
  expect(await screen.findByTestId("group-full")).toBeOnTheScreen();
  expect(screen.getAllByTestId("member")[0]).toHaveTextContent(en["messages.group.founder"], {
    exact: false,
  });
  expect(button(en["messages.group.leave"])).toBeEnabled();
  expect(screen.queryByRole("button", { name: /^Remove/ })).toBeNull();
  expect(screen.queryByLabelText(en["search.label"])).toBeNull();
  expect(screen.queryByTestId("group-name")).toBeNull();
});

it("tells two people apart who go by the same name", async () => {
  const said = { kind: "message", replyTo: null, at: NOW, state: "received" } as const;
  const lines: MessageLine[] = [
    { ...said, id: "1", account: ADA, text: "Send it to me." },
    { ...said, id: "2", account: BEN, text: "No, to me." },
    // Cleo left, and this message stays.
    { ...said, id: "3", account: CLEO, text: "Hello." },
  ];
  await open(`/group/${GROUP}`, [group(ADA, lines.length)], lines, {
    ben: "quill",
    cleo: "ada  EXAMPLE",
  });
  const [ada, ben, cleo] = [
    ["Ada Example", "ada"],
    ["quill", "ben.example"],
    ["ada  EXAMPLE", "cleo.example"],
  ].map(([name = "", handle = ""]) => `${inSentence(name)} (@${inSentence(handle)})`);
  const messages = await screen.findAllByTestId("message");
  for (const [at, who] of [ada, ben, cleo].entries()) {
    expect(messages[at]).toHaveTextContent(`${who}`, { exact: false });
  }
  expect(screen.getByRole("heading", { name: `Group with ${ada}, ${ben}` })).toBeOnTheScreen();
});

it("shows the handle of whoever has no name, or one that looks like it holds a handle", () => {
  const named = (account: string, handle: string, name: string) =>
    [account, { kind: "profile", profile: profileOf(account, handle, name) }] as const;
  const people = new Map([named(ADA, "ada", " "), named(BEN, "ben.example", "Cleo （＠cleo）")]);
  const nameOf = namesIn(people, intl, [ADA, BEN]);
  const nameless = inSentence(en["feed.unnamed"]);
  expect(nameOf(ADA)).toBe(`${nameless} (@${inSentence("ada")})`);
  expect(nameOf(BEN)).toBe(`${inSentence("Cleo （＠cleo）")} (@${inSentence("ben.example")})`);
});

it("says before the last other person goes that this ends the group", async () => {
  await open(`/group-members/${GROUP}`, [group(OWN, 0)], [], { members: [BEN] });
  const ben = inSentence("Ben Example");
  await fireEvent.press(await screen.findByRole("button", { name: `Remove ${ben}` }));
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    en["messages.group.removeLastConfirm"].replaceAll("{name}", ben),
  );
});

it("opens the started group only in place of the page that started it", async () => {
  const { startGroup } = await open("/new-group", []);
  await fireEvent.changeText(screen.getByLabelText(en["search.label"]), "example");
  await fireEvent.press(button(en["search.go"]));
  for (const name of ["Ada Example", "Ben Example"]) {
    await fireEvent.press(await screen.findByRole("button", { name: `Add ${inSentence(name)}` }));
  }
  const answer = hold(startGroup);
  await fireEvent.press(button(en["messages.group.start"]));
  const elsewhere = `/group-members/${GROUP}` as const;
  await act(async () => router.push(elsewhere));
  await answer({ ok: true, id: GROUP, waiting: false });
  expect(screen).toHavePathname(elsewhere);
  await act(async () => router.back());
  expect(screen).toHavePathname(`/group/${GROUP}`);
  expect(router.canGoBack()).toBe(false);
});

it("goes back once for somebody who went back before the hub answered that they left", async () => {
  const { end } = await open("/new-group", [group(ADA, 0)]);
  await act(async () => router.push(`/group/${GROUP}`));
  await act(async () => router.push(`/group-members/${GROUP}`));
  await fireEvent.press(await screen.findByRole("button", { name: en["messages.group.leave"] }));
  const answer = hold(end);
  await fireEvent.press(confirmButton(en["messages.group.leave"]));
  await act(async () => router.back());
  await answer(undefined);
  expect(screen).toHavePathname(`/group/${GROUP}`);
});

const OLD = "6".repeat(64);
const NEW = "8".repeat(64);
const instead = (without: string | null): Conversation => ({
  ...group(ADA, 0, "Choir"),
  replaces: { id: OLD, without },
});
const oldOne = (state: "open" | "behind"): Conversation => ({
  ...group(ADA, 0, "Choir"),
  id: OLD,
  state,
});

it("goes on in a new group where this device lost its place, or says why not", async () => {
  const replace = jest.fn(
    async (): Promise<GroupResult> => ({ ok: true, id: NEW, waiting: false }),
  );
  const next = { ...instead(null), id: NEW, replaces: { id: GROUP, without: null } };
  // One that the hub refused stays with the client, and the old group on its page.
  const conversations: Conversation[] = [
    { ...group(ADA, 0, "Choir"), state: "behind" },
    { ...next, state: "refused" },
  ];
  await open(`/group/${GROUP}`, conversations, [], { replace });
  const go = { name: en["messages.group.goOn"] };
  const reasons = [
    ["not_reachable", "messages.group.error.nobody"],
    ["account_left", "messages.group.error.nobody"],
    ["already_replaced", "messages.goesOnElsewhere"],
  ] as const;
  for (const [error, reason] of reasons) {
    replace.mockResolvedValueOnce({ ok: false, error, accounts: [ADA] });
    await fireEvent.press(await screen.findByRole("button", go));
    expect(await screen.findByTestId("group-failed")).toHaveTextContent(en[reason]);
    // Two of them say to wait, so nothing beside them says that nobody has to.
    expect(screen.queryByText(en["messages.group.goOn.about"])).toBeNull();
  }
  // Somebody else was first, and theirs asks: nothing goes on yet.
  conversations[1] = { ...next, state: "asking" };
  await fireEvent.press(button(go.name));
  expect(replace).toHaveBeenLastCalledWith(GROUP);
  expect(screen).toHavePathname(`/group/${NEW}`);
  expect(screen.getByTestId("announcements")).toHaveTextContent("");
});

it("says that it goes on in the new group that it started", async () => {
  const conversations: Conversation[] = [{ ...group(ADA, 0, "Choir"), state: "behind" }];
  const replace = async (): Promise<GroupResult> => {
    conversations.push({ ...instead(null), id: NEW, replaces: { id: GROUP, without: null } });
    return { ok: true, id: NEW, waiting: false };
  };
  await open(`/group/${GROUP}`, conversations, [], { replace });
  await fireEvent.press(await screen.findByRole("button", { name: en["messages.group.goOn"] }));
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["messages.goesOn"]);
});

it("shows a group and the one that took its place as one, and who is not there", async () => {
  const conversations = [
    oldOne("behind"),
    { ...instead(CLEO), leftOut: NOW } satisfies Conversation,
  ];
  await open(`/group/${GROUP}`, conversations, [], {
    members: [ADA],
    before: (id) => (id === GROUP ? [OLD] : []),
    missing: (id) => (id === GROUP ? [BEN] : []),
  });
  const [ben, cleo] = ["Ben Example", "Cleo Example"].map(inSentence);
  const line = await screen.findByTestId("goesOn");
  expect(line).toHaveTextContent(`${cleo} was left out of the new one.`, { exact: false });
  expect(line).toHaveTextContent(en["messages.goesOn"], { exact: false });
  expect(screen.queryByTestId("over")).toBeNull();
  expect(screen.getByTestId("group-missing")).toHaveTextContent(`Not here yet: ${ben}.`, {
    exact: false,
  });
  expect(screen.getByTestId("group-left-out")).toBeOnTheScreen();
  expect(screen.getByTestId("message-text")).toBeOnTheScreen();
});

it("says all it knows of a group that asks, and takes no message before the answer", async () => {
  const goOn = jest.fn(async () => {});
  const more = {
    members: [BEN, CLEO],
    goOn,
    question: () => ({ by: BEN, works: true, missing: [ADA], unknown: [CLEO] }),
  };
  const asks: Conversation = { ...instead(ADA), state: "asking" };
  const nobody = { founder: null, name: "Choir", full: false };
  const { end } = await open(
    `/group/${GROUP}`,
    [oldOne("open"), { ...asks, with: null, group: nobody }],
    [],
    more,
  );
  const [ada, ben, cleo] = ["Ada Example", "Ben Example", "Cleo Example"].map(inSentence);
  const asking = within(await screen.findByTestId("asking"));
  for (const fact of [
    `${ben} brought you in.`,
    en["messages.asking.works"],
    `In the earlier one and not here: ${ada}.`,
    `Whoever started this one left out ${ada}. That alone says nothing about ${ada}.`,
    `Here and not in the earlier one, as far as this device knows: ${cleo}.`,
    en["messages.asking.noFounder"],
  ]) {
    expect(asking.getByText(fact)).toBeOnTheScreen();
  }
  expect(screen.queryByTestId("message-text")).toBeNull();

  await fireEvent.press(button(en["messages.asking.goOn"]));
  expect(goOn).toHaveBeenCalledWith(GROUP);
  await fireEvent.press(button(en["messages.asking.decline"]));
  await fireEvent.press(confirmButton(en["messages.leaveThis"]));
  expect(end).toHaveBeenLastCalledWith(GROUP, "group");
});

it("puts the question in the place of the field of a direct chat, and says so", async () => {
  const chat = { ...base, id: OLD, with: ADA, group: null, lines: 0, at: NOW } as const;
  const conversations: Conversation[] = [chat];
  const question = () => ({ by: ADA, works: true, missing: [], unknown: [] });
  const { look, end } = await open("/conversation", conversations, [], { question });
  expect(await screen.findByTestId("message-text")).toBeOnTheScreen();
  const replaces = { id: OLD, without: null };
  conversations.push({ ...chat, id: NEW, state: "asking", replaces });
  await look();
  const asking = within(await screen.findByTestId("asking"));
  expect(asking.getByText(en["messages.asking.worksDirect"])).toBeOnTheScreen();
  expect(screen.queryByTestId("message-text")).toBeNull();
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["messages.asking.about"]);

  // The old one takes nothing any more, so there is nothing to choose between.
  await fireEvent.press(button(en["messages.end"]));
  expect(screen.queryByRole("button", { name: en["messages.leaveThis"] })).toBeNull();
  await fireEvent.press(confirmButton(en["messages.end"]));
  expect(end).toHaveBeenLastCalledWith(NEW, "whole");
});

/** Presses "Leave the group" of one with another, and gives the way to press an answer. */
async function leaves(conversations: Conversation[], more: Parameters<typeof open>[3]) {
  const { end } = await open(`/group-members/${GROUP}`, conversations, [], more);
  await fireEvent.press(await screen.findByRole("button", { name: en["messages.group.leave"] }));
  const say = (id: "messages.leaveBoth" | "messages.leaveWhich" | "messages.leaveTogether") =>
    intl.formatMessage({ id }, { others: 1, own: true });
  return { end, say };
}

it("asks whoever leaves one of two groups that belong together which they mean", async () => {
  const own = { ...instead(null), with: null, group: { founder: OWN, name: "Choir", full: false } };
  const together = () => [OLD, GROUP];
  const { end, say } = await leaves([oldOne("open"), own], { together });
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(say("messages.leaveWhich"));
  expect(say("messages.leaveWhich")).toContain("Only you can bring people in");
  await fireEvent.press(confirmButton(say("messages.leaveBoth")));
  expect(end).toHaveBeenLastCalledWith(GROUP, "whole");
});

it.each([
  ["asks to take its place", GROUP, "asking"],
  ["took the place of the same one", OLD, "open"],
] as const)("says that a leave takes along another group that %s", async (_, of, state) => {
  const other = { ...instead(null), id: NEW, state, replaces: { id: of, without: BEN } };
  const own = { ...instead(null), with: null, group: { founder: OWN, name: "Choir", full: false } };
  const { end, say } = await leaves([{ ...oldOne("open"), state: "ended" }, own, other], {
    together: () => [OLD, GROUP, NEW],
    before: (id) => (id === NEW && of === GROUP ? [] : [OLD]),
  });
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(say("messages.leaveTogether"));
  expect(screen.queryByRole("button", { name: en["messages.leaveThis"] })).toBeNull();
  await fireEvent.press(confirmButton(say("messages.leaveBoth")));
  expect(end).toHaveBeenLastCalledWith(GROUP, "whole");
});
