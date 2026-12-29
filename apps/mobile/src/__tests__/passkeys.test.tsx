// Passkeys in the whole app, on a device and a hub in memory: from the
// sign-up to the page a person came for, the ways on when there is no
// passkey, and the sign-in. What the hub and the device hold after each press
// is in session-passkeys.test.ts.

import * as core from "@whitespace/crypto";
import { type MemoryPasskeys, memoryPasskeys } from "@whitespace/crypto/test-passkeys";
import { MESSAGES } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import * as publicHub from "../session/publicHub";
import { createAccount, fillProfile, keepWords, openAppAt, press } from "../testing/app";
import { fakeHub } from "../testing/fakeHub";
import { deferred } from "../testing/memoryApi";
import { typePhrase } from "../testing/phrase";
import { type EnvironmentExtras, environmentFor, newDevice } from "../testing/session";
import { systemBack } from "../testing/systemBack";

// Each test walks the whole app through many screens: under two seconds on
// a quiet machine, and over Jest's limit of five beside other work.
jest.setTimeout(20_000);

jest.mock("expo-localization", () => ({ useLocales: () => [{ languageTag: "en-US" }] }));
jest.mock("../legal/useLegalText", () => ({
  useLegalText: () => ({ state: { kind: "none" }, retry: () => {} }),
}));

const en = MESSAGES.en;
let crypto: core.WhitespaceCrypto;
let hubRootKey: Uint8Array;

beforeAll(async () => {
  crypto = await core.loadCrypto();
  const root = crypto.generateRootKey();
  hubRootKey = root.verifyingKey;
  root.dispose();
});

function newPlace() {
  const passkeys = memoryPasskeys();
  jest.spyOn(passkeys, "create");
  jest.spyOn(passkeys, "open");
  return { device: newDevice(), hub: fakeHub(crypto), passkeys };
}

type Place = Omit<ReturnType<typeof newPlace>, "passkeys"> & { passkeys?: MemoryPasskeys };

function open({ device, hub, passkeys }: Place, url = "/", more: EnvironmentExtras = {}) {
  const extras = { ...more, ...(passkeys !== undefined && { passkeys }) };
  return openAppAt(url, environmentFor(device, { fetch: hub.fetch, hubRootKey }, extras));
}

const heading = (name: string) => screen.findByRole("heading", { name });
const HOME = "Home, tab, 1 of 4";

/** On the profile step, whose button says that the passkey comes next. */
async function name(handle: string) {
  await fireEvent.changeText(await screen.findByLabelText(en["profileForm.handle"]), handle);
  await fireEvent.changeText(await screen.findByLabelText(en["profileForm.name"]), "Quill");
  await press("button", en["profileSetup.savePasskey"]);
}

it.each([
  ["/", en["feed.emptyTitle"]],
  ["/explore", en["explore.empty"]],
  [`/organisation-page/${"0f".repeat(16)}`, en["organisationPage.missing"]],
])(
  "leads from %s over one press to a passkey under the handle, and to that page",
  async (url, shown) => {
    const place = newPlace();
    await open(place, url);
    await createAccount(en);
    expect(screen.getByText(en["profileSetup.bodyPasskey"])).toBeOnTheScreen();
    // A handle that turns out to be taken leaves no passkey behind.
    await name("taken");
    expect(await screen.findByText(en["profileForm.error.handleTaken"])).toBeOnTheScreen();
    expect(place.passkeys.create).not.toHaveBeenCalled();
    await name("quill");
    expect(await screen.findByText(shown)).toBeOnTheScreen();
    expect(screen).toHavePathname(url);
    expect(place.passkeys.create).toHaveBeenCalledTimes(1);
    expect(place.passkeys.create).toHaveBeenCalledWith(expect.objectContaining({ name: "quill" }));
  },
);

