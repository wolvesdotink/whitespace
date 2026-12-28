// The question whether a device keeps a backup of its messages, the page that
// turns it on and off, what a sign-out does with it and what a sign-in brings
// back, on a made-up backup.
// What a backup holds is tested in packages/crypto.

import type { BackupHalt, KeyFrom, Restored } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { AppState } from "react-native";
import AccountScreen from "../app/account";
import SignInScreen from "../app/sign-in-with-phrase";
import type { BothWords, Resealed } from "../devices/replacement";
import { BackupScreen } from "../messages/BackupScreen";
import { ConversationScreen } from "../messages/ConversationScreen";
import { ConversationsScreen } from "../messages/ConversationsScreen";
import { MESSAGES_PATH } from "../messages/routes";
import { signInWithPasskey } from "../onboarding/signInWithPasskey";
import type { AccountApi, SessionState } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { memoryApi, profileOf } from "../testing/memoryApi";
import { noMessages } from "../testing/noMessages";
import { confirmSignOut } from "../testing/phrase";
import { renderScreens } from "../testing/screens";

jest.mock("../messages/offered", () => ({ MESSAGES_OFFERED: true }));

const mockSession: { state: SessionState; signOut: (prepare: Prepare) => Promise<void> } = {
  state: { status: "loading" },
  signOut: async () => {},
};
jest.mock("../session/SessionProvider", () => ({
  needsOnboarding: () => false,
  useAccountApi: () => null,
  useSession: () => {
    const { useReducer } = jest.requireActual<typeof import("react")>("react");
    const [, draw] = useReducer((n: number) => n + 1, 0);
    const { state } = mockSession;
    const signOut = (prepare: Prepare) => mockSession.signOut(prepare).then(draw);
    const signIn = async () => null;
    return { state, actions: { signIn, signOut, getState: () => mockSession.state } };
  },
}));

type Prepare = () => Promise<Problem | null>;
type Messages = Awaited<ReturnType<AccountApi["openMessages"]>>;

const en = MESSAGES.en;
const ADA = "b".repeat(32);
const WORDS = "the right words";
const AT = 1_800_000_000;
const offline: BackupHalt = { kind: "retry", reason: "network", after: null };
const tooNew = "device_too_new";

/**
 * A device with one conversation. `keyless`: a backup takes the recovery
 * phrase. `others` are the devices with a backup at the hub beside this one.
 */
function device(
  state: Partial<Messages["backup"]["state"]> = {},
  { keyless = false, others = [] as string[], isNew = false } = {},
) {
  const world = { keyless, others, isNew, halt: null as BackupHalt | null, calls: [] as string[] };
  let now = { on: false, answered: false, gone: false, writtenAt: null as number | null, ...state };
  const on = { on: true, answered: true, gone: false };
  const off = { ...on, on: false, writtenAt: null };
  const backup: Messages["backup"] = {
    ...noMessages.backup,
    start: async (rootKey) => {
      if (world.keyless && rootKey === null) return "needs_phrase";
      now = { ...now, ...on };
      return null;
    },
    decline: async () => {
      now = off;
    },
    run: async (options) => {
      if (!now.on) return null;
      world.calls.push(options?.now === true ? "back up now" : "back up if due");
      if (world.halt === null) now = { ...now, writtenAt: AT };
      return world.halt;
    },
    list: async () => ({
      ok: true,
      backups: [...(now.on ? ["own"] : []), ...world.others].map((device_key_id) => ({
        ...{ device_key_id, own: device_key_id === "own", size: 1 },
        ...{ written_at: AT, recipient: "", behind: false },
      })),
    }),
    delete: async (id = "own") => {
      if (id === "own") now = off;
      else if (world.isNew) return refusal(tooNew);
      world.others = world.others.filter((other) => other !== id);
      return null;
    },
  };
  // A getter beside a spread would be read once.
  Object.defineProperty(backup, "state", { get: () => now });
  const messages: Messages = {
    ...noMessages,
    backup,
    conversations: [
      { id: "1", with: ADA, group: null, state: "open", lines: 0, at: 1, unread: false },
    ],
    sync: async () => {
      world.calls.push("sync");
      return null;
    },
  };
  const memory = memoryApi({ profiles: new Map([[ADA, profileOf(ADA, "ada", "Ada")]]) });
  const openMessages = jest.fn(async () => messages);
  const api: AccountApi = {
    ...memory.api,
    openMessages,
    holdsMessages: async () => true,
    withRootKey: async (phrase, use) => {
      if (phrase === null) return { ok: true, value: await use(null) };
      if (phrase !== WORDS)
        return { ok: false, problem: { kind: "sign_in", why: "other_root_key" } };
      return { ok: true, value: await use({} as Parameters<typeof use>[0]) };
    },
  };
  return { api, world, openMessages, state: () => now };
}

