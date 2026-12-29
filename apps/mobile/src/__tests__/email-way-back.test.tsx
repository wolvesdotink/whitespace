// What the app says and signs once an email address opens a way back into the
// account. Only the build of the browser suite does (`email/offered.ts`).

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen } from "expo-router/testing-library";
import { EmailScreen } from "../email/EmailScreen";
import { EMAIL_PATH, type EmailState } from "../email/email";
import { PasskeysScreen } from "../passkeys/PasskeysScreen";
import { PASSKEYS_PATH } from "../passkeys/passkeys";
import { memoryApi } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

jest.mock("../email/offered", () => {
  const isOn = (state: EmailState | null) => state?.address?.use === "way-back";
  return { WAY_BACK_OFFERED: true, countsAsWayIn: isOn };
});

const en = MESSAGES.en;
const has = (use: "notices" | "way-back"): EmailState => ({
  address: { text: "mira@mail.example", language: "en", confirmedOn: 20_000, use },
  ...{ fits: true, consent: use },
});

it.each([
  ["a first address opens it", { address: null, fits: true, consent: null }, " for the way back"],
  ["another address keeps it on", has("way-back"), " for the way back"],
  ["another address keeps it off", has("notices"), ""],
])("%s", async (_, email, use) => {
  const { api, requests } = memoryApi({ email });
  const page = () => <EmailScreen api={api} holdsKey />;
  await renderScreens(api, { "email-address": page }, EMAIL_PATH);
  expect(await screen.findByText(en["email.wayBack"])).toBeOnTheScreen();
  expect(screen.queryByText(en["email.noWayBack"])).toBeNull();
  await fireEvent.changeText(await screen.findByTestId("email-address"), "new@mail.example");
  const add = en[email.address === null ? "email.add" : "email.change"];
  await fireEvent.press(screen.getByRole("button", { name: add }));
  await fireEvent.press(await screen.findByRole("button", { name: "Add this address" }));
  await screen.findByTestId("email-code");
  expect(requests).toContain(`sign new@mail.example${use} with the key here`);
});

it.each([
  ["way-back", false],
  ["notices", true],
] as const)("with an address for %s, a passkey is the only way in: %s", async (use, only) => {
  const passkey = {
    ...{ id: "phone", credentialId: new Uint8Array([1]), name: "phone", madeAt: 0, opened: true },
    ...{ takenAt: 0, takenBy: "own" },
  };
  const { api } = memoryApi({ email: has(use), passkeys: [passkey] });
  await renderScreens(api, { passkeys: () => <PasskeysScreen api={api} /> }, PASSKEYS_PATH);
  await screen.findByTestId("passkey");
  expect(screen.queryAllByText(en["passkeys.single"])).toHaveLength(only ? 1 : 0);
});
