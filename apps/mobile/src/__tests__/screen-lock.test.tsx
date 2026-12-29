// Who holds the phone, asked before an act with the key to the account that
// the phone still holds itself: what each answer lets happen, and which pages
// ask. What the system shows is in apps/mobile/modules/vault.

import * as core from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { type ReactElement, useEffect } from "react";
import { AppState, Text } from "react-native";
import { DeleteScreen } from "../account/DeleteScreen";
import { AccountNotices } from "../devices/AccountNotices";
import { DevicePanel } from "../devices/DevicesScreen";
import type { Device } from "../devices/devices";
import { ReplaceWords } from "../devices/ReplaceWords";
import { EmailScreen } from "../email/EmailScreen";
import type { EmailState } from "../email/email";
import { KeepPhrase } from "../onboarding/KeepPhrase";
import { KeyAct } from "../passkeys/KeyAct";
import { AddKeyFile } from "../passkeys/KeyFile";
import type { Passkey, PasskeyList } from "../passkeys/passkeys";
import { RequestPanel } from "../passkeys/Requests";
import { useQuestion } from "../passkeys/useQuestion";
import type { AccountApi, Outcome, SessionController } from "../session/controller";
import type { Problem } from "../session/problems";
import {
  type LockAnswer,
  type LockModule,
  phoneLock,
  type ScreenLock,
} from "../session/screenLock";
import { storesFor } from "../state/accountStores";
import { type FakeHub, fakeHub } from "../testing/fakeHub";
import { deferred, memoryApi, refused, requestFrom, type World } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";
import { environmentFor, newDevice, startedController } from "../testing/session";

const en = MESSAGES.en;

/** A phone whose system gives `ask`. */
function phone(ask: LockModule["ask"], hasLock = true) {
  const module = { hasLock: () => hasLock, ask: jest.fn(ask), closeQuestion: jest.fn() };
  return { module, lock: phoneLock(module, () => "Show that it is you") };
}

describe("the question", () => {
  it.each<LockAnswer>(["yes", "no", "cannot"])("gives what the phone says: %s", async (answer) => {
    const { module, lock } = phone(async () => answer);
    expect(await lock.ask()).toBe(answer);
    expect(module.ask).toHaveBeenCalledWith("Show that it is you");
    expect(lock.question.isOpen()).toBe(false);
  });

  it("takes a phone that fails for one that nobody confirmed on", async () => {
    const { lock } = phone(async () => {
      throw new Error("no window to ask in");
    });
    expect(await lock.ask()).toBe("no");
  });

  it("counts as no once its page closed it, also if somebody confirms after that", async () => {
    const late = deferred<LockAnswer>();
    const { module, lock } = phone(() => late.promise);
    const answer = lock.ask();
    lock.question.close();
    expect(module.closeQuestion).toHaveBeenCalledTimes(1);
    late.resolve("yes");
    expect(await answer).toBe("no");
  });
});

