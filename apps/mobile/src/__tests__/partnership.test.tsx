// A partnership: how the first month is paid, what both sides read of the
// months, how one ends, which posts and stories count for it, and which pages
// name the other side.

import { createApiClient } from "@whitespace/api-client";
import {
  type CollaborationTerms,
  type TermsRead,
  type TermsVersion,
  unixSecondsFromMillis,
} from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { Stack } from "expo-router";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { AppState, Linking, Text } from "react-native";
import FromProviderRoute from "../app/from-provider/support";
import ObjectionRoute from "../app/request-objection/[request]";
import { collaborationsApi, type Partnership, type PartnershipMonth } from "../collaborations/api";
import { PartsScreen } from "../collaborations/PartsScreen";
import { ComposeScreen } from "../compose/ComposeScreen";
import type { Role } from "../organisations/api";
import { PublicPageScreen } from "../organisations/PublicPageScreen";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import { storesFor } from "../state/accountStores";
import { storedFlag } from "../stories/publishedHere";
import { StoryWriter } from "../stories/StoryWriter";
import { flush } from "../testing/manualClock";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";
import { renderScreens } from "../testing/screens";

jest.mock("../collaborations/offered", () => ({ COLLABORATIONS_OFFERED: true }));
const mockSignedIn = jest.fn();
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => mockSignedIn() }));

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const NORTH = "c".repeat(32);
const REQUEST = "1".repeat(32);
const KEY = "5".repeat(64);
const POST = "7".repeat(66);
const NOTICE = { entity: "Mira North", address: "1 Quay Street", contact: "+49 421 555" };
const PAGE = "https://provider.example/pay/1";
const PAY = "Pay €1,500.00 for each month";
const END = en["collaborations.partnership.end"];
const CONFIRM = en["collaborations.partnership.confirm"];
const PATH = `/collaborations/requests/${REQUEST}/partnership`;
const DAY = 86_400;
/** 1 March 2027. */
const START = 20_878 * DAY;

const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const state = () => screen.findByTestId("partnership-state");
const answer = <T,>(value: T) => ({ ok: true, value }) as const;

const opened = jest.spyOn(Linking, "openURL");
const onDay = (day: number) =>
  jest.spyOn(Date, "now").mockReturnValue((START + day * DAY) * 1000 + 1000);
beforeEach(() => {
  opened.mockReset().mockResolvedValue(undefined);
  onDay(10);
});
afterAll(() => jest.restoreAllMocks());

const month = (more: Partial<PartnershipMonth> = {}): PartnershipMonth => ({
  ...{ id: KEY, begins_at: START, ends_at: START + 31 * DAY, money: "paid", posts: [] },
  ...more,
});
const running: Partial<Partnership> = { state: "running", months: [month()] };