describe("when the sheet gave no passkey", () => {
  async function refused() {
    const place = newPlace();
    place.passkeys.refuses = "dismissed";
    await open(place, "/explore");
    await createAccount(en);
    await name("quill");
    expect(await screen.findByText(en["passkey.error.dismissed"])).toBeOnTheScreen();
    expect(await heading(en["passkey.save.title"])).toBeOnTheScreen();
    return place;
  }

  it("takes another try, and then goes to the page the person came for", async () => {
    const { passkeys } = await refused();
    passkeys.refuses = null;
    await press("button", en["passkey.save.press"]);
    expect(await screen.findByText(en["explore.empty"])).toBeOnTheScreen();
  });

  it("offers the words, and the way back from them", async () => {
    const back = systemBack();
    const place = await refused();
    await press("button", en["passkey.words"]);
    expect(await heading(en["recovery.title"])).toBeOnTheScreen();
    place.passkeys.refuses = null;
    await back.button();
    // The way back is no press on the passkey, so it makes none.
    expect(await screen.findByText(en["passkey.save.until"])).toBeOnTheScreen();
    expect(place.passkeys.create).toHaveBeenCalledTimes(1);
    await press("button", en["passkey.words"]);
    await typePhrase(en);
    await press("button", en["recovery.finish"]);
    expect(await screen.findByText(en["explore.empty"])).toBeOnTheScreen();
  });

  it.each([
    ["the words", "passkey.words", "recovery.title"],
    ["neither", "recovery.later", "passkey.save.title"],
  ] as const)("goes on with %s while the system still asks", async (_, way, title) => {
    const place = newPlace();
    place.passkeys.waits = true;
    await open(place, "/explore");
    await createAccount(en);
    await name("quill");
    expect(await screen.findByRole("button", { name: en["passkey.busy"] })).toBeDisabled();
    expect(await heading(en["passkey.save.title"])).toBeOnTheScreen();
    await press("button", en[way]);
    expect(await heading(en[title])).toBeOnTheScreen();
    expect(place.passkeys.question.isOpen()).toBe(false);
    if (way === "recovery.later") await press("button", en["passkey.confirmGoOn"]);
    else {
      await typePhrase(en);
      await press("button", en["recovery.finish"]);
    }
    expect(await screen.findByText(en["explore.empty"])).toBeOnTheScreen();
  });

  it("says what is at risk before it goes on with neither, and asks again on the account page", async () => {
    const back = systemBack();
    const place = await refused();
    await back.button();
    expect(await screen.findByText(en["passkey.confirmLater"])).toBeOnTheScreen();
    await back.button();
    await press("button", en["recovery.later"]);
    await press("button", en["passkey.confirmGoOn"]);
    expect(await screen.findByText(en["explore.empty"])).toBeOnTheScreen();

    place.passkeys.refuses = null;
    await press("button", "Profile, tab, 4 of 4");
    expect(await screen.findByText(en["account.phraseDue"])).toBeOnTheScreen();
    await press("link", en["account.keep"]);
    // Nobody pressed a button that said so, so no sheet opens.
    expect(await screen.findByText(en["passkey.save.until"])).toBeOnTheScreen();
    expect(place.passkeys.create).toHaveBeenCalledTimes(1);
    await press("button", en["passkey.save.press"]);
    await screen.findByRole("button", { name: en["ownProfile.account"] });
    expect(screen.queryByTestId("phrase-reminder")).toBeNull();
    await press("button", en["ownProfile.account"]);
    expect(await screen.findByText(en["account.passkeySaved"])).toBeOnTheScreen();
    // Nobody saw it open the account, and this is the last moment to say so.
    await press("button", en["account.signOut"]);
    expect(await screen.findByText(en["account.confirmDue"], { exact: false })).toBeOnTheScreen();
  });
});

it.each([
  ["the hub did not answer", "problem.unreachable"],
  ["the device failed", "problem.unexpected"],
] as const)("reads again where the person stands after %s", async (_, why) => {
  const place = newPlace();
  const readOpeners = jest.fn(core.readOpeners);
  await open(place, "/", { loadCore: async () => ({ ...core, readOpeners }) });
  await createAccount(en);
  if (why === "problem.unreachable") place.hub.queue("GET /identity/openers", "lost");
  else readOpeners.mockRejectedValueOnce(new Error("the store is gone"));
  await name("quill");
  expect(await screen.findByText(en[why])).toBeOnTheScreen();
  expect(place.passkeys.create).not.toHaveBeenCalled();
  await press("button", en["common.tryAgain"]);
  expect(await heading(en["passkey.save.title"])).toBeOnTheScreen();
});

