// The money of a part with a price: who can pay for it and when, what they
// read before, and what each side reads when it is paid or came back. And an
// objection to it, from the text of the one side to the decision of staff.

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
import type { DraftRead, PartMoney, PartsStand } from "../collaborations/api";
import { DraftScreen } from "../collaborations/DraftScreen";
import { PartDraftScreen } from "../collaborations/PartDraftScreen";
import { PartsScreen } from "../collaborations/PartsScreen";
import { moneyApi, type Receiving, storedPayment } from "../money/api";
import { leaveFor } from "../money/leaveFor";
import { MoneySection } from "../money/ReceiveScreen";
import type { Role } from "../organisations/api";
import type { PaymentRefusal } from "../session/problems";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";
import { renderScreens } from "../testing/screens";

const mockSignedIn = jest.fn();
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => mockSignedIn() }));

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const NORTH = "c".repeat(32);
const REQUEST = "1".repeat(32);
const KEY = "5".repeat(64);
const NOTICE = { entity: "Mira North", address: "1 Quay Street", contact: "+49 421 555" };
const PAGE = "https://provider.example/pay/1";
const PAY = "Pay €1,234.50";
const TAKE = en["collaborations.money.takeBack"];
const ASKED = `POST /payments/parts?organisation=${NORTH} ${REQUEST} 3 0`;
/** 16 January 2027. */
const LAST_DAY = 20_834;
const waiting = { id: "draft-1", submitted_at: 1_800_000_000, answer_by: 4_000_000_000 };

const shows: DraftRead = {
  ...{
    id: "draft-1",
    kind: "text",
    author: MIRA,
    language: null,
    paidPartnership: true,
    cameBackAt: null,
  },
  ...{ publishedAt: 1_800_000_000, envelope: "signed", playable: true, held: null },
  parts: [{ kind: "text", text: "Half past two." }],
};

const answer = <T,>(value: T) => ({ ok: true, value }) as const;
const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const says = () => screen.findByTestId("part-money");

const opened = jest.spyOn(Linking, "openURL");
/** The app comes back to the front, and the page reads again. */
const comesBack = () =>
  act(async () => {
    for (const [, changed] of jest.mocked(AppState.addEventListener).mock.calls) changed("active");
  });
const daysBefore = (days: number) =>
  jest.spyOn(Date, "now").mockReturnValue((LAST_DAY - days) * 86_400_000 + 1000);
beforeEach(() => {
  opened.mockReset().mockResolvedValue(undefined);
  daysBefore(10);
});
afterAll(() => jest.restoreAllMocks());

/** Terms by which Studio North pays Mira for a post. The reader acts for the one or is the other. */
function hub(
  money: PartMoney,
  {
    role = "owner",
    by = "second",
    isOpen = true,
    drafts = [],
    removed = false,
    isGone = false,
    signed = ["verified", "verified"],
    cameBackAt = { first: null, second: null },
    alike = 1,
    rounds = 2,
    stage = {},
  }: {
    /** The role of the reader in the organisation that pays, or `null` for who delivers. */
    role?: Role | null;
    /** Who delivers the part. */
    by?: "first" | "second";
    isOpen?: boolean;
    drafts?: PartsStand["parts"][number]["drafts"];
    removed?: boolean;
    /** Whether the account of who delivers is deleted. */
    isGone?: boolean;
    /** How the signatures of the side that pays and of the other stand. */
    signed?: readonly ["verified" | "gone", "verified" | "gone"];
    /** When whoever signed for a side got a new key by email. */
    cameBackAt?: TermsVersion["cameBackAt"];
    /** How many such parts the terms have. */
    alike?: number;
    /** How many rounds of changes the terms have. */
    rounds?: number;
    /** What else the hub says of the part. */
    stage?: Partial<PartsStand["parts"][number]>;
  } = {},
) {
  const second = role === null ? OWN : MIRA;
  const termsOf = (number: number, price: number): CollaborationTerms => ({
    ...{ termsIdText: "", requestText: REQUEST, number, title: "Night Shift", agreed: "" },
    ...{ owner: "first", answerDays: 3, changeRounds: rounds, publicDays: 30, sharesFigures: true },
    accounts: { first: NORTH, second },
    parts: Array.from({ length: alike }, () => {
      return { kind: "post", by, lastDay: LAST_DAY, shows: "The loft.", price };
    }),
    payment: { payer: "first", commissionRate: 1000 },
    monthly: null,
  });
  const read = (number: number, price: number): TermsRead => ({
    side: role === null ? "second" : "first",
    versions: [
      {
        ...{ number, writtenBy: "first", writtenAt: 1_800_000_000, note: "" },
        terms: termsOf(number, price),
        bytes: new Uint8Array(),
        signatures: { first: signed[0], second: signed[1] },
        signers: { first: role === null ? MIRA : OWN, second },
        cameBackAt,
      },
    ],
    ...{
      holds: signed[role === null ? 1 : 0] === "verified" ? number : null,
      project: "d".repeat(32),
      removed,
    },
    organisations: { first: true, second: false },
  });
  const stand = (holds: number, money: PartMoney): PartsStand => {
    const parts = Array.from({ length: alike }, () => ({ drafts, money, key: KEY, ...stage }));
    return { paid_work_open: isOpen, holds, parts };
  };
  const terms = new Map([[REQUEST, read(3, 123_450)]]);
  const parts = new Map([[REQUEST, stand(3, money)]]);
  const memory = memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      ...(isGone ? [] : [[MIRA, profileOf(MIRA, "mira", "Mira")] as const]),
    ]),
    organisations: new Map([
      [
        NORTH,
        {
          ...{ name: "Studio North", description: "", invitations: [], verifiedAt: 1 },
          ...{ legalNotice: NOTICE, website: "https://north.example" },
          members: [{ account: role === null ? MIRA : OWN, role: role ?? "owner" }],
        },
      ],
    ]),
    terms,
    drafts: new Map(drafts.map(({ id }) => [id, { ...shows, author: second }])),
    parts,
  });
  /** What the hub says of the part from now on, also with another version and price. */
  const becomes = (next: PartMoney, number = 3, price = 123_450) => {
    terms.set(REQUEST, read(number, price));
    parts.set(REQUEST, stand(number, next));
  };
  return { ...memory, becomes, organisation: role === null ? null : NORTH };
}

