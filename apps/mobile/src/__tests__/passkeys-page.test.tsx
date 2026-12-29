// The page of the passkeys that open the account: what it says of each, how
// another one comes on the list, and how one goes. What the hub keeps is in
// packages/crypto/test/openers.hub.test.ts.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { createIntl } from "react-intl";
import { Text } from "react-native";
import type { Device } from "../devices/devices";
import { PasskeysScreen } from "../passkeys/PasskeysScreen";
import { dayOf, type NewPasskey, PASSKEYS_PATH, type Passkey } from "../passkeys/passkeys";
import type { Outcome } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { memoryApi, profileOf, refused, requestFrom, type World } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const AT = 1_800_000_000;
const DAY = 86_400;

const own: Device = {
  ...{ id: "own", own: true, signedInAt: AT, newUntil: null, pausedUntil: null, endedAt: null },
};
const passkey = (id: string, more: Partial<Passkey> = {}): Passkey => ({
  ...{ id, credentialId: new Uint8Array([id.length]), name: id, madeAt: AT, opened: true },
  ...{ takenAt: AT, takenBy: "own" },
  ...more,
});
const phone = passkey("phone");
const key = passkey("security key");

async function open(
  passkeys: Passkey[],
  devices: Device[] = [own],
  names: Outcome<never>[] = [],
  world: Partial<World> = {},
) {
  const memory = memoryApi({ passkeys, devices, ...world });
  const { api } = memory;
  const profile = {
    ...profileOf("own", "quill", "Quill"),
    ...{ updated_at: AT, removed_fields: [], held_handles: [] },
  };
  const reads = jest.spyOn(api, "readProfile").mockResolvedValue({ ok: true, value: profile });
  for (const name of names) reads.mockResolvedValueOnce(name);
  await renderScreens(
    api,
    {
      passkeys: () => <PasskeysScreen api={api} />,
      "new-recovery-words": () => <Text>a new key</Text>,
    },
    PASSKEYS_PATH,
  );
  if (passkeys.length > 0) {
    expect(await screen.findAllByTestId("passkey")).toHaveLength(passkeys.length);
  }
  /** What the page did, without its reads. */
  const did = () => memory.requests.filter((one) => /^(make|sign|send)/.test(one));
  return { ...memory, did };
}

const press = async (id: keyof typeof en, at = 0) => {
  const button = (await screen.findAllByRole("button", { name: en[id] }))[at];
  if (button === undefined) throw new Error(`no ${id}`);
  await fireEvent.press(button);
};
const announced = (id: keyof typeof en) => screen.findByText(en[id]);

it("names the day of a passkey as everybody does, also west of Greenwich", () => {
  const intl = createIntl({ locale: "en", timeZone: "America/Los_Angeles" });
  expect(dayOf(intl, Date.UTC(2027, 0, 15) / 1000)).toBe("January 15, 2027");
});

it("says of each who added it and when, and what it could not know", async () => {
  await open(
    [
      phone,
      passkey("tablet", { takenBy: "other", opened: false }),
      passkey("gone", { takenBy: "somebody", name: "\u200b" }),
      passkey("file", { credentialId: null }),
    ],
    [own, { ...own, id: "other", own: false, signedInAt: AT + DAY }],
  );
  const texts = screen.getAllByTestId("passkey");
  expect(texts[0]).toHaveTextContent(/This device added it to your account on January 15, 2027/);
  expect(texts[1]).toHaveTextContent(/The device that signed in on January 16, 2027 added it/);
  expect(texts[1]).toHaveTextContent(new RegExp(en["replace.passkeyUnused"]));
  expect(texts[2]).toHaveTextContent(new RegExp(en["passkeys.noName"]));
  expect(texts[2]).toHaveTextContent(/Added to your account on January 15, 2027/);
  expect(texts[3]).toHaveTextContent(new RegExp(en["passkeys.keyFile"]));
  expect(screen.queryByText(en["passkeys.single"])).toBeNull();
});

