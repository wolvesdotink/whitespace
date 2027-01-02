// The notices about the account's keys: what each is about, that it stays
// until the person dismisses it on this device, and the block of a device.

import type { OpenedPasskey } from "@whitespace/crypto/passkey";
import { MESSAGES } from "@whitespace/i18n";
import { router, Stack, useLocalSearchParams } from "expo-router";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { AppState, Linking, Text } from "react-native";
import { AccountNotices } from "../devices/AccountNotices";
import { DevicesScreen } from "../devices/DevicesScreen";
import { blockableFrom, type Device, noticesOf } from "../devices/devices";
import { ReplaceWords } from "../devices/ReplaceWords";
import { useRead } from "../money/useRead";
import { storedWish } from "../passkeys/wish";
import { PushControl } from "../push/PushControl";
import { NO_PUSH, type PushMessage } from "../push/push";
import type { AccountApi, Outcome } from "../session/controller";
import type { ScreenLock } from "../session/screenLock";
import { storesFor } from "../state/accountStores";
import { type Page, PagedList } from "../state/pagedList";
import { deferred, memoryApi, OWN, refused, requestFrom } from "../testing/memoryApi";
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
  pausedUntil: null,
  endedAt: null,
  ...more,
});
const own = device("own", AT, { own: true });

const passkey = {
  id: "p",
  credentialId: new Uint8Array([7]),
  name: "iPhone",
  madeAt: AT,
  opened: true,
  takenAt: AT,
  takenBy: null,
};

const onStopped = jest.fn();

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
  [
    "blocked devices, and one signed out since",
    [
      own,
      device("a", AT - 1, { pausedUntil: AT + DAY }),
      device("b", AT - 1, { pausedUntil: AT + DAY }),
      device("c", AT - 1, { pausedUntil: AT + DAY, endedAt: AT + DAY }),
    ],
    [`blocked:a:${AT + DAY}`, `blocked:b:${AT}`],
    [`blocked:b:${AT + DAY}`],
  ],
])("the notice of %s names the right keys", (_, devices, dismissed, ids) => {
  expect(noticesOf(devices, null, dismissed).flatMap((notice) => notice.ids)).toEqual(ids);
});

it.each<[string, Device, Partial<Device>, number | null]>([
  ["a new one before it", device("b", AT - 1, { newUntil: 8 }), { newUntil: 9 }, 8],
  ["one of the same second", device("a", AT, { newUntil: 9 }), { newUntil: 9 }, 9],
  ["one after it", device("z", AT, { newUntil: AT + DAY }), { newUntil: 9 }, null],
  ["one that is not new", device("b", AT - 1), { newUntil: 9 }, null],
  ["one before it, once it is not new", device("b", AT - 1, { newUntil: AT + DAY }), {}, null],
])("a device can block %s from the right time", (_, other, mine, from) => {
  expect(blockableFrom(other, { ...own, ...mine })).toBe(from);
});

/** A screen that reads something of its own. */
function Reads({ read }: { read: () => Promise<Outcome<string>> }) {
  const [answer] = useRead(read);
  return <Text>{answer?.ok ? answer.value : "Refused"}</Text>;
}

/** Brings the app to the front. The Jest preset records who listens for it. */
const toFront = () =>
  act(async () => {
    for (const [, changed] of jest.mocked(AppState.addEventListener).mock.calls) changed("active");
  });

it("tells of a sign-in found when the app comes to the front, until it is dismissed for good", async () => {
  const storage = memoryStorage();
  const memory = memoryApi({ devices: [own] }, { storage });
  const routes = {
    index: () => <AccountNotices api={memory.api} onShown={() => {}} onStopped={onStopped} />,
    "signed-in-devices": () => null,
  };
  const { unmount } = await renderScreens(memory.api, routes);
  expect(screen.queryByTestId("account-notice")).toBeNull();
  memory.world.devices.push(device("a", AT + DAY));
  await toFront();
  expect(
    screen.getByText("Someone signed in to your account on January 16, 2027."),
  ).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["devices.dismiss"] }));
  expect(screen.queryByTestId("account-notice")).toBeNull();
  await unmount();

  // The next start, with one more sign-in, tells only of that one.
  memory.world.devices.push(device("b", AT + 2 * DAY));
  await renderScreens(memory.api, routes);
  expect(await screen.findByText(/^Someone signed in .* on January 17, 2027\.$/)).toBeOnTheScreen();
});

