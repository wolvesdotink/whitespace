// The notice that somebody asked by mail to take over the account: it stays
// until the hub says that nobody does any more, and any device can stop it.
// And what a device from before says once somebody did take it over.

import type { Conversation, MessageLine } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { AppState } from "react-native";
import { AccountNotices } from "../devices/AccountNotices";
import { DevicesScreen } from "../devices/DevicesScreen";
import type { Replacements } from "../devices/devices";
import { StoppedDevice } from "../devices/StoppedDevice";
import type { Takeover } from "../devices/takeover";
import { NO_PUSH } from "../push/push";
import type { AccountApi } from "../session/controller";
import { inSentence } from "../testing/fixtures";
import { deferred, memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";
import { noMessages } from "../testing/noMessages";
import { renderScreens } from "../testing/screens";

jest.mock("../messages/offered", () => ({ MESSAGES_OFFERED: true }));

const en = MESSAGES.en;
/** January 15, 2027, 08:00 UTC. */
const AT = 1_800_000_000;
const DAY = 86_400;
const ADA = "e".repeat(32);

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

const routes = ({ api }: { api: AccountApi }, only?: "takeover") => ({
  index: () => (
    <AccountNotices api={api} {...(only && { only })} onShown={() => {}} onStopped={onStopped} />
  ),
  inbox: () => <AccountNotices api={api} onShown={() => {}} onStopped={onStopped} />,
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

it("goes with It was me, but not from the page of the devices, and not for the next one", async () => {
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

it("is back after It was me with each reminder of the hub, where a press on the push leads", async () => {
  const memory = memoryApi({ devices: [own], takeover: from(AT) });
  let pushed: Parameters<AccountApi["push"]["listen"]>[0] = () => {};
  const push: AccountApi["push"] = {
    ...NO_PUSH,
    listen: (hears) => {
      pushed = hears;
      return () => {};
    },
  };
  const api = { ...memory.api, push };
  await renderScreens(api, routes({ api }));
  for (const day of [7, 13, 14]) {
    await screen.findByTestId("takeover");
    await press("wayBack.mine");
    jest.setSystemTime((AT + day * DAY - 1) * 1000);
    await toFront();
    expect(notice()).toBeNull();
    jest.setSystemTime((AT + day * DAY) * 1000);
    await act(async () => pushed("pressed"));
    expect(screen).toHavePathname("/inbox");
    expect(notice()).toBeOnTheScreen();
  }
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

it("keeps that the way back itself ended the device, also after a look that does not say so", async () => {
  const known = { kept: [], endedAt: null, recoveredAt: AT };
  const memory = memoryApi({ devices: [own] });
  const first = deferred<{ ok: true; value: Replacements }>();
  memory.queue("readReplacements", first.promise, { ok: true, value: known });
  await renderScreens(memory.api, routes(memory));
  await toFront();
  await act(async () => first.resolve({ ok: true, value: { ...known, endedByWayBack: true } }));
  expect(onStopped).toHaveBeenLastCalledWith({ kind: "recovered", at: AT, reads: true });
  const before = memory.requests.length;
  await toFront();
  expect(onStopped).toHaveBeenLastCalledWith({ kind: "recovered", at: AT, reads: true });
  expect(memory.requests.slice(before)).toEqual([]);
});

it("tells a device from before the way back at its start, whatever the hub says of its key", async () => {
  const memory = memoryApi({
    devices: [own],
    replacements: { kept: [], endedAt: null, recoveredAt: AT },
  });
  memory.queue("readDevices", refused({ kind: "unreachable" }));
  const readPush: AccountApi["readPush"] = () => {
    memory.requests.push("GET /notifications/push");
    return memory.api.readPush();
  };
  const push: AccountApi["push"] = { ...NO_PUSH, permission: async () => "default" };
  const api = { ...memory.api, push, readPush };
  await renderScreens(api, routes({ ...memory, api }));
  expect(onStopped).toHaveBeenLastCalledWith({ kind: "recovered", at: AT, reads: false });
  expect(memory.requests).toContain("GET /notifications/push");
  const before = memory.requests.length;
  await toFront();
  expect(onStopped).toHaveBeenLastCalledWith({ kind: "recovered", at: AT, reads: false });
  expect(memory.requests.slice(before)).toEqual([]);
});

describe("the page of a device from before a way back by mail", () => {
  const signOut = jest.fn();
  beforeEach(() => signOut.mockClear());

  async function open(
    holdsMessages: () => Promise<boolean>,
    reads = false,
    more: Partial<AccountApi> = {},
  ) {
    const ada = { ...profileOf(ADA, "ada", "Ada Example"), picture: `01${"4".repeat(64)}` };
    const memory = memoryApi({ profiles: new Map([[ADA, ada]]) });
    const api = { ...memory.api, holdsMessages, ...more };
    const state = {
      ...({ status: "signed_in", record: "r", account: "a", step: "done" } as const),
      ...{ api, storageKept: null, phraseDue: false, busy: null, problem: null },
    };
    await renderScreens(api, {
      index: () => (
        <StoppedDevice
          stopped={{ kind: "recovered", at: AT, reads }}
          state={state}
          signOut={signOut}
        />
      ),
    });
    expect(
      screen.getByText(/^Your account got a new key by email on January 15, 2027, /),
    ).toBeOnTheScreen();
    expect(screen.getByText(en["stopped.recoveredHelp"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["replace.title"] })).toBeNull();
    return memory;
  }

  const read = () => screen.queryByRole("button", { name: en["stopped.readMessages"] });

  it("shows its messages for reading alone, and signs nothing for it", async () => {
    const common = { state: "open", at: AT, unread: true, group: null } as const;
    const chat: Conversation = { ...common, id: "1".repeat(64), with: ADA, lines: 3 };
    const said = { kind: "message", id: null, at: AT, replyTo: null } as const;
    const photo = {
      ...{ content_id: `01${"2".repeat(64)}`, key: "3".repeat(64), size: 9 },
      ...{ media_type: "image/png", locations: ["https://photos.example/1"] },
    };
    const lines: MessageLine[] = [
      { ...said, account: ADA, text: "See you on Monday.", state: "received" },
      { ...said, account: ADA, text: "The garden.", state: "received", photo },
      { ...said, account: OWN, text: "I am late.", state: "waiting" },
    ];
    const asks = jest.fn();
    const messages = {
      ...noMessages,
      conversations: [chat],
      lines: async (_: string, from: number, to: number) => lines.slice(from - 1, to),
      sync: async () => asks("sync"),
      seen: async () => asks("seen"),
      uploadPhotos: async () => asks("uploadPhotos") ?? [],
      openPhoto: async () => asks("openPhoto") ?? { ok: false, reason: "damaged" },
      backup: { ...noMessages.backup, run: async () => asks("backup") },
    };
    const { requests } = await open(async () => true, true, {
      openMessages: async () => messages,
    });
    const before = requests.length;
    await press("stopped.readMessages");
    expect(screen.getByText(en["messages.kept.only"])).toBeOnTheScreen();
    const name = `Read: ${inSentence("Ada Example")}`;
    await fireEvent.press(await screen.findByRole("button", { name }));
    expect(await screen.findByText("See you on Monday.")).toBeOnTheScreen();
    expect(screen.getByText(en["messages.photo.notHere"])).toBeOnTheScreen();
    // What waited never goes out, and nothing can be written.
    expect(screen.getByText(/Whitespace did not confirm this message/)).toBeOnTheScreen();
    expect(screen.queryByTestId("message-text")).toBeNull();
    await act(() => jest.advanceTimersByTimeAsync(10 * 60_000));
    expect(asks).not.toHaveBeenCalled();
    expect(requests.slice(before).filter((one) => !one.startsWith("unsigned GET "))).toEqual([]);

    await press("common.back");
    expect(screen.getByRole("button", { name })).toBeOnTheScreen();
    await press("common.back");
    expect(read()).toBeOnTheScreen();
  });

  it.each([
    ["something else may have ended the device", async () => true, false],
    ["it holds none", async () => false, true],
    ["nobody knows whether it holds any", () => Promise.reject(new Error("gone")), true],
  ])("offers no messages to read if %s", async (_, holds, reads) => {
    await open(holds, reads);
    expect(read()).toBeNull();
  });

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
