// A new key for the account. By words: which of its two papers a person is told
// to go by, after each answer and each interruption, and what the next step
// does. By a passkey: what the person chooses, and what they are told of it.

import {
  ApiNetworkError,
  createApiClient,
  type ApiError as HubError,
} from "@whitespace/api-client";
import type { KeyFrom, OpenedKeyFile, ReplaceRootKeyResult } from "@whitespace/crypto";
import type { OpenedPasskey } from "@whitespace/crypto/passkey";
import { MESSAGES, type MessageId } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { Text } from "react-native";
import { AccountNotices } from "../devices/AccountNotices";
import { type Device, noticesOf, replacedId } from "../devices/devices";
import { ReplaceWords } from "../devices/ReplaceWords";
import { answerOf, type ReplacementApi, type Resealed, type Settled } from "../devices/replacement";
import type { KeyFileApi, Passkey } from "../passkeys/passkeys";
import type { AccountApi, Outcome } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { deferred, memoryApi, refused } from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";
import { typePhrase } from "../testing/phrase";
import { renderScreens } from "../testing/screens";
import { systemBack } from "../testing/systemBack";

jest.mock("../messages/offered", () => ({ MESSAGES_OFFERED: true }));

const en = MESSAGES.en;
/** No backup of messages is left that the old words open. */
const backups = { behind: 0, unverified: 0 };
const AT = 1_800_000_000;
const device = (id: string, more: Partial<Device> = {}): Device => ({
  id,
  own: id === "own",
  signedInAt: AT,
  newUntil: null,
  pausedUntil: null,
  endedAt: null,
  ...more,
});
const words = (word: string) => Array(24).fill(word).join(" ");

/**
 * An account whose hub answers `sent` to the changes, one after the other, and then takes one.
 * Old words that are wrong all at once were replaced: by the change that waited, or by others.
 */
function account(
  sent: ReplaceRootKeyResult[] = [],
  more: Partial<ReplacementApi> = {},
  passkeys: readonly Passkey[] | null = null,
) {
  const changes: Parameters<ReplacementApi["replace"]>[0][] = [];
  const devices = [
    device("own"),
    device("thief", { signedInAt: AT + 9, newUntil: AT + 99 }),
    device("tablet", { signedInAt: AT - 86_400 }),
    device("gone", { endedAt: AT }),
  ];
  const memory = memoryApi({ devices, passkeys }, { storage: memoryStorage() });
  const made = ["newer", "newest"];
  let counts = "old";
  let stored: Settled | null = null;
  const replacement: ReplacementApi = {
    ...memory.api.replacement,
    fresh: () => words(made.shift() ?? ""),
    check: async (phrase) =>
      phrase === counts ? null : { kind: "sign_in", why: "other_root_key" },
    resume: async () => stored,
    replace: async (change) => {
      changes.push(change);
      const only_openers = change.fresh === null;
      const result = sent.shift() ?? { ok: true, at: AT, backups, only_openers };
      const answer = answerOf(result);
      const wrong = !result.ok && result.step === "other_root_key" ? result.which : null;
      if (wrong === "old") counts = stored === null ? "theirs" : (change.fresh ?? "");
      stored = wrong === "new" ? { kind: "waiting", problem: null } : null;
      if (answer.kind === "refused") stored = answer;
      if (answer.kind === "replaced")
        memory.world.replacements = { kept: [AT], endedAt: null, recoveredAt: null };
      return answer;
    },
    ...more,
  };
  return { api: { ...memory.api, replacement } satisfies AccountApi, changes, memory };
}

const routes = (api: AccountApi) => ({
  index: () => <AccountNotices api={api} onShown={() => {}} onStopped={() => {}} />,
  "signed-in-devices": () => <Text>devices</Text>,
  "message-backup": () => <Text>backup</Text>,
  "new-recovery-words": () => <ReplaceWords api={api} leave={() => router.back()} />,
});
const open = (api: AccountApi) => renderScreens(api, routes(api), "/new-recovery-words");
const press = async (id: MessageId) =>
  fireEvent.press(await screen.findByRole("button", { name: en[id] }));
const typeOld = async () => {
  await screen.findByText(en["replace.typeOld"]);
  await fireEvent.changeText(screen.getByTestId("phrase"), "old");
  await press("replace.next");
};
/** Every step up to the change that is sent, which keeps the thief's device by mistake. */
const walk = async () => {
  await typeOld();
  const [, thief] = await screen.findAllByTestId("keep-device");
  if (thief !== undefined) await fireEvent.press(thief);
  await press("replace.next");
  await typePhrase(en);
  await press("replace.finish");
};