it("says that the terms changed, with the way to them, until each version is dismissed", async () => {
  const storage = memoryStorage();
  const memory = memoryApi({ devices: [own], changedTerms: ["en2", "de2"] }, { storage });
  const routes = {
    index: () => <AccountNotices api={memory.api} onShown={() => {}} onStopped={onStopped} />,
    "legal-texts/[document]": () => null,
  };
  const { unmount } = await renderScreens(memory.api, routes);
  expect(await screen.findByText(en["legal.termsChanged"])).toBeOnTheScreen();
  expect(screen.queryByTestId("push-offer")).toBeNull();
  await fireEvent.press(screen.getByRole("button", { name: en["devices.dismiss"] }));
  expect(screen.queryByTestId("terms-notice")).toBeNull();
  await unmount();

  // The next start says nothing of the same version, and tells of the next
  // beside what else there is to tell.
  await renderScreens(memory.api, routes);
  await toFront();
  expect(screen.queryByTestId("terms-notice")).toBeNull();
  memory.world.changedTerms = ["en3"];
  memory.world.devices = [own, device("a", AT + 1)];
  await toFront();
  expect(await screen.findByTestId("account-notice")).toBeOnTheScreen();
  await fireEvent.press(await screen.findByRole("link", { name: en["legal.terms"] }));
  expect(screen).toHavePathname("/legal-texts/terms");
});

it("someone else's device is blocked with the words, and the app says so until new words", async () => {
  const storage = memoryStorage();
  const recent = { ...own, newUntil: AT + 14 * DAY };
  const memory = memoryApi({ devices: [recent, device("a", AT + 1)] }, { storage });
  const notices = () => (
    <AccountNotices api={memory.api} onShown={() => {}} onStopped={onStopped} />
  );
  // The page of the new key, which this device cannot make yet.
  memory.api.replacement.prepare = async () => ({ kind: "too_new", until: AT + 14 * DAY });
  const page = () => {
    const { without } = useLocalSearchParams<{ without: string }>();
    return (
      <>
        {notices()}
        <ReplaceWords api={memory.api} leave={() => {}} without={without?.split(",") ?? []} />
      </>
    );
  };
  const routes = { index: notices, "new-recovery-words": page };
  const { unmount } = await renderScreens(memory.api, routes);
  await fireEvent.press(await screen.findByRole("button", { name: en["devices.someoneElse"] }));
  expect(
    await screen.findByText(
      /^Block the device that signed in on January 15, 2027, .*\? It can then/,
    ),
  ).toBeOnTheScreen();
  const confirm = () => fireEvent.press(screen.getByRole("button", { name: en["devices.block"] }));
  memory.queue("blockDevice", refused({ kind: "sign_in", why: "other_root_key" }));
  await fireEvent.changeText(screen.getByTestId("phrase"), "other words");
  await confirm();
  expect(await screen.findByText(en["signIn.error.other_root_key"])).toBeOnTheScreen();
  await fireEvent.changeText(screen.getByTestId("phrase"), "the words");
  await confirm();
  expect(await screen.findByText(/^Blocked, and signed out for good from/)).toBeOnTheScreen();
  expect(memory.requests).toContain("block a with the words");
  // Neither the sign-in nor the own block shows as a notice.
  expect(screen.queryByTestId("account-notice")).toBeNull();
  await unmount();

  const next = await renderScreens(memory.api, routes);
  expect(await screen.findByText(/^Somebody else .* from January 29, 2027/)).toBeOnTheScreen();
  // Once this device is not new any more, it leads to new words.
  memory.world.devices = memory.world.devices.map((d) => ({ ...d, newUntil: null }));
  await toFront();
  await fireEvent.press(screen.getByRole("link", { name: en["replace.title"] }));
  expect(screen).toHavePathname("/new-recovery-words");
  await next.unmount();
  memory.world.replacements = { kept: [AT + DAY], endedAt: null, recoveredAt: null };
  await renderScreens(memory.api, routes);
  expect(await screen.findByText(/^Your account got a new key on/)).toBeOnTheScreen();
  expect(screen.queryByTestId("someone-else")).toBeNull();
});

/** The page of a device that still holds the key, with the block of another one open. */
async function blocking(screenLock?: ScreenLock) {
  const memory = memoryApi({
    ...{ devices: [own, device("a", AT + 1)], passkeys: [], holdsRootKey: true },
  });
  const api = { ...memory.api, ...(screenLock && { screenLock }) };
  await renderScreens(api, { index: () => <DevicesScreen api={api} /> });
  await fireEvent.press(await screen.findByRole("button", { name: en["devices.block"] }));
  const isAsked = () => screen.getByTestId("confirm-question");
  await waitFor(() =>
    expect(screen.getByRole("button", { name: en["devices.block"] })).toBeEnabled(),
  );
  const yes = () => fireEvent.press(screen.getByRole("button", { name: en["devices.block"] }));
  return { memory, isAsked, yes };
}

