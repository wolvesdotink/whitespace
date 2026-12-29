// Who may post as an organisation: what the page passes on, to whom, and
// after which question.

import {
  type KeyDevice,
  type KeyKind,
  type KeyMember,
  unixSecondsFromMillis,
} from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import type { ComponentType } from "react";
import { AppState } from "react-native";
import AccountScreen from "../app/account";
import DeleteAccountScreen from "../app/delete-account";
import OrganisationBlocksRoute from "../app/organisation-blocks/[organisation]";
import OrganisationComputerRoute from "../app/organisation-computer/[organisation]";
import OrganisationDecisionsRoute from "../app/organisation-decisions/[organisation]";
import OrganisationExportRoute from "../app/organisation-export/[organisation]";
import OrganisationFootprintRoute from "../app/organisation-footprint/[organisation]";
import OrganisationInboxRoute from "../app/organisation-inbox/[organisation]";
import OrganisationKeyRoute from "../app/organisation-key/[organisation]";
import OrganisationPostsRoute from "../app/organisation-posts/[organisation]";
import OrganisationProjectsRoute from "../app/organisation-projects/[organisation]";
import { AccountNotices } from "../devices/AccountNotices";
import type { Role } from "../organisations/api";
import { OrganisationScreen } from "../organisations/OrganisationScreen";
import type { AccountApi, HeldEntry, Notification, SessionState } from "../session/controller";
import { inSentence } from "../testing/fixtures";
import { deferred, memoryApi, NOT_ASKED, OWN, profileOf } from "../testing/memoryApi";
import type { StoredOrganisation } from "../testing/memoryPages";
import { renderScreens } from "../testing/screens";
import type { Voice, VoiceApi } from "../voice/api";
import { VoiceDevicesScreen } from "../voice/VoiceDevicesScreen";

let mockOpen = false;
jest.mock("../node/open", () => ({
  get OWN_COMPUTER_OPEN() {
    return mockOpen;
  },
}));
afterEach(() => {
  mockOpen = false;
});
jest.mock("../members/offered", () => ({ VOICES_OFFERED: true }));

let mockApi: AccountApi | null = null;
function mockState(): SessionState {
  if (mockApi === null) return { status: "loading" };
  const idle = { storageKept: null, busy: null, problem: null };
  const rest = { step: "done", phraseDue: false, ...idle } as const;
  return { status: "signed_in", record: "", account: OWN, api: mockApi, ...rest };
}
jest.mock("../session/SessionProvider", () => ({
  ...jest.requireActual<object>("../session/SessionProvider"),
  useAccountApi: () => mockApi,
  useSession: () => ({ state: mockState(), actions: {} }),
}));

const en = MESSAGES.en;
const ID = "1".repeat(32);
const MIRA = "b".repeat(32);
const CODE = "01234 56789 01234 56789 01234 56789";
const NORTH = inSentence("Studio North");
const VOICE: readonly KeyKind[] = ["voice"];
const LOST = { ok: false, problem: { kind: "unreachable" } } as const;

const device = (account: string, id: string, holds: readonly KeyKind[]): KeyDevice => ({
  account,
  id: id.repeat(64),
  addedAt: 1_800_000_000,
  holds,
  receivingKey: "",
});
const mira = (more: Partial<KeyMember>): KeyMember => ({
  account: MIRA,
  owner: false,
  code: CODE,
  confirmed: "no",
  cameBackAt: null,
  devices: [device(MIRA, "d", [])],
  ...more,
});
const holding = (held: readonly KeyKind[], more: Partial<Voice> = {}): Voice => ({
  held,
  ...NOT_ASKED,
  damaged: [],
  exists: true,
  ...more,
});

interface Opened {
  readonly Screen?: ComponentType<{ api: AccountApi; id: string }>;
  readonly dueSince?: number | null;
  /** Whether the hub answers which main key counts. */
  readonly answers?: boolean;
  readonly notifications?: Notification[];
  /** What waits for a person's check. */
  readonly held?: readonly HeldEntry[];
  /** What else the hub holds of the organisation. */
  readonly page?: Partial<StoredOrganisation>;
}

const DECIDES = holding(["voice", "root"]);