/** The steps for a change that the hub refused. */
const retype = async () => {
  await typeOld();
  await press("replace.next");
  expect(await screen.findByRole("heading", { name: en["replace.typeNew"] })).toBeOnTheScreen();
  await fireEvent.changeText(screen.getByTestId("phrase"), words("newer"));
  await press("replace.next");
};

it("says before the change which address goes along, and whether it opens a way back", async () => {
  const { api, memory } = account();
  const address = { text: "ada@mail.example", language: "en", confirmedOn: 20_000 } as const;
  const state = { fits: true, consent: "signed", consentedOn: 20_000 };
  const line = () => screen.queryByTestId("replace-address");
  const said = [
    [{ ...state, address: { ...address, use: "way-back" } }, /ada@mail\.example.* It opens a way/],
    [{ ...state, address: { ...address, use: "notices" } }, /ada@mail\.example.* It opens no way/],
    // Nothing goes along then, and nobody can say which one the account has.
    [{ ...state, address: null, fits: false }, en["replace.addressUnread"]],
    [{ ...state, address: null }, null],
    [null, null],
  ] as const;
  for (const [email, sentence] of said) {
    memory.world.email = email;
    const { unmount } = await open(api);
    await typeOld();
    await screen.findAllByTestId("keep-device");
    if (sentence === null) expect(line()).toBeNull();
    else expect(line()).toHaveTextContent(sentence);
    await unmount();
  }
  memory.queue("readEmail", refused({ kind: "unreachable" }));
  await open(api);
  await typeOld();
  expect(line()).toHaveTextContent(en["replace.addressUnread"]);
});

it("names an address that came and whose notice nobody has read yet", async () => {
  const { api, memory } = account();
  const none = { address: null, fits: true, consent: null, consentedOn: null };
  memory.world.email = none;
  await renderScreens(api, routes(api));
  expect(api.knownAddress().read()).toEqual({ address: null, mark: null });
  const address = { text: "thief@mail.example", language: "en", confirmedOn: 20_000 } as const;
  const email = { ...address, use: "way-back" } as const;
  memory.world.email = { ...none, address: email, consent: "theirs" };
  await act(() => storesFor(api).devices.refresh());
  expect(await screen.findByText(en["email.news.help"])).toBeOnTheScreen();
  await act(() => router.push("/new-recovery-words"));
  await typeOld();
  expect(await screen.findByTestId("replace-address")).toHaveTextContent(/thief@mail\.example/);
});

it("sends the change once the new words are typed back, and keeps only the devices the person ticked", async () => {
  const check = jest.fn<ReturnType<ReplacementApi["check"]>, [string]>(async () => null);
  check.mockResolvedValueOnce({ kind: "sign_in", why: "other_root_key" });
  const { api, changes } = account([], { check });
  await open(api);
  await typeOld();
  expect(await screen.findByText(en["signIn.error.other_root_key"])).toBeOnTheScreen();
  await press("replace.next");
  // The one that signed in long ago, then the new one. None is ticked for the person.
  const [tablet, thief] = await screen.findAllByTestId("keep-device");
  if (tablet === undefined || thief === undefined) throw new Error("a device is missing");
  expect(tablet).not.toBeChecked();
  expect(thief).not.toBeChecked();
  await fireEvent.press(tablet);
  await press("replace.next");
  await typePhrase(en);
  expect(changes).toEqual([]);
  await press("replace.finish");
  expect(await screen.findByText(en["replace.replaced"])).toBeOnTheScreen();
  expect(changes).toMatchObject([{ from: "old", fresh: words("newer"), keep: [{ id: "tablet" }] }]);
});

it("holds a swipe while the new words are at stake, and leaves once the person agrees", async () => {
  const back = systemBack();
  const { api } = account();
  await renderScreens(api, routes(api));
  await act(() => router.push("/new-recovery-words"));
  await typeOld();
  await press("replace.next");
  await typePhrase(en);
  await back.swipe();
  await back.swipe();
  await press("replace.stop");
  await waitFor(() => expect(screen).toHavePathname("/"));
});

it("asks on every way back while words on paper were not sent", async () => {
  const back = systemBack();
  const { api } = account([{ ok: false, step: "read", error: new ApiNetworkError(false) }]);
  await renderScreens(api, routes(api));
  await act(() => router.push("/new-recovery-words"));
  await walk();
  await screen.findByText(en["problem.unreachable"]);
  for (const leave of [() => press("common.back"), back.button, back.swipe]) {
    await leave();
    expect(screen.getByText(en["replace.confirmStop"])).toBeOnTheScreen();
    await press("common.cancel");
  }
  await press("common.tryAgain");
  expect(await screen.findByText(en["replace.replaced"])).toBeOnTheScreen();
});

