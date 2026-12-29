// The notice that somebody asked by mail to take over the account: it stays
// until the hub says that nobody does any more, and any device can stop it.
// And what a device from before says once somebody did take it over.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { AppState } from "react-native";
import { AccountNotices } from "../devices/AccountNotices";
import { DevicesScreen } from "../devices/DevicesScreen";
import { StoppedDevice } from "../devices/StoppedDevice";
import type { Takeover } from "../devices/takeover";
import { deferred, memoryApi, refused } from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";
import { renderScreens } from "../testing/screens";

jest.mock("../messages/offered", () => ({ MESSAGES_OFFERED: true }));

const en = MESSAGES.en;
/** January 15, 2027, 08:00 UTC. */
const AT = 1_800_000_000;
const DAY = 86_400;

const from = (started_at: number): Takeover => ({
  started_at,
  opens_at: started_at + 14 * DAY,
  ends_at: started_at + 44 * DAY,
});
const own = {
  id: "own",
  own: true,
  signedInAt: AT - 90 * DAY,
  newUntil: null,
  pausedUntil: null,
  endedAt: null,
};

const onStopped = jest.fn();
beforeEach(() => {
  jest.useFakeTimers({ doNotFake: ["performance"], now: (AT + DAY) * 1000 });
  onStopped.mockClear();
});
afterEach(() => jest.useRealTimers());

const routes = ({ api }: ReturnType<typeof memoryApi>, only?: "takeover") => ({
  index: () => (
    <AccountNotices api={api} {...(only && { only })} onShown={() => {}} onStopped={onStopped} />
  ),
  "signed-in-devices": () => (
    <>
      <AccountNotices api={api} onShown={() => {}} onStopped={onStopped} />
      <DevicesScreen api={api} />
    </>
  ),
});

const toFront = () =>
  act(async () => {
    for (const [, changed] of jest.mocked(AppState.addEventListener).mock.calls) changed("active");
  });
const press = (id: keyof typeof en) =>
  fireEvent.press(screen.getByRole("button", { name: en[id] }));
const notice = () => screen.queryByTestId("takeover");

it("stays while the hub does not answer, also after a start without a network, until none runs", async () => {
  const storage = memoryStorage();
  const memory = memoryApi({ devices: [own], takeover: from(AT) }, { storage });
  const { unmount } = await renderScreens(memory.api, routes(memory));
  expect(
    await screen.findByText(/^On January 15, 2027 somebody asked .* from January 29, 2027, /),
  ).toBeOnTheScreen();
  await unmount();

  const offline = refused({ kind: "unreachable" });
  const next = memoryApi({ devices: [own], takeover: null }, { storage });
  next.queue("readTakeover", offline, offline);
  await renderScreens(next.api, routes(next));
  expect(notice()).toBeOnTheScreen();
  await toFront();
  expect(notice()).toBeOnTheScreen();
  await toFront();
  expect(notice()).toBeNull();
  // What ended stays away at a start without a network.
  const last = memoryApi({ devices: [own] }, { storage });
  expect(last.api.takeoverStorage().read()).toBeNull();
});

it("says after the 14 days that it can happen at any moment", async () => {
  jest.setSystemTime((AT + 15 * DAY) * 1000);
  const memory = memoryApi({ devices: [own], takeover: from(AT) });
  await renderScreens(memory.api, routes(memory));
  expect(
    await screen.findByText(/^On January 15, 2027 .* Since January 29, 2027, .* at any moment/),
  ).toBeOnTheScreen();
});

it("goes for good with It was me, but not from the page of the devices, and not for the next one", async () => {
  const storage = memoryStorage();
  const memory = memoryApi({ devices: [own], takeover: from(AT) }, { storage });
  const first = await renderScreens(memory.api, routes(memory));
  await screen.findByTestId("takeover");
  await press("wayBack.mine");
  expect(notice()).toBeNull();
  await toFront();
  expect(notice()).toBeNull();
  await first.unmount();

  // One notice, and nothing there puts it away.
  const page = await renderScreens(memory.api, routes(memory), "/signed-in-devices");
  expect(await screen.findAllByTestId("takeover")).toHaveLength(1);
  expect(screen.queryByRole("button", { name: en["wayBack.mine"] })).toBeNull();
  expect(screen.getByRole("button", { name: en["stop.press"] })).toBeEnabled();
  await page.unmount();

  const again = memoryApi({ devices: [own], takeover: from(AT + 2 * DAY) }, { storage });
  await renderScreens(again.api, routes(again));
  expect(await screen.findByText(/^On January 17, 2027 somebody asked/)).toBeOnTheScreen();
});

