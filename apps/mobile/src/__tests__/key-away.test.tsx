// The page that leads to an account which nothing on the person's phone opens.
// What the new key does is in replace-words.test.tsx.

import type { OpenedKeyFile } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen } from "expo-router/testing-library";
import { Text } from "react-native";
import { KeyAway } from "../passkeys/KeyAway";
import { PasskeysScreen } from "../passkeys/PasskeysScreen";
import { KEY_AWAY_PATH, type KeyFileApi, type Passkey } from "../passkeys/passkeys";
import { memoryApi, type World } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const AT = 1_800_000_000;

const phone: Passkey = {
  ...{ id: "phone", credentialId: new Uint8Array([1]), name: "phone", madeAt: AT, opened: true },
  ...{ takenAt: AT, takenBy: "own" },
};
const fileOf = (id: string, opened: boolean): Passkey => ({
  ...{ ...phone, id, credentialId: null, name: `${id}.txt`, opened },
});

/** The page, for an account whose hub notes what opened it. */
async function open(passkeys: Passkey[], world: Partial<World> = {}, url = KEY_AWAY_PATH) {
  const keyFile = {
    save: jest.fn<ReturnType<KeyFileApi["save"]>, [string]>(),
    open: jest.fn<ReturnType<KeyFileApi["open"]>, []>(),
  };
  const { api } = memoryApi({ passkeys, ...world }, { keyFile });
  let listed = passkeys;
  const read = api.passkeys.read;
  jest.spyOn(api.passkeys, "read").mockImplementation(async () => {
    const answer = await read();
    return answer.ok ? { ok: true, value: { ...answer.value, passkeys: listed } } : answer;
  });
  const opens = (id: string) =>
    jest.spyOn(api, "withRootKey").mockImplementationOnce(async (_, use) => {
      listed = listed.map((one) => (one.id === id ? { ...one, opened: true } : one));
      return { ok: true, value: await use({} as never) };
    });
  await renderScreens(
    api,
    {
      passkeys: () => <PasskeysScreen api={api} />,
      "key-off-phone": () => <KeyAway api={api} leave={() => {}} />,
      "new-recovery-words": () => <Text>a new key</Text>,
      "recovery-phrase": () => <Text>keep it first</Text>,
    },
    url,
  );
  return { api, keyFile, opens };
}

const tick = async (name: string) =>
  fireEvent.press(await screen.findByRole("checkbox", { name: new RegExp(`^.?${name}`) }));
const press = async (id: keyof typeof en) =>
  fireEvent.press(await screen.findByRole("button", { name: en[id] }));

it("leads to the new key once two keys that the phone cannot reach opened the account", async () => {
  const { keyFile, opens } = await open([phone, fileOf("one", true), fileOf("two", false)]);
  await tick("one");
  expect(screen.getByText(en["away.newNotYet"])).toBeOnTheScreen();
  await tick("two");
  expect(screen.getByText(en["away.newNotYet"])).toBeOnTheScreen();

  const file: OpenedKeyFile = {
    ...{ opener: "two", name: "two.txt", account: null, secret: new Uint8Array(32) },
  };
  keyFile.open.mockResolvedValueOnce({ ok: true, value: file });
  opens("two");
  await press("away.tryFile");
  expect(await screen.findByText(/tick only .*one\.txt.* and .*two\.txt/)).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["away.tryFile"] })).toBeNull();
  await fireEvent.press(screen.getByRole("link", { name: en["replace.title"] }));
  expect(await screen.findByText("a new key")).toBeOnTheScreen();
});

it("tries a security key, and offers no passkey that the person left out", async () => {
  const stick = { ...phone, id: "stick", name: "stick", opened: false };
  const { api, opens } = await open([{ ...phone, opened: false }, stick, fileOf("one", true)]);
  const use = jest.spyOn(api.passkeys, "use");
  opens("stick");
  await tick("one");
  expect(screen.queryByRole("button", { name: en["away.tryPasskey"] })).toBeNull();
  await tick("stick");
  await press("away.tryPasskey");
  expect(use).toHaveBeenCalledWith([stick]);
  expect(await screen.findByText(en["away.newWhy"])).toBeOnTheScreen();
});

it("goes on after a file dialog that nobody closed", async () => {
  const { keyFile } = await open([fileOf("one", false)]);
  keyFile.open.mockReturnValueOnce(new Promise(() => {}));
  await tick("one");
  await press("away.tryFile");
  await press("common.cancel");
  expect(await screen.findByRole("button", { name: en["away.tryFile"] })).toBeEnabled();
});

it("sends somebody whose device alone holds the key to keep it first", async () => {
  await open([], { holdsRootKey: true });
  await fireEvent.press(await screen.findByRole("link", { name: en["account.keep"] }));
  expect(await screen.findByText("keep it first")).toBeOnTheScreen();
});

it("is offered on the page of the passkeys, with the reason", async () => {
  await open([phone], {}, "/passkeys");
  expect(await screen.findByText(en["passkeys.phoneCode"])).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("link", { name: en["away.title"] }));
  expect(await screen.findByText(en["away.intro"])).toBeOnTheScreen();
});
