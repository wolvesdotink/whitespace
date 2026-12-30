// The question whether a device keeps a backup of its messages, the page that
// turns it on and off, what a sign-out does with it and what a sign-in brings
// back, on a made-up backup.
// What a backup holds is tested in packages/crypto.

import { ApiNetworkError } from "@whitespace/api-client";
import type { BackupHalt, KeyFrom, OpenedKeyFile, Restored } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { AppState } from "react-native";
import AccountScreen from "../app/account";
import SignInScreen from "../app/sign-in-with-phrase";
import type { Device } from "../devices/devices";
import type { Resealed } from "../devices/replacement";
import { BackupScreen } from "../messages/BackupScreen";
import { ConversationScreen } from "../messages/ConversationScreen";
import { ConversationsScreen } from "../messages/ConversationsScreen";
import { MESSAGES_PATH } from "../messages/routes";
import { signInWithKeyFile, signInWithPasskey } from "../onboarding/signInWithPasskey";
import type { Passkey } from "../passkeys/passkeys";
import type { AccountApi, SessionState } from "../session/controller";
import type { Problem } from "../session/problems";
import type { ScreenLock } from "../session/screenLock";
import { storesFor } from "../state/accountStores";
import { memoryApi, profileOf, refused } from "../testing/memoryApi";
import { noMessages, noRootKey } from "../testing/noMessages";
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

const conversationOf = (chat: "ada" | "group"): Messages["conversations"][number] => ({
  ...{ id: "1", state: "open", lines: 0, unread: false },
  ...(chat === "ada"
    ? { with: ADA, group: null, at: 1 }
    : { with: null, group: { founder: ADA, name: "Choir", thread: "1", full: false }, at: null }),
});

/**
 * A device with one conversation. `keyless`: a backup takes the recovery
 * phrase, or a passkey where `passkeys` has one. `others` are the devices with a backup at the hub beside this one.
 */