it("changes a backup that is left with the new words, and asks for them once the app let go of them", async () => {
  const answers: Resealed[] = [{ problem: { kind: "unreachable" } }, { behind: true }];
  const asked: KeyFrom[] = [];
  const reseal = async (from: KeyFrom) => {
    asked.push(from);
    return answers.shift() ?? { behind: false };
  };
  const left = {
    ok: true,
    at: AT,
    backups: { behind: 1, unverified: 0 },
    only_openers: false,
  } as const;
  const { api } = account([left], { reseal });
  await open(api);
  await walk();
  expect(await screen.findByText(en["replace.behind"])).toBeOnTheScreen();
  await press("replace.reseal");
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  await press("replace.reseal");
  expect(await screen.findByText(en["replace.stillBehind"])).toBeOnTheScreen();
  expect(asked).toEqual([words("newer"), words("newer")]);
  await press("replace.reseal");
  await fireEvent.changeText(await screen.findByTestId("phrase"), "typed");
  await press("replace.reseal");
  await waitFor(() => expect(screen.queryByText(en["replace.behind"])).toBeNull());
  expect(asked).toHaveLength(3);
  expect(asked[2]).toBe("typed");
});

const offline: HubError = new ApiNetworkError(false);
let revoked: HubError;
beforeAll(async () => {
  const body = JSON.stringify({ type: "about:blank", status: 409, code: "revoked" });
  const headers = { "Content-Type": "application/problem+json" };
  const fetch = async () => new Response(body, { status: 409, headers });
  const answer = await createApiClient({ baseUrl: "https://hub.example", fetch }).get(
    "/directory/hub-keys",
  );
  if (answer.ok) throw new Error("the stand-in hub took the request");
  revoked = answer.error;
});
const no = { ok: false } as const;

/** What a person reads, and where the next step leads. */
type Row = [string, () => ReplaceRootKeyResult, MessageId[], MessageId, () => Promise<unknown>];
const outcome = (id: MessageId) => screen.findByText(en[id]);
it.each<Row>([
  [
    "no answer",
    () => ({ ...no, step: "waiting", error: offline, only_openers: false }),
    ["replace.waiting", "replace.waitingHelp", "problem.unreachable"],
    "common.tryAgain",
    () => outcome("replace.replaced"),
  ],
  [
    "a refusal",
    () => ({ ...no, step: "waiting", error: revoked, only_openers: false }),
    ["replace.waiting", "replace.refusedHelp"],
    "replace.typeAgain",
    async () => {
      await retype();
      return outcome("replace.replaced");
    },
  ],
  [
    "a change that came too late",
    () => ({ ...no, step: "expired", only_openers: false }),
    ["replace.expired", "replace.expiredHelp"],
    "replace.again",
    typeOld,
  ],
  [
    "another device that was first",
    () => ({ ...no, step: "replaced_elsewhere" }),
    ["replace.elsewhere", "replace.elsewhereHelp"],
    "devices.dismiss",
    async () => expect(screen.queryByText(en["devices.dismiss"])).toBeNull(),
  ],
  [
    "another window with words of its own",
    () => ({ ...no, step: "other_root_key", which: "new" }),
    ["replace.otherWindow", "replace.otherWindowHelp"],
    "devices.dismiss",
    async () => expect(screen.queryByText(en["devices.dismiss"])).toBeNull(),
  ],
  [
    "old words that stopped counting on the way",
    () => ({ ...no, step: "other_root_key", which: "old" }),
    ["replace.elsewhere", "replace.elsewhereHelp"],
    "devices.dismiss",
    async () => expect(screen.queryByText(en["devices.dismiss"])).toBeNull(),
  ],
  [
    "a network that failed before the change was stored",
    () => ({ ...no, step: "read", error: offline }),
    ["replace.nothingChanged", "replace.waiting", "problem.unreachable"],
    "common.tryAgain",
    () => outcome("replace.replaced"),
  ],
  [
    "devices that changed meanwhile",
    () => ({ ...no, step: "list_mismatch" }),
    ["replace.nothingChanged", "replace.waiting", "replace.listChanged"],
    "replace.chooseAgain",
    async () => {
      for (const box of await screen.findAllByTestId("keep-device")) {
        expect(box).not.toBeChecked();
      }
      // The words are on paper already.
      await press("replace.next");
      return outcome("replace.replaced");
    },
  ],
  [
    "new words that somebody has",
    () => ({ ...no, step: "new_phrase_used" }),
    ["replace.nothingChanged", "replace.wordsUsed"],
    "replace.otherWords",
    async () => expect(await typePhrase(en)).toBe(words("newest")),
  ],
])("says after %s which words count, and what to do", async (_, sent, sentences, next, then) => {
  const { api } = account([sent()]);
  await open(api);
  await walk();
  for (const id of sentences) expect(await screen.findByText(en[id])).toBeOnTheScreen();
  if (sentences.includes("replace.waitingHelp")) {
    api.replacement.resume = async () => ({ kind: "replaced", at: AT });
  }
  await press(next);
  await then();
});