/** Terms by which Studio North pays Mira for each month. The reader acts for the one or is the other. */
function hub(
  now: Partial<Partnership> = {},
  {
    role = "owner",
    isOpen = true,
    lastStart = null,
    partners = {},
    hasPage = true,
    signed = ["verified", "verified"],
    cameBackAt = { first: null, second: null },
  }: {
    /** The role of the reader in the organisation that pays, or `null` for who publishes. */
    role?: Role | null;
    isOpen?: boolean;
    lastStart?: number | null;
    partners?: Record<string, readonly string[]>;
    /** Whether the organisation that pays is still there. */
    hasPage?: boolean;
    /** How the signatures of the side that pays and of the other stand. */
    signed?: readonly ["verified" | "gone", "verified" | "gone"];
    /** When whoever signed for a side got a new key by email. */
    cameBackAt?: TermsVersion["cameBackAt"];
  } = {},
) {
  const second = role === null ? OWN : MIRA;
  const termsOf = (number: number, fee: number): CollaborationTerms => ({
    ...{ termsIdText: "", requestText: REQUEST, number, title: "Night Shift", agreed: "" },
    ...{ owner: "first", answerDays: 0, changeRounds: 0, publicDays: 30, sharesFigures: false },
    accounts: { first: NORTH, second },
    parts: [{ kind: "post", by: "second", lastDay: 0, shows: "The loft.", price: null }],
    payment: { payer: "first", commissionRate: 1000 },
    monthly: { fee, lastStart },
  });
  const read = (number: number, fee: number): TermsRead => ({
    side: role === null ? "second" : "first",
    versions: [
      {
        ...{ number, writtenBy: "first", writtenAt: START, note: "" },
        terms: termsOf(number, fee),
        bytes: new Uint8Array(),
        signatures: { first: signed[0], second: signed[1] },
        signers: { first: OWN, second },
        cameBackAt,
      },
    ],
    ...{ holds: signed[role === null ? 1 : 0] === "verified" ? number : null },
    ...{ project: null, removed: false },
    organisations: { first: true, second: false },
  });
  const stand = (holds: number, more: Partial<Partnership>): Partnership => ({
    ...{ holds, state: "not_paid", payable: false, ended_by: null, shown: false, months: [] },
    ...more,
  });
  const terms = new Map([[REQUEST, read(2, 150_000)]]);
  const partnerships = new Map([[REQUEST, stand(2, now)]]);
  const parts = new Map([[REQUEST, { paid_work_open: isOpen, holds: 2, parts: [] }]]);
  const memory = memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, profileOf(MIRA, "mira", "Mira")],
    ]),
    organisations: new Map(
      (hasPage ? [NORTH] : []).map((id) => [
        id,
        {
          ...{ name: "Studio North", description: "", invitations: [], verifiedAt: 1 },
          ...{ legalNotice: NOTICE, website: "https://north.example" },
          members: [{ account: role === null ? MIRA : OWN, role: role ?? "owner" }],
        },
      ]),
    ),
    ...{ terms, parts, partnerships },
    collaborations: { received: [], sent: [], partners },
  });
  /** Where it stands from now on, also with another version and fee. */
  const becomes = (next: Partial<Partnership>, number = 2, fee = 150_000) => {
    terms.set(REQUEST, read(number, fee));
    parts.set(REQUEST, { paid_work_open: isOpen, holds: number, parts: [] });
    partnerships.set(REQUEST, stand(number, next));
  };
  return { ...memory, becomes, organisation: role === null ? null : NORTH };
}

/** Opens the page, with the form for an objection one step further. */
const open = ({ api, organisation }: ReturnType<typeof hub>) => {
  mockSignedIn.mockReturnValue(api);
  return renderScreens(api, {
    _layout: () => <Stack />,
    index: () => <PartsScreen {...{ api, organisation }} request={REQUEST} />,
    "request-objection/[request]": ObjectionRoute,
    "post-comments/[post]": () => <Text>post</Text>,
  });
};
/** The app comes back to the front, and the page reads again. */
const comesBack = () =>
  act(async () => {
    for (const [, changed] of jest.mocked(AppState.addEventListener).mock.calls) changed("active");
  });

it("lets an owner of the side that pays read what the payment means, and pays the first month once", async () => {
  const memory = hub({ payable: true });
  memory.queue("payPart", answer(PAGE));
  await open(memory);
  expect(await state()).toHaveTextContent(en["collaborations.partnership.notPaid"]);
  expect(screen.getByTestId("partnership-terms")).toHaveTextContent(
    /Your side pays €1,500\.00 for each month.*No last month is agreed/,
  );
  await press(PAY);
  const question = screen.getByTestId("confirm-question");
  for (const words of [
    /Studio North.* pays €1,500\.00 now for the first month\. .*for each next month by itself/,
    /holds the money for a month until 7 days after its end.*goes to .*Mira/,
    /Both sides can end the partnership here at any time/,
  ])
    expect(question).toHaveTextContent(words);
  const asked = `POST /payments/parts?organisation=${NORTH} ${REQUEST} 2 month`;
  expect(memory.requests).not.toContain(asked);
  await press(en["collaborations.money.goOn"]);
  await waitFor(() => expect(opened.mock.calls).toEqual([[PAGE]]));
  expect(memory.requests.filter((request) => request === asked)).toHaveLength(1);
  expect(await screen.findByText(en["collaborations.money.justPaid"])).toBeOnTheScreen();
  memory.becomes(running);
  await press(en["money.payment.check"]);
  expect(await state()).toHaveTextContent(en["collaborations.partnership.running"]);
  expect(screen.queryByRole("button", { name: PAY })).toBeNull();
});