const open = ({ api, organisation }: ReturnType<typeof hub>) =>
  renderScreens(api, {
    index: () => <PartsScreen {...{ api, organisation }} request={REQUEST} />,
  });

it("lets an owner of the side that pays read what the payment means, and opens the page once", async () => {
  const memory = hub("not_paid");
  memory.queue("payPart", answer(PAGE));
  await open(memory);
  expect(await says()).toHaveTextContent(/Not paid yet\. .*Mira.* only once it is paid/);
  await press(PAY);
  const question = screen.getByTestId("confirm-question");
  for (const words of [
    /Studio North.* pays €1,234\.50 .*holds the money .*7 days after its publication.*Mira/,
    /not public by the end of January 16, 2027, .*Studio North.* can take all of the money back/,
    /62 days after the payment, Whitespace gives the money back by itself/,
    /both sides can still sign terms without it/,
  ])
    expect(question).toHaveTextContent(words);
  expect(memory.requests).not.toContain(ASKED);
  await press(en["collaborations.money.goOn"]);
  await waitFor(() => expect(opened.mock.calls).toEqual([[PAGE]]));
  expect(memory.requests.filter((request) => request === ASKED)).toHaveLength(1);
  // On a phone the page stays: the hub hears of the payment a moment later.
  expect(await screen.findByText(en["collaborations.money.justPaid"])).toBeOnTheScreen();
  memory.becomes("paid");
  await press(en["money.payment.check"]);
  expect(await screen.findByText(/This part is paid.*Mira.* can begin now/)).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: PAY })).toBeNull();
});

it.each([
  ["not_begun", /cannot pay yet.*check it first/],
  ["pending", /cannot pay yet.*needs something from you/],
  ["in_review", /cannot pay yet.*nothing for you to do/],
  ["disabled", /cannot pay\. .*turned its account off/],
] as const)("leads an owner to the setup while the organisation is %s", async (state, words) => {
  const { api, queue, organisation } = hub("not_paid", { alike: 2 });
  queue("readReceiving", answer({ state, countries: [], supporters: null }));
  await renderScreens(api, {
    index: () => <PartsScreen {...{ api, organisation }} request={REQUEST} />,
    "organisation-money/[organisation]": () => <Text>the setup</Text>,
  });
  // Once, however many parts wait for a payment.
  expect(await screen.findByTestId("payer-set-up")).toHaveTextContent(words);
  await fireEvent.press(screen.getByRole("link", { name: en["collaborations.payer.open"] }));
  expect(await screen.findByText("the setup")).toBeOnTheScreen();
  expect(screen).toHavePathname(`/organisation-money/${NORTH}`);
});

it.each<[string, PartMoney, Parameters<typeof hub>[1], Receiving["state"], RegExp | null]>([
  ["an owner once it is set up", "not_paid", {}, "enabled", null],
  ["an owner once nothing is to pay", "paid", {}, "disabled", null],
  ["who delivers", "not_paid", { role: null }, "disabled", null],
  ["an admin", "not_paid", { role: "admin" }, "disabled", /sets that up, if nobody has yet/],
])("tells %s no more of the setup than is theirs", async (_, money, of, state, words) => {
  const memory = hub(money, of);
  const read = jest.spyOn(memory.api.money, "readReceiving");
  read.mockResolvedValue(answer({ state, countries: [], supporters: null }));
  await open(memory);
  await says();
  if (words === null) expect(screen.queryByTestId("payer-set-up")).toBeNull();
  else expect(screen.getByTestId("payer-set-up")).toHaveTextContent(words);
  // The hub tells the state to owners alone.
  expect(read).toHaveBeenCalledTimes(state === "enabled" ? 1 : 0);
});

it("closes the question once other terms hold, so nobody pays a price they did not read", async () => {
  const memory = hub("not_paid");
  await open(memory);
  await press(PAY);
  memory.becomes("not_paid", 4, 200_000);
  await comesBack();
  expect(screen.queryByTestId("confirm-question")).toBeNull();
  await press("Pay €2,000.00");
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(/pays €2,000\.00/);
});

it("opens no page to pay for a version that no longer holds", async () => {
  const memory = hub("not_paid");
  let arrives = (_: Awaited<ReturnType<typeof memory.api.money.payPart>>) => {};
  const page = new Promise<Parameters<typeof arrives>[0]>((resolve) => {
    arrives = resolve;
  });
  jest.spyOn(memory.api.money, "payPart").mockReturnValue(page);
  await open(memory);
  await press(PAY);
  await press(en["collaborations.money.goOn"]);
  memory.becomes("not_paid", 4, 200_000);
  await comesBack();
  await act(async () => arrives(answer(PAGE)));
  expect(await screen.findByText(en["money.error.partGone"])).toBeOnTheScreen();
  expect(opened).not.toHaveBeenCalled();
});