it("asks for the new passkey at the next start, and lets the person in without it", async () => {
  const place = newPlace();
  const first = await open(place);
  await createAccount(en);
  await name("quill");
  await screen.findByRole("button", { name: HOME });
  await first.unmount();
  await open(place);
  expect(await heading(en["passkey.check.title"])).toBeOnTheScreen();
  expect(place.passkeys.open).not.toHaveBeenCalled();
  // The hub has the passkey, so nothing is at risk and nothing asks twice.
  await press("button", en["recovery.later"]);
  expect(await screen.findByRole("button", { name: HOME })).toBeOnTheScreen();
});

it("signs an address right after the passkey without a second touch, and after a reload only with it", async () => {
  const place = newPlace();
  const signAddress = jest.fn(core.signAddress);
  // The hub in memory keeps no addresses.
  const none = { ok: true, address: null, fits: true, consent: null, consentedOn: null } as const;
  const loadCore = async () => ({ ...core, readAddress: async () => none, signAddress });
  const add = async () => {
    expect(await heading(en["email.stepTitle"])).toBeOnTheScreen();
    await fireEvent.changeText(screen.getByTestId("email-address"), "quill@mail.example");
    await press("button", en["email.add"]);
  };
  const first = await open(place, "/", { loadCore });
  await createAccount(en);
  await name("quill");
  await add();
  await press("button", "Add this address");
  await waitFor(() => expect(signAddress).toHaveBeenCalledTimes(1));
  expect(place.passkeys.open).not.toHaveBeenCalled();
  await first.unmount();

  await open(place, "/", { loadCore });
  await heading(en["passkey.check.title"]);
  await press("button", en["recovery.later"]);
  place.passkeys.refuses = "dismissed";
  await add();
  await press("button", "Add this address with a passkey");
  expect(await screen.findByText(en["passkey.error.dismissed"])).toBeOnTheScreen();
  expect(signAddress).toHaveBeenCalledTimes(1);
});

it("asks for the key file at the next start where there are no passkeys, and holds nobody there", async () => {
  const { device, hub } = newPlace();
  const first = await open({ device, hub });
  await createAccount(en);
  await fillProfile(en, "quill", "Quill");
  await press("button", en["recovery.later"]);
  await press("button", en["recovery.confirmGoOn"]);
  await screen.findByRole("button", { name: HOME });
  await first.unmount();

  // The settings put a file on the list, and the app ended there.
  const file = {
    ...{ id: new Uint8Array([1]), credentialId: null, name: "file.txt", madeOn: 0 },
    ...{ opened: false, takenOn: null, takenBy: null },
  };
  const readOpeners: typeof core.readOpeners = async (...on) => {
    const read = await core.readOpeners(...on);
    return read.ok ? { ...read, openers: [file] } : read;
  };
  // The dialog that some browsers never report as closed, and then one that they do.
  const pickSmallFile = jest.fn<Promise<Uint8Array | null>, []>(async () => null);
  pickSmallFile.mockReturnValueOnce(new Promise(() => {}));
  const files = { saveFile: async () => false, pickSmallFile };
  await open({ device, hub }, "/", { ...files, loadCore: async () => ({ ...core, readOpeners }) });
  expect(await heading(en["keyFile.check.title"])).toBeOnTheScreen();
  await press("button", en["keyFile.choose"]);
  await press("button", en["common.cancel"]);
  expect(await screen.findByText(en["keyFile.error.dismissed"])).toBeOnTheScreen();
  await press("button", en["keyFile.choose"]);
  expect(pickSmallFile).toHaveBeenCalledTimes(2);
  expect(await screen.findByText(en["keyFile.error.dismissed"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["common.cancel"] })).toBeNull();
  expect(await screen.findByRole("button", { name: en["passkey.words"] })).toBeEnabled();
  expect(screen.queryByRole("button", { name: en["passkey.save.press"] })).toBeNull();
  await press("button", en["recovery.later"]);
  expect(await screen.findByRole("button", { name: HOME })).toBeOnTheScreen();
  await press("button", "Profile, tab, 4 of 4");
  await press("button", en["ownProfile.account"]);
  expect(await screen.findByText(en["account.keyFileSaved"])).toBeOnTheScreen();
  await press("link", en["keyFile.check.title"]);
  expect(await heading(en["keyFile.check.title"])).toBeOnTheScreen();
});