it.each<[string, Partial<Partnership>, Role | null, RegExp | null]>([
  ["an owner before a first month", { payable: true }, "owner", /turned its account off/],
  ["an owner while a month runs", running, "owner", null],
  ["an admin", { payable: true }, "admin", /One of its owners sets that up/],
  ["who publishes", { payable: true }, null, null],
])("says that the organisation has to be set up to pay: %s", async (_, now, role, words) => {
  const memory = hub(now, { role });
  const off = { state: "disabled", countries: [], supporters: null } as const;
  memory.queue("readReceiving", { ok: true, value: off });
  await open(memory);
  await state();
  if (words === null) expect(screen.queryByTestId("payer-set-up")).toBeNull();
  else expect(await screen.findByTestId("payer-set-up")).toHaveTextContent(words);
});

it("closes the question once other terms hold, so nobody pays a fee they did not read", async () => {
  const memory = hub({ payable: true });
  await open(memory);
  await press(PAY);
  memory.becomes({ payable: true }, 3, 200_000);
  await comesBack();
  expect(screen.queryByTestId("confirm-question")).toBeNull();
  await press("Pay €2,000.00 for each month");
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(/pays €2,000\.00 now/);
});

it("comes back from the provider to the partnership", async () => {
  const value = memoryStorage();
  Object.defineProperty(globalThis, "sessionStorage", { configurable: true, value });
  const memory = hub({ payable: true });
  memory.queue("payPart", answer(PAGE));
  await open(memory);
  await press(PAY);
  await press(en["collaborations.money.goOn"]);
  await waitFor(() => expect(opened).toHaveBeenCalled());
  await screen.unmount();
  await renderScreens(memory.api, { index: () => <FromProviderRoute /> });
  expect(await screen.findByText(en["collaborations.money.justPaid"])).toBeOnTheScreen();
  Reflect.deleteProperty(globalThis, "sessionStorage");
});

it.each<[string, Partial<Partnership>, Parameters<typeof hub>[1], RegExp]>([
  ["an admin", { payable: true }, { role: "admin" }, /An owner of .*Studio North.* can pay/],
  ["who publishes", { payable: true }, { role: null }, /You need not begin before that/],
  ["a closed hub", {}, { isOpen: false }, /does not take work with a price/],
  ["the last day is over", { state: "over" }, { lastStart: 20_887 }, /can begin is over/],
])("shows no way to pay and says why: %s", async (_, now, of, words) => {
  await open(hub(now, of));
  expect(await state()).toHaveTextContent(words);
  expect(screen.queryByRole("button", { name: PAY })).toBeNull();
});

it.each<[string, Partial<Partnership>, Role | null, number, RegExp, boolean]>([
  [
    "a month runs whose money the bank asks for",
    { state: "running", months: [month({ money: "disputed" })] },
    null,
    10,
    /A paid month runs\./,
    true,
  ],
  [
    "a first month can be paid anew",
    { ...running, state: "over", payable: true },
    null,
    40,
    /No paid month runs\. *.*Studio North.* can pay for the first month now/,
    true,
  ],
  ["a month runs", running, null, 10, /A paid month runs\..*Choose this partnership/, true],
  [
    "the next charge is due",
    running,
    null,
    32,
    /on its way\..*counts for the next month once that is paid/,
    true,
  ],
  [
    "a charge failed",
    { ...running, state: "waiting" },
    "admin",
    30,
    /did not go through.*To pay with another card, wait.*an owner can pay here again/,
    true,
  ],
  [
    "a charge of the other side failed",
    { ...running, state: "waiting" },
    null,
    30,
    /did not go through(?!.*card)/,
    true,
  ],
  [
    "the paid month ended meanwhile",
    { ...running, state: "waiting" },
    null,
    33,
    /nothing that is published counts/,
    true,
  ],
  [
    "the own side ended it",
    { ...running, state: "ending", ended_by: "first" },
    "admin",
    10,
    /Your side ended the partnership\..*still runs to its end/,
    false,
  ],
  [
    "the other side ended it",
    { ...running, state: "over", ended_by: "first" },
    null,
    40,
    /Studio North.* ended the partnership\..*none follows/,
    false,
  ],
])("says where it stands, and who can still end it: %s", async (_, now, role, day, words, ends) => {
  onDay(day);
  await open(hub(now, { role }));
  expect(await state()).toHaveTextContent(words);
  expect(screen.queryByRole("button", { name: END }) !== null).toBe(ends);
});

