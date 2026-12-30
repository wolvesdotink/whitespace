// The page of the account's email address, and the panel that leads there. What
// the hub keeps and the root key signs is in
// packages/crypto/test/address.hub.test.ts.

import type { OpenedKeyFile } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import type { Device } from "../devices/devices";
import { EmailScreen, EmailSection } from "../email/EmailScreen";
import { EMAIL_PATH, type EmailState } from "../email/email";
import type { KeyFileApi, Passkey } from "../passkeys/passkeys";
import { storesFor } from "../state/accountStores";
import { inSentence } from "../testing/fixtures";
import { deferred, memoryApi, refused } from "../testing/memoryApi";
import { type Look, renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const OLD = "mira@mail.example";
const NEW = "mira.north@mail.example";

const none: EmailState = { address: null, fits: true, consent: null, consentedOn: null };
const has = (use: "notices" | "way-back" | null = "notices"): EmailState => ({
  address: { text: OLD, language: "en", confirmedOn: 20_000, use },
  fits: true,
  consentedOn: 20_000,
  consent: use && OLD,
});
const own: Device = {
  ...{ id: "own", own: true, signedInAt: 0, newUntil: null, pausedUntil: null, endedAt: null },
};

const listedFile: Passkey = {
  ...{ id: "f0", credentialId: null, name: "file", madeAt: 0, opened: true },
  ...{ takenAt: 0, takenBy: "own" },
};

async function open(
  email: EmailState | null,
  { holdsKey = false, newUntil = 0, look = {}, keyFile = undefined as KeyFileApi | undefined } = {},
) {
  const devices = [{ ...own, newUntil: newUntil || null }];
  const passkeys = keyFile === undefined ? null : [listedFile];
  const memory = memoryApi(
    { email, devices, passkeys, holdsRootKey: holdsKey },
    keyFile && { keyFile },
  );
  await storesFor(memory.api).devices.load();
  const page = () => <EmailScreen api={memory.api} />;
  const routes = {
    _layout: () => <Stack screenOptions={{ headerShown: false }} />,
    "email-address": page,
    account: () => null,
  };
  await renderScreens(memory.api, routes, EMAIL_PATH, look as Look);
  await screen.findByTestId("email");
  /** What the page did, without its reads. */
  const did = () => memory.requests.filter((one) => /^(sign|mail|send)/.test(one));
  return { ...memory, did };
}

const says = (words: string) => screen.findByText(new RegExp(words.replaceAll(/[.?]/g, "\\$&")));
const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const type = async (field: string, text: string) =>
  fireEvent.changeText(await screen.findByTestId(field), text);

/** Types an address and says yes to the question about it, with the 24 words. */
async function give(address: string) {
  await type("email-address", address);
  await press(en[screen.queryByText(en["email.none"]) ? "email.add" : "email.change"]);
  expect(await says(`Is ${inSentence(address.trim())} right?`)).toBeOnTheScreen();
  await type("phrase", "the words");
  await press("Add this address");
}

it("gives the account an address with one yes, also after a wrong code", async () => {
  const { did, queue } = await open(none);
  expect(await screen.findByText(en["email.none"])).toBeOnTheScreen();
  await type("email-address", "mira.north");
  await press(en["email.add"]);
  expect(screen.getByText(en["email.error.invalid"])).toBeOnTheScreen();
  expect(did()).toEqual([]);

  await give(` ${NEW} `);
  expect(await says(`sent a code to ${inSentence(NEW)}`)).toBeOnTheScreen();
  queue("sendEmail", refused({ kind: "email", why: "code_wrong" }));
  await type("email-code", "11112222");
  await press(en["email.confirm"]);
  expect(await screen.findByText(en["email.error.code_wrong"])).toBeOnTheScreen();
  await press(en["email.again"]);
  await waitFor(() => expect(did()).toHaveLength(4));
  await type("email-code", "3333 4444");
  await press(en["email.confirm"]);
  expect(await says(`Whitespace writes to ${inSentence(NEW)}`)).toBeOnTheScreen();
  expect(did()).toEqual([
    `sign ${NEW} for the way back with the words`,
    `mail a code to ${NEW} in en`,
    `send ${NEW} for the way back with 11112222`,
    `mail a code to ${NEW} in en`,
    `send ${NEW} for the way back with 33334444`,
  ]);
});

it("asks for another address, and signs anew, if no email can go to this one", async () => {
  const { did, queue } = await open(none);
  queue("askEmailCode", refused({ kind: "email", why: "invalid" }));
  await give(NEW);
  expect(await screen.findByText(en["email.error.invalid"])).toBeOnTheScreen();
  expect(screen.queryByTestId("email-code")).toBeNull();
  await give(OLD);
  expect(await screen.findByTestId("email-code")).toBeOnTheScreen();
  expect(did().filter((one) => one.startsWith("sign"))).toEqual([
    `sign ${NEW} for the way back with the words`,
    `sign ${OLD} for the way back with the words`,
  ]);
});

it("shows what holds now after another device was first, and signs nothing by itself", async () => {
  const memory = await open(has());
  await give(NEW);
  memory.queue("sendEmail", refused({ kind: "email", why: "changed" }));
  memory.queue("readEmail", { ok: true, value: { ...none, consent: "removed" } });
  await type("email-code", "11112222");
  await press(en["email.confirm"]);
  expect(await screen.findByText(en["email.error.changed"])).toBeOnTheScreen();
  expect(await screen.findByText(en["email.none"])).toBeOnTheScreen();
  expect(screen.queryByTestId("email-code")).toBeNull();
  expect(memory.did()).toHaveLength(3);
});

it("removes the address, and after a lost answer sends the same again", async () => {
  const { did, queue } = await open(has());
  expect(
    await says(`writes to ${inSentence(OLD)}. You confirmed it on October 4, 2024`),
  ).toBeOnTheScreen();
  await press("Remove the address");
  expect(await says(`Remove ${inSentence(OLD)} from your account?`)).toBeOnTheScreen();
  await type("phrase", "the words");
  queue("sendEmail", refused({ kind: "unreachable" }));
  await press("Remove the address");
  await press(en["common.tryAgain"]);
  expect(await screen.findByText(en["email.none"])).toBeOnTheScreen();
  expect(did()).toEqual(["sign null with the words", "send none with null", "send none with null"]);
});

it("offers to confirm the address with a new key", async () => {
  const { did } = await open(has(null), { holdsKey: true });
  expect(await says(`${en["email.unconfirmed"]} ${en["email.wayOff"]}`)).toBeOnTheScreen();
  // One thing, and what the key would sign for another address then.
  expect(screen.getByText(en["email.notices"])).toBeOnTheScreen();
  expect(screen.queryByText(en["email.wayBack"])).toBeNull();
  await press("Confirm it for notices only");
  await press("Confirm it for notices only");
  await waitFor(() => expect(screen.queryByText(new RegExp(en["email.unconfirmed"]))).toBeNull());
  // This device still has the key, so it asks for nothing.
  expect(did()).toEqual([`sign ${OLD} with the key here`, `send ${OLD} with null`]);
});

it("takes a key file, also after the person cancelled while its dialog was open", async () => {
  const value: OpenedKeyFile = {
    ...{ opener: "f0", name: "whitespace-key-f0.txt", account: null },
    secret: new Uint8Array(32),
  };
  const never = deferred<Awaited<ReturnType<KeyFileApi["open"]>>>();
  const choose = jest.fn(() => never.promise);
  const { did } = await open(none, { keyFile: { save: jest.fn(), open: choose } });
  const begin = async () => {
    await type("email-address", NEW);
    await press(en["email.add"]);
    await press(en["keyFile.instead"]);
    expect(await screen.findByText(en["keyFile.atOnce"])).toBeOnTheScreen();
    await press(en["keyFile.choose"]);
  };
  await begin();
  await press(en["common.cancel"]);
  expect(await screen.findByTestId("email-address")).toBeOnTheScreen();
  expect(did()).toEqual([]);

  choose.mockResolvedValueOnce({ ok: true, value });
  await begin();
  expect(await screen.findByTestId("email-code")).toBeOnTheScreen();
  expect(did()[0]).toBe(`sign ${NEW} for the way back with whitespace-key-f0.txt`);
});

it("shows no address that the key did not sign", async () => {
  await open({ address: null, fits: false, consent: "of another", consentedOn: 20_000 });
  expect(await screen.findByText(en["email.mismatch"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: "Remove the address" })).toBeNull();
  expect(screen.getByTestId("email-address")).toBeOnTheScreen();
});

it("says on a new device from when it can change the address, and offers nothing before", async () => {
  await open(has(), { newUntil: Date.UTC(2027, 0, 15, 12) / 1000 });
  expect(await screen.findByTestId("new-device")).toHaveTextContent(/January 15, 2027/);
  expect(await screen.findByTestId("email-now")).toBeOnTheScreen();
  expect(screen.queryByTestId("email-address")).toBeNull();
  expect(screen.queryByRole("button", { name: "Remove the address" })).toBeNull();
});

it("throws away what was signed when the person cancels", async () => {
  const { did } = await open(none, { holdsKey: true });
  for (const address of [NEW, NEW]) {
    await type("email-address", address);
    await press(en["email.add"]);
    await press("Add this address");
    await screen.findByTestId("email-code");
    await press(en["common.cancel"]);
  }
  expect(did().filter((one) => one.startsWith("sign"))).toHaveLength(2);
});

it("throws away what was signed when another page opens over it", async () => {
  const { did, queue } = await open(has(), { holdsKey: true });
  await press("Remove the address");
  queue("sendEmail", refused({ kind: "unreachable" }));
  await press("Remove the address");
  expect(await screen.findByRole("button", { name: en["common.tryAgain"] })).toBeOnTheScreen();
  await act(async () => router.push("/account"));
  await act(async () => router.back());
  await press("Remove the address");
  await waitFor(() => expect(did()).toHaveLength(4));
  expect(did()[2]).toBe("sign null with the key here");
});

it("sends nothing that the key signed after the person left", async () => {
  const { api, did } = await open(has(), { holdsKey: true });
  const late = deferred<Awaited<ReturnType<typeof api.email.sign>>>();
  const sign = jest.spyOn(api.email, "sign").mockReturnValue(late.promise);
  await press("Remove the address");
  await press("Remove the address");
  expect(sign).toHaveBeenCalled();
  await act(async () => router.push("/account"));
  await act(async () =>
    late.resolve({ ok: true, value: { consent: "none", salt: null, address: null } }),
  );
  expect(did()).toEqual([]);
});

it("asks for no code if the hub finds the device too new, and says why", async () => {
  const { did, queue } = await open(none, { holdsKey: true });
  queue("askEmailCode", refused({ kind: "email", why: "too_new" }));
  await type("email-address", NEW);
  await press(en["email.add"]);
  await press("Add this address");
  expect(await screen.findByText(en["email.error.too_new"])).toBeOnTheScreen();
  expect(screen.queryByTestId("email-code")).toBeNull();
  expect(screen.getByTestId("email-address")).toHaveProp("accessibilityHint", en["email.own"]);
  expect(did()).toHaveLength(2);
});

it("leads there from the page of the account, and shows nothing on a hub without addresses", async () => {
  const panel = async (email: EmailState | null) => {
    const { api } = memoryApi({ email });
    const read = jest.spyOn(api.email, "read");
    await renderScreens(
      api,
      { panel: () => <EmailSection api={api} disabled={false} /> },
      "/panel",
    );
    await waitFor(() => expect(read).toHaveBeenCalled());
    await act(async () => void (await read.mock.results[0]?.value));
  };
  await panel(null);
  expect(screen.queryByTestId("email-panel")).toBeNull();
  await panel(none);
  expect(await screen.findByText(new RegExp(en["email.what"].slice(0, 40)))).toBeOnTheScreen();
  await panel({ address: null, fits: false, consent: "of another", consentedOn: 20_000 });
  expect(await screen.findByText(en["email.mismatch"])).toBeOnTheScreen();
  expect(screen.queryByText(en["email.none"])).toBeNull();
  await panel(has());
  expect(await says(`Whitespace writes to ${inSentence(OLD)}.`)).toBeOnTheScreen();
  expect(screen.getByRole("link", { name: en["email.look"] })).toBeOnTheScreen();
});