const unlocked = { isMissing: () => false } as ScreenLock;
it.each<[string, ScreenLock | undefined]>([
  ["a browser, whose question says that nothing asks who sits there", undefined],
  ["a phone, whose lock asks", unlocked],
])("a device is blocked with the key that this one holds: %s", async (_, lock) => {
  const { memory, isAsked, yes } = await blocking(lock);
  expect(isAsked()).toHaveTextContent(/^Block the device that signed in on January 15, 2027, /);
  const says = screen.queryByText(new RegExp(`${en["devices.blockHere"]}$`)) !== null;
  expect(says).toBe(lock === undefined);
  expect(screen.queryByTestId("phrase")).toBeNull();
  await yes();
  expect(await screen.findByText(/^Blocked, and signed out for good from/)).toBeOnTheScreen();
  expect(memory.requests).toContain("block a with the key it holds");
});

it("a block waits until this device knows whether something opens the account", async () => {
  const listed = deferred<Outcome<never>>();
  const memory = memoryApi({
    ...{ devices: [own, device("a", AT + 1)], passkeys: [], holdsRootKey: true },
  });
  memory.queue("readPasskeys", listed.promise);
  await renderScreens(memory.api, { index: () => <DevicesScreen api={memory.api} /> });
  await fireEvent.press(await screen.findByRole("button", { name: en["devices.block"] }));
  expect(screen.getByRole("button", { name: en["devices.block"] })).toBeDisabled();
  expect(screen.queryByTestId("phrase")).toBeNull();
  await act(async () => listed.resolve(refused({ kind: "unreachable" })));
  // It cannot know, so it asks for more than its own key.
  const touch = await screen.findByRole("button", { name: en["devices.blockPasskey"] });
  expect(touch).toBeEnabled();
});

it("a block goes on with the words where another tab let the key go meanwhile", async () => {
  const { memory, yes } = await blocking();
  memory.queue("blockDevice", refused({ kind: "passkey", why: "key_gone" }));
  await yes();
  await act(async () => memory.forgetKey());
  expect(screen.getByText(en["passkey.error.key_gone"])).toBeOnTheScreen();
  await fireEvent.changeText(await screen.findByTestId("phrase"), "the words");
  await yes();
  expect(await screen.findByText(/^Blocked, and signed out for good from/)).toBeOnTheScreen();
  expect(memory.requests).toContain("block a with the words");
});

it("a device is blocked with a passkey, or with the words by who asks for them", async () => {
  const other = device("a", AT + 1);
  const passkeyRequests = [requestFrom(other, new Uint8Array([9]))];
  const memory = memoryApi({ devices: [own, other], passkeys: [passkey], passkeyRequests });
  const { api } = memory;
  const { passkeys } = storesFor(api);
  await passkeys.load();
  const use = jest.spyOn(api.passkeys, "use");
  await renderScreens(api, { index: () => <DevicesScreen api={api} /> });
  await fireEvent.press(await screen.findByRole("button", { name: en["devices.block"] }));
  expect(screen.queryByTestId("phrase")).toBeNull();
  const touch = () => screen.getByRole("button", { name: en["devices.blockPasskey"] });
  memory.queue("usePasskey", refused({ kind: "passkey", why: "dismissed" }));
  await fireEvent.press(touch());
  expect(await screen.findByText(en["passkey.error.dismissed"])).toBeOnTheScreen();
  expect(memory.requests.filter((sent) => sent.startsWith("block"))).toEqual([]);

  // The words are for somebody whose passkey is somewhere else.
  await fireEvent.press(screen.getByRole("button", { name: en["passkey.words"] }));
  expect(await screen.findByTestId("phrase")).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["common.cancel"] }));
  await fireEvent.press(await screen.findByRole("button", { name: en["devices.block"] }));
  await fireEvent.press(touch());
  expect(await screen.findByText(/^Blocked, and signed out for good from/)).toBeOnTheScreen();
  expect(use).toHaveBeenLastCalledWith([passkey]);
  expect(memory.requests).toContain("block a with a passkey");
  // The notice of what it asked for goes by this list.
  await waitFor(() => expect(passkeys.getSnapshot().meta?.requests).toEqual([]));
});