it("lets who publishes end it with the paid month, after a question", async () => {
  const memory = hub(running, { role: null });
  await open(memory);
  await press(END);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    /with .*Studio North.*\? The paid month still runs to its end and stays paid/,
  );
  expect(memory.requests).not.toContain(`POST ${PATH}/end`);
  await press(END);
  expect(await screen.findByText(/You ended the partnership/)).toBeOnTheScreen();
  expect(memory.requests).toContain(`POST ${PATH}/end`);
  expect(screen.queryByRole("button", { name: END })).toBeNull();
});

it("shows it on the own page only once somebody says so", async () => {
  const memory = hub(running, { role: "admin" });
  await open(memory);
  const box = await screen.findByRole("checkbox", { name: /on the page of .*Studio North/ });
  expect(box).not.toBeChecked();
  await fireEvent.press(box);
  await waitFor(() => expect(screen.getByRole("checkbox")).toBeChecked());
  expect(memory.requests).toContain(`PUT ${PATH}/page true for ${NORTH}`);
});

const over = () => month({ confirm_by: START + 38 * DAY });

it("lets an admin of the payer confirm a month that is over, after a question", async () => {
  onDay(33);
  const memory = hub({ ...running, months: [over()] }, { role: "admin" });
  await open(memory);
  const panel = await screen.findByTestId("partnership-month");
  expect(panel).toHaveTextContent(/March 1, 2027 to April 1, 2027/);
  expect(panel).toHaveTextContent(/until April 8, 2027.*goes to .*Mira/);
  expect(panel).toHaveTextContent(/Nothing was published for this month/);
  await press(CONFIRM);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    /Its money then goes to .*Mira.*nobody can object/,
  );
  await press(CONFIRM);
  expect(await screen.findByText(/The money for this month goes to .*Mira/)).toBeOnTheScreen();
  expect(memory.requests).toContain(`POST ${PATH}/confirm ${KEY} for ${NORTH}`);
  expect(screen.queryByRole("button", { name: CONFIRM })).toBeNull();
});

it("says where a month is confirmed that who is paid got a new key by email", async () => {
  onDay(33);
  const cameBackAt = { first: null, second: unixSecondsFromMillis(Date.UTC(2027, 2, 3, 12)) };
  await open(hub({ payable: true, months: [over()] }, { cameBackAt }));
  expect(await screen.findByRole("button", { name: CONFIRM })).toBeOnTheScreen();
  expect(
    screen.getByText(/Mira.* got a new key by email on March 3, 2027\. Whitespace cannot prove/),
  ).toBeOnTheScreen();
});

it("offers no payment to a deleted account, also if the hub still shows its profile", async () => {
  await open(hub({ payable: true }, { signed: ["verified", "gone"] }));
  const state = await screen.findByTestId("partnership-state");
  expect(state).toHaveTextContent(en["collaborations.partnership.nobodyThere"], { exact: false });
  expect(screen.queryByRole("button", { name: PAY })).toBeNull();
});

it("tells who publishes that nobody is there to pay, not that Whitespace takes no paid work", async () => {
  await open(hub({}, { role: null, hasPage: false }));
  const state = await screen.findByTestId("partnership-state");
  expect(state).toHaveTextContent(en["collaborations.partnership.nobodyThere"], { exact: false });
  expect(state).not.toHaveTextContent(en["collaborations.error.paidWorkClosed"], { exact: false });
});