describe("another passkey", () => {
  it("comes on the list with one that opens the account already", async () => {
    const { did, api } = await open([phone]);
    api.knownPasskeys().write([phone]);
    expect(screen.getByText(en["passkeys.single"])).toBeOnTheScreen();
    await press("passkeys.add");
    expect(did()).toEqual(["make a passkey for quill beside phone"]);
    // Nobody else is there to ask.
    expect(screen.queryByRole("button", { name: en["passkeys.ask"] })).toBeNull();
    await press("passkeys.connect");
    expect(await announced("passkeys.added")).toBeOnTheScreen();
    expect(did().slice(1)).toEqual(["sign with a passkey", "send add"]);
    // No notice tells the person of their own passkey.
    expect(api.knownPasskeys().read()).toEqual([
      { id: "phone", name: "phone" },
      { id: "new", name: "new" },
    ]);
    expect(screen.getAllByTestId("passkey")).toHaveLength(2);
    expect(await screen.findByRole("button", { name: en["passkeys.add"] })).toBeEnabled();
  });

  it("is used once more where its provider gives the secret only then", async () => {
    const memory = await open([phone]);
    const use = jest.spyOn(memory.api.passkeys, "use");
    const made: NewPasskey = { id: new Uint8Array([9]), secret: null };
    memory.queue("makePasskey", { ok: true, value: made });
    await press("passkeys.add");
    await press("passkeys.useNew");
    expect(use).toHaveBeenLastCalledWith([{ credentialId: made.id }]);
    await press("passkeys.connect");
    expect(use).toHaveBeenLastCalledWith([phone]);
    expect(await announced("passkeys.added")).toBeOnTheScreen();
  });

  it("makes way for another one if its provider has no secret for it", async () => {
    const memory = await open([phone]);
    const made: NewPasskey = { id: new Uint8Array([9]), secret: null };
    memory.queue("makePasskey", { ok: true, value: made });
    memory.queue("usePasskey", refused({ kind: "passkey", why: "no_secret" }));
    await press("passkeys.add");
    expect(screen.getByRole("button", { name: en["common.cancel"] })).toBeEnabled();
    await press("passkeys.useNew");
    expect(await screen.findByText(en["passkey.error.no_secret"])).toBeOnTheScreen();
    await press("passkeys.add");
    await press("passkeys.connect");
    expect(await announced("passkeys.added")).toBeOnTheScreen();
  });

  it("is not offered once the list is full", async () => {
    await open(Array.from({ length: 16 }, (_, at) => passkey(`${at}`)));
    expect(screen.getByText(en["passkey.error.full"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["passkeys.add"] })).toBeNull();
  });

  it("waits for the handle to name it by", async () => {
    await open([phone], [own], [refused({ kind: "unreachable" })]);
    expect(screen.queryByRole("button", { name: en["passkeys.add"] })).toBeNull();
    await press("common.tryAgain");
    expect(await screen.findByRole("button", { name: en["passkeys.add"] })).toBeEnabled();
  });

  it("opens nothing if the person stops before it is on the list", async () => {
    const { did } = await open([phone]);
    await press("passkeys.add");
    await press("common.cancel");
    expect(await screen.findByRole("button", { name: en["passkeys.add"] })).toBeEnabled();
    expect(did()).toHaveLength(1);
  });

  it("is sent again after a lost answer, and nobody touches a passkey for that", async () => {
    const memory = await open([phone]);
    const use = jest.spyOn(memory.api.passkeys, "use");
    const secret = new Uint8Array(32).fill(7);
    memory.queue("makePasskey", { ok: true, value: { id: new Uint8Array([9]), secret } });
    memory.queue("sendPasskeys", refused({ kind: "unreachable" }));
    await press("passkeys.add");
    await press("passkeys.connect");
    expect(await screen.findByText(en["passkeys.unsent"])).toBeOnTheScreen();
    // The signed list goes as it is, so nothing needs the secret any more.
    expect(secret).toEqual(new Uint8Array(32));
    await press("common.tryAgain");
    expect(await announced("passkeys.added")).toBeOnTheScreen();
    expect(use).toHaveBeenCalledTimes(1);
    expect(memory.did().slice(1)).toEqual(["sign with a passkey", "send add", "send add"]);
  });

  it("needs a new choice after somebody else changed the list", async () => {
    const memory = await open([phone]);
    memory.queue("sendPasskeys", refused({ kind: "passkey", why: "list_changed" }));
    memory.world.passkeys = [phone, key];
    await press("passkeys.add");
    await press("passkeys.connect");
    expect(await screen.findByText(en["passkey.error.list_changed"])).toBeOnTheScreen();
    expect(screen.queryByText(en["passkeys.unsent"])).toBeNull();
    expect(screen.getAllByTestId("passkey")).toHaveLength(2);
    await press("passkeys.connect");
    expect(await announced("passkeys.added")).toBeOnTheScreen();
  });
});