it.each([
  ["the words are asked for", null],
  ["the page is left", () => router.replace("/account")],
  // The page stays in its place under the one that came.
  ["another page came over this one", () => router.push("/account")],
])("a passkey that comes after %s blocks nothing", async (_, leave) => {
  const memory = memoryApi({ devices: [own, device("a", AT + 1)], passkeys: [passkey] });
  const { api } = memory;
  const late = deferred<Outcome<OpenedPasskey>>();
  memory.queue("usePasskey", late.promise);
  await renderScreens(api, {
    _layout: () => <Stack screenOptions={{ headerShown: false }} />,
    index: () => <DevicesScreen api={api} />,
    account: () => null,
  });
  await fireEvent.press(await screen.findByRole("button", { name: en["devices.block"] }));
  await fireEvent.press(screen.getByRole("button", { name: en["devices.blockPasskey"] }));
  expect(screen.getByRole("button", { name: en["passkey.busy"] })).toBeDisabled();
  if (leave !== null) await act(leave);
  else await fireEvent.press(screen.getByRole("button", { name: en["passkey.words"] }));
  const used = {
    ok: true,
    id: new Uint8Array(),
    account: null,
    secret: new Uint8Array(32),
  } as const;
  await act(async () => late.resolve({ ok: true, value: used }));
  if (leave === null) {
    expect(screen.getByTestId("phrase")).toBeEnabled();
    expect(screen.queryByText(en["passkey.error.dismissed"])).toBeNull();
  }
  expect(memory.requests.filter((sent) => sent.startsWith("block"))).toEqual([]);
});

it.each([
  // The sheet offers what there is, and the account decides.
  ["while the list of passkeys is still being read", new Promise<never>(() => {}), null],
  [
    "after the list could not be read, which it tries again",
    refused({ kind: "unreachable" }),
    [passkey],
  ],
])("a passkey blocks a device also %s", async (_, answer, among) => {
  const memory = memoryApi({ devices: [own, device("a", AT + 1)], passkeys: [passkey] });
  const { api } = memory;
  memory.queue("readPasskeys", answer);
  const read = storesFor(api).passkeys.load();
  if (among !== null) await read;
  const use = jest.spyOn(api.passkeys, "use");
  await renderScreens(api, { index: () => <DevicesScreen api={api} /> });
  await fireEvent.press(await screen.findByRole("button", { name: en["devices.block"] }));
  await fireEvent.press(screen.getByRole("button", { name: en["devices.blockPasskey"] }));
  expect(await screen.findByText(/^Blocked, and signed out for good from/)).toBeOnTheScreen();
  expect(use).toHaveBeenLastCalledWith(among);
});

it("two presses at once open one sheet", async () => {
  const memory = memoryApi({ devices: [own, device("a", AT + 1)], passkeys: [passkey] });
  const { api } = memory;
  const use = jest.spyOn(api.passkeys, "use");
  await renderScreens(api, { index: () => <DevicesScreen api={api} /> });
  await fireEvent.press(await screen.findByRole("button", { name: en["devices.block"] }));
  const touch = screen.getByRole("button", { name: en["devices.blockPasskey"] });
  // The page draws nothing between the two.
  await act(async () => void (await Promise.all([fireEvent.press(touch), fireEvent.press(touch)])));
  expect(await screen.findByText(/^Blocked, and signed out for good from/)).toBeOnTheScreen();
  expect(use).toHaveBeenCalledTimes(1);
});

it.each([
  ["a device that is not new ends the pause of another one", null, 1],
  ["a new device cannot end a pause", AT + 14 * DAY, 0],
])("%s", async (_, newUntil, buttons) => {
  const paused = device("a", AT + 1, { pausedUntil: AT + DAY });
  const { api } = memoryApi({ devices: [{ ...own, newUntil }, paused] });
  await renderScreens(api, { index: () => <DevicesScreen api={api} /> });
  await screen.findByText(/^Blocked, and signed out for good from/);
  expect(screen.queryAllByRole("button", { name: en["devices.block"] })).toHaveLength(buttons);
});