function refusal(code: string) {
  return { kind: "problem", status: 403, is: (other: string) => other === code } as never;
}

const button = (name: string) => screen.findByRole("button", { name });
const press = async (name: string) => fireEvent.press(await button(name));
const confirm = async (name: string) =>
  fireEvent.press(within(await screen.findByTestId("confirm")).getByRole("button", { name }));
const conversation = (api: AccountApi) =>
  renderScreens(api, { index: () => <ConversationScreen api={api} account={ADA} /> });
const settings = (api: AccountApi) =>
  renderScreens(api, { index: () => <BackupScreen api={api} /> });

it("asks beside the first conversation, and backs up only after a yes with the right words", async () => {
  const { api, world, state } = device({}, { keyless: true });
  await conversation(api);
  expect(await screen.findByText(en["messages.backup.risk"])).toBeOnTheScreen();
  expect(state().on).toBe(false);
  await press(en["messages.backup.yes"]);
  const type = async (words: string) => {
    await fireEvent.changeText(await screen.findByTestId("phrase"), words);
    await press(en["messages.backup.yes"]);
  };
  await type("other words");
  expect(await screen.findByText(en["signIn.error.other_root_key"])).toBeOnTheScreen();
  expect(state().on).toBe(false);
  await type(WORDS);
  expect(await screen.findByText(en["messages.backup.saidOn"])).toBeOnTheScreen();
  expect(screen.queryByTestId("phrase")).toBeNull();
  expect(world.calls).toEqual(["sync", "back up now"]);
});

it("takes a no, and asks no second time", async () => {
  const { api, state } = device();
  await conversation(api);
  await press(en["messages.backup.no"]);
  expect(await screen.findByText(en["messages.backup.off"])).toBeOnTheScreen();
  expect(screen.queryByTestId("backup-question")).toBeNull();
  expect(state()).toMatchObject({ on: false, answered: true });
});

it.each<[string, Parameters<typeof device>[0], BackupHalt | null]>([
  ["messages.backup.gone", { answered: true, gone: true }, null],
  ["messages.backup.stopped", { answered: true, on: true, writtenAt: AT }, "needs_phrase"],
])("says so and asks again: %s", async (id, state, halt) => {
  const { api, world } = device(state);
  world.halt = halt;
  await conversation(api);
  expect(await screen.findByText(en[id as "messages.backup.gone"])).toBeOnTheScreen();
});

it("shows the last backup and why the next is missing, and backs up after a look for messages", async () => {
  const { api, world } = device({ on: true, answered: true, writtenAt: AT });
  world.halt = offline;
  await settings(api);
  expect(await screen.findByText(/The last one is from Jan 15, 2027/)).toBeOnTheScreen();
  expect(await screen.findByText(en["messages.backup.failed"])).toBeOnTheScreen();
  expect(world.calls).toEqual(["sync", "back up if due"]);
});

it("turns off the backups of all devices, or says on a new device that the others stay", async () => {
  const { api, world, state } = device({ on: true, answered: true }, { others: ["a", "b"] });
  world.isNew = true;
  await settings(api);
  await press(en["messages.backup.turnOff"]);
  expect(await screen.findByText(en["messages.backup.turnOffConfirm"])).toBeOnTheScreen();
  await confirm(en["messages.backup.turnOff"]);
  expect(await screen.findByText(en["messages.backup.tooNew"])).toBeOnTheScreen();
  expect(state().on).toBe(false);
  expect(world.others).toEqual(["a", "b"]);
});