it("ends with Stop it, says what to do now, and a look from before does not bring it back", async () => {
  const memory = memoryApi({ devices: [own], takeover: from(AT) });
  await renderScreens(memory.api, routes(memory));
  await screen.findByTestId("takeover");
  const look = deferred<{ ok: true; value: Takeover | null }>();
  memory.queue("readTakeover", look.promise);
  await toFront();
  await press("stop.press");
  await act(async () => look.resolve({ ok: true, value: from(AT) }));
  expect(await screen.findByText(en["stop.stopped"])).toBeOnTheScreen();
  expect(memory.world.takeover).toBeNull();
  expect(screen.getByText(`${en["stop.mailbox"]} ${en["wayBack.lostMailbox"]}`)).toBeOnTheScreen();
  // It stays until the person read it, and a new one is worth more than it.
  await toFront();
  expect(screen.getByText(en["stop.stopped"])).toBeOnTheScreen();
  memory.world.takeover = from(AT + DAY);
  await toFront();
  expect(screen.queryByText(en["stop.stopped"])).toBeNull();
  // Another device stops that one, so this one has nothing to say of it.
  memory.world.takeover = null;
  await toFront();
  expect(notice()).toBeNull();
  memory.world.takeover = from(AT + 2 * DAY);
  await toFront();
  await press("stop.press");
  await screen.findByText(en["stop.stopped"]);
  await press("replace.done");
  expect(notice()).toBeNull();
});

it("stays with the reason when the stop fails, and gives way to the page of a blocked device", async () => {
  const memory = memoryApi({ devices: [own], takeover: from(AT) });
  await renderScreens(memory.api, routes(memory));
  await screen.findByTestId("takeover");
  memory.queue("stopTakeover", refused({ kind: "unreachable" }));
  await press("stop.press");
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  expect(screen.getByRole("button", { name: en["stop.press"] })).toBeEnabled();

  memory.world.devices[0] = { ...own, pausedUntil: AT + 30 * DAY };
  memory.queue("stopTakeover", refused({ kind: "device_paused" }));
  await press("stop.press");
  expect(onStopped).toHaveBeenLastCalledWith({
    ...{ kind: "paused", until: AT + 30 * DAY, replaces: true },
  });
});

it("is all that shows while a device still asks the person to keep the key to the account", async () => {
  const later = { ...own, id: "later", own: false, signedInAt: AT + 1 };
  const memory = memoryApi({ devices: [own, later], takeover: from(AT) });
  await renderScreens(memory.api, routes(memory, "takeover"));
  expect(await screen.findByTestId("takeover")).toBeOnTheScreen();
  expect(screen.getAllByTestId("account-notice")).toHaveLength(1);
  expect(screen.queryByTestId("push-offer")).toBeNull();
});

it("tells a device from before the way back at its start, whatever the hub says of its key", async () => {
  const memory = memoryApi({
    devices: [own],
    replacements: { kept: [], endedAt: null, recoveredAt: AT },
  });
  memory.queue("readDevices", refused({ kind: "unreachable" }));
  await renderScreens(memory.api, routes(memory));
  expect(onStopped).toHaveBeenLastCalledWith({ kind: "recovered", at: AT });
  await toFront();
  expect(onStopped).toHaveBeenLastCalledWith({ kind: "recovered", at: AT });
});

describe("the page of a device from before a way back by mail", () => {
  const signOut = jest.fn();
  beforeEach(() => signOut.mockClear());

  async function open(holdsMessages: () => Promise<boolean>) {
    const api = { ...memoryApi().api, holdsMessages };
    const state = {
      ...({ status: "signed_in", record: "r", account: "a", step: "done" } as const),
      ...{ api, storageKept: null, phraseDue: false, busy: null, problem: null },
    };
    await renderScreens(api, {
      index: () => (
        <StoppedDevice stopped={{ kind: "recovered", at: AT }} state={state} signOut={signOut} />
      ),
    });
    expect(
      screen.getByText(/^Your account got a new key by email on January 15, 2027, /),
    ).toBeOnTheScreen();
    expect(screen.getByText(en["stopped.recoveredHelp"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["replace.title"] })).toBeNull();
  }

  it.each([
    ["it holds messages", async () => true],
    ["nobody knows whether it does", () => Promise.reject(new Error("the storage is gone"))],
  ])(
    "says that they may be the last copy, and asks before the sign-out, if %s",
    async (_, holds) => {
      await open(holds);
      expect(screen.getByText(en["stopped.lastMessages"])).toBeOnTheScreen();
      await press("account.signOut");
      expect(screen.getByText(en["stopped.confirmMessages"])).toBeOnTheScreen();
      await press("common.cancel");
      expect(signOut).not.toHaveBeenCalled();
      await press("account.signOut");
      await press("account.signOut");
      expect(signOut).toHaveBeenCalledTimes(1);
    },
  );

  it("signs out at once if it holds none", async () => {
    await open(async () => false);
    expect(screen.queryByText(en["stopped.lastMessages"])).toBeNull();
    await press("account.signOut");
    expect(signOut).toHaveBeenCalledTimes(1);
  });
});