/** Opens the page of an organisation in which the own account has `role`. */
async function open(
  role: Role,
  voice: Voice,
  members: readonly KeyMember[] | Promise<readonly KeyMember[]> = [],
  share: VoiceApi["share"] = async () => ({ ok: true, value: null }),
  {
    Screen = OrganisationScreen,
    dueSince = null,
    notifications = [],
    held = [],
    answers = true,
    page = {},
  }: Opened = {},
) {
  const memory = memoryApi({
    notifications,
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, profileOf(MIRA, "mira", "Mira")],
    ]),
    organisations: new Map([
      [
        ID,
        {
          name: "Studio North",
          description: "",
          members: [
            { account: MIRA, role: "editor" },
            { account: OWN, role },
          ],
          invitations: [],
          ...page,
        },
      ],
    ]),
  });
  if (held.length > 0) memory.queue("readHeld", { ok: true, value: held });
  const world = { voice, members, dueSince, answers };
  // As the device, which asks nothing before it looked which main key counts.
  let looked = false;
  const calls = {
    ...memory.api.voice,
    lookAgain: async (id: string) => {
      if (!world.answers) return LOST;
      looked ||= id === ID;
      return { ok: true, value: undefined } as const;
    },
    read: async () => {
      const asked = looked ? world.voice.asked : null;
      return { ok: true, value: { ...world.voice, asked } } as const;
    },
    readMembers: async () => ({ ok: true, value: await world.members }) as const,
    readDueSince: async () => ({ ok: true, value: world.dueSince }) as const,
    readMainKeyChanges: async () => ({ ok: true, value: [] }) as const,
    setUp: jest.fn<ReturnType<VoiceApi["setUp"]>, [string]>(),
    replace: jest.fn<ReturnType<VoiceApi["replace"]>, [string]>(),
    confirm: jest.fn<ReturnType<VoiceApi["confirm"]>, Parameters<VoiceApi["confirm"]>>(
      async () => ({ ok: true, value: undefined }) as const,
    ),
    share: jest.fn(share),
  };
  const api = { ...memory.api, voice: calls };
  mockApi = api;
  await renderScreens(api, {
    index: () => <Screen api={api} id={ID} />,
    "organisation-blocks/[organisation]": OrganisationBlocksRoute,
    "organisation-computer/[organisation]": OrganisationComputerRoute,
    "organisation-decisions/[organisation]": OrganisationDecisionsRoute,
    "organisation-export/[organisation]": OrganisationExportRoute,
    "organisation-footprint/[organisation]": OrganisationFootprintRoute,
    "organisation-inbox/[organisation]": OrganisationInboxRoute,
    "organisation-key/[organisation]": OrganisationKeyRoute,
    "organisation-posts/[organisation]": OrganisationPostsRoute,
    "organisation-projects/[organisation]": OrganisationProjectsRoute,
  });
  return { world, calls, memory };
}

/** The sentence `id` about Mira and the organisation. */
function words(id: keyof typeof en, name = NORTH): string {
  return en[id].replaceAll("{name}", name).replaceAll("{from}", NORTH).replaceAll("{code}", CODE);
}
const MIRA_SAID = inSentence("Mira");
const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const answer = async (label: string) =>
  fireEvent.press(
    within(await screen.findByTestId("confirm")).getByRole("button", { name: label }),
  );

it("sets an organisation up, and goes on with a set-up that broke off", async () => {
  const { world, calls } = await open("owner", holding([], { exists: false }));
  expect(await screen.findByText(words("voice.alone"))).toBeOnTheScreen();
  calls.setUp.mockImplementationOnce(async () => {
    world.voice = holding([], { exists: false, unfinished: true });
    return LOST;
  });
  await press(en["voice.setUp"]);
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  expect(await screen.findByText(words("voice.unfinished"))).toBeOnTheScreen();
  calls.setUp.mockImplementationOnce(async () => {
    world.voice = holding(["voice", "root"]);
    return { ok: true, value: "done" };
  });
  await press(en["voice.goOn"]);
  expect(await screen.findByText(words("voice.can"))).toBeOnTheScreen();
});

it("shows what a set-up led to that was sent again and answered other_owner", async () => {
  const { world, calls } = await open("owner", holding([], { exists: false }));
  calls.setUp.mockImplementationOnce(async () => {
    world.voice = holding([], { exists: false, unfinished: true });
    return LOST;
  });
  await press(en["voice.setUp"]);
  expect(await screen.findByText(words("voice.unfinished"))).toBeOnTheScreen();
  calls.setUp.mockImplementationOnce(async () => {
    world.voice = holding([]);
    return { ok: true, value: "other_owner" };
  });
  // The one of the notice.
  await press(en["common.tryAgain"]);
  expect(await screen.findByText(words("voice.otherOwner"))).toBeOnTheScreen();
  expect(screen.queryByText(words("voice.unfinished"))).toBeNull();
});