it("takes the words of a refused change again, over a line that comes and goes", async () => {
  const resume = jest.fn(async (): Promise<Settled> => ({ kind: "refused" }));
  const dropped = [
    { ...no, step: "read", error: offline },
    { ...no, step: "waiting", error: offline, only_openers: false },
  ] as const;
  const { api, changes } = account([...dropped], { resume });
  await renderScreens(api, routes(api));
  await press("replace.typeAgain");
  await retype();
  await press("common.tryAgain");
  await outcome("replace.waitingHelp");
  expect(changes).toHaveLength(2);
  await press("common.tryAgain");
  await outcome("replace.refusedHelp");
  resume.mockResolvedValueOnce({ kind: "waiting", problem: { kind: "unreachable" } });
  await press("replace.typeAgain");
  await outcome("replace.waitingHelp");
  await press("common.tryAgain");
  await press("replace.typeAgain");
  expect(await outcome("replace.typeOld")).toBeOnTheScreen();
});

it("says that the new words count when another window sent the refused change again", async () => {
  const moved = { ...no, step: "other_root_key", which: "old" } as const;
  const { api } = account([{ ...no, step: "waiting", error: revoked, only_openers: false }, moved]);
  await open(api);
  await walk();
  const reseal = jest.fn(async (_: KeyFrom): Promise<Resealed> => ({ behind: false }));
  Object.assign(api.replacement, { reseal });
  await press("replace.typeAgain");
  await retype();
  expect(await outcome("replace.replaced")).toBeOnTheScreen();
  // What that window left behind is not known here, until the hub says none.
  expect(screen.getByText(en["replace.behind"])).toBeOnTheScreen();
  await press("replace.reseal");
  await waitFor(() => expect(screen.queryByText(en["replace.behind"])).toBeNull());
  expect(reseal.mock.calls).toEqual([[words("newer")]]);
});

it("offers to change the backups when the page finds an earlier change recorded", async () => {
  const prepare = async () =>
    answerOf({ ...no, step: "replaced_here", at: AT, only_openers: false });
  const { api } = account([], { prepare: prepare as ReplacementApi["prepare"] });
  await open(api);
  expect(await outcome("replace.behind")).toBeOnTheScreen();
});

it("says at the next start which words count, and then no more of the own replacement", async () => {
  let answered = false;
  const resume = async () =>
    answered
      ? answerOf({ ok: true, at: AT, backups, only_openers: false })
      : answerOf({ ...no, step: "waiting", error: offline, only_openers: false });
  const { api, memory } = account([], { resume });
  memory.world.devices = [device("own")];
  await renderScreens(api, routes(api));
  expect(await screen.findByText(en["replace.waiting"])).toBeOnTheScreen();
  answered = true;
  memory.world.replacements = { kept: [AT], endedAt: null, recoveredAt: null };
  await press("common.tryAgain");
  expect(await screen.findByText(en["replace.replaced"])).toBeOnTheScreen();
  expect(screen.queryByTestId("account-notice")).toBeNull();
  await press("replace.done");
  await waitFor(() => expect(screen.queryByTestId("replacement-outcome")).toBeNull());
  expect(screen.queryByTestId("account-notice")).toBeNull();
});

