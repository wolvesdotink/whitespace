// Who holds the phone, asked before an act with the key to the account that
// the phone still holds itself: what each answer lets happen, and which pages
// ask. What the system shows is in apps/mobile/modules/vault.

import * as core from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { type ReactElement, useEffect } from "react";
import { Text } from "react-native";
import { DeleteScreen } from "../account/DeleteScreen";
import { ReplaceWords } from "../devices/ReplaceWords";
import { KeepPhrase } from "../onboarding/KeepPhrase";
import { AddKeyFile } from "../passkeys/KeyFile";
import { RequestPanel } from "../passkeys/Requests";
import { useQuestion } from "../passkeys/useQuestion";
import type { AccountApi, SessionController } from "../session/controller";
import type { Problem } from "../session/problems";
import {
  type LockAnswer,
  type LockModule,
  phoneLock,
  type ScreenLock,
} from "../session/screenLock";
import { type FakeHub, fakeHub } from "../testing/fakeHub";
import { deferred, memoryApi, requestFrom } from "../testing/memoryApi";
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
    ["an act of the messages", ({ api }) => api.withRootKey(null, async (key) => key !== null)],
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
    expect(await api.withRootKey(null, async (key) => key !== null)).toEqual({
      ok: true,
      value: true,
    });
    await controller.deleteAccount(null);
    expect(hub.count(DELETION)).toBe(1);
  });

  it("asks nothing where the words open the key, or the phone holds none", async () => {
    const { controller, api, device, module } = await account("yes");
    const phrase = await controller.readPhrase();
    if (!phrase.ok) throw new Error(phrase.problem.kind);
    module.ask.mockClear();
    const isThere = async (key: core.RootKey | null) => key !== null;
    const words = phrase.value.join(" ");
    expect(await api.withRootKey(words, isThere)).toEqual({ ok: true, value: true });
    const record = await core.readAccountRecord(device.store);
    if (record === null) throw new Error("no record");
    await core.forgetRootKey(crypto, device.store, record);
    expect(await api.withRootKey(null, isThere)).toEqual({ ok: true, value: false });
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

describe("the other pages of such an act", () => {
  const deletion = { status: "signed_in", record: "r", account: "a", step: "done" } as const;
  const rest = { storageKept: null, busy: null, problem: null } as const;
  const request = requestFrom({ id: "d", own: false, signedInAt: 0 }, new Uint8Array());
  const pages: [string, (api: AccountApi, phraseDue: boolean) => ReactElement][] = [
    [
      "deleting the account",
      (api, phraseDue) => (
        <DeleteScreen state={{ ...deletion, ...rest, phraseDue, api }} onDelete={async () => {}} />
      ),
    ],
    ["a new key", (api) => <ReplaceWords api={api} leave={() => {}} />],
    [
      "agreeing to the passkey of a device",
      (api) => <RequestPanel request={request} devices={[]} api={api} onGone={() => {}} />,
    ],
  ];

  it.each(pages)("say where the phone cannot ask, if it holds the key: %s", async (_, page) => {
    for (const isHeld of [true, false]) {
      const { api } = memoryApi({ passkeys: [], holdsRootKey: isHeld });
      const { lock: screenLock } = phone(async () => "cannot", false);
      const prepare = async () =>
        ({ kind: "ready", devices: [], passkeys: [], held: isHeld }) as const;
      const replacement = { ...api.replacement, prepare };
      const { unmount } = await renderScreens(api, {
        index: () => page({ ...api, replacement, screenLock }, isHeld),
      });
      await screen.findAllByRole("button");
      await act(async () => {});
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
