// What the app says and signs once an email address opens a way back into the
// account. Only the build of the browser suite does (`email/offered.ts`).

import { MESSAGES } from "@whitespace/i18n";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { EmailScreen } from "../email/EmailScreen";
import { EMAIL_PATH, type EmailState } from "../email/email";
import { KeyAway } from "../passkeys/KeyAway";
import { PasskeysScreen } from "../passkeys/PasskeysScreen";
import { PASSKEYS_PATH, type Passkey, type PasskeyList } from "../passkeys/passkeys";
import type { Outcome } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { deferred, memoryApi, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

jest.mock("../email/offered", () => {
  const isOn = (state: EmailState | null) => state?.address?.use === "way-back";
  return { WAY_BACK_OFFERED: true, countsAsWayIn: isOn };
});

const en = MESSAGES.en;
const has = (use: "notices" | "way-back" | null): EmailState => ({
  address: { text: "mira@mail.example", language: "en", confirmedOn: 20_000, use },
  ...{ fits: true, consent: use },
});

it.each([
  [
    "a first address opens it",
    { address: null, fits: true, consent: null },
    " for the way back",
    "wayBack",
  ],
  ["another address keeps it on", has("way-back"), " for the way back", "wayBack"],
  ["another address keeps it off", has("notices"), "", "notices"],
] as const)("%s", async (_, email, use, says) => {
  const { api, requests } = memoryApi({ email });
  const page = () => <EmailScreen api={api} holdsKey />;
  await renderScreens(api, { "email-address": page }, EMAIL_PATH);
  expect(await screen.findByText(en[`email.${says}`])).toBeOnTheScreen();
  await fireEvent.changeText(await screen.findByTestId("email-address"), "new@mail.example");
  const add = en[email.address === null ? "email.add" : "email.change"];
  await fireEvent.press(screen.getByRole("button", { name: add }));
  await fireEvent.press(await screen.findByRole("button", { name: "Add this address" }));
  await screen.findByTestId("email-code");
  expect(requests).toContain(`sign new@mail.example${use} with the key here`);
});

const passkey: Passkey = {
  ...{ id: "phone", credentialId: new Uint8Array([1]), name: "phone", madeAt: 0, opened: true },
  ...{ takenAt: 0, takenBy: "own" },
};

async function open(email: EmailState, passkeys: Passkey[], holdsKey = false) {
  const memory = memoryApi({ email, passkeys });
  await show(memory, EMAIL_PATH, holdsKey);
  return () => memory.requests.filter((one) => /^(sign|send)/.test(one));
}

async function show({ api }: ReturnType<typeof memoryApi>, path: string, holdsKey = false) {
  await renderScreens(
    api,
    {
      _layout: () => <Stack />,
      "email-address": () => <EmailScreen api={api} holdsKey={holdsKey} />,
      "key-off-phone": () => <KeyAway api={api} leave={() => {}} />,
    },
    path,
  );
}
const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));

it.each([
  [1, /Then only .*phone.* opens your account, .* nobody can bring your account back/],
  [2, /These still open your account: .*phone.* and .*stick/],
])("says what is left before it switches the way back off, with %s", async (count, left) => {
  const stick = { ...passkey, id: "stick", name: "stick" };
  const unseen = { ...passkey, id: "unseen", name: "unseen", opened: false };
  const did = await open(has("way-back"), [...[passkey, stick].slice(0, count), unseen]);
  await press("Remove the address");
  expect(await screen.findByText(/The way back into your account goes with it/)).toHaveTextContent(
    left,
  );
  await press(en["common.cancel"]);
  await press("Switch the way back off");
  expect(await screen.findByText(left)).not.toHaveTextContent(/unseen/);
  await press(en["passkey.words"]);
  await fireEvent.changeText(await screen.findByTestId("phrase"), "the words");
  await press("Switch the way back off");
  expect(await screen.findByText(en["email.notices"])).toBeOnTheScreen();
  expect(did()).toEqual([
    "sign mira@mail.example with the words",
    "send mira@mail.example with null",
  ]);
});