/** What the store takes in before the person looks at the notices again. */
type Steps = (account: { memory: ReturnType<typeof memoryApi>; api: AccountApi }) => Promise<void>;
const store = (api: AccountApi) => storesFor(api).replacement;
const OTHER = AT - 5;
const LATER = AT + 5;
it.each<[string, number | null, Steps, number[]]>([
  [
    "a change that waited until its answer came",
    AT,
    async ({ memory, api }) => {
      memory.world.replacements = { kept: [AT], endedAt: null, recoveredAt: null };
      const resume = async (): Promise<Settled> => ({ kind: "waiting", problem: null });
      const waits = { ...api, replacement: { ...api.replacement, resume } };
      await store(waits).look();
      Object.assign(waits.replacement, { resume: api.replacement.resume });
      memory.world.replacements = { kept: [AT, LATER], endedAt: null, recoveredAt: null };
      await store(waits).look();
    },
    [LATER],
  ],
  [
    'the person\'s "Done"',
    AT,
    async ({ api }) => {
      await store(api).look();
      store(api).dismiss();
    },
    [OTHER],
  ],
  [
    "an answer that does not say which one is its own",
    null,
    ({ api }) => store(api).look(),
    [OTHER, AT],
  ],
])("keeps the notice of every replacement but its own after %s", async (_, at, steps, left) => {
  const { api, memory } = account([], { resume: async () => ({ kind: "replaced", at }) });
  memory.world.replacements = { kept: [OTHER, AT], endedAt: null, recoveredAt: null };
  await steps({ api, memory });
  const dismissed = api.dismissedStorage().read() ?? [];
  const [notice] = noticesOf([device("own")], memory.world.replacements, dismissed);
  expect(notice?.ids).toEqual(left.map(replacedId));
});

it("says nothing more of a change that another window settled", async () => {
  const resume = jest.fn(async (): ReturnType<ReplacementApi["resume"]> => null);
  resume.mockResolvedValueOnce({ kind: "waiting", problem: null });
  const { api } = account([], { resume });
  await renderScreens(api, routes(api));
  await press("common.tryAgain");
  await waitFor(() => expect(screen.queryByTestId("replacement-outcome")).toBeNull());
});

it("a new device says from which day it can, and leads to the devices until then", async () => {
  const until = Date.UTC(2027, 0, 29, 12) / 1000;
  const { api } = account([], { prepare: async () => ({ kind: "too_new", until }) });
  await open(api);
  expect(
    await screen.findByText(/It can make a new key for your account from January 29, 2027/),
  ).toBeVisible();
  await fireEvent.press(screen.getByRole("link", { name: en["devices.title"] }));
  expect(await screen.findByText("devices")).toBeOnTheScreen();
});

