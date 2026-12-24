// The messages about an accepted request: who belongs to them, what an admin
// changes about that, and the way to the group. The client's tests run one
// over a real hub.

import type { Conversation, GroupResult } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import type { CollaborationThread } from "../collaborations/api";
import { ThreadScreen } from "../collaborations/ThreadScreen";
import { GroupScreen } from "../messages/GroupScreen";
import type { AccountApi } from "../session/controller";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, profileOf } from "../testing/memoryApi";
import { noMessages } from "../testing/noMessages";
import { renderScreens } from "../testing/screens";

jest.mock("../session/config", () => ({
  ...jest.requireActual("../session/config"),
  buildWebUrl: () => "https://app.example",
}));

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const NOA = "c".repeat(32);
const HARBOUR = "d".repeat(32);
const REQUEST = "1".repeat(32);
const GROUP = "7".repeat(64);
const PEOPLE = [
  { account: MIRA, side: "first" },
  { account: OWN, side: "second" },
] as const;

const carried: Conversation = {
  id: GROUP,
  with: null,
  group: { founder: null, name: null, thread: REQUEST, full: false },
  state: "open",
  lines: 0,
  at: null,
  unread: false,
};

/** Mira asked the Harbour Museum, for which the own account acts and Noa works. */
async function open(
  thread: Partial<CollaborationThread>,
  {
    organisation = null as string | null,
    answer = null as GroupResult | null,
    there = false,
    others = [MIRA],
    hidden = [] as readonly string[],
  } = {},
) {
  const memory = memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, profileOf(MIRA, "mira", "Mira")],
      [NOA, profileOf(NOA, "noa", "Noa")],
    ]),
    organisations: new Map([
      [
        HARBOUR,
        {
          name: "Harbour Museum",
          description: "",
          members: [
            { account: OWN, role: "admin", hidden: hidden.includes(OWN) },
            { account: NOA, role: "editor", hidden: hidden.includes(NOA) },
          ],
          invitations: [],
        },
      ],
    ]),
    collaborations: {
      received: [],
      sent: [],
      threads: {
        [REQUEST]: {
          open: true,
          group: null,
          side: "second",
          people: [...PEOPLE],
          waiting: [],
          ...thread,
          hidden,
        },
      },
    },
  });
  const conversations: Conversation[] = there ? [carried] : [];
  const openThread = jest.fn(async (): Promise<GroupResult> => {
    if (answer !== null) return answer;
    if (!there) conversations.push(carried);
    return { ok: true, id: GROUP, waiting: false };
  });
  const messages = { ...noMessages, conversations, members: () => others, openThread };
  const api: AccountApi = { ...memory.api, openMessages: async () => messages };
  await renderScreens(
    api,
    {
      index: () => <ThreadScreen api={api} request={REQUEST} organisation={organisation} />,
      "group/[group]": () => <GroupScreen api={api} id={GROUP} />,
    },
    "/",
  );
  await screen.findByText(en["collaborations.thread.intro"]);
  return { memory, openThread };
}

const start = en["collaborations.thread.start"];
const press = async (name: string) => {
  const button = await screen.findByRole("button", { name });
  await waitFor(() => expect(button).toBeEnabled());
  await fireEvent.press(button);
};

const confirm = async (name: string) =>
  fireEvent.press(within(screen.getByTestId("confirm")).getByRole("button", { name }));

it("starts the messages, and leads to them", async () => {
  const { openThread } = await open({});
  expect(screen.getAllByTestId("thread-person")).toHaveLength(2);
  await press(start);
  expect(await screen.findByText(/^Working together with .*Mira/)).toBeOnTheScreen();
  expect(screen).toHavePathname(`/group/${GROUP}`);
  expect(openThread).toHaveBeenCalledWith(REQUEST);
});

it("keeps the messages open for somebody whom all others left", async () => {
  await open({ group: GROUP }, { there: true, others: [] });
  await fireEvent.press(
    await screen.findByRole("link", { name: en["collaborations.thread.open"] }),
  );
  expect(await screen.findByText(en["messages.group.alone"])).toBeOnTheScreen();
  expect(screen.getByRole("heading", { name: en["messages.group.threadAlone"] })).toBeOnTheScreen();
});

it("says that somebody else started them, or that nobody can write", async () => {
  const waits = { ok: false, error: "thread_exists", accounts: [] } as const;
  await open({}, { answer: waits });
  await press(start);
  expect(await screen.findByText(en["collaborations.thread.waits"])).toBeOnTheScreen();
  await screen.unmount();
  await open({ open: false });
  expect(await screen.findByText(en["collaborations.thread.closed"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: start })).toBeNull();
});

it("lets an admin add a member of the organisation, and take them out again", async () => {
  const { memory, openThread } = await open(
    { group: GROUP },
    { organisation: HARBOUR, there: true },
  );
  await press(`Add ${inSentence("Noa")}`);
  await waitFor(() => expect(screen.getAllByTestId("thread-person")).toHaveLength(3));
  // The device brings them in at once.
  expect(openThread).toHaveBeenCalledTimes(1);
  await press(`Remove ${inSentence("Noa")}`);
  await confirm(en["messages.group.remove"]);
  await waitFor(() => expect(screen.getAllByTestId("thread-person")).toHaveLength(2));
  const path = `/collaborations/requests/${REQUEST}/thread/people/${NOA} for ${HARBOUR}`;
  expect(memory.requests.filter((one) => one.includes("/people/"))).toEqual([
    `PUT ${path}`,
    `DELETE ${path}`,
  ]);
});

it("asks an admin who hides the membership before the other side sees it, and lets them out again", async () => {
  const alone = { people: [PEOPLE[0]], waiting: [OWN], open: false };
  const { memory } = await open(alone, { organisation: HARBOUR, hidden: [OWN] });
  expect(screen.getByTestId("take-part")).toHaveTextContent(/everybody in them sees who you are/);
  expect(await screen.findByTestId("messages-state")).toHaveTextContent(/^Nobody from .*Harbour/);
  expect(screen.queryByRole("button", { name: start })).toBeNull();
  await press(en["collaborations.thread.takePart"]);
  await waitFor(() => expect(screen.getAllByTestId("thread-person")).toHaveLength(2));
  expect(await screen.findByRole("button", { name: start })).toBeOnTheScreen();
  const stop = en["collaborations.thread.stop"];
  await press(stop);
  await confirm(stop);
  expect(await screen.findByTestId("take-part")).toBeOnTheScreen();
  const path = `/collaborations/requests/${REQUEST}/thread/people/${OWN} for ${HARBOUR}`;
  expect(memory.requests.filter((one) => one.includes("/people/"))).toEqual([
    `PUT ${path}`,
    `DELETE ${path}`,
  ]);
});

it("tells an admin that a member who hides has to take part themselves", async () => {
  await open({}, { organisation: HARBOUR, hidden: [NOA] });
  expect(screen.queryByRole("button", { name: /address of this page/ })).toBeNull();
  await press(`Add ${inSentence("Noa")}`);
  expect(await screen.findByText(en["collaborations.thread.hides"])).toBeOnTheScreen();
  expect(screen.getAllByTestId("thread-person")).toHaveLength(2);
  expect(screen.getByRole("button", { name: /address of this page/ })).toBeOnTheScreen();
  await press(`Remove ${inSentence("Noa")}`);
  expect(await screen.findByRole("button", { name: `Add ${inSentence("Noa")}` })).toBeEnabled();
});