it("keeps a notice that the person answers before the replacements are read", async () => {
  const recent = { ...own, newUntil: AT + 14 * DAY };
  const memory = memoryApi({ devices: [recent, device("a", AT + 1)] });
  memory.world.replacements = { kept: [AT - DAY], endedAt: null, recoveredAt: null };
  memory.queue("readReplacements", refused({ kind: "unreachable" }));
  const page = () => <AccountNotices api={memory.api} onShown={() => {}} onStopped={onStopped} />;
  await renderScreens(memory.api, { index: page, "new-recovery-words": () => null });
  const answer = async () =>
    fireEvent.press(await screen.findByRole("button", { name: en["devices.someoneElse"] }));
  await answer();
  await act(() => router.back());
  await toFront();
  await answer();
  // The older replacement did not take the words from them.
  expect(memory.api.dismissedStorage().read()).toEqual(["a", `someone:${AT - DAY}`]);
});

it("says that the words were replaced to a device they signed out", async () => {
  const replacements = { kept: [], endedAt: AT + DAY, recoveredAt: null };
  const memory = memoryApi({ devices: [own], replacements });
  memory.queue("readDevices", refused({ kind: "device_not_accepted" }));
  const index = () => <AccountNotices api={memory.api} onShown={() => {}} onStopped={onStopped} />;
  await renderScreens(memory.api, { index });
  await waitFor(() =>
    expect(onStopped).toHaveBeenLastCalledWith({ kind: "ended", replaced: true }),
  );
  onStopped.mockClear();
  memory.queue("readDevices", refused({ kind: "unreachable" }));
  await toFront();
  expect(onStopped).not.toHaveBeenCalledWith(null);
});

it("reads again what a screen of its own asked for, once the block of this device is over", async () => {
  const memory = memoryApi({ devices: [{ ...own, pausedUntil: AT + DAY }] });
  const { devices, storyDraft } = storesFor(memory.api);
  const paused = refused({ kind: "device_paused" });
  const read = jest.fn(async (): Promise<Outcome<string>> => ({ ok: true, value: "Read" }));
  const page = jest.fn(async (): Promise<Outcome<Page<{ id: string }>>> => paused);
  page.mockResolvedValueOnce({ ok: true, value: { items: [{ id: "a" }], nextCursor: "b" } });
  read.mockResolvedValueOnce(paused);
  const list = new PagedList(page);
  await list.load();
  await list.loadMore();
  memory.queue("publishStory", paused);
  storyDraft.setText("Kept");
  await storyDraft.publish(null, { set: () => {} });
  expect(storyDraft.getSnapshot().status).toMatchObject({ problem: { kind: "device_paused" } });
  await renderScreens(memory.api, { index: () => <Reads read={read} /> });
  await screen.findByText("Refused");
  await act(() => devices.refresh());
  expect(read).toHaveBeenCalledTimes(1);

  memory.world.devices = [own];
  page.mockResolvedValueOnce({ ok: true, value: { items: [{ id: "b" }], nextCursor: null } });
  await act(() => devices.refresh());
  expect(await screen.findByText("Read")).toBeOnTheScreen();
  expect(list.getSnapshot().items).toEqual([{ id: "a" }, { id: "b" }]);
  expect(storyDraft.getSnapshot()).toMatchObject({ text: "Kept", status: { problem: null } });
  await act(() => devices.refresh());
  expect(read).toHaveBeenCalledTimes(2);
});

it("asks again for the likes, the follow and the block of a page once the block of this device is over", async () => {
  const memory = memoryApi({ devices: [{ ...own, pausedUntil: AT + DAY }] });
  const { devices, likes, followStore, blockStore } = storesFor(memory.api);
  const paused = refused({ kind: "device_paused" });
  const states = () => [likes.get("p"), followStore.get("b"), blockStore.get("b")];
  memory.queue("readLikes", paused);
  memory.queue("readFollow", paused);
  memory.queue("readBlock", paused);
  likes.show({}, ["p"]);
  followStore.watch("b");
  blockStore.watch("b");
  const problem = { kind: "device_paused" };
  await waitFor(() => expect(states()).toMatchObject([{ problem }, { problem }, { problem }]));
  await devices.refresh();
  expect(states()).toMatchObject([{ problem }, { problem }, { problem }]);

  memory.world.devices = [own];
  await devices.refresh();
  const off = { kind: "ready", on: false, problem: null };
  await waitFor(() => expect(states()).toMatchObject([off, off, off]));

  // What it refused to change says so no more, and stays as it was.
  memory.queue("setLike", paused);
  memory.queue("setFollow", paused);
  memory.queue("setBlock", paused);
  likes.toggle("p");
  await followStore.change("b", true);
  await blockStore.change("b", true);
  await waitFor(() => expect(states()).toMatchObject([{ problem }, { problem }, { problem }]));
  await devices.refresh();
  expect(states()).toMatchObject([off, off, off]);
});