it("does not turn the question about paying into the one about taking the money back", async () => {
  daysBefore(0);
  const memory = hub("not_paid");
  await open(memory);
  await press(PAY);
  // Another owner paid.
  memory.becomes("paid");
  await comesBack();
  daysBefore(-1);
  await comesBack();
  expect(await screen.findByRole("button", { name: TAKE })).toBeOnTheScreen();
  expect(screen.queryByTestId("confirm-question")).toBeNull();
});

it("names the part that each button and question is about, where there are several", async () => {
  const memory = hub("not_paid", { alike: 2 });
  memory.queue("payPart", answer(PAGE));
  await open(memory);
  await press(`Part 2: ${PAY}`);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(/This part: “.?The loft\..?”/);
  await press(en["collaborations.money.goOn"]);
  expect(
    await screen.findByRole("button", { name: `Part 2: ${en["money.payment.check"]}` }),
  ).toBeOnTheScreen();
  expect(memory.requests).toContain(ASKED.replace(/0$/, "1"));
});

it.each<[string, Parameters<typeof hub>[1], RegExp]>([
  ["a removal", { removed: true }, /If it never went live, your side can take the money back now/],
  ["a deletion", { isGone: true }, /If it never went live, your side can take the money back now/],
  ["a removal", { removed: true, role: null }, /If it never went live, the side that paid can/],
])("does not say whether a part is public that %s hides", async (_, of, words) => {
  daysBefore(-1);
  await open(hub("paid", of));
  expect(await says()).toHaveTextContent(words);
  expect(screen.queryByRole("button", { name: TAKE }) !== null).toBe(of?.role !== null);
  await screen.unmount();
  daysBefore(1);
  await open(hub("paid", of));
  expect(await says()).not.toHaveTextContent(/can begin now/);
});

it.each<[string, Parameters<typeof hub>[1], number, RegExp]>([
  ["an admin", { role: "admin" }, 10, /An owner of .*Studio North.* can pay for this part now/],
  ["too early", {}, 46, /An owner of .*Studio North.* from December 2, 2026 on/],
  ["the day after the last", {}, -1, /Nobody paid for this part, and its last day is over/],
  ["a closed hub", { isOpen: false }, 10, /does not take work with a price at the moment/],
  ["who delivers", { role: null }, 10, /You need not begin before it is.*Studio North.* has paid/],
])("shows no way to pay and says why: %s", async (_, of, days, words) => {
  daysBefore(days);
  await open(hub("not_paid", of));
  expect(await says()).toHaveTextContent(words);
  expect(screen.queryByRole("button", { name: PAY })).toBeNull();
  // Nobody begins before the payment.
  expect(screen.queryByRole("link", { name: en["collaborations.parts.write"] })).toBeNull();
});

it.each([45, 0])("lets an owner pay %i days before the last day", async (days) => {
  daysBefore(days);
  await open(hub("not_paid"));
  expect(await screen.findByRole("button", { name: PAY })).toBeOnTheScreen();
});

it.each<[PaymentRefusal, PartMoney, string]>([
  ["part_paid", "paid", en["money.error.partPaid"]],
  ["part_not_found", "not_paid", en["money.error.partGone"]],
  ["part_closed", "not_paid", en["money.error.partClosed"]],
  ["parts_limit_reached", "not_paid", en["money.error.partsLimit"]],
  ["payer_not_set_up", "not_paid", en["money.error.payerNotSetUp"]],
])("says that nothing was paid, and reads the page again: %s", async (code, now, words) => {
  const memory = hub("not_paid");
  memory.queue("payPart", refused({ kind: "payment", code }));
  await open(memory);
  await press(PAY);
  memory.becomes(now);
  await press(en["collaborations.money.goOn"]);
  expect(await screen.findByText(words)).toBeOnTheScreen();
  expect(opened).not.toHaveBeenCalled();
  expect(screen.queryByText(/This part is paid/) !== null).toBe(now === "paid");
  expect(screen.queryByRole("button", { name: PAY }) !== null).toBe(now === "not_paid");
});

it("tells who delivers to begin once the part is paid", async () => {
  await open(hub("paid", { role: null }));
  expect(await says()).toHaveTextContent(/You can begin now/);
  expect(screen.getByRole("link", { name: en["collaborations.parts.write"] })).toBeOnTheScreen();
});

it.each<Role | null>(["owner", "admin", null])(
  "says to both sides that the money went back and the part is over: %s",
  async (role) => {
    const drafts = [{ ...waiting, answer: "approved", answered_at: 1_800_086_400 } as const];
    await open(hub("returned", { role, drafts }));
    expect(await says()).toHaveTextContent(/went back to .*Studio North/);
    expect(screen.queryByTestId("part-state")).toBeNull();
    for (const name of ["publish", "writeAnother"] as const)
      expect(screen.queryByRole("link", { name: en[`collaborations.parts.${name}`] })).toBeNull();
    expect(screen.getByRole("link", { name: en["collaborations.parts.read"] })).toBeOnTheScreen();
  },
);