describe("by a passkey", () => {
  const passkey = (id: string, more: Partial<Passkey> = {}): Passkey => ({
    ...{ id, credentialId: new Uint8Array([id.length]), name: id, madeAt: AT, opened: true },
    ...{ takenAt: AT, takenBy: null },
    ...more,
  });
  const passkeys = [passkey("phone"), passkey("lost one", { opened: false })];
  const tick = async (id: "keep-passkey" | "keep-device", at: number) => {
    const box = (await screen.findAllByTestId(id))[at];
    if (box === undefined) throw new Error("nothing to tick");
    expect(box).not.toBeChecked();
    await fireEvent.press(box);
  };
  const make = () => screen.getByRole("button", { name: en["replace.withPasskey"] });
  const toChoice = async () => {
    await screen.findByText(en["replace.bodyPasskey"]);
    await press("replace.next");
    await outcome("replace.passkeysBody");
  };
  /** The choice of one passkey and one device, and the sheet. */
  const byPasskey = async () => {
    await toChoice();
    await tick("keep-passkey", 0);
    await tick("keep-device", 0);
    await fireEvent.press(make());
  };

  it("asks for one of the passkeys that stay, and sends what the person ticked", async () => {
    const { api, changes, memory } = account([], {}, passkeys);
    const use = jest.spyOn(api.passkeys, "use");
    await open(api);
    await toChoice();
    expect(make()).toBeDisabled();
    expect(screen.queryByTestId("phrase")).toBeNull();
    expect(screen.getAllByText(en["replace.passkeyUnused"])).toHaveLength(1);
    await tick("keep-passkey", 0);
    await tick("keep-device", 0);
    const asked = deferred<ReturnType<typeof refused>>();
    memory.queue("usePasskey", asked.promise);
    await fireEvent.press(make());
    expect(screen.getByRole("button", { name: en["passkey.busy"] })).toBeDisabled();
    await act(async () => asked.resolve(refused({ kind: "passkey", why: "dismissed" })));
    // The sheet closed, so nothing was sent, and the choice is still there.
    expect(await outcome("passkey.error.dismissed")).toBeOnTheScreen();
    expect(changes).toEqual([]);
    expect(screen.getAllByTestId("keep-passkey")[0]).toBeChecked();
    await fireEvent.press(make());
    expect(await outcome("replace.replacedPasskeyHelp")).toBeOnTheScreen();
    expect(use).toHaveBeenLastCalledWith([passkeys[0]]);
    expect(changes).toMatchObject([
      { from: { ok: true }, fresh: null, keep: [{ id: "tablet" }], keepPasskeys: [passkeys[0]] },
    ]);
  });

  it("changes a backup that is left with one more press, which opens the sheet", async () => {
    const reseal = jest.fn(async (_: KeyFrom): Promise<Resealed> => ({ behind: false }));
    const left = { behind: 1, unverified: 0 };
    const sent = { ok: true, at: AT, backups: left, only_openers: true } as const;
    const { api } = account([sent], { reseal }, passkeys);
    await open(api);
    await byPasskey();
    await press("replace.reseal");
    await waitFor(() => expect(screen.queryByText(en["replace.behind"])).toBeNull());
    expect(screen.getByText(en["replace.replacedPasskeyHelp"])).toBeOnTheScreen();
    expect(reseal.mock.calls).toMatchObject([[{ ok: true }]]);
  });

  it("offers none that this device cannot ask for", async () => {
    const file = passkey("file", { credentialId: null });
    const { api } = account([], {}, [file, passkey("phone")]);
    await open(api);
    await toChoice();
    await tick("keep-passkey", 0);
    expect(make()).toBeDisabled();
    await tick("keep-passkey", 1);
    expect(make()).toBeEnabled();
  });

  it.each([
    ["where the person asks for words", true],
    ["where this device can use no passkey", false],
  ])("takes the 24 words %s, and the passkeys that stay", async (_, offered) => {
    const { api, changes } = account([], {}, passkeys);
    await open({ ...api, passkeys: { ...api.passkeys, offered } });
    if (offered) {
      await press("replace.useWords");
      await press("replace.typeInstead");
    }
    await typeOld();
    await tick("keep-passkey", 0);
    await press("replace.next");
    await typePhrase(en);
    await press("replace.finish");
    expect(await outcome("replace.replacedHelp")).toBeOnTheScreen();
    expect(changes).toMatchObject([
      { from: "old", fresh: words("newer"), keep: [], keepPasskeys: [passkeys[0]] },
    ]);
  });

  it("makes new words with a passkey that goes, for whoever has no others", async () => {
    const lost = passkey("lost");
    const { api, changes, memory } = account([], {}, [lost]);
    const use = jest.spyOn(api.passkeys, "use");
    await open(api);
    await press("replace.useWords");
    expect(await outcome("replace.touchOld")).toBeOnTheScreen();
    expect(screen.queryByTestId("phrase")).toBeNull();
    await press("replace.next");
    expect((await screen.findAllByTestId("keep-passkey"))[0]).not.toBeChecked();
    await press("replace.next");
    await typePhrase(en);
    await press("replace.check");
    await outcome("replace.touchBody");
    // The sheet with the words is right already, and a closed question costs nothing.
    memory.queue("usePasskey", refused({ kind: "passkey", why: "dismissed" }));
    await fireEvent.press(make());
    expect(await outcome("passkey.error.dismissed")).toBeOnTheScreen();
    expect(changes).toEqual([]);
    await fireEvent.press(make());
    expect(await outcome("replace.replacedHelp")).toBeOnTheScreen();
    expect(use).toHaveBeenLastCalledWith([lost]);
    expect(changes).toMatchObject([
      { from: { ok: true }, fresh: words("newer"), keepPasskeys: [] },
    ]);
  });

  it.each([
    ["at the first try", "replace.withPasskey"],
    ["at another one", "common.tryAgain"],
  ] as const)(
    "makes no key once the person goes back over the open sheet, %s",
    async (_, again) => {
      const isSecond = again === "common.tryAgain";
      const sent = isSecond ? [{ ...no, step: "read", error: offline } as const] : [];
      const { api, changes, memory } = account(sent, {}, [passkey("lost")]);
      await open(api);
      await press("replace.useWords");
      await press("replace.next");
      await screen.findAllByTestId("keep-passkey");
      await press("replace.next");
      await typePhrase(en);
      await press("replace.check");
      await outcome("replace.touchBody");
      if (isSecond) {
        await fireEvent.press(make());
        await outcome("problem.unreachable");
      }
      const tried = changes.length;
      const late = deferred<Outcome<OpenedPasskey>>();
      memory.queue("usePasskey", late.promise);
      await press(again);
      await press("common.back");
      expect(await screen.findByText(en["replace.confirmStop"])).toBeOnTheScreen();
      expect(screen.getByRole("button", { name: en["replace.stop"] })).toBeEnabled();
      const used = { ok: true, id: new Uint8Array(), account: null } as const;
      const value = { ...used, secret: new Uint8Array(32) };
      await act(async () => late.resolve({ ok: true, value }));
      expect(changes).toHaveLength(tried);
      expect(screen.getByText(en["replace.confirmStop"])).toBeOnTheScreen();
      // Whoever stays finds the step as it was.
      await press("common.cancel");
      await press(again);
      expect(await outcome("replace.replacedHelp")).toBeOnTheScreen();
    },
  );

  it("tells whoever has one passkey to create another, and then lets the first one go", async () => {
    const { api, memory } = account([], {}, [passkey("lost")]);
    await open(api);
    await toChoice();
    expect(screen.getByText(en["replace.single"])).toBeOnTheScreen();
    expect(screen.getByRole("link", { name: en["passkeys.add"] })).toBeOnTheScreen();
    // The page of the passkeys is in front, and reads its list once the new one is on it.
    await act(() => storesFor(api).passkeys.load());
    memory.world.passkeys = [passkey("lost"), passkey("another")];
    await act(() => storesFor(api).passkeys.refresh());
    await waitFor(() => expect(screen.getAllByTestId("keep-passkey")).toHaveLength(2));
    expect(screen.queryByText(en["replace.single"])).toBeNull();
    await tick("keep-passkey", 1);
    expect(make()).toBeEnabled();
  });

  describe("with a key file", () => {
    const listed = passkey("whitespace-key-f0f0.txt", { credentialId: null });
    const chosen = (): OpenedKeyFile => ({
      ...{ opener: listed.id, name: "whitespace-key-f0f0.txt", account: null },
      secret: new Uint8Array(32).fill(7),
    });
    const withFile = (all: readonly Passkey[]) => {
      const { api, changes } = account([], {}, all);
      const choose = jest.fn<ReturnType<KeyFileApi["open"]>, []>();
      const keyFile = { save: jest.fn(), open: choose };
      return { api: { ...api, passkeys: { ...api.passkeys, keyFile } }, changes, choose };
    };

    it("makes the key with a file that stays, and not with one that goes", async () => {
      const { api, changes, choose } = withFile([passkey("phone"), listed]);
      await open(api);
      await toChoice();
      const byFile = () => screen.getByRole("button", { name: en["replace.withKeyFile"] });
      await tick("keep-passkey", 0);
      expect(make()).toBeEnabled();
      expect(byFile()).toBeDisabled();
      await fireEvent.press((await screen.findAllByTestId("keep-passkey"))[0] ?? make());
      await tick("keep-passkey", 1);
      expect(make()).toBeDisabled();
      choose.mockResolvedValueOnce(refused({ kind: "key_file", why: "no_key" }));
      await fireEvent.press(byFile());
      expect(await outcome("keyFile.error.no_key")).toBeOnTheScreen();
      expect(changes).toEqual([]);
      const from = chosen();
      choose.mockResolvedValueOnce({ ok: true, value: from });
      await fireEvent.press(byFile());
      expect(await outcome("replace.replacedPasskeyHelp")).toBeOnTheScreen();
      expect(changes).toMatchObject([{ from, fresh: null, keepPasskeys: [listed] }]);
    });

    it("makes new words with a file that goes", async () => {
      const { api, changes, choose } = withFile([listed]);
      await open(api);
      await press("replace.useWords");
      await press("replace.next");
      await screen.findAllByTestId("keep-passkey");
      await press("replace.next");
      await typePhrase(en);
      await press("replace.check");
      choose.mockResolvedValueOnce({ ok: true, value: chosen() });
      await press("replace.withKeyFile");
      expect(await outcome("replace.replacedHelp")).toBeOnTheScreen();
      expect(changes).toMatchObject([
        { from: { opener: listed.id }, fresh: words("newer"), keepPasskeys: [] },
      ]);
    });

    it("needs no passkey, and makes no key with a file that comes after the person went back", async () => {
      const { api, changes, choose } = withFile([listed]);
      await open(api);
      await toChoice();
      expect(screen.queryByRole("button", { name: en["replace.withPasskey"] })).toBeNull();
      expect(screen.getByText(en["replace.single"])).toBeOnTheScreen();
      expect(screen.getByRole("link", { name: en["keyFile.make"] })).toBeOnTheScreen();
      await tick("keep-passkey", 0);
      const late = deferred<Outcome<OpenedKeyFile>>();
      choose.mockReturnValueOnce(late.promise);
      await press("replace.withKeyFile");
      await press("common.back");
      const value = chosen();
      await act(async () => late.resolve({ ok: true, value }));
      expect(changes).toEqual([]);
      expect(value.secret).toEqual(new Uint8Array(32));
    });
  });

  const only = { ...no, only_openers: true } as const;
  it.each<Row>([
    [
      "no answer",
      () => ({ ...only, step: "waiting", error: offline }),
      ["replace.waitingPasskey", "replace.waitingPasskeyHelp", "problem.unreachable"],
      "common.tryAgain",
      () => outcome("replace.replacedPasskey"),
    ],
    [
      "a refusal",
      () => ({ ...only, step: "waiting", error: revoked }),
      ["replace.waitingPasskey", "replace.refusedPasskeyHelp"],
      "replace.chooseAgain",
      async () => {
        expect(await outcome("replace.refusedPasskeyHelp")).toBeOnTheScreen();
        await press("replace.next");
        await tick("keep-passkey", 0);
        await fireEvent.press(make());
        return outcome("replace.replacedPasskey");
      },
    ],
    [
      "a change that came too late",
      () => ({ ...only, step: "expired" }),
      ["replace.expiredPasskey", "replace.expiredPasskeyHelp"],
      "replace.again",
      toChoice,
    ],
    [
      "passkeys that changed meanwhile",
      () => ({ ...no, step: "list_mismatch" }),
      ["replace.nothingChanged", "replace.listChanged"],
      "replace.chooseAgain",
      async () => {
        for (const box of await screen.findAllByTestId("keep-passkey")) {
          expect(box).not.toBeChecked();
        }
      },
    ],
    [
      "a passkey that is not ticked",
      () => ({ ...no, step: "opener_ends" }),
      ["passkey.error.not_ticked"],
      "replace.withPasskey",
      () => outcome("replace.replacedPasskey"),
    ],
    [
      "another passkey than at the first try",
      () => ({ ...no, step: "not_chosen" }),
      ["passkey.error.not_chosen"],
      "replace.withPasskey",
      () => outcome("replace.replacedPasskey"),
    ],
    [
      "a passkey that opens nothing",
      () => ({ ...no, step: "closed" }),
      ["passkey.error.closed"],
      "replace.withPasskey",
      () => outcome("replace.replacedPasskey"),
    ],
  ])(
    "says after %s what opens the account, and what to do",
    async (_, sent, sentences, next, then) => {
      const { api } = account([sent()], {}, passkeys);
      await open(api);
      await byPasskey();
      for (const id of sentences) expect(await screen.findByText(en[id])).toBeOnTheScreen();
      if (sentences.includes("replace.waitingPasskeyHelp")) {
        api.replacement.resume = async () => ({ kind: "replaced", at: AT, byPasskey: true });
      }
      await press(next);
      await then();
    },
  );

  it("speaks of no sheet with words when another window makes the key", async () => {
    const { api } = account([], { replace: async () => ({ kind: "other_window" }) }, passkeys);
    await open(api);
    await byPasskey();
    expect(await outcome("replace.otherWindowPasskeyHelp")).toBeOnTheScreen();
  });

  it("says that older backups may be lost, and goes on only if the person says so", async () => {
    const closed = { ...no, step: "earlier_backups_closed" } as const;
    const { api, changes } = account([closed], {}, passkeys);
    await open(api);
    await byPasskey();
    expect(await outcome("replace.backupsLost")).toBeOnTheScreen();
    expect(screen.getByText(en["replace.nothingChanged"])).toBeOnTheScreen();
    await press("replace.loseBackups");
    await outcome("replace.replacedPasskey");
    expect(changes.map(({ loseBackups }) => loseBackups)).toEqual([false, true]);
  });

  it("lets the devices go that somebody else signed in on, and names them", async () => {
    const { api, changes } = account([], {}, passkeys);
    await renderScreens(api, {
      index: () => <ReplaceWords api={api} leave={() => {}} without={["thief"]} />,
    });
    await toChoice();
    expect(screen.getAllByTestId("keep-device")).toHaveLength(1);
    expect(screen.getByText(/^The device that signed in on January 15, 2027/)).toBeOnTheScreen();
    await tick("keep-passkey", 0);
    await fireEvent.press(make());
    await outcome("replace.replacedPasskey");
    expect(changes).toMatchObject([{ keep: [] }]);
  });
});