describe("a passkey for a device that has none at hand", () => {
  const tablet: Device = { ...own, id: "tablet", own: false, signedInAt: AT + DAY };
  const made = new Uint8Array([9]);

  it("waits for another device, and is used once after the yes", async () => {
    const memory = await open([phone], [own, tablet]);
    const { api, world } = memory;
    api.knownPasskeys().write([phone]);
    await press("passkeys.add");
    await press("passkeys.ask");
    expect(await screen.findByText(en["passkeys.askedTitle"])).toBeOnTheScreen();
    expect(memory.requests).toContain("ask for a passkey");
    expect(screen.queryByRole("button", { name: en["passkeys.add"] })).toBeNull();

    world.passkeyRequests = [];
    world.passkeys = [phone, passkey("mine", { credentialId: made, opened: false })];
    await press("passkeys.lookAgain");
    expect(await screen.findByText(en["passkeys.readyTitle"])).toBeOnTheScreen();
    const use = jest.spyOn(api.passkeys, "use");
    const opens = jest.spyOn(api, "withRootKey").mockResolvedValue({ ok: true, value: null });
    await press("passkeys.useNew");
    expect(await announced("passkeys.opens")).toBeOnTheScreen();
    expect(use).toHaveBeenCalledWith([expect.objectContaining({ id: "mine" })]);
    expect(opens).toHaveBeenCalledTimes(1);
    expect(api.knownPasskeys().read()).toEqual([
      { id: "phone", name: "phone" },
      { id: "mine", name: "mine" },
    ]);
    await waitFor(() =>
      expect(screen.getByRole("button", { name: en["passkeys.add"] })).toBeEnabled(),
    );
  });

  it("asks again with the same passkey if nobody agreed, or gives it up", async () => {
    const memory = await open([phone], [own, tablet]);
    const use = jest.spyOn(memory.api.passkeys, "use");
    memory.queue("requestPasskey", refused({ kind: "unreachable" }));
    await press("passkeys.add");
    await press("passkeys.ask");
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    // Its answer can get lost, and then the others ask all the same.
    expect(memory.api.passkeyWish().read()).toEqual([9]);
    await press("passkeys.ask");
    await press("passkeys.takeBack");
    expect(await screen.findByText(en["passkeys.unanswered"])).toBeOnTheScreen();
    await press("passkeys.useNew");
    expect(use).toHaveBeenCalledWith([{ credentialId: made }]);
    await press("passkeys.ask");
    await press("passkeys.takeBack");
    await press("passkeys.giveUp");
    await waitFor(() =>
      expect(screen.getByRole("button", { name: en["passkeys.add"] })).toBeEnabled(),
    );
    expect(memory.api.passkeyWish().read()).toBeNull();
    expect(memory.requests.filter((one) => /ask/.test(one))).toEqual([
      "ask for a passkey",
      "ask for a passkey",
      "end what own asks",
      "ask for a passkey",
      "end what own asks",
    ]);
  });

  it("is forgotten if its provider has no secret for it any more", async () => {
    const memory = await open([phone], [own, tablet]);
    await press("passkeys.add");
    await press("passkeys.ask");
    await press("passkeys.takeBack");
    memory.queue("usePasskey", refused({ kind: "passkey", why: "no_secret" }));
    await press("passkeys.useNew");
    expect(await screen.findByText(en["passkey.error.no_secret"])).toBeOnTheScreen();
    expect(memory.api.passkeyWish().read()).toBeNull();
    expect(screen.getByRole("button", { name: en["passkeys.add"] })).toBeEnabled();
  });

  it("is forgotten by a cancel after a request that failed", async () => {
    const memory = await open([phone], [own, tablet]);
    memory.queue("requestPasskey", refused({ kind: "unreachable" }));
    await press("passkeys.add");
    await press("passkeys.ask");
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    await press("common.cancel");
    expect(memory.api.passkeyWish().read()).toBeNull();
  });

  it("leaves no secret in memory once the others ask, also where the list cannot be read", async () => {
    const memory = await open([phone], [own, tablet]);
    const secret = new Uint8Array(32).fill(1);
    memory.queue("makePasskey", { ok: true, value: { id: made, secret } });
    await press("passkeys.add");
    await screen.findByRole("button", { name: en["passkeys.ask"] });
    memory.queue("readPasskeys", refused({ kind: "unreachable" }));
    await press("passkeys.ask");
    expect(await announced("passkeys.asked")).toBeOnTheScreen();
    expect(secret).toEqual(new Uint8Array(32));
  });

  describe("on the other device", () => {
    const wanting = { passkeyRequests: [requestFrom(tablet, made)] };
    const asked = () => screen.queryByTestId("passkey-request");

    it("asks the person, and a passkey says yes, also after a lost answer", async () => {
      const memory = await open([phone], [own, tablet], [], wanting);
      memory.api.knownPasskeys().write([phone]);
      memory.queue("sendPasskeys", refused({ kind: "unreachable" }));
      expect(asked()).toHaveTextContent(
        /Your device of January 16, 2027, .* wants a passkey, which it calls “.*Laptop.*”\./,
      );
      await press("passkeys.agreeWith");
      expect(await screen.findByText(en["passkeys.unsent"])).toBeOnTheScreen();
      await press("common.tryAgain");
      expect(await announced("passkeys.added")).toBeOnTheScreen();
      expect(memory.did()).toEqual([
        "sign with a passkey",
        "send add for tablet",
        "send add for tablet",
      ]);
      expect(asked()).toBeNull();
      expect(memory.api.knownPasskeys().read()).toHaveLength(2);
    });

    it("says that a passkey has no name, and calls it nothing else", async () => {
      const nameless = { ...requestFrom(tablet, made), name: "\u200b" };
      await open([phone], [own, tablet], [], { passkeyRequests: [nameless] });
      expect(asked()).toHaveTextContent(/wants a passkey and gives it no name\./);
    });

    it("takes a no", async () => {
      const memory = await open([phone], [own, tablet], [], wanting);
      await press("passkeys.refuse");
      expect(await announced("passkeys.refused")).toBeOnTheScreen();
      expect(memory.requests).toContain("end what tablet asks");
      expect(memory.did()).toEqual([]);
      expect(asked()).toBeNull();
    });

    it("needs a yes alone where the device still holds the key to the account", async () => {
      const memory = await open([], [own, tablet], [], { ...wanting, holdsRootKey: true });
      await press("passkeys.agree");
      expect(await announced("passkeys.added")).toBeOnTheScreen();
      expect(memory.did()).toEqual(["sign with the key here", "send add for tablet"]);
    });

    it("asks for the passkey where there is one, also while the device holds the key", async () => {
      await open([phone], [own, tablet], [], { ...wanting, holdsRootKey: true });
      expect(screen.getByRole("button", { name: en["passkeys.agreeWith"] })).toBeEnabled();
      expect(screen.queryByRole("button", { name: en["passkeys.agree"] })).toBeNull();
    });

    it("offers no no on a device that is new, which cannot say it", async () => {
      const { api } = await open([phone], [{ ...own, newUntil: AT + DAY }, tablet], [], wanting);
      expect(screen.getByText(en["passkeys.refuseElsewhere"])).toBeOnTheScreen();
      expect(screen.queryByRole("button", { name: en["passkeys.refuse"] })).toBeNull();
      await press("passkeys.later");
      expect(asked()).toBeNull();
      expect(api.dismissedStorage().read()).toEqual(["wants:tablet:passkey of tablet"]);
    });
  });
});