it("offers another passkey only where the one at the hub gives no answer for itself", async () => {
  const place = newPlace();
  const first = await open(place);
  await createAccount(en);
  await name("quill");
  await screen.findByRole("button", { name: HOME });
  await first.unmount();
  const provePasskey = jest.fn(core.provePasskey);
  await open(place, "/", { loadCore: async () => ({ ...core, provePasskey }) });
  const another = () => screen.queryByRole("button", { name: en["passkey.another"] });
  await heading(en["passkey.check.title"]);
  expect(another()).toBeNull();

  // The hub's answer is what does not hold, and the passkey may be fine.
  provePasskey.mockResolvedValueOnce({ ok: false, step: "unverified", code: "broken_chain" });
  await press("button", en["passkey.use.press"]);
  expect(await screen.findByText(en["passkey.error.not_fitting"])).toBeOnTheScreen();
  expect(another()).toBeNull();

  provePasskey.mockResolvedValueOnce({ ok: false, step: "closed" });
  await press("button", en["passkey.use.press"]);
  expect(await screen.findByText(en["passkey.error.not_opening"])).toBeOnTheScreen();
  await press("button", en["passkey.another"]);
  expect(await screen.findByRole("button", { name: HOME })).toBeOnTheScreen();
  expect(place.passkeys.create).toHaveBeenCalledTimes(2);
});

it("shows the words to somebody who has no handle yet to name a passkey by, and lets them leave", async () => {
  const place = newPlace();
  await open(place);
  await createAccount(en);
  await press("button", en["account.title"]);
  await press("link", en["account.keep"]);
  expect(await heading(en["recovery.title"])).toBeOnTheScreen();
  expect(place.passkeys.create).not.toHaveBeenCalled();
  await press("button", en["recovery.later"]);
  expect(await screen.findByText(en["account.phraseDue"])).toBeOnTheScreen();
  expect(screen).toHavePathname("/account");
});

it("speaks of no passkey where there are none, at the sign-up and at the sign-in", async () => {
  const { device, hub } = newPlace();
  const first = await open({ device, hub });
  await createAccount(en);
  expect(screen.queryByText(en["profileSetup.bodyPasskey"])).toBeNull();
  await fillProfile(en, "taken", "Quill");
  await screen.findByText(en["profileForm.error.handleTaken"]);
  await keepWords(en, "quill", "Quill");
  expect(await screen.findByRole("button", { name: HOME })).toBeOnTheScreen();
  await first.unmount();

  await open({ device: newDevice(), hub });
  await press("link", en["welcome.signIn"]);
  expect(await screen.findByText(en["signIn.choose"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["passkey.signIn.use"] })).toBeNull();
});