it("takes back what a block of this device refused, once the hub says that the block is over", async () => {
  const paused = { ...own, pausedUntil: AT + DAY };
  const memory = memoryApi({ devices: [paused] });
  const { devices, draft, feed } = storesFor(memory.api);
  memory.queue("readFeed", refused({ kind: "device_paused" }));
  await feed.load();
  memory.publishSteps({ kind: "refused", code: "device_paused" });
  draft.setText("Kept");
  await draft.publish(null);
  const problem = { kind: "device_paused" };
  await devices.refresh();
  expect(feed.getSnapshot().first).toEqual({ kind: "error", problem });
  expect(draft.getSnapshot().publishing).toMatchObject({ problem: { at: "screen", problem } });

  memory.world.devices = [own];
  await devices.refresh();
  await waitFor(() => expect(feed.getSnapshot().first).toEqual({ kind: "ready" }));
  expect(draft.getSnapshot()).toMatchObject({ text: "Kept", publishing: { problem: null } });
});

it("tells of a sign-in that the page does not show yet, and shows it with the rest", async () => {
  // The page shows the devices that act first.
  const acting = Array.from({ length: 50 }, (_, n) => device(`old-${n}`, AT - 1 - n));
  const ended = device("a", AT + DAY, { endedAt: AT + 2 * DAY });
  const memory = memoryApi({ devices: [own, ...acting, ended] });
  const list = () => (
    <>
      <AccountNotices api={memory.api} onShown={() => {}} onStopped={onStopped} />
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
    readPush: async () => ({
      ok: true,
      value: {
        kinds: [],
        application_server_key: "k",
        news: { when: "off" },
        messages: false,
        quiet_hours: { when: "off" },
      },
    }),
    push: { ...NO_PUSH, permission: async () => permission },
  };
  const index = () => (
    <>
      <AccountNotices api={api} onShown={() => {}} onStopped={onStopped} />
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

it("says who learns what of each way on Android, and what a distributor is where none is", async () => {
  const name = "Distributor";
  let ways = [{ id: "", name: "" }];
  const api: AccountApi = {
    ...memoryApi().api,
    readPush: async () => ({
      ok: true,
      value: {
        kinds: ["google", "unified_push"],
        news: { when: "off" },
        messages: false,
        quiet_hours: { when: "off" },
      },
    }),
    push: {
      ...NO_PUSH,
      kind: "google",
      permission: async () => "default",
      choice: { ways: async () => ways, picked: () => "", pick: async () => {} },
    },
  };
  await renderScreens(api, {
    index: () => <AccountNotices api={api} onShown={() => {}} onStopped={onStopped} />,
  });
  const control = within(await screen.findByTestId("push-control"));
  expect(await control.findByText(en["push.googleLearns"])).toBeOnTheScreen();
  expect(control.getByText(en["push.noDistributor"])).toBeOnTheScreen();
  ways = [{ id: "org.example.distributor", name }, ...ways];
  await toFront();
  expect(screen.queryByText(en["push.noDistributor"])).toBeNull();
  expect(
    screen.getByText(new RegExp(`^Whoever runs the server of ${name} learns`)),
  ).toBeOnTheScreen();
  for (const label of [`Turn on through ${name}`, en["push.turnOnGoogle"]]) {
    expect(screen.getAllByRole("button", { name: label })).not.toHaveLength(0);
  }
});

it("leads to another way on Android, or to none, after one that did not work", async () => {
  const picked = [""];
  const api: AccountApi = {
    ...memoryApi().api,
    readPush: async () => ({
      ok: true,
      value: {
        kinds: ["google", "unified_push"],
        application_server_key: "key",
        news: { when: "off" },
        messages: false,
        quiet_hours: { when: "off" },
      },
    }),
    registerPush: async () => ({ ok: true, value: false }),
    push: {
      ...NO_PUSH,
      permission: async () => "granted",
      ask: async () => true,
      subscribe: async () => "address",
      choice: {
        ways: async () => [
          { id: "org.example.distributor", name: "Distributor" },
          { id: "", name: "" },
        ],
        picked: () => picked.at(-1) ?? "",
        pick: async (way) => {
          picked.push(way);
        },
      },
    },
  };
  const { push } = storesFor(api);
  const words = { title: "", body: "", opens: "/inbox" } as const;
  await push.check({ signIn: words, news: words });
  await renderScreens(api, { index: () => <PushControl push={push} /> });
  await fireEvent.press(await screen.findByRole("button", { name: /through Distributor$/ }));
  expect(await screen.findByText(en["push.refused"])).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["push.turnOnGoogle"] }));
  expect(picked).toEqual(["", "org.example.distributor", ""]);
  await fireEvent.press(await screen.findByRole("button", { name: en["push.later"] }));
  expect(await screen.findByText(en["push.offPick"])).toBeOnTheScreen();
});