describe("removing a passkey", () => {
  it("takes one of the others, once the person said that nobody else has it", async () => {
    const memory = await open([phone, key]);
    memory.api.knownPasskeys().write([phone, key]);
    const use = jest.spyOn(memory.api.passkeys, "use");
    await press("passkeys.remove", 1);
    expect(screen.getByText(en["passkeys.removeAsk"])).toBeOnTheScreen();
    await press("passkeys.nobodyElse");
    await press("passkeys.removeWith");
    expect(await announced("passkeys.removed")).toBeOnTheScreen();
    expect(use).toHaveBeenCalledWith([phone]);
    expect(memory.did()).toEqual(["sign with a passkey", "send remove security key"]);
    expect(screen.getAllByTestId("passkey")).toHaveLength(1);
    expect(memory.api.knownPasskeys().read()).toEqual([{ id: "phone", name: "phone" }]);
  });

  it("leads to a new key where somebody else may have it", async () => {
    const { did } = await open([phone, key]);
    await press("passkeys.remove");
    await fireEvent.press(screen.getByRole("link", { name: en["passkeys.somebodyElse"] }));
    expect(await screen.findByText("a new key")).toBeOnTheScreen();
    expect(did()).toEqual([]);
  });

  it("takes the 24 words for the last one that this device can ask for", async () => {
    const file = passkey("file", { credentialId: null });
    const { did } = await open([phone, file]);
    await press("passkeys.remove");
    await press("passkeys.nobodyElse");
    expect(screen.queryByRole("button", { name: en["passkeys.removeWith"] })).toBeNull();
    expect(screen.getByRole("button", { name: en["passkeys.removeWords"] })).toBeDisabled();
    await fireEvent.changeText(screen.getByTestId("phrase"), "the words");
    await press("passkeys.removeWords");
    expect(await announced("passkeys.removed")).toBeOnTheScreen();
    expect(did()).toEqual(["sign with the words", "send remove phone"]);
  });

  it.each([
    ["the only one, which then takes the words", [phone], null],
    ["one of two, which the other one removes", [phone, key], [key]],
  ])("never lets it remove itself after a failed refresh: %s", async (_, passkeys, among) => {
    const memory = await open(passkeys);
    const use = jest.spyOn(memory.api.passkeys, "use");
    await press("passkeys.remove");
    await press("passkeys.nobodyElse");
    memory.queue("readPasskeys", refused({ kind: "unreachable" }));
    await act(() => storesFor(memory.api).passkeys.refresh());
    expect(screen.getByText(en["problem.unreachable"])).toBeOnTheScreen();
    if (among === null) {
      expect(screen.getByRole("button", { name: en["passkeys.removeWords"] })).toBeDisabled();
      expect(screen.queryByRole("button", { name: en["passkeys.removeWith"] })).toBeNull();
      expect(use).not.toHaveBeenCalled();
      return;
    }
    await press("passkeys.removeWith");
    expect(use.mock.calls).toEqual([[among]]);
  });

  it("says what the hub refused, also after the person took the words", async () => {
    const memory = await open([phone, key]);
    memory.queue("usePasskey", refused({ kind: "passkey", why: "failed" }));
    await press("passkeys.remove");
    await press("passkeys.nobodyElse");
    await press("passkeys.removeWith");
    expect(await screen.findByText(en["passkey.error.failed"])).toBeOnTheScreen();
    await press("passkey.words");
    expect(screen.queryByText(en["passkey.error.failed"])).toBeNull();
    await fireEvent.changeText(screen.getByTestId("phrase"), "the words");
    memory.queue("sendPasskeys", refused({ kind: "passkey", why: "list_changed" }));
    await press("passkeys.removeWords");
    expect(await screen.findByText(en["passkey.error.list_changed"])).toBeOnTheScreen();
  });

  it("waits until this device is not new", async () => {
    await open([phone, key], [{ ...own, newUntil: AT + 14 * DAY }]);
    expect(screen.queryByRole("button", { name: en["passkeys.remove"] })).toBeNull();
    expect(screen.getAllByText(/It can remove passkeys from January 29, 2027/)).toHaveLength(2);
    expect(screen.getByRole("button", { name: en["passkeys.add"] })).toBeEnabled();
  });
});
