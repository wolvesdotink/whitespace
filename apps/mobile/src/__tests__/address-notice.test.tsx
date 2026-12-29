// The notice on every other device that the email address of the account is
// another one, or is for something else: with it somebody who had the key for a
// moment could take the account 14 days later.

import { MESSAGES } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { AppState } from "react-native";
import { AccountNotices } from "../devices/AccountNotices";
import type { EmailState } from "../email/email";
import { storesFor } from "../state/accountStores";
import { inSentence } from "../testing/fixtures";
import { memoryApi, refused } from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
/** January 15, 2027. */
const DAY = 20_833;
const OLD = "ada@mail.example";
const NEW = "thief@mail.example";
const own = {
  ...{ id: "own", own: true, signedInAt: 1_700_000_000 },
  ...{ newUntil: null, pausedUntil: null, endedAt: null },
};

type Use = "notices" | "way-back" | null;
const has = (
  text: string,
  use: Use,
  consent: string | null = `${text.length} ${use}`,
): EmailState => ({
  address: { text, language: "en", confirmedOn: DAY - 100, use },
  ...{ fits: true, consent, consentedOn: consent === null ? null : DAY },
});
const none: EmailState = { address: null, fits: true, consent: null, consentedOn: null };
const removed: EmailState = { ...none, consent: "none", consentedOn: DAY };

afterEach(() => jest.restoreAllMocks());

const toFront = () =>
  act(async () => {
    for (const [, changed] of jest.mocked(AppState.addEventListener).mock.calls) changed("active");
  });
const alerts = () => screen.queryAllByTestId("account-notice");
const press = (name: string) => fireEvent.press(screen.getByRole("button", { name }));

async function start(email: EmailState | null, storage = memoryStorage()) {
  const memory = memoryApi({ devices: [own], email }, { storage });
  const read = jest.spyOn(memory.api.email, "read");
  const page = () => <AccountNotices api={memory.api} onShown={() => {}} onStopped={() => {}} />;
  const routes = { index: page, "email-address": page, "new-recovery-words": () => null };
  const { unmount } = await renderScreens(memory.api, routes);
  return { ...memory, read, storage, unmount };
}

const on = "That was on January 15, 2027.";
it.each([
  [
    "a first one",
    none,
    has(NEW, "way-back"),
    `Your account has an email address now: ${inSentence(NEW)}. It opens a way back into your account. ${on}`,
  ],
  [
    "another one",
    has(OLD, "way-back"),
    has(NEW, "notices"),
    `Your account has another email address now: ${inSentence(NEW)}. It opens no way back into your account. ${on}`,
  ],
  [
    "none any more",
    has(OLD, "way-back"),
    removed,
    `Your account has no email address any more. ${on}`,
  ],
  [
    // The key that removed it is gone, and its statement with it.
    "none any more, and a new key since",
    has(OLD, "way-back"),
    none,
    `Your account has no email address any more.`,
  ],
  [
    "a way back",
    has(OLD, "notices"),
    has(OLD, "way-back"),
    `The way back into your account by email was switched on, for ${inSentence(OLD)}. ${on}`,
  ],
  [
    "no way back any more",
    has(OLD, "way-back"),
    has(OLD, "notices"),
    `The way back into your account by email was switched off, for ${inSentence(OLD)}. ${on}`,
  ],
])("tells of %s, until the person dismisses it for good", async (_, before, after, sentence) => {
  const { api, world, storage, unmount } = await start(before);
  // What was there at the first look is no news.
  expect(alerts()).toHaveLength(0);
  // A stolen device that is blocked by now must not name the mailbox.
  expect(JSON.stringify(api.knownAddress().read())).not.toContain("mail.example");
  world.email = after;
  await toFront();
  expect(screen.getByRole("alert")).toHaveTextContent(sentence, { exact: true });
  expect(screen.getByText(en["email.news.help"])).toBeOnTheScreen();
  await unmount();

  const again = await start(after, storage);
  expect(alerts()).toHaveLength(1);
  await press(en["devices.dismiss"]);
  expect(alerts()).toHaveLength(0);
  await again.unmount();
  const last = await start(after, storage);
  expect(alerts()).toHaveLength(0);
  expect(last.read).not.toHaveBeenCalled();
});

it.each([
  ["before the next start", undefined],
  ["and whose answer got lost", refused({ kind: "unreachable" })],
])("says nothing of what this device changed itself %s", async (_, lost) => {
  const storage = memoryStorage();
  const first = await start(has(OLD, "notices"), storage);
  const address = { text: OLD, wayBack: true };
  if (lost !== undefined) first.queue("sendEmail", lost);
  await act(async () => {
    const { address: watch } = storesFor(first.api);
    await watch.send({ consent: "own", salt: null, address }, null);
  });
  const own = has(OLD, "way-back", "own");
  let { world } = first;
  if (lost === undefined) {
    await first.unmount();
    ({ world } = await start(own, storage));
  } else {
    world.email = own;
    await toFront();
  }
  expect(alerts()).toHaveLength(0);
  // Of what somebody else did next it does.
  world.email = has(OLD, "notices", "theirs");
  await toFront();
  expect(alerts()).toHaveLength(1);
});

it("leads to the page of the address", async () => {
  const { world } = await start(has(OLD, "notices"));
  world.email = has(NEW, "way-back");
  await toFront();
  await fireEvent.press(screen.getByRole("link", { name: en["email.title"] }));
  expect(screen).toHavePathname("/email-address");
  // That page says what holds now.
  expect(alerts()).toHaveLength(0);
});

it("leads to a new key if it was somebody else, and reminds of that", async () => {
  const { world } = await start(has(OLD, "notices"));
  world.email = has(NEW, "way-back");
  await toFront();
  await press(en["devices.someoneElse"]);
  expect(screen).toHavePathname("/new-recovery-words");
  await act(() => router.back());
  expect(alerts()).toHaveLength(0);
  expect(screen.getByText(en["devices.reminder"])).toBeOnTheScreen();
});

it("tells nothing that the key to the account did not sign", async () => {
  const { world } = await start(has(OLD, "way-back"));
  for (const email of [
    { ...none, fits: false, consent: "of another" },
    // A new key could not take it along, and its page said so.
    has(OLD, null, null),
  ]) {
    world.email = email;
    await toFront();
    expect(alerts()).toHaveLength(0);
  }
  world.email = has(OLD, "notices");
  await toFront();
  expect(screen.getByRole("alert")).toHaveTextContent(/was switched off/);
});

it("tells of a change once a hub that could read no address can again", async () => {
  const { world, queue } = await start(has(OLD, "notices"));
  world.email = has(OLD, "way-back");
  queue("readEmail", { ok: true, value: null });
  await toFront();
  expect(alerts()).toHaveLength(0);
  await toFront();
  expect(screen.getByRole("alert")).toHaveTextContent(/was switched on/);
});

it("asks nothing on a hub that keeps no addresses", async () => {
  const { read, requests } = await start(null);
  await toFront();
  expect(read).not.toHaveBeenCalled();
  expect(requests).toContain("GET /identity/accounts/{account}/keys");
  expect(alerts()).toHaveLength(0);
});