it.each<[Role | null, RegExp]>([
  [
    "owner",
    /The bank of your side is asking .*nobody can .* publish one, and .*Mira.* need not go on/,
  ],
  [
    null,
    /The bank of the side that paid is asking .*nobody can .* publish one, and you need not go/,
  ],
])(
  "says that the bank of the payer asks for the money, and stops the part: %s",
  async (role, words) => {
    daysBefore(-1);
    await open(hub("disputed", { role }));
    expect(await says()).toHaveTextContent(words);
    expect(screen.queryByTestId("part-state")).toBeNull();
    for (const name of [PAY, TAKE]) expect(screen.queryByRole("button", { name })).toBeNull();
    expect(screen.queryByRole("link", { name: en["collaborations.parts.write"] })).toBeNull();
  },
);

it("takes an answer to a draft while the bank asks for the money, but no publication", async () => {
  const show = async (role: Role | null, draft: PartsStand["parts"][number]["drafts"][number]) => {
    const { api, organisation } = hub("disputed", { role, drafts: [draft] });
    await renderScreens(api, {
      index: () => <DraftScreen {...{ api, organisation }} request={REQUEST} draft="draft-1" />,
    });
    expect(await screen.findByText(en["collaborations.error.partDisputed"])).toBeOnTheScreen();
  };
  const button = (name: "approve" | "publish") =>
    screen.queryByRole("button", { name: en[`collaborations.draft.${name}`] });
  await show("owner", waiting);
  expect(button("approve")).toBeOnTheScreen();
  await screen.unmount();
  await show(null, approvedAt(-11));
  expect(button("publish")).toBeNull();
});

it.each<[PartMoney, string]>([
  ["not_paid", en["collaborations.error.partNotPaid"]],
  ["disputed", en["collaborations.error.partDisputed"]],
  ["returned", en["collaborations.error.partOver"]],
  ["objected", en["collaborations.error.partObjected"]],
  // Also after an objection to a draft, which then never goes live.
  ["released", en["collaborations.error.partDone"]],
])("opens no form for the draft of a part that is %s", async (money, words) => {
  const { api } = hub(money, { role: null });
  await renderScreens(api, {
    index: () => <PartDraftScreen api={api} request={REQUEST} at={0} organisation={null} />,
  });
  expect(await screen.findByText(words)).toBeOnTheScreen();
});

it.each([
  ["owner", waiting],
  [null, { ...waiting, answer: "approved", answered_at: 1_800_086_400 }],
] as const)(
  "offers no answer to a draft whose money went back, and no publication: %s",
  async (role, draft) => {
    const { api, organisation } = hub("returned", { role, drafts: [draft] });
    await renderScreens(api, {
      index: () => <DraftScreen {...{ api, organisation }} request={REQUEST} draft="draft-1" />,
    });
    expect(await screen.findByText("Half past two.")).toBeOnTheScreen();
    expect(screen.getByText(en["collaborations.error.partOver"])).toBeOnTheScreen();
    for (const name of ["approve", "askChanges", "publish"] as const)
      expect(screen.queryByRole("button", { name: en[`collaborations.draft.${name}`] })).toBeNull();
  },
);

const DAY = 86_400;
/** A time so many days before the last day of the part, or after it. */
const at = (days: number) => (LAST_DAY + days) * DAY;
const approvedAt = (days: number) =>
  ({ ...waiting, answer: "approved", answered_at: at(days) }) as const;
const changes = { ...waiting, answer: "changes", answered_at: at(1), note: "Darker." } as const;

it("lets an admin of the payer take back the money of a part that did not come, after a question", async () => {
  daysBefore(-1);
  const memory = hub("paid", { role: "admin" });
  await open(memory);
  expect(await says()).toHaveTextContent(/its last day is over.*Your side can take the money back/);
  await press(TAKE);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    /Take €1,234\.50 back to .*Studio North.*\? The part is over then, and you cannot undo that/,
  );
  const back = `POST /collaborations/requests/${REQUEST}/parts/return 3 0 for ${NORTH}`;
  expect(memory.requests).not.toContain(back);
  await press(TAKE);
  expect(await screen.findByText(/went back to .*Studio North/)).toBeOnTheScreen();
  expect(memory.requests).toContain(back);
  expect(screen.queryByRole("button", { name: TAKE })).toBeNull();
});

it("says why the hub keeps the money, and reads the page again", async () => {
  daysBefore(-1);
  const memory = hub("paid");
  memory.queue("takeBackMoney", refused({ kind: "collaboration", code: "part_open" }));
  await open(memory);
  await press(TAKE);
  await press(TAKE);
  expect(await screen.findByText(en["collaborations.error.partOpen"])).toBeOnTheScreen();
  const reads = memory.requests.filter((request) => request.includes("/parts for"));
  expect(reads).toHaveLength(2);
});

it.each<[string, Parameters<typeof hub>[1], number, boolean]>([
  ["on the last day", {}, 0, false],
  ["while a draft waits", { drafts: [waiting] }, -5, false],
  ["within three days after an approval", { drafts: [approvedAt(2)] }, -4, false],
  ["later than that", { drafts: [approvedAt(1)] }, -4, true],
  ["after changes were asked for", { drafts: [changes] }, -1, true],
  ["once the request was removed", { removed: true }, -1, true],
  [
    "once it is live",
    { drafts: [{ ...approvedAt(0), live_at: at(0) }], stage: { object_until: at(7) } },
    -5,
    false,
  ],
  ["for who delivers", { role: null }, -1, false],
])("offers the money back only where the part cannot come: %s", async (_, of, days, isOffered) => {
  daysBefore(days);
  await open(hub("paid", of));
  await says();
  expect(screen.queryByRole("button", { name: TAKE }) !== null).toBe(isOffered);
});