it("says that something waits for a person's check, and leads whoever posts as it there", async () => {
  const held = [{ post_id: "e".repeat(64), since: 1_800_000_000 }];
  const { memory } = await open("editor", holding(VOICE), [], undefined, { held });
  const waits = within(await screen.findByTestId("waits"));
  expect(waits.getByText(words("voice.held"))).toBeOnTheScreen();
  expect(memory.requests).toContain(`GET /moderation/held?organisation=${ID}`);
  await fireEvent.press(waits.getByRole("link", { name: en["statements.voice.title"] }));
  expect(screen).toHavePathname(`/organisation-decisions/${ID}`);
});

it("asks nothing of what waits for a member who does not post as it", async () => {
  const { memory } = await open("member", holding([]));
  await screen.findByText("Mira");
  expect(memory.count(`GET /moderation/held?organisation=${ID}`)).toBe(0);
});

it("warns while no other device can shut devices out", async () => {
  const own = mira({ account: OWN, owner: true, confirmed: "root" });
  const both = ["voice", "root"] as const;
  const alone = { ...own, devices: [device(OWN, "f", both), device(OWN, "e", VOICE)] };
  const { world, calls } = await open("owner", holding(both), [alone]);
  expect(await screen.findByText(words("voice.stillAlone"))).toBeOnTheScreen();
  world.members = [{ ...own, devices: [device(OWN, "f", both), device(OWN, "e", both)] }];
  await press(words("voice.decideMyself"));
  await answer(words("voice.decideMyself"));
  await waitFor(() => expect(screen.queryByText(words("voice.stillAlone"))).toBeNull());
  expect(calls.share).toHaveBeenCalledWith(ID, "root", [alone.devices[1]]);
});

it("goes on with a member whom the hub refused at first", async () => {
  const { world, calls } = await open("admin", holding(VOICE), [mira({})]);
  calls.share.mockImplementationOnce(async () => {
    world.members = [mira({ confirmed: "voice" })];
    return { ok: false, problem: { kind: "organisation", code: "not_a_recipient" } };
  });
  await press(words("voice.letIn", MIRA_SAID));
  await answer(en["voice.sameCode"]);
  expect(await screen.findByTestId("voice-further")).toHaveTextContent(/Mira/);
  expect(calls.share).toHaveBeenCalledTimes(2);
});

it("lets a member in only after the person compared the code", async () => {
  const member = mira({});
  const { world, calls } = await open("admin", holding(VOICE), [member]);
  await press(words("voice.letIn", MIRA_SAID));
  expect(await screen.findByText(words("voice.letInConfirm", MIRA_SAID))).toBeOnTheScreen();
  await answer(en["common.cancel"]);
  expect(calls.confirm).not.toHaveBeenCalled();
  expect(calls.share).not.toHaveBeenCalled();

  // The hub shows another root key than the one behind the code on the screen.
  calls.share.mockResolvedValueOnce({
    ok: false,
    problem: { kind: "organisation", code: "other_code" },
  });
  const changed = "9".repeat(5);
  world.members = [mira({ confirmed: "other_code", code: changed })];
  await press(words("voice.letIn", MIRA_SAID));
  await answer(en["voice.sameCode"]);
  expect(await screen.findByText(en["organisations.error.voiceCode"])).toBeOnTheScreen();
  expect(await screen.findByText(words("voice.otherCode", MIRA_SAID))).toBeOnTheScreen();

  world.members = [mira({ confirmed: "voice", devices: [device(MIRA, "d", VOICE)] })];
  await press(words("voice.letIn", MIRA_SAID));
  await answer(en["voice.sameCode"]);
  await waitFor(() => expect(screen.queryByTestId("confirm")).toBeNull());
  expect(calls.confirm.mock.calls).toEqual([
    [ID, MIRA, CODE, "voice"],
    [ID, MIRA, changed, "voice"],
  ]);
  expect(calls.share).toHaveBeenLastCalledWith(ID, "voice", member.devices);
  expect(screen.queryByRole("button", { name: words("voice.letIn", MIRA_SAID) })).toBeNull();
});