it.each([
  ["a closed account leads to the decision", "account_closed", "statements.link"],
  ["a failed request offers another try", "server", "common.tryAgain"],
] as const)("%s where the push state is unknown", async (_, kind, only) => {
  const api: AccountApi = {
    ...memoryApi().api,
    readPush: async () => refused({ kind }),
    push: { ...NO_PUSH, permission: async () => "default" },
  };
  const { push } = storesFor(api);
  await push.check({
    signIn: { title: "", body: "", opens: "/inbox" },
    news: { title: "", body: "", opens: "/inbox" },
  });
  await renderScreens(api, { index: () => <PushControl push={push} /> });
  const buttons = within(screen.getByTestId("push-control")).getAllByRole("button");
  expect(buttons).toHaveLength(1);
  expect(buttons[0]).toHaveTextContent(en[only]);
});

it.each([
  ["what is new, for an account that is told of warnings alone", "off", false, false, "/inbox"],
  ["what is new, for an account that is told of news", "as_it_happens", false, false, "/inbox"],
  ["the messages, for one that is told of them", "off", true, true, "/your-messages"],
  ["what is new, for one that is told of both", "as_it_happens", true, true, "/inbox"],
  ["the messages, for such a one without news", "as_it_happens", true, false, "/your-messages"],
] as const)(
  "a press on the notification leads to %s, under a new sign-in",
  async (_, when, messages, anythingNew, path) => {
    let press: (message: PushMessage) => void = () => {};
    const removal = { id: 7, made_at: AT, about: { kind: "post_removed", case_id: "ab" } } as const;
    const memory = memoryApi({ devices: [own], notifications: anythingNew ? [removal] : [] });
    await memory.api.chooseNews({ when });
    await memory.api.chooseMessages(messages);
    const push = {
      ...NO_PUSH,
      permission: async () => "default" as const,
      listen: (onMessage: typeof press) => {
        press = onMessage;
        return () => {};
      },
    };
    const api = { ...memory.api, push };
    const page = () => <AccountNotices api={api} onShown={() => {}} onStopped={onStopped} />;
    await renderScreens(api, {
      index: page,
      inbox: page,
      "your-messages": page,
    });
    await act(async () => press("pressed"));
    expect(screen).toHavePathname(path);
    // A page that is open already reads the devices again.
    memory.world.devices.push(device("a", AT + 1));
    await act(async () => press("pressed"));
    expect(await screen.findByTestId("account-notice")).toBeOnTheScreen();
  },
);

