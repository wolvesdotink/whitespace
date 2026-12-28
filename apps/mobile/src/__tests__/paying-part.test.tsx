// The money of a part with a price: who can pay for it and when, what they
// read before, and what each side reads when it is paid or came back.

import { createApiClient } from "@whitespace/api-client";
import type { CollaborationTerms, TermsRead } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { AppState, Linking } from "react-native";
import FromProviderRoute from "../app/from-provider/support";
import type { DraftRead, PartMoney, PartsStand } from "../collaborations/api";
import { DraftScreen } from "../collaborations/DraftScreen";
import { PartDraftScreen } from "../collaborations/PartDraftScreen";
import { PartsScreen } from "../collaborations/PartsScreen";
import { moneyApi, storedPayment } from "../money/api";
import { leaveFor } from "../money/leaveFor";
import { MoneyPanel } from "../money/ReceiveScreen";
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
const NOTICE = { entity: "Mira North", address: "1 Quay Street", contact: "+49 421 555" };
const PAGE = "https://provider.example/pay/1";
const PAY = "Pay €1,234.50";
const TAKE = en["collaborations.money.takeBack"];
const ASKED = `POST /payments/parts?organisation=${NORTH} ${REQUEST} 3 0`;
/** 16 January 2027. */
const LAST_DAY = 20_834;
const waiting = { id: "draft-1", submitted_at: 1_800_000_000, answer_by: 4_000_000_000 };

const shows: DraftRead = {
  ...{ id: "draft-1", kind: "text", author: MIRA, language: null, paidPartnership: true },
  ...{ publishedAt: 1_800_000_000, envelope: "signed" },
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
    isOpen = true,
    drafts = [],
    removed = false,
    isGone = false,
    alike = 1,
  }: {
    /** The role of the reader in the organisation that pays, or `null` for who delivers. */
    role?: Role | null;
    isOpen?: boolean;
    drafts?: PartsStand["parts"][number]["drafts"];
    removed?: boolean;
    /** Whether the account of who delivers is deleted. */
    isGone?: boolean;
    /** How many such parts the terms have. */
    alike?: number;
  } = {},
) {
  const second = role === null ? OWN : MIRA;
  const termsOf = (number: number, price: number): CollaborationTerms => ({
    ...{ termsIdText: "", requestText: REQUEST, number, title: "Night Shift", agreed: "" },
    ...{ owner: "first", answerDays: 3, changeRounds: 2, publicDays: 30, sharesFigures: true },
    accounts: { first: NORTH, second },
    parts: Array.from({ length: alike }, () => {
      return { kind: "post", by: "second", lastDay: LAST_DAY, shows: "The loft.", price };
    }),
    payment: { payer: "first", commissionRate: 1000 },
  });
  const read = (number: number, price: number): TermsRead => ({
    side: role === null ? "second" : "first",
    versions: [
      {
        ...{ number, writtenBy: "first", writtenAt: 1_800_000_000, note: "" },
        terms: termsOf(number, price),
        bytes: new Uint8Array(),
        signatures: { first: "verified", second: "verified" },
        signers: { first: OWN, second },
      },
    ],
    ...{ holds: number, project: "d".repeat(32), removed },
    organisations: { first: true, second: false },
  });
  const stand = (holds: number, money: PartMoney): PartsStand => {
    const parts = Array.from({ length: alike }, () => ({ drafts, money }));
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
  ["once it is live", { drafts: [{ ...approvedAt(0), live_at: at(0) }] }, -5, false],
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

it.each<[Role | null, RegExp, RegExp]>([
  ["admin", /until January 20, 2027.*it goes to .*Mira/, /done, and its money goes to .*Mira/],
  [null, /until January 20, 2027.*it goes to your side/, /done, and its money goes to your side/],
])("says where the money of a live part goes, and when: %s", async (role, waits, gone) => {
  const drafts = [{ ...approvedAt(-4), live_at: at(-3) }];
  await open(hub("paid", { role, drafts }));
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
    index: () => <MoneyPanel api={memory.api} disabled={false} />,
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