it("says of a member with a new key by email since when, before the code is compared again", async () => {
  // 3 March 2027, at noon.
  const cameBackAt = unixSecondsFromMillis(Date.UTC(2027, 2, 3, 12));
  await open("admin", holding(VOICE), [mira({ confirmed: "other_code", cameBackAt })]);
  const said = `${MIRA_SAID} got a new key by email on March 3, 2027, and with it another code.`;
  expect(await screen.findByText(said, { exact: false })).toHaveTextContent(/compare the new code/);
  expect(screen.queryByText(words("voice.otherCode", MIRA_SAID))).toBeNull();
  await press(words("voice.letIn", MIRA_SAID));
  expect(await screen.findByText(words("voice.letInConfirm", MIRA_SAID))).toBeOnTheScreen();
});

it("names a further device of a member it knows before it lets that one in", async () => {
  const added = device(MIRA, "e", []);
  const known = mira({ confirmed: "voice", devices: [device(MIRA, "d", VOICE), added] });
  const named: boolean[] = [];
  const listed = deferred<readonly KeyMember[]>();
  const { calls } = await open("admin", holding(VOICE), listed.promise, async () => {
    named.push(screen.queryByText(new RegExp(`A device of ${MIRA_SAID}.* now gets`)) !== null);
    return { ok: true, value: null };
  });
  await act(async () => listed.resolve([known]));
  await waitFor(() => expect(calls.share).toHaveBeenCalledTimes(1));
  expect(calls.share).toHaveBeenCalledWith(ID, "voice", [added]);
  expect(named).toEqual([true]);
});

it("has the person confirm the role and the code before another owner can shut devices out", async () => {
  const owner = mira({ owner: true, confirmed: "voice", devices: [device(MIRA, "d", VOICE)] });
  const { calls } = await open("owner", holding(["voice", "root"]), [owner]);
  await press(words("voice.letDecide", MIRA_SAID));
  expect(await screen.findByText(words("voice.letDecideConfirm", MIRA_SAID))).toBeOnTheScreen();
  expect(calls.share).not.toHaveBeenCalled();
  await answer(en["voice.ownerSameCode"]);
  await waitFor(() => expect(calls.share).toHaveBeenCalledWith(ID, "root", owner.devices));
  expect(calls.confirm).toHaveBeenCalledWith(ID, MIRA, CODE, "root");
});

it("asks nothing about a member whom another owner let in", async () => {
  await open("admin", holding(VOICE), [mira({ devices: [device(MIRA, "d", VOICE)] })]);
  expect(await screen.findByText(words("voice.missing"))).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: words("voice.letIn", MIRA_SAID) })).toBeNull();
});

it("lets nobody in under a name for which the hub shows no valid code", async () => {
  await open("admin", holding(VOICE), [mira({ code: null })]);
  expect(await screen.findByText(words("voice.noCode", MIRA_SAID))).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: words("voice.letIn", MIRA_SAID) })).toBeNull();
});

it.each([
  ["waits for an owner or admin", holding([]), "voice.waits"],
  ["got something that does not work", holding([], { damaged: VOICE }), "voice.damaged"],
  ["got a right that does not work", holding(VOICE, { damaged: ["root"] }), "voice.damagedDecides"],
  ["is in", holding(VOICE), "voice.can"],
] as const)("tells an editor whose device %s, and shows no other", async (_, voice, said) => {
  await open("editor", voice, [mira({})]);
  expect(await screen.findByText(words(said))).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: words("voice.letIn", MIRA_SAID) })).toBeNull();
});

/** The start of `warning` as far as its first full stop, which no other sentence has. */
const warns = (warning: keyof typeof en) =>
  screen.queryByText(words(warning).split(". ")[0] ?? "", { exact: false }) !== null;

it.each([
  ["account.signOut", AccountScreen, "account.confirmDecides"],
  ["deleteAccount.delete", DeleteAccountScreen, "deleteAccount.confirmDecides"],
] as const)(
  "%s warns whoever can shut devices out, also since the screen opened",
  async (label, Screen, warning) => {
    const { api } = memoryApi();
    let decides = false;
    const readDecides = async () => ({ ok: true, value: decides }) as const;
    mockApi = { ...api, voice: { ...api.voice, readDecides } };
    await renderScreens(mockApi, { index: Screen });
    await press(en[label]);
    expect(await screen.findByTestId("confirm")).toBeOnTheScreen();
    expect(warns(warning)).toBe(false);
    decides = true;
    await answer(en["common.cancel"]);
    await press(en[label]);
    expect(await screen.findByTestId("confirm")).toBeOnTheScreen();
    expect(warns(warning)).toBe(true);
  },
);