describe("the notices of the passkeys", () => {
  // The hub says that this device sent it, which nobody signed.
  const key = {
    ...{ ...passkey, id: "k", credentialId: new Uint8Array([8]) },
    ...{ name: "Security key", takenBy: "own" },
  };
  const alerts = () => screen.queryAllByTestId("account-notice");

  /** `unread`: what every read of the replacements gives in place of them. */
  async function start(storage = memoryStorage(), unread?: Outcome<never>) {
    const memory = memoryApi({ devices: [own], passkeys: [passkey] }, { storage });
    if (unread !== undefined) memory.api.readReplacements = async () => unread;
    const page = () => <AccountNotices api={memory.api} onShown={() => {}} onStopped={onStopped} />;
    const routes = { index: page, "new-recovery-words": () => null, passkeys: () => null };
    const { unmount } = await renderScreens(memory.api, routes);
    return { memory, unmount, storage };
  }

  it("tell of one that came and one that went, until the person dismisses it for good", async () => {
    const { memory, unmount, storage } = await start();
    // What was there at the first look is no news.
    expect(alerts()).toHaveLength(0);
    memory.world.passkeys = [key];
    await toFront();
    expect(
      await screen.findByText(/^A new passkey opens your account: .*Security key/),
    ).toBeVisible();
    expect(
      screen.getByText(/^A passkey does not open your account any more: .*iPhone/),
    ).toBeVisible();
    for (const how of [1, 0]) {
      await fireEvent.press((await screen.findAllByText(en["devices.dismiss"]))[0] as never);
      expect(alerts()).toHaveLength(how);
    }
    expect(alerts()).toHaveLength(0);
    await unmount();
    const again = memoryApi({ devices: [own], passkeys: [key] }, { storage });
    await renderScreens(again.api, {
      index: () => <AccountNotices api={again.api} onShown={() => {}} onStopped={onStopped} />,
    });
    await screen.findByTestId("push-offer").catch(() => null);
    expect(alerts()).toHaveLength(0);
  });

  it("lead to a new key for the account if somebody else added it", async () => {
    const { memory } = await start();
    memory.world.passkeys = [passkey, key];
    await toFront();
    await fireEvent.press(await screen.findByRole("button", { name: en["devices.someoneElse"] }));
    expect(screen).toHavePathname("/new-recovery-words");
    expect(memory.api.knownPasskeys().read()).toEqual([
      { id: "p", name: "iPhone" },
      { id: "k", name: "Security key" },
    ]);
  });

  it("tell that a device wants one, which the page of the passkeys asks", async () => {
    const { memory } = await start();
    memory.world.passkeyRequests = [
      requestFrom(own, new Uint8Array([8])),
      requestFrom(device("a", AT + 1), key.credentialId),
    ];
    await toFront();
    // What this device asks itself is no question for it.
    expect(await screen.findAllByTestId("account-notice")).toHaveLength(1);
    expect(screen.getByRole("alert")).toHaveTextContent(
      /^Your device of January 15, 2027 wants a passkey\. It can do everything with your account\.$/,
    );
    await fireEvent.press(screen.getByRole("button", { name: en["passkeys.later"] }));
    expect(alerts()).toHaveLength(0);
    await toFront();
    expect(alerts()).toHaveLength(0);
    // Another request of the same device is another question.
    memory.world.passkeyRequests = [
      { ...requestFrom(device("a", AT + 1), key.credentialId), id: "another" },
    ];
    await toFront();
    await fireEvent.press(await screen.findByRole("link", { name: en["passkeys.answer"] }));
    expect(screen).toHavePathname("/passkeys");
    expect(alerts()).toHaveLength(0);
  });

  it("offer one to a device that another one let in, and tell it of the yes", async () => {
    const storage = memoryStorage();
    storedWish(storage).of(OWN).write("offer");
    const { memory } = await start(storage);
    expect(await screen.findByText(en["passkeys.offerNotice"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["passkeys.later"] }));
    expect(alerts()).toHaveLength(0);

    memory.api.passkeyWish().write([...key.credentialId]);
    memory.world.passkeys = [passkey, { ...key, opened: false }];
    await toFront();
    // It is the person's own, so nothing asks whether it was somebody else.
    expect(await screen.findByText(en["passkeys.readyNotice"])).toBeOnTheScreen();
    expect(alerts()).toHaveLength(1);
    memory.world.passkeys = [passkey, { ...key, opened: true }];
    await toFront();
    expect(alerts()).toHaveLength(0);
    expect(memory.api.passkeyWish().read()).toBeNull();
    expect(memory.api.knownPasskeys().read()).toHaveLength(2);
  });

  it("stay until the app knows whom to remind of, if somebody else added it", async () => {
    const { memory } = await start(memoryStorage(), refused({ kind: "unreachable" }));
    memory.world.passkeys = [passkey, key];
    await toFront();
    await fireEvent.press(await screen.findByRole("button", { name: en["devices.someoneElse"] }));
    expect(screen).toHavePathname("/new-recovery-words");
    expect(memory.api.knownPasskeys().read()).toEqual([{ id: "p", name: "iPhone" }]);
  });

  it.each([
    [
      "now",
      async ({ api }: ReturnType<typeof memoryApi>) => {
        const change = { from: "old", fresh: null, keep: [], keepPasskeys: [key] };
        await act(() => storesFor(api).replacement.replace(change));
      },
    ],
    [
      "and that an earlier start had sent",
      async ({ api }: ReturnType<typeof memoryApi>) => {
        api.replacement.resume = async () => ({ kind: "replaced", at: AT, byPasskey: true });
        await act(() => storesFor(api).replacement.look());
        api.replacement.resume = async () => null;
      },
    ],
  ])("say nothing of those that a new key left out which this device made %s", async (_, make) => {
    const { memory } = await start();
    memory.world.passkeys = [key];
    await make(memory);
    await fireEvent.press(await screen.findByRole("button", { name: en["replace.done"] }));
    await toFront();
    expect(alerts()).toHaveLength(0);
  });
});