describe("an act with the key on this phone", () => {
  let crypto: core.WhitespaceCrypto;
  let hubRootKey: Uint8Array;
  beforeAll(async () => {
    crypto = await core.loadCrypto();
    const root = crypto.generateRootKey();
    hubRootKey = root.verifyingKey;
    root.dispose();
  });
  const controllers: SessionController[] = [];
  afterEach(() => {
    for (const controller of controllers.splice(0)) controller.dispose();
  });

  /** An account whose key is on this phone alone, and what is asked of the phone and the hub. */
  async function account(answer: LockAnswer) {
    const hub: FakeHub = fakeHub(crypto);
    const device = newDevice();
    const { module, lock: screenLock } = phone(async () => answer);
    const opened = jest.fn(core.loadRootKey);
    // The new device is there, and waits for the key.
    const approveDevice: typeof core.approveDevice = async (_, { openRootKey }) => {
      const key = await openRootKey();
      key?.dispose();
      return key === null ? { ok: false, step: "refused" } : { ok: true };
    };
    const loadCore = async () => ({ ...core, loadRootKey: opened, approveDevice });
    const on = { fetch: hub.fetch, hubRootKey };
    const controller = await startedController(
      environmentFor(device, on, { screenLock, loadCore }),
    );
    controllers.push(controller);
    await controller.create();
    controller.finishOnboarding();
    controller.putPhraseOff();
    const state = controller.getState();
    if (state.status !== "signed_in") throw new Error(state.status);
    opened.mockClear();
    return { controller, api: state.api, hub, device, module, opened };
  }
  type Account = Awaited<ReturnType<typeof account>>;
  const DELETION = "POST /identity/accounts/{account}/deletion";
  const notConfirmed = { kind: "passkey", why: "not_confirmed" };

  const acts: [string, (one: Account) => Promise<unknown>][] = [
    ["showing the words", ({ controller }) => controller.readPhrase()],
    [
      "putting the first key file on the list",
      ({ api }) => {
        const add = { opener: "f0", name: "f0.txt", account: null, secret: new Uint8Array(32) };
        return api.passkeys.sign(null, { before: null, add });
      },
    ],
    ["an act of the messages", ({ api }) => api.withRootKey(null, async () => "done")],
    ["blocking a device", ({ api }) => api.blockDevice("a".repeat(64), null)],
    ["changing old backups", ({ api }) => api.replacement.reseal(null)],
    [
      "a new key",
      ({ api }) => {
        const { replacement } = api;
        const rest = { keep: [], keepPasskeys: [], loseBackups: false };
        return replacement.replace({ from: null, fresh: replacement.fresh(), ...rest });
      },
    ],
    [
      "letting in a new device",
      async ({ api }) => {
        let problem: Problem | null = null;
        await api.approveDevice({
          ...{ code: null, signal: new AbortController().signal },
          ...{ showCode: () => {}, askDigits: async () => null, onTrouble: () => {} },
          // The question stands again, and says why.
          askKey: async (why) => {
            problem = why;
            return why === null ? { from: null } : null;
          },
        });
        return { problem };
      },
    ],
    [
      "deleting the account",
      async ({ controller }) => {
        await controller.deleteAccount(null);
        const state = controller.getState();
        return state.status === "signed_in" ? { problem: state.problem } : state;
      },
    ],
  ];

  it.each(acts)("does nothing where nobody confirmed: %s", async (_, run) => {
    const one = await account("no");
    const { calls } = jest.spyOn(one.hub, "fetch").mock;
    const before = await one.device.store.get("account");
    expect(await run(one)).toMatchObject({ problem: notConfirmed });
    expect(one.module.ask).toHaveBeenCalledTimes(1);
    expect(one.opened).not.toHaveBeenCalled();
    expect(calls.filter(([, { method }]) => method !== "GET")).toEqual([]);
    expect(await one.device.store.get("account")).toEqual(before);
  });

  it.each<LockAnswer>(["yes", "cannot"])("goes on after: %s", async (answer) => {
    const { controller, api, hub } = await account(answer);
    expect(await controller.readPhrase()).toMatchObject({ ok: true });
    expect(await api.withRootKey(null, async () => "done")).toEqual({ ok: true, value: "done" });
    await controller.deleteAccount(null);
    expect(hub.count(DELETION)).toBe(1);
  });

  it("wipes the key after the act", async () => {
    const { api } = await account("yes");
    const used: core.RootKey[] = [];
    await api.withRootKey(null, async (key) => {
      expect(key.verifyingKey).toHaveLength(hubRootKey.length);
      used.push(key);
    });
    expect(() => used[0]?.verifyingKey).toThrow();
  });

  it("asks nothing where the words open the key, or once another tab let it go, and then says so", async () => {
    const { controller, api, device, module } = await account("yes");
    const phrase = await controller.readPhrase();
    if (!phrase.ok) throw new Error(phrase.problem.kind);
    module.ask.mockClear();
    const done = async () => "done";
    const words = phrase.value.join(" ");
    expect(await api.withRootKey(words, done)).toEqual({ ok: true, value: "done" });
    expect(api.heldKey.isHere()).toBe(true);
    const record = await core.readAccountRecord(device.store);
    if (record === null) throw new Error("no record");
    await core.forgetRootKey(crypto, device.store, record);
    const told = new Promise<void>((resolve) => api.heldKey.subscribe(resolve));
    const gone = { ok: false, problem: { kind: "passkey", why: "key_gone" } };
    expect(await api.withRootKey(null, done)).toEqual(gone);
    await told;
    expect(api.heldKey.isHere()).toBe(false);
    expect(module.ask).not.toHaveBeenCalled();
  });
});