it("offers no draft of a paid part whose last day is over", async () => {
  daysBefore(-1);
  await open(hub("paid", { role: null }));
  expect(await says()).toHaveTextContent(/The side that paid can take the money back now/);
  expect(screen.queryByTestId("part-state")).toBeNull();
  expect(screen.queryByRole("link", { name: en["collaborations.parts.write"] })).toBeNull();
});

it("goes by the last day that the bank of the payer moved", async () => {
  daysBefore(-1);
  const stage = { last_day: LAST_DAY + 2 };
  await open(hub("paid", { stage }));
  expect(await says()).not.toHaveTextContent(/its last day is over/);
  expect(screen.queryByRole("button", { name: TAKE })).toBeNull();
  await screen.unmount();
  await open(hub("paid", { role: null, stage }));
  expect(
    await screen.findByRole("link", { name: en["collaborations.parts.write"] }),
  ).toBeOnTheScreen();
});

it.each<[Role | null, RegExp, RegExp]>([
  ["admin", /until January 20, 2027.*it goes to .*Mira/, /done, and its money goes to .*Mira/],
  [
    null,
    /7 days from the moment when everybody can read this part.*the money goes to your side/,
    /done, and its money goes to the account of your side.*says when it goes on to the bank/,
  ],
])("says where the money of a live part goes: %s", async (role, waits, gone) => {
  const drafts = [{ ...approvedAt(-4), live_at: at(-3) }];
  const stage = role === null ? {} : { object_until: at(4) };
  await open(hub("paid", { role, drafts, stage }));
  expect(await says()).toHaveTextContent(waits);
  await screen.unmount();
  // The hub forgets the draft later. The part is done all the same.
  await open(hub("released", { role }));
  expect(await says()).toHaveTextContent(gone);
  expect(screen.queryByTestId("part-state")).toBeNull();
  expect(screen.queryByRole("link", { name: en["collaborations.parts.write"] })).toBeNull();
});

it("says that the money can be the reason why an approved draft is not published", async () => {
  const { api, organisation, queue } = hub("paid", { role: null, drafts: [approvedAt(-11)] });
  queue("publishDraft", refused({ kind: "collaboration", code: "draft_not_approved" }));
  await renderScreens(api, {
    index: () => <DraftScreen {...{ api, organisation }} request={REQUEST} draft="draft-1" />,
  });
  await press(en["collaborations.draft.publish"]);
  const question = within(await screen.findByTestId("confirm"));
  await fireEvent.press(question.getByRole("button", { name: en["collaborations.draft.publish"] }));
  expect(await screen.findByText(en["collaborations.error.partMoneyAway"])).toBeOnTheScreen();
});

it.each([
  [
    null,
    true,
    null,
    /was approved\. .*It also makes the project .*Night Shift.* public for good, at once/,
  ],
  [null, true, at(3), /public for good, on January 19, 2027: everyone/],
  ["owner", true, null, /page of .*Studio North.*, exactly.* public for good, at once/],
  [null, false, null, null],
  [null, "unread", null, /could not find out whether this one does/],
] as const)(
  "says before a paid part is published that the project goes public (%s, %s, %s)",
  async (role, publicWithPart, partFrom, words) => {
    const by = role === null ? "second" : "first";
    const memory = hub("paid", { role, by, drafts: [approvedAt(-11)] });
    const project = { name: "Night Shift", publicWithPart, partFrom };
    memory.queue(
      "projects.read",
      publicWithPart === "unread" ? refused({ kind: "unreachable" }) : answer(project),
    );
    await renderScreens(memory.api, {
      index: () => (
        <DraftScreen
          {...{ api: memory.api, organisation: memory.organisation }}
          request={REQUEST}
          draft="draft-1"
        />
      ),
    });
    await press(en["collaborations.draft.publish"]);
    const question = await screen.findByTestId("confirm-question");
    const acting = role === null ? "" : `?organisation=${NORTH}`;
    expect(memory.requests).toContain(`GET /projects/${"d".repeat(32)}${acting}`);
    if (words === null) expect(question).not.toHaveTextContent(/project/);
    else expect(question).toHaveTextContent(words);
  },
);

const live = { ...approvedAt(-4), live_at: at(-3) };
/** An objection from two days before the last day of the part. */
const objection = {
  ...{ text: "The label is missing.", objected_at: at(-2) },
  ...{ answer_by: at(5), decide_by: at(60) },
};
const answered = { ...objection, statement: "It stands above the text.", stated_at: at(-1) };
const objects = () => screen.findByTestId("part-objection");

/** Opens the parts, with the form that a side writes in one step further. */
const openBoth = ({ api, organisation }: ReturnType<typeof hub>, url?: string) => {
  mockSignedIn.mockReturnValue(api);
  const screens = {
    // As in the app, a screen stays below the one it leads to.
    _layout: () => <Stack />,
    index: () => <PartsScreen {...{ api, organisation }} request={REQUEST} />,
    "request-objection/[request]": ObjectionRoute,
    "request-draft/[request]": () => (
      <DraftScreen {...{ api, organisation }} request={REQUEST} draft="draft-1" />
    ),
    "new-draft/[request]": () => (
      <PartDraftScreen {...{ api, organisation }} request={REQUEST} at={0} />
    ),
  };
  return renderScreens(api, screens, url);
};
const OBJECT = "Object to this part";
const follow = async (name: string) => fireEvent.press(await screen.findByRole("link", { name }));