it("warns an owner who can shut devices out before they leave or lower their role", async () => {
  const { calls } = await open("owner", DECIDES);
  calls.readDecides = async (organisation) => ({ ok: true, value: organisation === ID });
  await press(en["organisation.leave"]);
  expect(await screen.findByText(new RegExp(words("voice.leaveDecides")))).toBeOnTheScreen();
  await answer(en["common.cancel"]);
  await press(en["organisation.memberMenu"].replace("{name}", inSentence("Quill")));
  await press(en["organisations.role.member"]);
  expect(await screen.findByText(new RegExp(words("voice.leaveDecides")))).toBeOnTheScreen();
  await answer(en["common.cancel"]);
  await press(en["organisations.role.admin"]);
  // An admin goes on posting, so nothing is said of that.
  expect(
    await screen.findByText(new RegExp(`${words("voice.stepDownDecides")}$`)),
  ).toBeOnTheScreen();
});

it("fetches what others passed on when the app starts and when it comes to the front", async () => {
  const memory = memoryApi();
  const receiveAll = jest.fn(async () => {});
  const api = { ...memory.api, voice: { ...memory.api.voice, receiveAll } };
  await renderScreens(api, {
    index: () => <AccountNotices api={api} onShown={() => {}} onStopped={() => {}} />,
  });
  expect(receiveAll).toHaveBeenCalledTimes(1);
  // The Jest preset records who listens for the front.
  await act(async () => {
    for (const [, changed] of jest.mocked(AppState.addEventListener).mock.calls) changed("active");
  });
  expect(receiveAll).toHaveBeenCalledTimes(2);
});

// The start of the day in UTC, which is still the 13th in New York.
const DUE = Date.UTC(2027, 0, 14) / 1000;
const dated = (id: keyof typeof en) => words(id).replaceAll("{date}", "January 14, 2027");

it("asks an owner to renew the right to post, and goes on where that broke off", async () => {
  const { world, calls } = await open("owner", DECIDES, [], undefined, { dueSince: DUE });
  expect(await screen.findByText(dated("voice.due"))).toBeOnTheScreen();
  await press(en["voice.renew"]);
  expect(await screen.findByText(words("voice.renewConfirm"))).toBeOnTheScreen();
  expect(calls.replace).not.toHaveBeenCalled();
  calls.replace.mockImplementationOnce(async () => {
    world.voice = { ...DECIDES, replacing: true };
    return LOST;
  });
  await answer(en["voice.renew"]);
  expect(await screen.findByText(en["voice.renewBroke"])).toBeOnTheScreen();
  calls.replace.mockImplementationOnce(async () => {
    [world.voice, world.dueSince] = [DECIDES, null];
    return { ok: true, value: "done" };
  });
  const question = within(screen.getByTestId("confirm"));
  expect(question.getByRole("button", { name: en["voice.renewGoOn"] })).toBeOnTheScreen();
  await press(en["common.tryAgain"]);
  await waitFor(() => expect(screen.queryByText(dated("voice.due"))).toBeNull());
  expect(screen.queryByRole("button", { name: en["voice.renew"] })).toBeNull();
});

it("has an owner whose device has the main key and cannot post renew the right to post", async () => {
  const { world, calls } = await open("owner", holding(["root"]));
  expect(await screen.findByText(words("voice.renewsItself"))).toBeOnTheScreen();
  calls.replace.mockImplementationOnce(async () => {
    world.voice = DECIDES;
    return { ok: true, value: "done" };
  });
  await press(en["voice.renew"]);
  await answer(en["voice.renew"]);
  expect(await screen.findByText(words("voice.can"))).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["voice.renew"] })).toBeNull();
});

it("says that another owner renewed the right to post first", async () => {
  const { world, calls } = await open("owner", DECIDES, [], undefined, { dueSince: DUE });
  calls.replace.mockImplementationOnce(async () => {
    world.dueSince = null;
    return { ok: true, value: "other_owner" };
  });
  await press(en["voice.renew"]);
  await answer(en["voice.renew"]);
  expect(await screen.findByText(en["voice.renewOther"])).toBeOnTheScreen();
});

