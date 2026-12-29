// The key file in the settings and in the acts that need the key to the
// account: what stands between a saved file and one that opens the account.
// What the file holds is in packages/crypto/test/key-file.test.ts.

import type { OpenedKeyFile } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { DevicesScreen } from "../devices/DevicesScreen";
import type { Device } from "../devices/devices";
import { PasskeysScreen } from "../passkeys/PasskeysScreen";
import type { KeyFileApi, Passkey } from "../passkeys/passkeys";
import type { Outcome } from "../session/controller";
import { deferred, memoryApi, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const AT = 1_800_000_000;

const own: Device = {
  ...{ id: "own", own: true, signedInAt: AT, newUntil: null, pausedUntil: null, endedAt: null },
};
const passkey: Passkey = {
  ...{ id: "phone", credentialId: new Uint8Array([1]), name: "phone", madeAt: AT, opened: true },
  ...{ takenAt: AT, takenBy: "own" },
};
const listedFile: Passkey = { ...passkey, id: "f0", credentialId: null, name: "file" };

/** What the person chooses. Its secret is not zero until somebody wipes it. */
const file = (opener: string) => {
  const value: OpenedKeyFile = {
    ...{ opener, name: `whitespace-key-${opener}.txt`, account: null },
    secret: new Uint8Array(32).fill(7),
  };
  return { value, answer: { ok: true, value } as const };
};
const isWiped = ({ value }: ReturnType<typeof file>) => value.secret.every((byte) => byte === 0);

async function open(passkeys: Passkey[], devices = [own], Page = PasskeysScreen) {
  const keyFile = {
    save: jest.fn<ReturnType<KeyFileApi["save"]>, [string]>(async () => ({
      ok: true,
      value: { opener: "abcd", name: "whitespace-key-abcd.txt" },
    })),
    open: jest.fn<ReturnType<KeyFileApi["open"]>, []>(),
  };
  const memory = memoryApi({ passkeys, devices }, { keyFile });
  const { api } = memory;
  await renderScreens(api, {
    _layout: () => <Stack screenOptions={{ headerShown: false }} />,
    index: () => <Page api={api} />,
    account: () => null,
  });
  const did = () => memory.requests.filter((one) => /^(sign|send|block)/.test(one));
  return { ...memory, keyFile, did };
}

const press = async (id: keyof typeof en) =>
  fireEvent.press(await screen.findByRole("button", { name: en[id] }));

describe("making one", () => {
  it("puts the file on the list that was saved and read back, with a passkey", async () => {
    const { keyFile, did, api } = await open([passkey]);
    api.knownPasskeys().write([passkey]);
    await press("keyFile.make");
    expect(keyFile.save).toHaveBeenCalledWith(en["keyFile.notice"]);
    expect(await screen.findByText(/whitespace-key-abcd\.txt/)).toBeOnTheScreen();

    const [other, right] = [file("0123"), file("abcd")];
    keyFile.open.mockResolvedValueOnce(other.answer).mockResolvedValueOnce(right.answer);
    await press("keyFile.choose");
    expect(await screen.findByText(en["keyFile.error.another"])).toBeOnTheScreen();
    expect(isWiped(other)).toBe(true);
    expect(did()).toEqual([]);
    await press("keyFile.choose");
    expect(await screen.findByText(en["keyFile.connectBody"])).toBeOnTheScreen();
    await press("passkeys.agreeWith");
    expect(await screen.findByText(en["keyFile.added"])).toBeOnTheScreen();
    expect(did()).toEqual(["sign with a passkey", "send add file abcd"]);
    expect(isWiped(right)).toBe(true);
    // No notice tells the person of their own file.
    expect(
      api
        .knownPasskeys()
        .read()
        ?.map(({ id }) => id),
    ).toEqual(["phone", "abcd"]);
    expect(await screen.findByRole("button", { name: en["keyFile.make"] })).toBeEnabled();
  });

  it("goes nowhere without a saved file", async () => {
    const { keyFile } = await open([passkey]);
    keyFile.save.mockResolvedValueOnce({ ok: true, value: null });
    await press("keyFile.make");
    expect(await screen.findByRole("button", { name: en["keyFile.make"] })).toBeEnabled();
    await press("keyFile.make");
    keyFile.open.mockResolvedValueOnce(refused({ kind: "key_file", why: "dismissed" }));
    await press("keyFile.choose");
    expect(await screen.findByText(en["keyFile.error.dismissed"])).toBeOnTheScreen();
    expect(screen.queryByText(en["keyFile.connectBody"])).toBeNull();
  });

  it.each([
    ["stops", () => press("common.cancel")],
    ["leaves the page", () => act(async () => router.replace("/account"))],
    ["opens another page over it", () => act(async () => router.push("/account"))],
  ])("wipes the key if the person %s before it is on the list", async (_, leave) => {
    const { keyFile, did } = await open([passkey]);
    await press("keyFile.make");
    const right = file("abcd");
    keyFile.open.mockResolvedValueOnce(right.answer);
    await press("keyFile.choose");
    await screen.findByText(en["keyFile.connectBody"]);
    expect(isWiped(right)).toBe(false);
    await leave();
    expect(isWiped(right)).toBe(true);
    expect(did()).toEqual([]);
  });

  it("sends the same list again after a lost answer, and holds no key meanwhile", async () => {
    const memory = await open([passkey]);
    await press("keyFile.make");
    const right = file("abcd");
    memory.keyFile.open.mockResolvedValueOnce(right.answer);
    await press("keyFile.choose");
    memory.queue("sendPasskeys", refused({ kind: "unreachable" }));
    await press("passkeys.agreeWith");
    expect(await screen.findByText(en["passkeys.unsent"])).toBeOnTheScreen();
    expect(isWiped(right)).toBe(true);
    await press("common.tryAgain");
    expect(await screen.findByText(en["keyFile.added"])).toBeOnTheScreen();
    expect(memory.did()).toEqual([
      "sign with a passkey",
      "send add file abcd",
      "send add file abcd",
    ]);
  });
});

describe("an act that needs the key to the account", () => {
  const other: Device = { ...own, id: "a", own: false, signedInAt: AT + 1 };
  const block = async (passkeys: Passkey[]) => {
    const memory = await open(passkeys, [own, other], DevicesScreen);
    await press("devices.block");
    return memory;
  };

  it("takes a key file in place of the passkey", async () => {
    const { keyFile, did } = await block([passkey, listedFile]);
    await press("keyFile.instead");
    expect(await screen.findByText(en["keyFile.atOnce"])).toBeOnTheScreen();
    keyFile.open
      .mockResolvedValueOnce(refused({ kind: "key_file", why: "no_key" }))
      .mockResolvedValueOnce(file("f0").answer);
    await press("keyFile.choose");
    expect(await screen.findByText(en["keyFile.error.no_key"])).toBeOnTheScreen();
    expect(did()).toEqual([]);
    await press("keyFile.choose");
    expect(await screen.findByText(/^Blocked, and signed out for good from/)).toBeOnTheScreen();
    expect(did()).toEqual(["block a with whitespace-key-f0.txt"]);
  });

  it("offers it beside the words, and only to an account that has one", async () => {
    const first = await block([listedFile]);
    expect(await screen.findByTestId("phrase")).toBeOnTheScreen();
    expect(await screen.findByRole("button", { name: en["keyFile.instead"] })).toBeEnabled();
    expect(first.did()).toEqual([]);
    await screen.unmount();
    await block([passkey]);
    await screen.findByRole("button", { name: en["passkey.words"] });
    expect(screen.queryByRole("button", { name: en["keyFile.instead"] })).toBeNull();
  });

  it.each([
    ["the person took the words", () => press("passkey.words")],
    ["the person cancelled", () => press("common.cancel")],
    ["another page came over this one", () => act(async () => router.push("/account"))],
  ])("drops a file that comes after %s", async (_, leave) => {
    const { keyFile, did } = await block([passkey, listedFile]);
    await press("keyFile.instead");
    const late = deferred<Outcome<OpenedKeyFile>>();
    keyFile.open.mockReturnValueOnce(late.promise);
    await press("keyFile.choose");
    await leave();
    expect(screen.queryByText(en["keyFile.error.dismissed"])).toBeNull();
    const chosen = file("f0");
    await act(async () => late.resolve(chosen.answer));
    expect(isWiped(chosen)).toBe(true);
    expect(did()).toEqual([]);
  });
});

it("warns of a key file that is alone on the list as of a file", async () => {
  await open([listedFile]);
  expect(await screen.findByText(en["keyFile.single"])).toBeOnTheScreen();
});

it("asks who else has the file before it is removed", async () => {
  const { did } = await open([passkey, listedFile]);
  await press("keyFile.remove");
  expect(await screen.findByText(en["keyFile.removeAsk"])).toBeOnTheScreen();
  await press("passkeys.nobodyElse");
  expect(await screen.findByText(en["keyFile.removeConfirm"])).toBeOnTheScreen();
  await press("keyFile.removeWith");
  expect(await screen.findByText(en["keyFile.removed"])).toBeOnTheScreen();
  expect(did()).toEqual(["sign with a passkey", "send remove f0"]);
});