it("lets nobody pay or confirm for an organisation whose signature only the hub knows, but object", async () => {
  onDay(33);
  await open(hub({ payable: true, months: [over()] }, { signed: ["gone", "verified"] }));
  const again = await screen.findByText(/Until both sides sign the same terms again/);
  expect(again).toHaveTextContent(/nobody can pay, confirm a month .*end the partnership\.$/);
  expect(screen.getByRole("checkbox", { name: /^Show this partnership/ })).toBeDisabled();
  for (const name of [PAY, CONFIRM]) expect(screen.queryByRole("button", { name })).toBeNull();
  expect(screen.getByTestId("part-objection")).toHaveTextContent(/you can object until/);
});

it("does not wait for posts to a month whose money went back before its last day", async () => {
  onDay(10);
  await open(hub({ ...running, state: "over", months: [month({ money: "returned" })] }));
  const panel = await screen.findByTestId("partnership-month");
  expect(panel).toHaveTextContent(/went back to .*Nothing was published for this month\./);
});

it("says why a month was not confirmed, and reads the page again", async () => {
  onDay(33);
  const memory = hub({ ...running, months: [over()] });
  const code = "month_money_away";
  memory.queue("confirmMonth", refused({ kind: "collaboration", code }));
  await open(memory);
  await press(CONFIRM);
  memory.becomes({ state: "over", months: [month({ money: "returned" })] });
  await press(CONFIRM);
  expect(await screen.findByText(en["collaborations.error.monthMoneyAway"])).toBeOnTheScreen();
  expect(screen.getByText(/went back to .*Studio North/)).toBeOnTheScreen();
});

it("lets the payer object to a month that is over", async () => {
  onDay(33);
  const memory = hub({ ...running, months: [over()] }, { role: "admin" });
  await open(memory);
  const name = "Object to this month";
  await fireEvent.press(await screen.findByRole("link", { name }));
  expect(await screen.findByText(/March 1, 2027 to April 1, 2027/)).toBeOnTheScreen();
  await fireEvent.changeText(screen.getByTestId("objection-text"), "No post came.");
  await press(en["collaborations.objection.send"]);
  await press(en["collaborations.objection.send"]);
  expect(await screen.findByTestId("part-objection")).toHaveTextContent(
    /You objected to this month on .*No post came\..*Whitespace holds the money and decides/,
  );
  expect(memory.requests).toContain(
    `POST /collaborations/requests/${REQUEST}/objections ${KEY} No post came. for ${NORTH}`,
  );
  expect(screen.queryByRole("button", { name: CONFIRM })).toBeNull();
});

it("shows the objection to a month to who delivers, who answers it once", async () => {
  onDay(40);
  const objection = {
    ...{ text: "No post came.", objected_at: START + 33 * DAY },
    ...{ answer_by: START + 42 * DAY, decide_by: START + 80 * DAY },
  };
  const months = [month({ money: "objected", objection })];
  const memory = hub({ ...running, months }, { role: null });
  await open(memory);
  expect(await screen.findByTestId("partnership-month")).toHaveTextContent(
    /Studio North.* objected to this month on .*No post came\..*You can answer until April 12, 2027/,
  );
  const name = en["collaborations.objection.answer"];
  await fireEvent.press(screen.getByRole("link", { name }));
  await fireEvent.changeText(await screen.findByTestId("objection-text"), "Two are there.");
  await press(en["collaborations.objection.sendAnswer"]);
  await press(en["collaborations.objection.sendAnswer"]);
  expect(await screen.findByText("Two are there.")).toBeOnTheScreen();
  expect(memory.requests).toContain(
    `POST /collaborations/requests/${REQUEST}/objections/answer ${KEY} Two are there.`,
  );
  expect(screen.queryByRole("link", { name })).toBeNull();
});

it.each<[Partial<PartnershipMonth>, Role | null, RegExp]>([
  [{}, null, /holds the money until the month is over and confirmed/],
  [{ confirm_by: START + 38 * DAY }, null, /goes to your side, unless .*Studio North.* objects/],
  [{ money: "disputed" }, null, /bank of the side that paid/],
  [{ money: "disputed" }, "admin", /bank of your side/],
  [{ money: "released" }, null, /goes to the account of your side.*goes on to the bank/],
  [{ money: "returned" }, null, /went back to .*Studio North/],
  [{ ends_at: null }, null, /Since March 1, 2027/],
])("says to both sides where the money of a month is: %j %s", async (now, role, words) => {
  await open(hub({ ...running, months: [month(now)] }, { role }));
  expect(await screen.findByTestId("partnership-month")).toHaveTextContent(words);
  expect(screen.queryByRole("button", { name: CONFIRM })).toBeNull();
  expect(screen.queryByRole("link", { name: /Object/ })).toBeNull();
});

