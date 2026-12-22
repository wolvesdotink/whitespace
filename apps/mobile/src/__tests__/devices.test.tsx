// The notice of a sign-in: which devices it is about, and that it stays
// until the person dismisses it on this device.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { AppState } from "react-native";
import { AccountNotices } from "../devices/AccountNotices";
import { type Device, noticeOf } from "../devices/devices";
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
  ended: null,
  ...more,
});
const own = device("own", AT, { own: true });

it.each<[string, Device[], string[], string[]]>([
  ["this device's own sign-in", [own], [], []],
  ["a device that was there before this one", [own, device("a", AT - 1)], [], []],
  ["a device of the same second", [own, device("a", AT)], [], ["a"]],
  [
    "a later device that signed out again",
    [own, device("a", AT + 1, { ended: { at: AT + 2, signedOut: true } })],
    [],
    ["a"],
  ],
  ["a dismissed device", [own, device("a", AT + 1), device("b", AT + 2)], ["a"], ["b"]],
  ["a list without this device", [device("a", AT + 1)], [], []],
])("the notice of %s names the right keys", (_, devices, dismissed, ids) => {
  expect(noticeOf(devices, dismissed)?.ids ?? []).toEqual(ids);
});

it("tells of a sign-in found when the app comes to the front, until it is dismissed for good", async () => {
  const listen = jest.spyOn(AppState, "addEventListener");
  const storage = memoryStorage();
  const memory = memoryApi({ devices: [own] }, { storage });
  const routes = {
    index: () => <AccountNotices api={memory.api} />,
    "signed-in-devices": () => null,
  };
  const { unmount } = await renderScreens(memory.api, routes);
  expect(screen.queryByTestId("account-notice")).toBeNull();
  memory.world.devices.push(device("a", AT + DAY));
  await act(async () => {
    for (const [, changed] of listen.mock.calls) changed("active");
  });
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
  listen.mockRestore();
});