it("deletes the backups of other devices once this one is no longer new", async () => {
  const { api, world } = device({ answered: true }, { others: ["a", "b"] });
  await settings(api);
  await press(en["messages.backup.deleteOthers"]);
  await confirm(en["messages.backup.deleteOthers"]);
  await waitFor(() => expect(world.others).toEqual([]));
  expect(screen.queryByTestId("backup-others")).toBeNull();
});

const signedIn = (api: AccountApi, problem: Problem | null = null): SessionState => ({
  status: "signed_in",
  ...{ record: "1", account: api.account, api, problem },
  ...{ step: "done", phraseDue: false, storageKept: null, busy: null },
});

/** The account page, whose sign-out ends the session once nothing stops it. */
async function account(api: AccountApi) {
  mockSession.state = signedIn(api);
  mockSession.signOut = async (prepare) => {
    const problem = await prepare();
    mockSession.state = problem === null ? { status: "loading" } : signedIn(api, problem);
  };
  await renderScreens(api, { index: AccountScreen });
  await press(en["account.signOut"]);
  await act(() => confirmSignOut(en));
}

it("backs up what came last before a sign-out, and says what is lost if that fails", async () => {
  const { api, world } = device({ on: true, answered: true, writtenAt: AT });
  world.halt = offline;
  await account(api);
  expect(world.calls).toEqual(["sync", "back up now"]);
  expect(
    await screen.findByText(/^Your latest messages could not be backed up\./),
  ).toBeOnTheScreen();
  expect(mockSession.state.status).toBe("signed_in");
  await press(en["account.signOutAnyway"]);
  await waitFor(() => expect(mockSession.state.status).toBe("loading"));
  expect(world.calls).toHaveLength(2);
});

it("signs out a device without messages and loads no messenger for it", async () => {
  const { api, openMessages } = device();
  await account({ ...api, holdsMessages: async () => false });
  expect(mockSession.state.status).toBe("loading");
  expect(openMessages).not.toHaveBeenCalled();
});

type Came = Awaited<ReturnType<AccountApi["restoreMessages"]>>;
const came = (...results: Restored["result"][]): Came => ({
  ok: true,
  value: results.map((result, n) => ({ device: `${n}`, writtenAt: AT - n, result })) as Restored[],
});
const unreachable: Came = { ok: false, problem: { kind: "unreachable" } };

/**
 * Signs in with the words on a device whose hub has a backup, and shows the
 * list of messages. `answers` are what the tries come to, one after the other.
 */
async function signIn(...answers: (Came | Promise<Came>)[]) {
  const { api, openMessages } = device({ answered: true }, { others: ["a"] });
  const typed: KeyFrom[] = [];
  const back: AccountApi = {
    ...api,
    newestBackup: async () => ({ ok: true, value: AT }),
    restoreMessages: async (_messages, phrase) => {
      typed.push(phrase);
      return answers.shift() ?? came("whole");
    },
  };
  mockSession.state = signedIn(back);
  await renderScreens(back, {
    index: SignInScreen,
    "your-messages": () => <ConversationsScreen api={back} />,
    "message-backup": () => <BackupScreen api={back} />,
  });
  await fireEvent.changeText(await screen.findByTestId("phrase"), WORDS);
  await press(en["signIn.submit"]);
  await act(() => router.push(MESSAGES_PATH));
  return { api: back, typed, openMessages };
}

const type = async () => fireEvent.changeText(await screen.findByTestId("phrase"), WORDS);
const leaveApp = () =>
  act(async () => {
    const { calls } = jest.mocked(AppState.addEventListener).mock;
    for (const state of ["background", "active"] as const) {
      for (const [, changed] of calls) changed(state);
    }
  });

