// Where the app asks for the email address by itself: after a sign-up, and
// after a new key for the account that could not take the address along.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor } from "expo-router/testing-library";
import type { Device } from "../devices/devices";
import { ReplacementOutcome } from "../devices/ReplacementOutcome";
import { answerOf } from "../devices/replacement";
import { EmailScreen } from "../email/EmailScreen";
import { EmailStep } from "../email/EmailStep";
import type { EmailState } from "../email/email";
import type { AccountApi, Outcome } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { deferred, memoryApi, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const ADDRESS = "mira@mail.example";
const none: EmailState = { address: null, fits: true, consent: null, consentedOn: null };
const has = (use: "notices" | null): EmailState => ({
  address: { text: ADDRESS, language: "en", confirmedOn: 20_000, use },
  fits: true,
  consentedOn: 20_000,
  consent: use && ADDRESS,
});
const own: Device = {
  ...{ id: "own", own: true, signedInAt: 0, newUntil: null, pausedUntil: null, endedAt: null },
};
const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));

/** What became of the new key, as the notices above every screen say it. */
function Said({ api }: { api: AccountApi }) {
  const store = storesFor(api).replacement;
  const { said } = useSnapshot(store);
  return said && <ReplacementOutcome {...{ api, said, store }} start={() => {}} />;
}

describe("after a sign-up", () => {
  const step = async (memory: ReturnType<typeof memoryApi>) => {
    const onDone = jest.fn();
    await renderScreens(memory.api, {
      index: () => <EmailStep api={memory.api} onDone={onDone} />,
    });
    return onDone;
  };

  it("asks for an address, and goes on once the code came back", async () => {
    const memory = memoryApi({ email: none, devices: [own], holdsRootKey: true });
    const onDone = await step(memory);
    expect(await screen.findByText(en["email.stepTitle"])).toBeOnTheScreen();
    expect(screen.getByText(en["email.wayBack"])).toBeOnTheScreen();
    await fireEvent.changeText(screen.getByTestId("email-address"), ADDRESS);
    await press(en["email.add"]);
    await press("Add this address");
    await fireEvent.changeText(await screen.findByTestId("email-code"), "11112222");
    expect(onDone).not.toHaveBeenCalled();
    await press(en["email.confirm"]);
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
    expect(memory.requests).toContain(`send ${ADDRESS} for the way back with 11112222`);
  });

  it("lets the person go on without one, also while the hub does not answer", async () => {
    const memory = memoryApi({ devices: [own] });
    jest
      .spyOn(memory.api.email, "read")
      .mockReturnValue(deferred<Outcome<EmailState | null>>().promise);
    const onDone = await step(memory);
    await press(en["recovery.later"]);
    expect(onDone).toHaveBeenCalledTimes(1);
  });

  it.each<[string, EmailState | null, Device]>([
    ["on a hub that takes no addresses", null, own],
    ["for an account that has one", has("notices"), own],
    ["if the hub names one that the key did not sign for", { ...none, fits: false }, own],
    ["on a device that is new", none, { ...own, newUntil: 2_000_000_000 }],
  ])("asks nothing %s", async (_, email, device) => {
    const onDone = await step(memoryApi({ email, devices: [device] }));
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
    expect(screen.queryByTestId("email-address")).toBeNull();
  });
});

describe("after a new key that said nothing of the address", () => {
  const unread = answerOf({
    ...{ ok: true, at: 1_800_000_000, backups: null, only_openers: false, address_unread: true },
  });

  async function replaced(email: Outcome<EmailState | null>, onRead = () => {}) {
    const { api, queue } = memoryApi({
      ...{ email: email.ok ? email.value : null, devices: [own], holdsRootKey: true },
    });
    if (!email.ok) queue("readEmail", email);
    const { read } = api.email;
    jest.spyOn(api.email, "read").mockImplementation(() => read().finally(onRead));
    jest.spyOn(api.replacement, "replace").mockResolvedValue(unread);
    const store = storesFor(api).replacement;
    await store.replace({ from: null, fresh: null, keep: [], keepPasskeys: [] });
    await renderScreens(api, {
      index: () => <Said api={api} />,
      "email-address": () => <EmailScreen api={api} />,
    });
    expect(await screen.findByText(en["replace.replaced"])).toBeOnTheScreen();
    return store;
  }

  it("leads to the page that confirms the address, and says it no more after that", async () => {
    const store = await replaced({ ok: true, value: has(null) });
    const says = `${en["email.unconfirmed"]} ${en["email.wayOff"]}`;
    expect(await screen.findByText(says)).toBeOnTheScreen();
    await press(en["email.look"]);
    await press("Confirm it for notices only");
    await press("Confirm it for notices only");
    await waitFor(() => expect(store.getSnapshot().said).not.toHaveProperty("addressUnread"));
    expect(store.getSnapshot().said).toMatchObject({ kind: "replaced" });
  });

  it("says so if the address still cannot be read", async () => {
    await replaced(refused({ kind: "unreachable" }));
    expect(await screen.findByText(new RegExp(en["email.unread"]))).toBeOnTheScreen();
  });

  it("says nothing of an address that the account does not have", async () => {
    const read = jest.fn();
    await replaced({ ok: true, value: none }, read);
    await waitFor(() => expect(read).toHaveBeenCalled());
    expect(screen.queryByRole("button", { name: en["email.look"] })).toBeNull();
  });
});
