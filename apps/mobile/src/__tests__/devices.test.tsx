// The notice of a sign-in: which devices it is about, and that it stays
// until the person dismisses it on this device.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { AppState, Linking } from "react-native";
import { AccountNotices } from "../devices/AccountNotices";
import { DevicesScreen } from "../devices/DevicesScreen";
import { type Device, noticeOf } from "../devices/devices";
import { PushControl } from "../push/PushControl";
import { NO_PUSH, type PushMessage } from "../push/push";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { memoryApi } from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const AT = 1_800_000_000;
const DAY = 86_400;

const device = (id: string, signedInAt: number, more: Partial<Device> = {}): Device => ({
  id,
  own: false,
  signedInAt,
  newUntil: null,
  endedAt: null,
  ...more,
});
const own = device("own", AT, { own: true });

it.each<[string, Device[], string[], string[]]>([
  ["this device's own sign-in", [own], [], []],
  ["a device that was there before this one", [own, device("a", AT - 1)], [], []],
  ["a device of the same second", [own, device("a", AT)], [], ["a"]],
  [
    "a later device that signed out again",
    [own, device("a", AT + 1, { endedAt: AT + 2 })],
    [],
    ["a"],
  ],
  ["a dismissed device", [own, device("a", AT + 1), device("b", AT + 2)], ["a"], ["b"]],
  ["a list without this device", [device("a", AT + 1)], [], []],
])("the notice of %s names the right keys", (_, devices, dismissed, ids) => {
  expect(noticeOf(devices, dismissed)?.ids ?? []).toEqual(ids);
});

/** Brings the app to the front. The Jest preset records who listens for it. */
const toFront = () =>
  act(async () => {
    for (const [, changed] of jest.mocked(AppState.addEventListener).mock.calls) changed("active");
  });

it("tells of a sign-in found when the app comes to the front, until it is dismissed for good", async () => {
  const storage = memoryStorage();
  const memory = memoryApi({ devices: [own] }, { storage });
  const routes = {
    index: () => <AccountNotices api={memory.api} onShown={() => {}} />,
    "signed-in-devices": () => null,
  };
  const { unmount } = await renderScreens(memory.api, routes);
  expect(screen.queryByTestId("account-notice")).toBeNull();
  memory.world.devices.push(device("a", AT + DAY));
  await toFront();
  expect(
    screen.getByText(
      "Someone signed in to your account with your recovery words on January 16, 2027.",
    ),
  ).toBeOnTheScreen();
  expect(screen.getByText(en["devices.limits"])).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["devices.dismiss"] }));
  expect(screen.queryByTestId("account-notice")).toBeNull();
  await unmount();

  // The next start, with one more sign-in, tells only of that one.
  memory.world.devices.push(device("b", AT + 2 * DAY));
  await renderScreens(memory.api, routes);
  expect(await screen.findByText(/recovery words on January 17, 2027\.$/)).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("link", { name: en["devices.title"] }));
  expect(screen).toHavePathname("/signed-in-devices");
});

it("tells of a sign-in that the page does not show yet, and shows it with the rest", async () => {
  // The page shows the devices that act first.
  const acting = Array.from({ length: 50 }, (_, n) => device(`old-${n}`, AT - 1 - n));
  const ended = device("a", AT + DAY, { endedAt: AT + 2 * DAY });
  const memory = memoryApi({ devices: [own, ...acting, ended] });
  const list = () => (
    <>
      <AccountNotices api={memory.api} onShown={() => {}} />
      <DevicesScreen api={memory.api} />
    </>
  );
  await renderScreens(memory.api, { "signed-in-devices": list }, "/signed-in-devices");
  expect(await screen.findByTestId("account-notice")).toBeOnTheScreen();
  expect(screen.getAllByTestId("device")).toHaveLength(50);
  await fireEvent.press(screen.getByRole("button", { name: en["devices.more"] }));
  expect(await screen.findByText(/^No longer signed in since/)).toBeOnTheScreen();
  expect(screen.getAllByTestId("device")).toHaveLength(52);
});

it("follows the browser's settings when the app comes to the front", async () => {
  let permission: NotificationPermission = "denied";
  const api: AccountApi = {
    ...memoryApi({ devices: [own] }).api,
    readPush: async () => ({ ok: true, value: { kinds: [], application_server_key: "k" } }),
    push: { ...NO_PUSH, permission: async () => permission },
  };
  const index = () => (
    <>
      <AccountNotices api={api} onShown={() => {}} />
      <PushControl push={storesFor(api).push} />
    </>
  );
  await renderScreens(api, { index });
  expect(await screen.findByText(en["push.denied"])).toBeOnTheScreen();
  // The phone asks no second time, so this is the only way out.
  const settings = jest.spyOn(Linking, "openSettings").mockResolvedValue();
  await fireEvent.press(screen.getByRole("button", { name: en["push.settings"] }));
  expect(settings).toHaveBeenCalledTimes(1);
  permission = "default";
  await toFront();
  expect(screen.queryByText(en["push.denied"])).toBeNull();
  expect(screen.getAllByRole("button", { name: en["push.turnOn"] })).not.toHaveLength(0);
});

it("reads an open list again when the person presses the notification", async () => {
  let press: (message: PushMessage) => void = () => {};
  const memory = memoryApi({ devices: [own] });
  const push = {
    ...NO_PUSH,
    listen: (onMessage: typeof press) => {
      press = onMessage;
      return () => {};
    },
  };
  const api = { ...memory.api, push };
  const list = () => <AccountNotices api={api} onShown={() => {}} />;
  await renderScreens(api, { "signed-in-devices": list }, "/signed-in-devices");
  memory.world.devices.push(device("a", AT + 1));
  await act(async () => press("open_devices"));
  expect(await screen.findByTestId("account-notice")).toBeOnTheScreen();
});