const CAME_BACK = unixSecondsFromMillis(Date.UTC(2027, 2, 3, 12));
const NEW_KEY = "got a new key by email on March 3, 2027. Whitespace cannot prove that it is the";
it.each([
  ["pays", "/", { drafts: [waiting] }],
  ["approves a draft", "/request-draft/1", { drafts: [waiting] }],
  ["objects", `/request-objection/${REQUEST}?part=${KEY}`, { stage: { object_until: at(4) } }],
])("says where the payer %s that who delivers got a new key by email", async (_, url, of) => {
  const cameBackAt = { first: null, second: CAME_BACK };
  await openBoth(hub(url === "/" ? "not_paid" : "paid", { ...of, cameBackAt }), url);
  expect(await screen.findByText(new RegExp(`^[^,]*Mira[^,]* ${NEW_KEY}`))).toBeOnTheScreen();
});

it.each([
  ["writes a draft", `/new-draft/${REQUEST}`, []],
  ["publishes one", "/request-draft/1", [approvedAt(-11)]],
])(
  "names whoever signed for the payer and got a new key where the other side %s",
  async (...of) => {
    const [, url, drafts] = of;
    const cameBackAt = { first: CAME_BACK, second: null };
    await openBoth(hub("paid", { role: null, drafts, cameBackAt }), url);
    const said = new RegExp(`Mira.*@.*mira.*, who signed for .*Studio North.*, ${NEW_KEY}`);
    expect(await screen.findByText(said)).toBeOnTheScreen();
  },
);

it("lets an admin of the payer object once, after a question, to a live part that is gone", async () => {
  daysBefore(2);
  const drafts = [{ ...live, gone_at: at(-2) }];
  const memory = hub("paid", { role: "admin", drafts, stage: { object_until: at(4) } });
  await openBoth(memory);
  expect(await screen.findByTestId("part-state")).toHaveTextContent(
    /not been public since January 14, 2027/,
  );
  expect(await objects()).toHaveTextContent(/you can object until January 20, 2027/);
  await follow(OBJECT);
  await fireEvent.changeText(await screen.findByTestId("objection-text"), "The label is missing. ");
  await press(en["collaborations.objection.send"]);
  const question = screen.getByTestId("confirm-question");
  for (const words of [
    /only text .*cannot change it, add to it or take it back\. .*Mira.* reads it/,
    /Mira.* can then answer once, within 7 days/,
    /no decision 83 days after the payment, it goes back to .*Studio North/,
    /still go to court/,
  ])
    expect(question).toHaveTextContent(words);
  expect(question).not.toHaveTextContent(/draft/);
  const sent = `POST /collaborations/requests/${REQUEST}/objections ${KEY} The label is missing. for ${NORTH}`;
  expect(memory.requests).not.toContain(sent);
  await press(en["collaborations.objection.send"]);
  await waitFor(() => expect(screen.queryByTestId("objection-text")).toBeNull());
  expect(await objects()).toHaveTextContent(
    /You objected.*The label is missing\..*Mira.* can answer/,
  );
  expect(memory.requests).toContain(sent);
  expect(screen.queryByRole("link", { name: OBJECT })).toBeNull();
});

it("lets the payer object to a live part whose author deleted the account", async () => {
  daysBefore(2);
  const signed = ["verified", "gone"] as const;
  await openBoth(hub("paid", { isGone: true, signed, stage: { object_until: at(4) } }));
  expect(
    await screen.findByText(/other side” signed these terms\. .*is deleted/),
  ).toBeOnTheScreen();
  expect(await says()).toHaveTextContent(/holds the money until January 20, 2027/);
  expect(await objects()).toHaveTextContent(/you can object until January 20, 2027/);
  await follow(OBJECT);
  await fireEvent.changeText(await screen.findByTestId("objection-text"), "It is gone.");
  await press(en["collaborations.objection.send"]);
  const question = screen.getByTestId("confirm-question");
  expect(question).toHaveTextContent(/back\. Whoever decides at Whitespace reads it\./);
  expect(question).toHaveTextContent(/nobody can answer you\. After 7 days Whitespace decides/);
  await press(en["collaborations.objection.send"]);
  await waitFor(() => expect(screen.queryByTestId("objection-text")).toBeNull());
  expect(await objects()).toHaveTextContent(/It is gone\..*Whitespace holds the money and decides/);
  expect(await objects()).not.toHaveTextContent(/can answer/);
});

it("lets nobody pay for a part of somebody who is gone", async () => {
  await open(hub("not_paid", { isGone: true, signed: ["verified", "gone"] }));
  expect(await says()).toHaveTextContent(en["collaborations.money.nobodyThere"]);
  expect(screen.queryByRole("button", { name: PAY })).toBeNull();
});

it("goes on with a part after whoever signed for the payer deleted the account", async () => {
  await open(hub("paid", { role: null, signed: ["gone", "verified"] }));
  expect(await screen.findByText(/Studio North.* signed these terms/)).toBeOnTheScreen();
  expect(screen.getByRole("link", { name: en["collaborations.parts.write"] })).toBeOnTheScreen();
});