it("brings the messages back after a sign-in with the words, and says up to when", async () => {
  let end = (_: Came) => {};
  const slow = new Promise<Came>((resolve) => {
    end = resolve;
  });
  await signIn(slow);
  expect(
    await screen.findByText(/^Your messages up to Jan 15, 2027.* are coming back/),
  ).toBeOnTheScreen();
  await act(async () => end(came("other_phrase", "whole")));
  expect(await screen.findByText(/^Messages up to Jan 15, 2027.* are back/)).toBeOnTheScreen();
  expect(screen.getByText(en["messages.restore.earlier"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
  await press(en["devices.dismiss"]);
  expect(screen.queryByTestId("restore")).toBeNull();
});

it("says after a sign-in with a passkey that the messages of the other devices are not here", async () => {
  const { api, openMessages } = device();
  mockSession.state = signedIn(api);
  const actions = { signInWithPasskey: async () => {}, getState: () => mockSession.state };
  await signInWithPasskey(actions);
  expect(openMessages).not.toHaveBeenCalled();
  await renderScreens(api, { index: () => <ConversationsScreen api={api} /> });
  expect(await screen.findByText(en["messages.restore.leftBehind"])).toBeOnTheScreen();
  await press(en["devices.dismiss"]);
  expect(screen.queryByTestId("restore")).toBeNull();
});

it("asks about a backup below the conversations while the notice of a restore stands", async () => {
  const { api } = await signIn();
  const messages = await api.openMessages();
  Object.defineProperty(messages.backup, "state", {
    value: { ...messages.backup.state, answered: false },
  });
  await screen.findByText(/^Messages up to .* are back/);
  await act(() => storesFor(api).conversations.look());
  const order = () =>
    screen.getAllByTestId(/^(chat|backup-question)$/).map((one) => one.props["testID"]);
  await waitFor(() => expect(order()).toEqual(["chat", "backup-question"]));
  await press(en["devices.dismiss"]);
  expect(order()).toEqual(["backup-question", "chat"]);
});

it("tries once more with the same words, and after that asks for them and says why", async () => {
  const { typed } = await signIn(unreachable, came("partly"));
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  await press(en["common.tryAgain"]);
  expect(await screen.findByText(/^Messages up to .* are back/)).toBeOnTheScreen();
  expect(screen.getByText(en["messages.restore.missing"])).toBeOnTheScreen();
  expect(typed).toEqual([WORDS, WORDS]);
  await press(en["common.tryAgain"]);
  expect(await screen.findByText(en["messages.restore.wordsAgain"])).toBeOnTheScreen();
  expect(typed).toHaveLength(2);
  await type();
  await press(en["common.tryAgain"]);
  await waitFor(() => expect(screen.queryByText(en["messages.restore.missing"])).toBeNull());
  expect(typed).toHaveLength(3);
});

it("lets go of the words once the person leaves the app", async () => {
  const { typed } = await signIn(unreachable);
  await screen.findByText(en["problem.unreachable"]);
  await leaveApp();
  await press(en["common.tryAgain"]);
  expect(await screen.findByText(en["messages.restore.wordsAgain"])).toBeOnTheScreen();
  expect(typed).toEqual([WORDS]);
});

it("loads no messenger after a sign-in to an account without a backup", async () => {
  const { api, openMessages } = device();
  mockSession.state = signedIn(api);
  await renderScreens(api, { index: SignInScreen });
  await type();
  await press(en["signIn.submit"]);
  await act(async () => {});
  expect(openMessages).not.toHaveBeenCalled();
});

it("changes a backup of the words from before on its page, which asks for both", async () => {
  const { api } = device({ answered: true }, { others: ["a"] });
  const messages = await api.openMessages();
  const { list } = messages.backup;
  let behind = true;
  messages.backup.list = async () => {
    const listed = await list();
    if (!listed.ok) return listed;
    return { ok: true, backups: listed.backups.map((one) => ({ ...one, behind })) };
  };
  const asked: BothWords[] = [];
  const reseal = async (words: BothWords): Promise<Resealed> => {
    asked.push(words);
    if (words.old !== "old") {
      return { which: "old", problem: { kind: "sign_in", why: "other_root_key" } };
    }
    behind = false;
    return { behind };
  };
  await settings({ ...api, replacement: { ...api.replacement, reseal } });
  const field = (id: "messages.restore.oldWords" | "messages.restore.newWords", words: string) =>
    fireEvent.changeText(screen.getByLabelText(en[id]), words);
  await screen.findByTestId("earlier-words");
  await field("messages.restore.oldWords", "typo");
  await field("messages.restore.newWords", "new");
  await press(en["replace.reseal"]);
  expect(await screen.findByText(en["signIn.error.other_root_key"])).toBeOnTheScreen();
  await field("messages.restore.oldWords", "old");
  await press(en["replace.reseal"]);
  await waitFor(() => expect(screen.queryByTestId("earlier-words")).toBeNull());
  expect(asked.at(-1)).toEqual({ old: "old", fresh: "new" });
});