function device(
  state: Partial<Messages["backup"]["state"]> = {},
  {
    keyless = false,
    others = [] as string[],
    isNew = false,
    passkeys = null as readonly Passkey[] | null,
    holdsRootKey = false,
    /** Who the conversation is with, or `group` for a group without a message. */
    chat = "ada" as "ada" | "group" | "none",
  } = {},
) {
  const world = { keyless, others, isNew, halt: null as BackupHalt | null, calls: [] as string[] };
  let now = { on: false, answered: false, gone: false, writtenAt: null as number | null, ...state };
  const on = { on: true, answered: true, gone: false };
  const off = { ...on, on: false, writtenAt: null };
  const backup: Messages["backup"] = {
    ...noMessages.backup,
    start: async (rootKey) => {
      if (world.keyless && rootKey === null) return "needs_key";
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
    conversations: chat === "none" ? [] : [conversationOf(chat)],
    sync: async () => {
      world.calls.push("sync");
      return null;
    },
  };
  const memory = memoryApi({
    profiles: new Map([[ADA, profileOf(ADA, "ada", "Ada")]]),
    passkeys,
    holdsRootKey,
  });
  const openMessages = jest.fn(async () => messages);
  const api: AccountApi = {
    ...memory.api,
    openMessages,
    holdsMessages: async () => true,
    withRootKey: async (from, use) => {
      if (from === null && !memory.world.holdsRootKey) return noRootKey(from, use);
      if (typeof from === "string" && from !== WORDS)
        return { ok: false, problem: { kind: "sign_in", why: "other_root_key" } };
      return { ok: true, value: await use({} as Parameters<typeof use>[0]) };
    },
  };
  return { api, world, memory, openMessages, state: () => now };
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
  // The conversation itself has only the question, and a press opens all of it.
  expect(await screen.findByText(en["messages.backup.question"])).toBeOnTheScreen();
  expect(screen.queryByText(en["messages.backup.risk"])).toBeNull();
  await press(en["messages.backup.decide"]);
  expect(screen.getByText(en["messages.backup.risk"])).toBeOnTheScreen();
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

const passkey: Passkey = {
  ...{ id: "p", credentialId: new Uint8Array([7]), name: "phone", madeAt: AT, opened: true },
  ...{ takenAt: AT, takenBy: null },
};

it("turns the backup on with a passkey at the first press, unless the sheet was closed", async () => {
  const { api, memory, state } = device({}, { keyless: true, passkeys: [passkey] });
  await conversation(api);
  await press(en["messages.backup.decide"]);
  memory.queue("usePasskey", refused({ kind: "passkey", why: "dismissed" }));
  await press(en["messages.backup.yes"]);
  expect(await screen.findByText(en["passkey.error.dismissed"])).toBeOnTheScreen();
  expect(state().on).toBe(false);
  await press(en["messages.backup.yes"]);
  expect(await screen.findByText(en["messages.backup.saidOn"])).toBeOnTheScreen();
  expect(state().on).toBe(true);
});

it.each([
  ["a phone with passkeys", []],
  ["a phone that can use none", null],
])(
  "says that the phone cannot ask who holds it, only if it holds the key: %s",
  async (_, passkeys) => {
    const screenLock = { isMissing: () => true } as ScreenLock;
    for (const holds of ["yes", "no", "not read yet"]) {
      const { api, memory } = device({}, { passkeys, holdsRootKey: holds === "yes" });
      if (holds === "not read yet") memory.queue("readPasskeys", new Promise<never>(() => {}));
      const { unmount } = await settings({ ...api, screenLock });
      await button(en["messages.backup.yes"]);
      await act(async () => {});
      expect([holds, screen.queryByTestId("no-lock") !== null]).toEqual([holds, holds === "yes"]);
      await unmount();
    }
  },
);

it("takes a no, and asks no second time", async () => {
  const { api, state } = device();
  await conversation(api);
  await press(en["messages.backup.decide"]);
  await press(en["messages.backup.no"]);
  expect(await screen.findByText(en["messages.backup.off"])).toBeOnTheScreen();
  expect(screen.queryByTestId("backup-question")).toBeNull();
  expect(state()).toMatchObject({ on: false, answered: true });
});

it.each<[string, Parameters<typeof device>[0], BackupHalt | null]>([
  ["messages.backup.gone", { answered: true, gone: true }, null],
  ["messages.backup.stopped", { answered: true, on: true, writtenAt: AT }, "needs_key"],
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
 * A device whose hub has a backup of another one. `answers` are what the
 * tries come to, one after the other, and `opened` is with what.
 */
function other(answers: (Came | Promise<Came>)[], passkeys: readonly Passkey[] | null = null) {
  const { api, openMessages } = device({ answered: true }, { others: ["a"], passkeys });
  const opened: KeyFrom[] = [];
  const back: AccountApi = {
    ...api,
    newestBackup: async () => ({ ok: true, value: AT }),
    withRootKey: (from, use) => {
      if (from !== null) opened.push(from);
      return api.withRootKey(from, use);
    },
    restoreMessages: async () => answers.shift() ?? came("whole"),
  };
  mockSession.state = signedIn(back);
  return { back, opened, openMessages };
}

/** Signs in with the words there, and shows the list of messages. */
async function signIn(...answers: (Came | Promise<Came>)[]) {
  const { back, opened: typed, openMessages } = other(answers);
  await typeIn(back);
  return { api: back, typed, openMessages };
}

async function typeIn(back: AccountApi) {
  await renderScreens(back, {
    index: SignInScreen,
    "your-messages": () => <ConversationsScreen api={back} />,
    "message-backup": () => <BackupScreen api={back} />,
  });
  await fireEvent.changeText(await screen.findByTestId("phrase"), WORDS);
  await press(en["signIn.submit"]);
  await act(() => router.push(MESSAGES_PATH));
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
  await act(async () => end(came("other_key", "whole")));
  expect(await screen.findByText(/^Messages up to Jan 15, 2027.* are back/)).toBeOnTheScreen();
  expect(screen.getByText(en["messages.restore.earlier"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
  await press(en["devices.dismiss"]);
  expect(screen.queryByTestId("restore")).toBeNull();
});

const chosenFile = (): OpenedKeyFile => ({
  ...{ opener: "f", name: "file", account: null },
  secret: new Uint8Array(32),
});

/** The same for an account with a key file, whose first try leaves something out. */
function otherWithFile() {
  const file: Passkey = { ...passkey, id: "f", credentialId: null, name: "file" };
  const { back, opened } = other([came("partly"), came("whole")], [passkey, file]);
  const choose = async () => ({ ok: true, value: chosenFile() }) as const;
  const api: AccountApi = {
    ...back,
    passkeys: { ...back.passkeys, keyFile: { save: jest.fn(), open: choose } },
  };
  mockSession.state = signedIn(api);
  return { api, opened, choose };
}

it("takes the key file that the person chose instead of the words the app still has", async () => {
  const { api, opened } = otherWithFile();
  await typeIn(api);
  expect(await screen.findByText(en["messages.restore.missing"])).toBeOnTheScreen();
  await press(en["keyFile.instead"]);
  await press(en["keyFile.choose"]);
  await waitFor(() => expect(screen.queryByText(en["messages.restore.missing"])).toBeNull());
  expect(opened).toMatchObject([WORDS, { opener: "f" }]);
});

it("brings the messages back with the key file of a sign-in, and what is missing with another choice", async () => {
  const { api, opened, choose } = otherWithFile();
  const actions: Parameters<typeof signInWithKeyFile>[0] = {
    signInWithKeyFile: async (open, goOn) => {
      const chosen = await open();
      if (chosen.ok) await goOn?.(chosen.value);
    },
    getState: () => mockSession.state,
  };
  await signInWithKeyFile(actions, choose);
  await renderScreens(api, { index: () => <ConversationsScreen api={api} /> });
  expect(await screen.findByText(en["messages.restore.missing"])).toBeOnTheScreen();
  await press(en["keyFile.instead"]);
  expect(await screen.findByText(en["keyFile.atOnce"])).toBeOnTheScreen();
  // Nobody asks for the words, which another press would still bring.
  expect(screen.queryByText(en["messages.restore.wordsAgain"])).toBeNull();
  await press(en["keyFile.choose"]);
  await waitFor(() => expect(screen.queryByText(en["messages.restore.missing"])).toBeNull());
  expect(opened).toMatchObject([{ opener: "f" }, { opener: "f" }]);
});

it("brings the messages back with the touch of a sign-in, and what is missing with another one", async () => {
  let end = (_: Came) => {};
  const slow = new Promise<Came>((resolve) => {
    end = resolve;
  });
  const { back, opened } = other([slow], [passkey]);
  const used = {
    ok: true,
    id: new Uint8Array(),
    account: null,
    secret: new Uint8Array(32),
  } as const;
  const actions: Parameters<typeof signInWithPasskey>[0] = {
    signInWithPasskey: async (goOn) => void (await goOn?.(used)),
    getState: () => mockSession.state,
  };
  // It is over while the messages still come, so the passkey is wiped by then.
  await signInWithPasskey(actions);
  await renderScreens(back, { index: () => <ConversationsScreen api={back} /> });
  expect(
    await screen.findByText(/^Your messages up to Jan 15, 2027.* are coming back/),
  ).toBeOnTheScreen();
  await act(async () => end(came("partly")));
  expect(await screen.findByText(en["messages.restore.missing"])).toBeOnTheScreen();
  expect(opened).toEqual([used]);
  await press(en["common.tryAgain"]);
  await waitFor(() => expect(screen.queryByText(en["messages.restore.missing"])).toBeNull());
  expect(screen.getByText(/^Messages up to .* are back/)).toBeOnTheScreen();
  expect(opened).toHaveLength(2);
  expect(screen.queryByTestId("phrase")).toBeNull();
});

it("says after a sign-in with a passkey that the key did not open, and brings the messages back with another touch", async () => {
  const { back, opened } = other([came("whole")], [passkey]);
  const { withRootKey } = back;
  let isOffline = true;
  const api: AccountApi = {
    ...back,
    withRootKey: async (from, use) =>
      isOffline ? { ok: false, problem: { kind: "unreachable" } } : withRootKey(from, use),
  };
  mockSession.state = signedIn(api);
  const used = {
    ok: true,
    id: new Uint8Array(),
    account: null,
    secret: new Uint8Array(32),
  } as const;
  await signInWithPasskey({
    signInWithPasskey: async (goOn) => void (await goOn?.(used)),
    getState: () => mockSession.state,
  });
  await renderScreens(api, { index: () => <ConversationsScreen api={api} /> });
  expect(await screen.findByText(en["messages.restore.missing"])).toBeOnTheScreen();
  expect(screen.getByText(en["problem.unreachable"])).toBeOnTheScreen();
  isOffline = false;
  await press(en["common.tryAgain"]);
  expect(await screen.findByText(/^Messages up to .* are back/)).toBeOnTheScreen();
  expect(opened).toHaveLength(1);
});

it("wipes what a passkey gave if the messages do not open", async () => {
  const { api } = device();
  const failing = { ...api, openMessages: () => Promise.reject(new Error("no store")) };
  const secret = new Uint8Array(32).fill(7);
  const { backup } = storesFor(failing).conversations;
  const from = { ok: true, id: new Uint8Array(), account: null, secret } as const;
  await expect(backup.start(from)).rejects.toThrow("no store");
  expect(secret).toEqual(new Uint8Array(32));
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

it("changes a backup of an earlier key on its page, by what opens the account now", async () => {
  const { api } = device({ answered: true }, { others: ["a"] });
  const messages = await api.openMessages();
  const { list } = messages.backup;
  let behind = true;
  messages.backup.list = async () => {
    const listed = await list();
    if (!listed.ok) return listed;
    return { ok: true, backups: listed.backups.map((one) => ({ ...one, behind })) };
  };
  const reseal = async (from: KeyFrom): Promise<Resealed> => {
    if (from !== WORDS) return { problem: { kind: "sign_in", why: "other_root_key" } };
    behind = false;
    return { behind };
  };
  await settings({ ...api, replacement: { ...api.replacement, reseal } });
  await screen.findByTestId("earlier-backups");
  await press(en["replace.reseal"]);
  await fireEvent.changeText(await screen.findByTestId("phrase"), "typo");
  await press(en["replace.reseal"]);
  expect(await screen.findByText(en["signIn.error.other_root_key"])).toBeOnTheScreen();
  await type();
  await press(en["replace.reseal"]);
  await waitFor(() => expect(screen.queryByTestId("earlier-backups")).toBeNull());
});

it("opens one sheet for two presses at once", async () => {
  const { api } = device({ answered: true }, { others: ["a"], passkeys: [passkey] });
  const use = jest.fn(() => new Promise<never>(() => {}));
  await settings({ ...api, passkeys: { ...api.passkeys, use } });
  const bring = await button(en["messages.restore.bring"]);
  await act(async () => void (await Promise.all([fireEvent.press(bring), fireEvent.press(bring)])));
  expect(use).toHaveBeenCalledTimes(1);
});

it("brings messages back, changes old backups and goes on with a backup with the key that this device holds", async () => {
  const { api, state } = device(
    { answered: true, gone: true },
    { keyless: true, others: ["a"], passkeys: [], holdsRootKey: true },
  );
  const messages = await api.openMessages();
  const { list, start } = messages.backup;
  messages.backup.list = async () => {
    const listed = await list();
    if (!listed.ok) return listed;
    return { ok: true, backups: listed.backups.map((one) => ({ ...one, behind: true })) };
  };
  const opened = jest.spyOn(messages.backup, "start").mockImplementation(start);
  const reseal = jest.fn(async (): Promise<Resealed> => ({ behind: false }));
  const restoreMessages = jest.fn(async () => came("whole"));
  const newestBackup = async () => ({ ok: true, value: AT }) as const;
  const replacement = { ...api.replacement, reseal };
  await settings({ ...api, replacement, restoreMessages, newestBackup });
  await screen.findByTestId("earlier-backups");
  await press(en["replace.reseal"]);
  await waitFor(() => expect(reseal).toHaveBeenCalledWith(null));
  await press(en["messages.backup.yes"]);
  await waitFor(() => expect(state().on).toBe(true));
  expect(opened).toHaveBeenCalledWith(expect.anything());
  await press(en["messages.restore.bring"]);
  expect(await screen.findByText(/^Messages up to Jan 15, 2027.* are back/)).toBeOnTheScreen();
  expect(restoreMessages).toHaveBeenCalledTimes(1);
  expect(screen.queryByTestId("phrase")).toBeNull();
});

describe("a backup of an earlier key that cannot be changed", () => {
  /** The page of a device that the hub counts as new until `newUntil`. */
  async function page(newUntil: number | null) {
    const { api, memory } = device({ answered: true }, { others: ["a"] });
    memory.world.devices = [onDay("own", 0, { newUntil })];
    const messages = await api.openMessages();
    const { list } = messages.backup;
    messages.backup.list = async () => {
      const listed = await list();
      if (!listed.ok) return listed;
      return { ok: true, backups: listed.backups.map((one) => ({ ...one, behind: true })) };
    };
    // It is one that nothing opens, so the hub's list goes on naming the earlier key.
    const reseal = async (): Promise<Resealed> => ({ behind: false });
    const own = { ...api, replacement: { ...api.replacement, reseal } };
    await storesFor(own).devices.load();
    await settings(own);
    await screen.findByTestId("earlier-backups");
  }

  it("stays with a sentence that says so", async () => {
    await page(null);
    await press(en["replace.reseal"]);
    await type();
    await press(en["replace.reseal"]);
    expect(await screen.findByText(en["replace.stillBehind"])).toBeOnTheScreen();
    expect(screen.getByTestId("earlier-backups")).toBeOnTheScreen();
  });

  it("says on a new device from which day it can, in place of the button", async () => {
    await page(AT + 9 * DAY);
    expect(screen.getByText(/only from January 24, 2027/)).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["replace.reseal"] })).toBeNull();
  });
});

const DAY = 86_400;
const onDay = (id: string, day: number, rest: Partial<Device> = {}): Device => ({
  ...{ id, own: id === "own", signedInAt: AT + day * DAY },
  ...{ newUntil: null, pausedUntil: null, endedAt: null },
  ...rest,
});
const ended = { endedAt: AT + DAY };

const FIRST = [onDay("own", 0), onDay("a", 1)];

it.each([
  ["that there are none yet, on the first device", "none", FIRST, "messages.emptyBody"],
  ["nothing beside a new group on the first device", "group", FIRST, null],
  [
    "that they are on a device from before",
    "group",
    [onDay("own", 2), onDay("a", 0), onDay("b", 1, ended)],
    "messages.noneHere.devices",
  ],
  [
    "that they are gone with the devices from before",
    "none",
    [onDay("own", 2), onDay("a", 0, ended)],
    "messages.noneHere.ended",
  ],
  [
    "that they do not come from devices that are blocked",
    "none",
    [onDay("own", 3), onDay("a", 0, { pausedUntil: AT + 9 * DAY }), onDay("b", 1, ended)],
    "messages.noneHere.blocked",
  ],
] as const)("says on a device without messages: %s", async (_, chat, devices, says) => {
  const { api, memory } = device({ answered: true }, { chat });
  memory.world.devices = [...devices];
  await renderScreens(api, { index: () => <ConversationsScreen api={api} /> });
  await waitFor(() => expect(memory.requests).toContain("GET /identity/accounts/{account}/keys"));
  await act(async () => {});
  const texts = ["devices", "blocked", "ended", "backup"].map((id) => `messages.noneHere.${id}`);
  const shown = ["messages.emptyBody", ...texts].filter((id) =>
    screen.queryByText(en[id as keyof typeof en]),
  );
  expect(shown).toEqual(says === null ? [] : [says]);
});

it.each([
  ["whether there is a backup", "backups"],
  ["which devices there are", "devices"],
] as const)(
  "does not say that there are none where it could not read %s, and looks again",
  async (_, unread) => {
    const { api, memory } = device({ answered: true }, { chat: "none" });
    memory.world.devices = [onDay("own", 2), onDay("a", 0)];
    const messages = await api.openMessages();
    const { list } = messages.backup;
    let isOffline = true;
    messages.backup.list = async () =>
      isOffline && unread === "backups" ? { ok: false, error: new ApiNetworkError(false) } : list();
    const readDevices: AccountApi["readDevices"] = async () =>
      isOffline && unread === "devices"
        ? { ok: false, problem: { kind: "unreachable" } }
        : api.readDevices();
    const back = { ...api, readDevices };
    await renderScreens(back, { index: () => <ConversationsScreen api={back} /> });
    expect(await screen.findByText(en["messages.noneHere.unread"])).toBeOnTheScreen();
    expect(screen.getByText(en["problem.unreachable"])).toBeOnTheScreen();
    expect(screen.queryByText(en["messages.emptyTitle"])).toBeNull();
    isOffline = false;
    await press(en["common.tryAgain"]);
    expect(await screen.findByText(en["messages.noneHere.devices"])).toBeOnTheScreen();
  },
);

it("brings the messages back from the page that has none", async () => {
  const { api, world } = device({ answered: true }, { chat: "none", passkeys: [passkey] });
  world.others = ["a"];
  const restoreMessages = jest.fn(async () => came("whole"));
  const back: AccountApi = {
    ...api,
    restoreMessages,
    newestBackup: async () => ({ ok: true, value: AT }),
  };
  await renderScreens(back, { index: () => <ConversationsScreen api={back} /> });
  expect(await screen.findByText(en["messages.noneHere.backup"])).toBeOnTheScreen();
  await press(en["messages.restore.bring"]);
  expect(await screen.findByText(/^Messages up to .* are back/)).toBeOnTheScreen();
  expect(screen.queryByText(en["messages.noneHere.backup"])).toBeNull();
  expect(restoreMessages).toHaveBeenCalledTimes(1);
});