describe("the page of the words", () => {
  const { api } = memoryApi();
  const WORDS = Array(24).fill("abandon");
  /** The page, whose words come once `lock` answered. */
  const open = (lock: ScreenLock, read = jest.fn(async () => lock.ask())) =>
    renderScreens(api, {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => (
        <KeepPhrase
          lock={lock}
          read={async () =>
            (await read()) === "no"
              ? { ok: false, problem: { kind: "passkey", why: "not_confirmed" } }
              : { ok: true, value: WORDS }
          }
          onKept={async () => null}
          onLater={() => {}}
          askLater={false}
        />
      ),
      account: () => <Text>another page</Text>,
    });
  const show = () => fireEvent.press(screen.getByRole("button", { name: en["recovery.show"] }));

  it("ends its question once another page comes over it, and shows no word after that", async () => {
    const late = deferred<LockAnswer>();
    const { module, lock } = phone(() => late.promise);
    await open(lock);
    await show();
    // A second press while the phone asks opens no second question.
    await show();
    expect(module.ask).toHaveBeenCalledTimes(1);
    await act(() => router.push("/account"));
    expect(module.closeQuestion).toHaveBeenCalledTimes(1);
    await act(async () => late.resolve("yes"));
    await act(() => router.back());
    expect(await screen.findByText(en["passkey.error.not_confirmed"])).toBeOnTheScreen();
    expect(screen.queryByTestId("recovery-words")).toBeNull();
  });

  it.each([
    ["has no screen lock", false],
    ["has one", true],
  ])("says so only where the phone cannot ask: it %s", async (_, hasLock) => {
    const { lock } = phone(async () => (hasLock ? "yes" : "cannot"), hasLock);
    await open(lock);
    expect(screen.queryByText(en["passkey.noLock"]) === null).toBe(hasLock);
    await show();
    expect(await screen.findByTestId("recovery-words")).toBeOnTheScreen();
  });
});

type PageAsk = { ask?: ReturnType<typeof useQuestion>["ask"] };
/** A page that hands its `ask` to the test. */
function Asking({ lock, page }: { lock: ScreenLock; page: PageAsk }) {
  const { ask } = useQuestion(lock.question);
  useEffect(() => {
    page.ask = ask;
  });
  return null;
}

it("closes the question of a page also where an act that was called off ends after the next one began", async () => {
  const { module, lock } = phone(() => new Promise(() => {}));
  const calledOff = deferred<null>();
  const answer = jest.fn();
  const page: PageAsk = {};
  await renderScreens(memoryApi().api, {
    index: () => <Asking lock={lock} page={page} />,
    account: () => null,
  });
  await act(async () => {
    void page.ask?.(() => calledOff.promise);
    void page.ask?.(() => lock.ask()).then(answer);
    calledOff.resolve(null);
  });
  await act(async () => router.push("/account"));
  expect(module.closeQuestion).toHaveBeenCalledTimes(1);
  expect(answer).toHaveBeenCalledWith("no");
});

/** Brings the app to the front, or away from it. The Jest preset records who listens for it. */
const turn = (to: "active" | "background") =>
  act(async () => {
    for (const [, changed] of jest.mocked(AppState.addEventListener).mock.calls) changed(to);
  });