it("asks only with what the hub lists by now, also if the session has an older list", async () => {
  const stick = { ...passkey, id: "stick", name: "stick" };
  const memory = memoryApi({ email: has("way-back"), passkeys: [passkey, stick] });
  await storesFor(memory.api).passkeys.load();
  const answer = deferred<Outcome<PasskeyList>>();
  memory.queue("readPasskeys", answer.promise);
  await show(memory, EMAIL_PATH);
  for (const name of ["Switch the way back off", "Remove the address"]) {
    expect(await screen.findByRole("button", { name })).toBeDisabled();
  }
  const value = { passkeys: [passkey], requests: [], list: null, holdsRootKey: false };
  await act(async () => answer.resolve({ ok: true, value }));
  await press("Switch the way back off");
  expect(await screen.findByText(/Then only .*phone.* opens your account/)).toBeOnTheScreen();
});

it("keeps the way back as long as only this device holds the key", async () => {
  await open(has("way-back"), [], true);
  expect(await screen.findByText(en["email.keepFirst"])).toBeOnTheScreen();
  expect(screen.getByRole("link", { name: en["account.keep"] })).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: "Switch the way back off" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Remove the address" })).toBeNull();
});

it.each([
  ["notices", "Switch the way back on"],
  [null, "Confirm it and the way back"],
] as const)(
  "with an address for %s, it says what the way back means and turns it on",
  async (use, name) => {
    const did = await open(has(use), [], true);
    await press(name);
    expect(await screen.findByText(/Whoever reads the mail of this address/)).toBeOnTheScreen();
    await press(name);
    expect(await screen.findByText(en["email.wayBack"])).toBeOnTheScreen();
    expect(did()[0]).toBe("sign mira@mail.example for the way back with the key here");
  },
);

it.each([
  ["way-back", "costLossMail", 1],
  ["notices", "costLoss", 0],
] as const)(
  "an account with an address for %s reads what it loses without its keys",
  async (use, costs, asks) => {
    await open(has(use), [passkey]);
    await act(async () => router.push("/key-off-phone"));
    expect(await screen.findByText(en[`away.${costs}`])).toBeOnTheScreen();
    expect(screen.queryAllByText(en["away.mailBody"])).toHaveLength(asks);
  },
);

it("promises nothing about the way back while it cannot read the address", async () => {
  const memory = memoryApi({ email: has("way-back"), passkeys: [passkey] });
  memory.queue("readEmail", refused({ kind: "unreachable" }));
  await show(memory, "/key-off-phone");
  expect(await screen.findByText(en["away.costLossUnknown"])).toBeOnTheScreen();
  expect(screen.queryByText(en["away.costLoss"])).toBeNull();
  expect(screen.getByText(en["away.mailBody"])).toBeOnTheScreen();
});

it("says what holds once the person comes back from the page of the address", async () => {
  const memory = memoryApi({ email: has("way-back"), passkeys: [passkey] });
  await show(memory, "/key-off-phone");
  expect(await screen.findByText(en["away.costLossMail"])).toBeOnTheScreen();
  await act(async () => router.push(EMAIL_PATH));
  await press("Switch the way back off");
  await press(en["passkey.words"]);
  await fireEvent.changeText(await screen.findByTestId("phrase"), "the words");
  await press("Switch the way back off");
  await screen.findByText(en["email.notices"]);
  await act(async () => router.back());
  expect(await screen.findByText(en["away.costLoss"])).toBeOnTheScreen();
  expect(screen.queryByText(en["away.mailBody"])).toBeNull();
});

it.each([
  ["for the way back", { ok: true, value: has("way-back") }, false],
  ["for notices", { ok: true, value: has("notices") }, true],
  ["that it cannot read", refused({ kind: "unreachable" }), true],
] as const)(
  "with an address %s, it says rightly whether a passkey is the only way in",
  async (_, address, only) => {
    const { api, queue } = memoryApi({ passkeys: [passkey] });
    queue("readEmail", address);
    await renderScreens(api, { passkeys: () => <PasskeysScreen api={api} /> }, PASSKEYS_PATH);
    await screen.findByTestId("passkey");
    expect(screen.queryAllByText(en["passkeys.single"])).toHaveLength(only ? 1 : 0);
  },
);