it("tells an owner whose device cannot renew it who can", async () => {
  await open("owner", holding(VOICE), [], undefined, { dueSince: DUE });
  expect(await screen.findByText(dated("voice.due"))).toBeOnTheScreen();
  expect(await screen.findByText(words("voice.renewElsewhere"))).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["voice.renew"] })).toBeNull();
});

it("asks about a replaced main key beside what the device can do, and shuts nobody out by the old one", async () => {
  const asked = { code: CODE, declined: false, replacedAt: DUE };
  await open("owner", { ...DECIDES, asked }, [], undefined, { dueSince: DUE });
  expect(within(await screen.findByTestId("main-key-question")).getByText(CODE)).toBeOnTheScreen();
  expect(screen.getByText(words("voice.can"))).toBeOnTheScreen();
  expect(screen.getByText(words("voice.renewElsewhere"))).toBeOnTheScreen();
  expect(screen.queryByText(words("voice.stillAlone"))).toBeNull();
});

it("says on the page of an organisation that it could not look which main key counts", async () => {
  const asked = { code: CODE, declined: false, replacedAt: DUE };
  const voice = holding(VOICE, { asked });
  const { world } = await open("editor", voice, [], undefined, { answers: false });
  const part = within(await screen.findByTestId("voice"));
  expect(await part.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  expect(screen.queryByText(words("voice.can"))).toBeNull();
  world.answers = true;
  await press(en["common.tryAgain"]);
  expect(await screen.findByTestId("main-key-question")).toBeOnTheScreen();
});

it.each([
  ["admin", null],
  ["owner", { code: CODE, declined: true, replacedAt: DUE }],
] as const)("offers an %s no renewal that the hub refuses", async (role, asked) => {
  const Screen = VoiceDevicesScreen;
  const members = [mira({ account: OWN, devices: [device(OWN, "f", ["voice", "root"])] })];
  await open(role, { ...DECIDES, asked }, members, undefined, { Screen });
  expect(await screen.findByText(words("voice.renewElsewhere"))).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["voice.renew"] })).toBeNull();
});

it("lists the devices that can post, with their days, and says what to do about a strange one", async () => {
  const members = [
    mira({ owner: true, devices: [device(MIRA, "d", ["voice", "root"]), device(MIRA, "e", [])] }),
    mira({ account: OWN, devices: [device(OWN, "f", VOICE)] }),
  ];
  const waiting = deferred<readonly KeyMember[]>();
  const Screen = VoiceDevicesScreen;
  const { calls } = await open("owner", DECIDES, waiting.promise, undefined, { Screen });
  expect(screen.getByText(en["voiceDevices.loading"])).toBeOnTheScreen();
  await act(async () => waiting.resolve(members));
  const [theirs, own, ...more] = await screen.findAllByTestId("voice-device");
  expect(more).toEqual([]);
  expect(theirs).toHaveTextContent(/Mira.*Signed in on January 15, 2027.*shut devices out/);
  expect(own).toHaveTextContent(/A device of yours.*Signed in on January 15, 2027/);
  const stranger = within(screen.getByTestId("voice-stranger"));
  expect(stranger.getByRole("link", { name: en["devices.title"] })).toBeOnTheScreen();
  calls.replace.mockResolvedValueOnce({ ok: true, value: "done" });
  await press(en["voice.renew"]);
  await answer(en["voice.renew"]);
  expect(await stranger.findByText(en["voice.renewed"])).toBeOnTheScreen();
});

it.each([
  ["admin", "block.listLink", "block.voiceEmpty"],
  ["editor", "voicePosts.title", "voicePosts.none"],
  ["admin", "mainKey.title", "mainKey.onlyOwners"],
  ["admin", "projects.voice.title", "projects.voice.empty"],
  ["admin", "footprint.voice.title", "footprint.voice.intro"],
  ["admin", "exportData.voice.title", null],
  ["admin", "computer.voice.title", "computer.voice.about"],
] as const)("offers an %s what the role allows: %s", async (role, name, there) => {
  mockOpen = true;
  await open(role, holding(VOICE));
  await screen.findByText(en["voice.can"].replace("{name}", NORTH));
  const link = screen.queryByRole("link", { name: en[name] });
  if (there === null) return expect(link).toBeNull();
  if (link === null) throw new Error("no way there");
  await fireEvent.press(link);
  expect(await screen.findByText(en[there])).toBeOnTheScreen();
});