describe("the other pages of such an act", () => {
  const deletion = { status: "signed_in", record: "r", account: "a", step: "done" } as const;
  const rest = { storageKept: null, busy: null, problem: null } as const;
  const request = requestFrom({ id: "d", own: false, signedInAt: 0 }, new Uint8Array());
  const other: Device = {
    ...{ id: "d", own: false, signedInAt: 0, newUntil: null, pausedUntil: null, endedAt: null },
  };
  const own: Device = { ...other, id: "own", own: true, signedInAt: 1 };
  const email = { address: null, fits: true, consent: null };
  /** A page whose act takes the key that the phone holds, and what to press before it asks. */
  type Page = [string, (api: AccountApi) => ReactElement, press?: string];
  const pages: Page[] = [
    [
      "deleting the account",
      (api) => (
        <DeleteScreen
          state={{ ...deletion, ...rest, phraseDue: api.heldKey.isHere(), api }}
          onDelete={async () => {}}
        />
      ),
    ],
    [
      "agreeing to the passkey of a device",
      (api) => <RequestPanel request={request} devices={[]} api={api} onGone={() => {}} />,
    ],
    [
      "blocking a device",
      (api) => <DevicePanel device={other} own={own} api={api} />,
      en["devices.block"],
    ],
    [
      "an act of the messages",
      (api) => (
        <KeyAct
          api={api}
          ask="messages.restore.bring"
          why="messages.backup.words"
          act={async () => null}
        />
      ),
    ],
    ["another address", (api) => <EmailScreen api={api} />, "Remove the address"],
  ];
  const passkey: Passkey = {
    ...{ id: "p", credentialId: new Uint8Array([7]), name: "phone", madeAt: 0, opened: true },
    ...{ takenAt: 0, takenBy: null },
  };

  /** Whether the page says that the phone, which has no lock, cannot ask who holds it. */
  async function saysSo(
    [, page, button]: Page,
    world: Partial<World>,
    { isUnread = false, since = [] as Passkey[] } = {},
  ) {
    const address = { text: "mira@mail.example", language: "en", confirmedOn: 0, use: "notices" };
    const devices = [own, other];
    const memory = memoryApi({
      ...{ email: { ...email, address, consent: "notices" } as EmailState, devices },
      ...world,
    });
    if (since.length > 0) {
      await storesFor(memory.api).passkeys.load();
      memory.world.passkeys = since;
    }
    if (isUnread) memory.queue("readPasskeys", refused({ kind: "unreachable" }));
    const { lock: screenLock } = phone(async () => "cannot", false);
    const api = Object.assign(memory.api, { screenLock });
    await storesFor(api).devices.load();
    const { unmount } = await renderScreens(api, { index: () => page(api) });
    if (button !== undefined) {
      await fireEvent.press(await screen.findByRole("button", { name: button }));
    }
    await screen.findAllByRole("button");
    await act(async () => {});
    const says = screen.queryByText(en["passkey.noLock"]) !== null;
    await unmount();
    return says;
  }

  it.each(pages)(
    "take the key on it only if nothing opens the account, and say that the phone cannot ask: %s",
    async (...page) => {
      const isHeld = { holdsRootKey: true };
      expect({
        alone: await saysSo(page, { ...isHeld, passkeys: [] }),
        notHeld: await saysSo(page, { passkeys: [] }),
        withPasskey: await saysSo(page, { ...isHeld, passkeys: [passkey] }),
        withKeyFile: await saysSo(page, {
          ...isHeld,
          passkeys: [{ ...passkey, credentialId: null }],
        }),
        unread: await saysSo(page, { ...isHeld, passkeys: [] }, { isUnread: true }),
        madeSince: await saysSo(page, { ...isHeld, passkeys: [] }, { since: [passkey] }),
      }).toEqual({
        ...{ alone: true, notHeld: false, withPasskey: false, withKeyFile: false, unread: false },
        madeSince: false,
      });
    },
  );

  const inBackground = async (made: () => void) => {
    await turn("background");
    made();
    await turn("active");
  };
  it.each<[string, (made: () => void) => Promise<void>, boolean?]>([
    [
      "while another page was in front",
      async (made) => {
        await act(async () => router.push("/account"));
        made();
        await act(async () => router.back());
      },
    ],
    ["while the app was not in front", inBackground],
    ["while the app was not in front and had no notices, as in the sign-up", inBackground, false],
  ])("ask for the passkey that was made %s, over one read", async (_, away, hasNotices = true) => {
    const { api, world } = memoryApi({ passkeys: [], holdsRootKey: true, devices: [own] });
    const read = jest.spyOn(api.passkeys, "read");
    const did = jest.fn(async () => null);
    await renderScreens(api, {
      _layout: () => (
        <>
          {hasNotices && <AccountNotices api={api} onShown={() => {}} onStopped={() => {}} />}
          <Stack screenOptions={{ headerShown: false }} />
        </>
      ),
      index: () => (
        <>
          <KeyAct api={api} ask="messages.restore.bring" why="messages.backup.words" act={did} />
          <KeyAct api={api} ask="replace.reseal" why="messages.backup.words" act={did} />
        </>
      ),
      account: () => null,
    });
    const bring = () => screen.getByRole("button", { name: en["messages.restore.bring"] });
    await waitFor(() => expect(bring()).toBeEnabled());
    await away(() => {
      read.mockClear();
      world.passkeys = [passkey];
    });
    expect(read).toHaveBeenCalledTimes(1);
    await fireEvent.press(bring());
    await waitFor(() => expect(did).toHaveBeenCalledWith(expect.objectContaining({ ok: true })));
    expect(did).toHaveBeenCalledTimes(1);
  });

  it("go by no read that began before the page", async () => {
    const { api, world, queue } = memoryApi({ passkeys: [], holdsRootKey: true });
    const early = deferred<Outcome<PasskeyList>>();
    queue("readPasskeys", early.promise);
    void storesFor(api).passkeys.load();
    world.passkeys = [passkey];
    const did = jest.fn(async () => null);
    await renderScreens(api, {
      index: () => (
        <KeyAct api={api} ask="messages.restore.bring" why="messages.backup.words" act={did} />
      ),
    });
    const value = { passkeys: [], requests: [], list: null, holdsRootKey: true };
    await act(async () => early.resolve({ ok: true, value }));
    await fireEvent.press(
      await screen.findByRole("button", { name: en["messages.restore.bring"] }),
    );
    await waitFor(() => expect(did).toHaveBeenCalledWith(expect.objectContaining({ ok: true })));
  });

  it("offer the passkey once the list turned out to have one", async () => {
    const { api, world, queue } = memoryApi({ passkeys: [], holdsRootKey: true });
    await renderScreens(api, {
      index: () => <RequestPanel request={request} devices={[]} api={api} onGone={() => {}} />,
    });
    const agree = await screen.findByRole("button", { name: en["passkeys.agree"] });
    await waitFor(() => expect(agree).toBeEnabled());
    world.passkeys = [passkey];
    queue("signPasskeys", refused({ kind: "passkey", why: "list_changed" }));
    await fireEvent.press(agree);
    expect(await screen.findByRole("button", { name: en["passkeys.agreeWith"] })).toBeEnabled();
    expect(screen.getByText(en["passkey.error.list_changed"])).toBeOnTheScreen();
  });

  it.each<[string, LockAnswer | null]>([
    ["nobody confirmed", "no"],
    ["never asked", null],
  ])("close only the question of their own act, after one where %s", async (_, first) => {
    const asked = deferred<LockAnswer>();
    const { module, lock: screenLock } = phone(() => asked.promise);
    if (first !== null) module.ask.mockResolvedValueOnce(first);
    const memory = memoryApi({ passkeys: [], holdsRootKey: true, devices: [own, other] });
    let isFirst = true;
    const blockDevice: AccountApi["blockDevice"] = async (id, from) => {
      const asks = !isFirst || first !== null;
      isFirst = false;
      return asks && (await screenLock.ask()) !== "no"
        ? memory.api.blockDevice(id, from)
        : refused({ kind: "passkey", why: asks ? "not_confirmed" : "key_gone" });
    };
    const api = { ...memory.api, screenLock, blockDevice };
    await renderScreens(api, {
      index: () => (
        <>
          <DevicePanel device={other} own={own} api={api} />
          <DevicePanel device={{ ...other, id: "e" }} own={own} api={api} />
        </>
      ),
      account: () => null,
    });
    const button = (at: number, label = en["devices.block"]) => {
      const found = screen.getAllByRole("button", { name: label })[at];
      if (found === undefined) throw new Error(`no button ${at}`);
      return found;
    };
    const press = (at: number) => act(async () => fireEvent.press(button(at)));
    await press(0);
    await waitFor(() => expect(button(0)).toBeEnabled());
    await press(0);
    await press(1);
    await waitFor(() => expect(button(1)).toBeEnabled());
    await press(1);
    await waitFor(() => expect(screenLock.question.isOpen()).toBe(true));
    await fireEvent.press(button(0, en["common.cancel"]));
    expect(module.closeQuestion).not.toHaveBeenCalled();
    await act(async () => router.push("/account"));
    expect(module.closeQuestion).toHaveBeenCalledTimes(1);
    expect(memory.requests.filter((one) => one.startsWith("block"))).toEqual([]);
  });

  it("say of the deletion that this device holds the key and still asks for a passkey", async () => {
    const { api } = memoryApi({ passkeys: [passkey], holdsRootKey: true });
    await renderScreens(api, {
      index: () => (
        <DeleteScreen
          state={{ ...deletion, ...rest, phraseDue: true, api }}
          onDelete={async () => {}}
        />
      ),
    });
    expect(await screen.findByText(en["deleteAccount.held"])).toBeOnTheScreen();
  });

  it("say so for a new key whether or not something opens the account", async () => {
    for (const isHeld of [true, false]) {
      const { api } = memoryApi({ passkeys: [], holdsRootKey: isHeld });
      const { lock: screenLock } = phone(async () => "cannot", false);
      const prepare = async () =>
        ({ kind: "ready", devices: [], passkeys: [], held: isHeld }) as const;
      const own = { ...api, replacement: { ...api.replacement, prepare }, screenLock };
      const { unmount } = await renderScreens(own, {
        index: () => <ReplaceWords api={own} leave={() => {}} />,
      });
      await screen.findAllByRole("button");
      expect([isHeld, screen.queryByText(en["passkey.noLock"]) !== null]).toEqual([isHeld, isHeld]);
      await unmount();
    }
  });
});