describe("once whoever signed for the reader's organisation deleted the account", () => {
  const signed = ["gone", "verified"] as const;

  it("lets the payer object, and leads to the terms to sign them again", async () => {
    daysBefore(2);
    await openBoth(hub("paid", { signed, stage: { object_until: at(4) } }));
    expect(await screen.findByText(/Until both sides sign the same terms again/)).toBeOnTheScreen();
    expect(
      screen.getByRole("link", { name: en["collaborations.parts.openTerms"] }),
    ).toBeOnTheScreen();
    await follow(OBJECT);
    expect(await screen.findByTestId("objection-text")).toBeOnTheScreen();
  });

  it("lets nobody pay on the word of the hub", async () => {
    await open(hub("not_paid", { signed }));
    expect(await screen.findByText(/Until both sides sign the same terms again/)).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: PAY })).toBeNull();
  });
});

it("still says until when to answer an objection of an organisation whose signer is gone", async () => {
  daysBefore(0);
  await open(hub("objected", { role: null, signed: ["gone", "verified"], stage: { objection } }));
  expect(await objects()).toHaveTextContent(/You can answer until/);
});

it("leads to the operator once nobody who signed is left", async () => {
  const { api, organisation } = hub("paid", { isGone: true, signed: ["gone", "gone"] });
  await renderScreens(api, {
    index: () => <PartsScreen {...{ api, organisation }} request={REQUEST} />,
    "legal-texts/[document]": () => <Text>the contact points</Text>,
  });
  expect(await screen.findByText(en["collaborations.error.signersGone"])).toBeOnTheScreen();
  await press(en["legal.contact"]);
  expect(screen).toHavePathname("/legal-texts/contact");
});

it("does not take a live part for a draft once the hub hides its drafts", async () => {
  daysBefore(2);
  const memory = hub("paid", { removed: true, stage: { object_until: at(4) } });
  await openBoth(memory, `/request-objection/${REQUEST}?part=${KEY}`);
  await fireEvent.changeText(await screen.findByTestId("objection-text"), "The label is missing.");
  await press(en["collaborations.objection.send"]);
  expect(screen.getByTestId("confirm-question")).not.toHaveTextContent(/draft/);
});

it("lets the payer object to a draft once it can ask for no more changes, and shows it on the draft", async () => {
  const memory = hub("paid", { drafts: [waiting], rounds: 0 });
  await openBoth(memory, "/request-draft/1");
  await follow(OBJECT);
  await fireEvent.changeText(await screen.findByTestId("objection-text"), "Another harbour.");
  await press(en["collaborations.objection.send"]);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    /Nobody can publish the draft any more, even if the money goes to .*Mira/,
  );
  await press(en["collaborations.objection.send"]);
  expect(await screen.findByText(/You objected to the draft on/)).toBeOnTheScreen();
  expect(screen).toHavePathname("/request-draft/1");
  expect(screen.queryByRole("button", { name: en["collaborations.draft.approve"] })).toBeNull();
});

it("lets who delivers read the objection and answer it once", async () => {
  daysBefore(1);
  const memory = hub("objected", { role: null, drafts: [live], stage: { objection } });
  await openBoth(memory);
  expect(await objects()).toHaveTextContent(
    /Studio North.* objected.*The label is missing\..*You can answer until January 21, 2027.*no decision by March 17, 2027/,
  );
  await follow(en["collaborations.objection.answer"]);
  expect(await screen.findByText("The label is missing.")).toBeOnTheScreen();
  await fireEvent.changeText(screen.getByTestId("objection-text"), "It stands above the text.");
  await press(en["collaborations.objection.sendAnswer"]);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    /to your side or back to .*Studio North.*no decision by March 17, 2027/,
  );
  await press(en["collaborations.objection.sendAnswer"]);
  await waitFor(() => expect(screen.queryByTestId("objection-text")).toBeNull());
  expect(await objects()).toHaveTextContent(/You answered.*It stands above the text\./);
  expect(memory.requests).toContain(
    `POST /collaborations/requests/${REQUEST}/objections/answer ${KEY} It stands above the text.`,
  );
  expect(screen.queryByRole("link", { name: en["collaborations.objection.answer"] })).toBeNull();
});

it("keeps what a side wrote when the answer is lost, also while it goes on writing", async () => {
  daysBefore(2);
  const memory = hub("paid", { drafts: [live], stage: { object_until: at(4) } });
  memory.queue("objectToPart", refused({ kind: "unreachable" }));
  await openBoth(memory);
  await follow(OBJECT);
  await fireEvent.changeText(await screen.findByTestId("objection-text"), "The label is missing.");
  await press(en["collaborations.objection.send"]);
  // Without a line, the page cannot read the part again either.
  memory.queue("readParts", refused({ kind: "unreachable" }));
  await press(en["collaborations.objection.send"]);
  await screen.findByTestId("change-failed");
  expect(screen.getByTestId("objection-text")).toHaveDisplayValue("The label is missing.");
  // The next letter clears the failure. The page still has no fresh answer.
  await fireEvent.changeText(screen.getByTestId("objection-text"), "The label is missing!");
  expect(screen.queryByTestId("change-failed")).toBeNull();
  expect(screen.getByTestId("objection-text")).toHaveDisplayValue("The label is missing!");
  await press(en["collaborations.objection.send"]);
  await press(en["collaborations.objection.send"]);
  await waitFor(() => expect(screen.queryByTestId("objection-text")).toBeNull());
  expect(memory.requests.filter((request) => request.includes("/objections "))).toHaveLength(2);
});