it("says before an organisation is deleted that its posts, stories and projects go too", async () => {
  await open("owner", holding(VOICE));
  await press(en["organisation.delete"]);
  const question = screen.getByTestId("confirm-question");
  expect(question).toHaveTextContent(/posts and stories go at once.*project it owns/);
});

it("leads owners and admins to the reasons for a removed page where the organisation has them", async () => {
  await open("admin", holding(VOICE), [], undefined, { page: { pageRemoved: true } });
  expect(await screen.findByTestId("organisation-removed")).toHaveTextContent(
    en["organisation.pageRemovedVoice"],
    { exact: false },
  );
  expect(screen.getByRole("link", { name: en["statements.voice.title"] })).toBeOnTheScreen();
});

it("takes the page off the public once the owner read what stops, and has it back by a check", async () => {
  const legalNotice = { entity: "Mira North", address: "1 Quay Street", contact: "+49 421 555" };
  const page = { legalNotice, website: "https://north.example", verifiedAt: 1 };
  const { memory } = await open("owner", holding(VOICE), [], undefined, { page });
  await press(en["organisation.takeOff"]);
  const said = (...parts: readonly ("Confirm" | "Ends" | "Website" | "Voice" | "Support")[]) =>
    parts.map((what) => words(`organisation.takeOff${what}`)).join("\n\n");
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(said("Confirm", "Ends"));
  await answer(en["common.moreAbout"]);
  expect(screen.getByText(said("Website", "Voice", "Support"))).toBeOnTheScreen();
  expect(memory.count("DELETE /organisations")).toBe(0);
  await answer(en["organisation.takeOff"]);
  expect(await screen.findByText(en["organisation.missingCheck"])).toBeOnTheScreen();
  expect(screen.queryByText(en["organisation.missingWebsite"])).toBeNull();
  expect(screen.queryByRole("button", { name: en["organisation.takeOff"] })).toBeNull();
  await press(en["organisation.check"]);
  expect(await screen.findByText(en["organisation.isPublic"])).toBeOnTheScreen();
  expect(memory.count(`PUT /organisations/${ID}/website`)).toBe(0);
});

it("offers an editor no way to what takes managing the organisation", async () => {
  mockOpen = true;
  await open("editor", holding(VOICE));
  await screen.findByText(en["voice.can"].replace("{name}", NORTH));
  for (const name of [
    "block.listLink",
    "mainKey.title",
    "projects.voice.title",
    "footprint.voice.title",
    "computer.voice.title",
  ] as const) {
    expect(screen.queryByRole("link", { name: en[name] })).toBeNull();
  }
});

it("saves the export of the organisation for an owner, and says what it leaves out", async () => {
  const { memory } = await open("owner", holding(VOICE));
  const name = en["exportData.voice.title"];
  await fireEvent.press(await screen.findByRole("link", { name }));
  expect(await screen.findByText(en["exportData.voice.leavesOut"])).toBeOnTheScreen();
  await press(en["exportData.voice.export"]);
  expect(await screen.findByTestId("export-saved")).toHaveTextContent(
    `Your export is saved as whitespace-export-${ID}-2027-01-15.jsonl, with 7 records.`,
  );
  expect(memory.requests.at(-1)).toBe(`POST /identity/accounts/${OWN}/export?organisation=${ID}`);
});

it("says on the way to the notifications whether one is new, and asks once", async () => {
  const about = { kind: "project_owned", project: ID } as const;
  const notifications = [{ id: 3, made_at: 1_800_000_000, about }];
  const { memory } = await open("editor", holding(VOICE), [], undefined, { notifications });
  const name = en["notifications.voice.linkNew"];
  expect(await screen.findByRole("link", { name })).toBeOnTheScreen();
  expect(memory.count(`GET /notifications/mine?organisation=${ID}`)).toBe(1);
});

it.each(["statements", "notifications"] as const)(
  "leads an editor to the %s of the organisation",
  async (page) => {
    await open("editor", holding(VOICE));
    const name = en[`${page}.voice.title`];
    await fireEvent.press(await screen.findByRole("link", { name }));
    expect(await screen.findByText(en[`${page}.voice.empty`])).toBeOnTheScreen();
  },
);