it("sends no key file from a page that somebody left while the phone asked", async () => {
  const asked = deferred<LockAnswer>();
  const { module, lock: screenLock } = phone(() => asked.promise);
  const saved = { opener: "f0", name: "f0.txt" };
  const secret = new Uint8Array(32).fill(7);
  const keyFile = {
    save: async () => ({ ok: true, value: saved }) as const,
    open: async () => ({ ok: true, value: { ...saved, account: null, secret } }) as const,
  };
  const memory = memoryApi({ passkeys: [], holdsRootKey: true }, { keyFile });
  const { passkeys } = memory.api;
  const sign: typeof passkeys.sign = async (from, change) =>
    (await screenLock.ask()) === "no"
      ? { ok: false, problem: { kind: "passkey", why: "not_confirmed" } }
      : passkeys.sign(from, change);
  const api = { ...memory.api, screenLock, passkeys: { ...passkeys, sign } };
  await renderScreens(api, { index: () => <AddKeyFile api={api} />, account: () => null });
  for (const id of ["keyFile.make", "keyFile.choose", "keyFile.connect"] as const) {
    const button = await screen.findByRole("button", { name: en[id] });
    await act(async () => fireEvent.press(button));
  }
  await waitFor(() => expect(module.ask).toHaveBeenCalledTimes(1));
  await act(async () => router.push("/account"));
  expect(module.closeQuestion).toHaveBeenCalledTimes(1);
  await act(async () => asked.resolve("yes"));
  expect(memory.requests.filter((one) => /^(sign|send|prove)/.test(one))).toEqual([]);
});