it("leads to the posts that count for a month, and names the stories, which are gone after a day", async () => {
  const posts = [
    { story_id: "8".repeat(66), published_at: START + 2 * DAY },
    { post_id: POST, published_at: START + DAY },
  ];
  await open(hub({ ...running, months: [month({ posts })] }));
  const panel = within(await screen.findByTestId("partnership-month"));
  expect(panel.getByText(/2 posts and stories count/)).toBeOnTheScreen();
  expect(panel.getByText(/Story of March 3, 2027/)).toBeOnTheScreen();
  await fireEvent.press(panel.getByRole("link", { name: /Post of March 2, 2027/ }));
  expect(screen).toHavePathname(`/post-comments/${POST}`);
});

const CHANGE = en["collaborations.partnership.change"];
const label = (words: "compose" | "storyWriter") =>
  screen.getByRole("checkbox", { name: en[`${words}.advertising`] });
const choose = async () => {
  await press(CHANGE);
  await press("Studio North");
  const meaning = await screen.findByTestId("meaning-partnership");
  expect(meaning).toHaveTextContent(/advertising with .*Studio North/);
};

it("lets a post count for the partnership whose month runs, with the label and on the own profile alone", async () => {
  const memory = hub(running, { role: null });
  const { api } = memory;
  const prepare = jest.spyOn(api, "preparePost");
  await renderScreens(api, { index: () => <ComposeScreen api={api} /> });
  await fireEvent.changeText(await screen.findByTestId("compose-text"), "Half past two.");
  await choose();
  expect(label("compose")).toBeChecked();
  expect(label("compose")).toBeDisabled();
  const { draft } = storesFor(api);
  await act(async () => void (await draft.publish("en")));
  const [post] = prepare.mock.lastCall ?? [];
  expect(post).toMatchObject({ partnership: REQUEST, paidPartnership: true, organisation: null });
  // The next post counts for none, until its author says so.
  expect(draft.getSnapshot().partnership).toBeNull();
});

it("does not let a post of an organisation count for a person's partnership", async () => {
  const { draft, storyDraft } = storesFor(hub().api);
  const partnership = { id: REQUEST, name: "Studio North" };
  for (const store of [draft, storyDraft]) {
    store.setPartnership(partnership);
    store.pickVoice(NORTH);
    expect(store.getSnapshot().partnership).toBeNull();
    store.setPartnership(partnership);
    expect(store.getSnapshot().partnership).toBeNull();
  }
});

it.each(["draft", "storyDraft"] as const)(
  "keeps the label when the partnership is taken off, and lets the person decide: %s",
  (name) => {
    const store = storesFor(hub({}, { role: null }).api)[name];
    const isLabelled = () => store.getSnapshot().paidPartnership;
    store.setPartnership({ id: REQUEST, name: "Studio North" });
    store.setPaidPartnership(false);
    expect(isLabelled()).toBe(true);
    store.setPartnership(null);
    expect(isLabelled()).toBe(true);
    store.setPaidPartnership(false);
    expect(isLabelled()).toBe(false);
  },
);

it.each<[string, Partial<Partnership>, number, boolean]>([
  ["the paid month runs its last days", { ...running, state: "ending" }, 10, true],
  ["a charge failed and the paid month still runs", { ...running, state: "waiting" }, 30, true],
  ["a charge failed and the paid month is over", { ...running, state: "waiting" }, 33, false],
  ["it is over", { ...running, state: "over" }, 10, false],
])(
  "offers a partnership only while something counts for it: %s",
  async (_, now, day, isOffered) => {
    onDay(day);
    const { api, requests } = hub(now, { role: null });
    await renderScreens(api, { index: () => <ComposeScreen api={api} /> });
    await waitFor(() => expect(requests).toContain(`GET ${PATH}`));
    await act(flush);
    expect(screen.queryByRole("button", { name: CHANGE }) !== null).toBe(isOffered);
  },
);