const decision = { reason: "The label is there.", decided_at: at(1) };
it.each<[string, Parameters<typeof hub>, RegExp]>([
  [
    "the money went out",
    [
      "released",
      { stage: { objection: { ...answered, decision: { ...decision, outcome: "released" } } } },
    ],
    /that the money goes to .*Mira.*The label is there\./,
  ],
  [
    "it went back",
    [
      "returned",
      {
        role: null,
        stage: { objection: { ...answered, decision: { ...decision, outcome: "returned" } } },
      },
    ],
    /that the money goes back to .*Studio North.*The label is there\./,
  ],
  [
    "nobody decided",
    ["returned", { stage: { objection: { ...answered, decide_by: null } } }],
    /went back to .*Studio North.* without a decision/,
  ],
  [
    "no answer came",
    ["objected", { stage: { objection: { ...objection, answer_by: at(-1) } } }],
    /Mira.* did not answer by/,
  ],
  [
    "the text is hidden",
    ["objected", { role: null, stage: { objection: { ...answered, text: null } } }],
    /Studio North.* objected to this part on January 14, 2027:What .*Studio North.* wrote about this part is not shown/,
  ],
])("says what became of an objection: %s", async (_, of, words) => {
  daysBefore(0);
  await openBoth(hub(...of));
  expect(await objects()).toHaveTextContent(words);
  expect(await objects()).toHaveTextContent(/still go to court/);
  expect(screen.queryByRole("link", { name: /object/i })).toBeNull();
});

it.each<[string, Parameters<typeof hub>[0], Parameters<typeof hub>[1], string | null]>([
  [
    "seven days after the publication",
    "released",
    { drafts: [live] },
    en["collaborations.objection.over"],
  ],
  ["while the hub withholds the part", "paid", { drafts: [live] }, null],
  ["while changes can be asked for", "paid", { drafts: [waiting] }, null],
  ["before there is a draft", "paid", { rounds: 0 }, null],
  ["for who delivers", "paid", { role: null, drafts: [waiting], rounds: 0 }, null],
])("offers no objection %s", async (_, money, of, words) => {
  const memory = hub(money, of);
  await openBoth(memory);
  await says();
  expect(screen.queryByTestId("part-objection")?.props["children"] ?? null).toEqual(words);
  await screen.unmount();
  await openBoth(memory, `/request-objection/${REQUEST}?part=${KEY}`);
  const refusal = of?.role === null ? "objectionGone" : "cannotObject";
  expect(await screen.findByText(en[`collaborations.error.${refusal}`])).toBeOnTheScreen();
  expect(screen.queryByTestId("objection-text")).toBeNull();
});

it("comes back from the provider to the part, and after a support to the payment", async () => {
  Object.defineProperty(globalThis, "sessionStorage", {
    configurable: true,
    value: memoryStorage(),
  });
  const memory = hub("not_paid");
  mockSignedIn.mockReturnValue(memory.api);
  memory.queue("payPart", answer(PAGE));
  await open(memory);
  await press(PAY);
  await press(en["collaborations.money.goOn"]);
  await waitFor(() => expect(opened).toHaveBeenCalled());
  await screen.unmount();
  await renderScreens(memory.api, { index: () => <FromProviderRoute /> });
  expect(await screen.findByText(en["collaborations.money.justPaid"])).toBeOnTheScreen();
  await screen.unmount();
  // The account screen leads to the support all the same, and the way back stays.
  jest.spyOn(memory.api.money, "underWay").mockReturnValue("pay-1");
  memory.queue("readReceiving", answer({ state: "not_begun" }));
  const routes = {
    index: () => <MoneySection api={memory.api} disabled={false} />,
    "from-provider/support": () => <FromProviderRoute />,
  };
  await renderScreens(memory.api, routes);
  await fireEvent.press(await screen.findByRole("link", { name: en["money.payment.title"] }));
  expect(await screen.findByTestId("payment")).toBeOnTheScreen();
  await screen.unmount();
  await renderScreens(memory.api, { index: () => <FromProviderRoute /> });
  expect(await screen.findByText(en["collaborations.money.justPaid"])).toBeOnTheScreen();
  await screen.unmount();
  await leaveFor(PAGE);
  await renderScreens(memory.api, { index: () => <FromProviderRoute /> });
  expect(await screen.findByText(en["money.payment.title"])).toBeOnTheScreen();
  Reflect.deleteProperty(globalThis, "sessionStorage");
});

it("asks the hub for the page of exactly the part that the person read", async () => {
  const sent: string[] = [];
  const replies = [{ id: "9", url: PAGE, expires_at: 1 }, { code: "cannot_receive" }];
  const client = createApiClient({
    baseUrl: "https://hub.test",
    fetch: async (url, init) => {
      const { pathname, search } = new URL(`${url}`);
      const body = init?.body instanceof Uint8Array ? new TextDecoder().decode(init.body) : "";
      sent.push(`${pathname}${search} ${body}`);
      const reply = replies.shift() ?? {};
      const isRefusal = "code" in reply;
      return new Response(JSON.stringify(isRefusal ? { ...reply, status: 409 } : reply), {
        status: isRefusal ? 409 : 200,
        headers: { "Content-Type": `application/${isRefusal ? "problem+json" : "json"}` },
      });
    },
    signer: () => "AAAA",
  });
  const money = moneyApi(client, storedPayment(undefined).of(OWN), { versionOf: () => "" });
  const part = { request: REQUEST, version: 3, index: 0 };
  expect(await money.payPart(NORTH, part)).toEqual(answer(PAGE));
  expect(sent).toEqual([`/payments/parts?organisation=${NORTH} ${JSON.stringify(part)}`]);
  // Not the words for a support that is not possible.
  expect(await money.payPart(NORTH, part)).toEqual(
    refused({ kind: "payment", code: "part_closed" }),
  );
});