describe("signing in", () => {
  afterEach(() => jest.restoreAllMocks());

  it("opens the sheet from the welcome screen, and says behind it what else there is", async () => {
    const { passkeys, ...place } = newPlace();
    await open({ ...place, passkeys });
    await press("link", en["welcome.signIn"]);
    expect(passkeys.open).toHaveBeenCalledTimes(1);
    expect(passkeys.open).toHaveBeenCalledWith();
    expect(await screen.findByText(en["passkey.error.dismissed"])).toBeOnTheScreen();
    expect(screen).toHavePathname("/sign-in");
    await press("button", en["passkey.signIn.use"]);
    expect(passkeys.open).toHaveBeenCalledTimes(2);
    await press("link", en["passkey.signIn.words"]);
    expect(await screen.findByTestId("phrase")).toBeOnTheScreen();
  });

  it("leads to the words while the system still asks, and then nobody waits for the passkey", async () => {
    const place = newPlace();
    place.passkeys.waits = true;
    await open(place);
    await press("link", en["welcome.signIn"]);
    expect(await screen.findByRole("button", { name: en["passkey.busy"] })).toBeDisabled();
    expect(screen).toHavePathname("/sign-in");
    await press("link", en["passkey.signIn.words"]);
    expect(await screen.findByTestId("phrase")).toBeEnabled();
    expect(place.passkeys.question.isOpen()).toBe(false);
    await press("button", en["common.back"]);
    expect(await screen.findByRole("button", { name: en["passkey.signIn.use"] })).toBeEnabled();
    expect(screen.queryByText(en["passkey.error.dismissed"])).toBeNull();
  });

  it.each([
    ["another press asked again", "button", en["keyFile.signIn"]],
    ["the person took the passkey", "button", en["passkey.signIn.use"]],
    ["the person took the words", "link", en["passkey.signIn.words"]],
  ] as const)("drops a key file that comes after %s", async (_, role, name) => {
    const dialogs = [deferred<Uint8Array | null>(), deferred<Uint8Array | null>()];
    const [first] = dialogs;
    const pickSmallFile = async () => (await dialogs.shift()?.promise) ?? null;
    await open(newPlace(), "/", { saveFile: async () => {}, pickSmallFile });
    await press("link", en["welcome.signIn"]);
    await press("button", en["keyFile.signIn"]);
    await press(role, name);
    if (role === "link") await press("button", en["common.back"]);
    await act(async () => first?.resolve(new TextEncoder().encode("no key")));
    expect(await screen.findByRole("button", { name: en["keyFile.signIn"] })).toBeEnabled();
    expect(screen.queryByText(en["keyFile.error.no_key"])).toBeNull();
  });

  it.each([
    ["keeps addresses", true, false, "wayBack.cannot"],
    ["keeps none", false, false, null],
    ["keeps none any more, once this device asked", false, true, "wayBack.show"],
    ["does not answer", null, false, "wayBack.cannot"],
  ] as const)("offers the way back by email where the hub %s", async (_, keeps, asked, link) => {
    const answer = JSON.stringify({ sign_up: "everybody", email_addresses: keeps });
    jest.spyOn(publicHub, "publicHubUrl").mockReturnValue("https://hub.example");
    jest.spyOn(globalThis, "fetch").mockImplementation(async () => {
      if (keeps === null) throw new TypeError("connection reset");
      const headers = { "Content-Type": "application/json" };
      // At once, since a real body arrives with real timers only.
      return Object.assign(new Response("", { headers }), { text: async () => answer });
    });
    const place = newPlace();
    if (asked) {
      const lost = () => Promise.reject(new TypeError("connection reset"));
      const by = { baseUrl: "https://hub.example", hubRootKey, store: place.device.store };
      const asks = { account: "aa".repeat(16), handle: null, address: "a@mail.example", code: "" };
      await core.beginWayBack(crypto, { ...by, ...asks, fetch: lost });
    }
    await open(place);
    await press("link", en["welcome.signIn"]);
    await screen.findByText(en["passkey.error.dismissed"]);
    const shown = (["wayBack.cannot", "wayBack.show"] as const).filter(
      (id) => screen.queryByRole("link", { name: en[id] }) !== null,
    );
    expect(shown).toEqual(link === null ? [] : [link]);
  });

  it("waits for a press where a visitor's page led there, and says nothing of an earlier try", async () => {
    const place = newPlace();
    await open(place);
    await press("link", en["welcome.signIn"]);
    expect(await screen.findByText(en["passkey.error.dismissed"])).toBeOnTheScreen();
    await press("button", en["common.back"]);
    await heading(en["welcome.title"]);
    jest.mocked(place.passkeys.open).mockClear();
    await act(async () => router.push("/sign-in"));
    await screen.findByRole("button", { name: en["passkey.signIn.use"] });
    expect(place.passkeys.open).not.toHaveBeenCalled();
    expect(screen.queryByText(en["passkey.error.dismissed"])).toBeNull();
    await press("button", en["common.back"]);
    expect(await heading(en["welcome.title"])).toBeOnTheScreen();
  });
});