it("lets a story count for a partnership, and says when its month ended meanwhile", async () => {
  const memory = hub(running, { role: null });
  const { api } = memory;
  memory.queue("publishStory", refused({ kind: "collaboration", code: "partnership_not_running" }));
  await renderScreens(
    api,
    { "new-story": () => <StoryWriter api={api} published={storedFlag(undefined)} /> },
    "/new-story",
  );
  await fireEvent.changeText(await screen.findByLabelText(en["storyWriter.label"]), "Dusk.");
  await choose();
  expect(label("storyWriter")).toBeChecked();
  expect(screen.getByTestId("story-preview-advertising")).toHaveTextContent(
    /Advertisement with .*Studio North/,
  );
  await press(en["storyWriter.publish"]);
  expect(await screen.findByTestId("story-problem")).toHaveTextContent(
    en["collaborations.error.partnershipNotRunning"],
  );
  expect(memory.requests.filter((request) => request.startsWith("PUT /stories/"))).toEqual([
    expect.stringMatching(new RegExp(`for ${REQUEST}$`)),
  ]);
});

it.each<[string, string, string, RegExp]>([
  ["the own profile", OWN, NORTH, /Studio North/],
  ["the profile of somebody else", MIRA, NORTH, /Studio North/],
  ["the page of an organisation", NORTH, MIRA, /Mira/],
])("names the other side on %s", async (_, account, partner, name) => {
  const { api } = hub({}, { partners: { [account]: [partner] } });
  const pages = {
    [OWN]: () => <OwnProfileScreen api={api} />,
    [NORTH]: () => <PublicPageScreen api={api} id={NORTH} />,
  };
  const index = pages[account];
  await renderScreens(api, index === undefined ? {} : { index }, index ? "/" : "/u/mira");
  expect(await screen.findByTestId("shown-partner")).toHaveTextContent(name);
});

/** The module's own calls against a hub that answers `replies` in turn. */
function calls(...replies: object[]) {
  const sent: string[] = [];
  const client = createApiClient({
    baseUrl: "https://hub.test",
    fetch: async (url, init) => {
      const { pathname, search } = new URL(`${url}`);
      sent.push(`${init?.method} ${pathname}${search}`);
      const reply = replies.shift() ?? {};
      const isRefusal = "code" in reply;
      const status = isRefusal ? 409 : 200;
      return new Response(JSON.stringify(isRefusal ? { ...reply, status } : reply), {
        status,
        headers: { "Content-Type": `application/${isRefusal ? "problem+json" : "json"}` },
      });
    },
    signer: () => "AAAA",
  });
  const never = () => Promise.reject(new Error("not asked"));
  const held = { verifyFigures: () => null, readDraft: never, publishStory: never };
  const api = collaborationsApi(client, { ...held, readTerms: never, signTerms: never });
  return { api, sent };
}

it("finds the partnerships for which the account lately got a month paid, each once", async () => {
  const paid = { request: REQUEST, is_month: true, pays: false, other: NORTH, paid_at: START };
  const { api } = calls(
    {
      payments: [
        paid,
        paid,
        { ...paid, request: "2".repeat(32), is_month: false },
        { ...paid, request: "3".repeat(32), pays: true },
        { ...paid, request: "4".repeat(32), paid_at: START - 60 * DAY },
        { ...paid, request: "5".repeat(32), paid_at: null },
      ],
    },
    { code: "payments_off" },
  );
  expect(await api.readPaidPartnerships()).toEqual(answer([{ request: REQUEST, payer: NORTH }]));
  expect(await api.readPaidPartnerships()).toEqual(answer([]));
});

it.each(["part_not_paid", "part_disputed", "part_objected"])(
  "says of a month, not of a part, why it cannot be confirmed: %s",
  async (code) => {
    const { api, sent } = calls({ code });
    expect(await api.of(NORTH).confirmMonth(REQUEST, KEY)).toEqual(
      refused({ kind: "collaboration", code: "month_money_away" }),
    );
    expect(sent).toEqual([`POST ${PATH}/confirm?organisation=${NORTH}`]);
  },
);
