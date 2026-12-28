// What staff read before they decide about the money of a part, and what they send.

import { ApiProblem } from "@whitespace/api-client";
import type { CollaborationTerms, StaffClient, WhitespaceCrypto } from "@whitespace/crypto";
import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import { ThemeProvider } from "@whitespace/ui";
import type { ReactNode } from "react";
import { IntlProvider } from "react-intl";
import PaymentCases from "../app/payments/index";
import { ObjectionContent } from "../objections/content";
import { DecideForm } from "../objections/DecideForm";
import { agreedIn, livePostOf, type ObjectionCase, reasonFits, sentOf } from "../objections/words";

// The package has no @types/react-dom, so this names the one call it uses.
const { renderToStaticMarkup } = jest.requireActual("react-dom/server") as {
  renderToStaticMarkup: (node: ReactNode) => string;
};

// Jest has no asset registry for the typeface and the drawings, which say nothing here.
jest.mock("react-native-svg", () => ({}));
jest.mock("expo-font", () => ({ useFonts: () => [true], isLoaded: () => true }));
jest.mock("expo-router", () => ({ router: {}, usePathname: () => "/payments" }));
jest.mock("../device/DeviceProvider", () => ({
  useDevice: () => ({ announce: () => {}, step: { kind: "loading" } }),
}));
const mockLists = jest.fn();
jest.mock("../payments/cases", () => ({ useCases: () => mockLists() }));

const REQUEST = "07".repeat(16);
const PAYER = "0b".repeat(16);
const MAKER = "0c".repeat(16);
/** 27 January 2027, 08:00 UTC. */
const START = 1_801_036_800;
const DAY = 86_400;

const TERMS = {
  ...{ requestText: REQUEST, number: 2, title: "A walk", agreed: "No drone." },
  ...{ answerDays: 7, changeRounds: 2, publicDays: 90 },
  parts: [
    { kind: "story", by: "first", lastDay: 20_900, shows: "The boat", price: null },
    { kind: "post", by: "first", lastDay: 20_853, shows: "The harbour at dawn", price: 10_000 },
  ],
  monthly: null,
} as unknown as CollaborationTerms;
const crypto = { readTerms: () => TERMS } as unknown as WhitespaceCrypto;

type Draft = ObjectionCase["drafts"][number];
const draft = (id: string, given: Partial<Draft>, of: Partial<Draft["draft"]> = {}): Draft => ({
  draft: { id, submitted_at: START, answer_by: START + DAY, ...of },
  ...given,
});
const waiting = draft(
  "d2",
  { post: "cG9zdA", words: "Fog over the pier." },
  { answer: "objected" },
);
const earlier = draft("d1", {}, { answer: "changes", note: "Less fog." });

const VIEW: ObjectionCase = {
  ...{ request: REQUEST, part: "0d".repeat(32), first: MAKER, second: PAYER, payer: "second" },
  terms: {
    ...{ number: 2, written_by: "first", written_at: START, note: "As we said." },
    ...{ terms: "dGVybXM", signatures: [] },
  },
  index: 1,
  drafts: [waiting, earlier],
  objection: {
    ...{ text: "No harbour in it.", objected_at: START, answer_by: START + 7 * DAY },
    ...{ statement: "The fog hides it.", stated_at: START + DAY, decide_by: START + 30 * DAY },
  },
  can_decide: true,
};

const markup = (node: ReactNode) =>
  renderToStaticMarkup(
    <IntlProvider locale="en" timeZone="UTC" messages={ADMIN_MESSAGES.en}>
      <ThemeProvider>{node}</ThemeProvider>
    </IntlProvider>,
  );
const said = (view: ObjectionCase, core = crypto) => {
  const agreed = agreedIn(core, view);
  const livePost = livePostOf(view, agreed);
  return markup(<ObjectionContent id="0e" {...{ view, agreed, livePost }} />);
};

it("shows both texts, the agreed part, the words of its draft and what the hub cannot show", () => {
  const page = said(VIEW);
  for (const words of [
    `Paid, and objects: ${PAYER}`,
    `Delivers: ${MAKER}`,
    "No harbour in it.",
    "The fog hides it.",
    "The harbour at dawn",
    "A post for €100.00, to go live by the end of Feb 4, 2027 (UTC). A draft sent in time can go live later.",
    "No drone.",
    "Fog over the pier.",
    "the hub cannot show them to you",
    "Less fog.",
    "It keeps only the newest one",
  ])
    expect(page).toContain(words);
  expect(page).not.toContain("The boat");
});

const { objection } = VIEW;
it.each([
  ["somebody can decide", {}, "You can decide until Feb 26, 2027, 8:00 AM. If nobody has decided"],
  [
    "the other side can still answer",
    { can_decide: false, objection: { ...objection, statement: null, stated_at: null } },
    "Nobody can decide yet: the other side can answer until Feb 3, 2027, 8:00 AM.",
  ],
  [
    "nobody decided in time",
    { can_decide: false, objection: { ...objection, decide_by: null } },
    "The money went back to the side that paid without a decision.",
  ],
  [
    "somebody decided",
    {
      can_decide: false,
      objection: {
        ...{ ...objection, decide_by: null },
        decision: { outcome: "released", reason: "Fog was agreed.", decided_at: START },
      },
    },
    "decided on Jan 27, 2027, 8:00 AM that the money goes to the side that delivered.",
  ],
] as [string, Partial<ObjectionCase>, string][])(
  "says where the money stands when %s",
  (_, change, says) => {
    expect(said({ ...VIEW, ...change })).toContain(says);
  },
);

it("points to the public post of a live part, and gives a story by its words alone", () => {
  const gone = { answer: "approved", live_at: START, gone_at: START + DAY } as const;
  const post = { ...VIEW, drafts: [draft("d3", {}, gone)] };
  expect(livePostOf(post, agreedIn(crypto, post))).toBe("d3");
  expect(said(post)).toContain("This draft became the post of this part.");
  expect(said(post)).toContain("It has not been public since Jan 28, 2027, 8:00 AM.");
  const ran = draft("d4", { story: "c3Rvcnk", words: "The boat leaves." }, { live_at: START });
  const story = { ...VIEW, index: 0, drafts: [ran] };
  expect(livePostOf(story, agreedIn(crypto, story))).toBeNull();
  expect(said(story)).toContain("This draft ran as a story.");
  const deleted = { ...story, drafts: [draft("d4", {}, { live_at: START })] };
  expect(livePostOf(deleted, agreedIn(crypto, deleted))).toBeNull();
});

it("names a last day that the bank of the side that paid moved, beside the one in the terms", () => {
  const page = said({ ...VIEW, last_day: 20_860 });
  expect(page).toContain("to go live by the end of Feb 4, 2027 (UTC).");
  expect(page).toContain("the last day of this part, which by now is Feb 11, 2027 (UTC).");
  expect(said(VIEW)).not.toContain("asked for the money back");
});

it("says of a draft that the hub withheld from the start that nobody could read it", () => {
  const live = (gone_at: number | null) =>
    said({ ...VIEW, drafts: [draft("d3", {}, { live_at: START, gone_at })] });
  expect(live(START)).toContain("the hub withheld it from the start.");
  for (const words of ["It went live on", "not been public since"])
    expect(live(START)).not.toContain(words);
  for (const page of [live(null), live(START + DAY)]) {
    expect(page).toContain("It went live on Jan 27, 2027, 8:00 AM.");
    expect(page).not.toContain("withheld");
  }
});

it("shows of a month when it was and what was published for it, in place of a part and its drafts", () => {
  const posts = [
    { post_id: null, story_id: "5b".repeat(33), published_at: START + 2 * DAY },
    { post_id: "4a".repeat(33), story_id: null, published_at: START + DAY },
  ];
  const month = { begins_at: START, ends_at: START + 31 * DAY, posts };
  const view = { ...VIEW, index: null, drafts: [], month };
  const terms = { ...TERMS, monthly: { fee: 30_000, lastStart: null } };
  const core = { readTerms: () => terms } as unknown as WhitespaceCrypto;
  const page = said(view, core);
  for (const words of [
    "a month of a partnership, from Jan 27, 2027, 8:00 AM to Feb 27, 2027, 8:00 AM.",
    `Story of Jan 29, 2027, 8:00 AM, ${"5b".repeat(33)}`,
    `Post of Jan 28, 2027, 8:00 AM, ${"4a".repeat(33)}`,
    "By these terms each month costs €300.00, paid in advance.",
    "What each month owes: a story",
    "The boat",
    "What each month owes: a post",
    "The harbour at dawn",
  ])
    expect(page).toContain(words);
  // What the terms of a partnership leave at zero or do not have.
  for (const words of [
    "Drafts of the part",
    "to go live by",
    "answers a draft",
    "no longer stands",
  ])
    expect(page).not.toContain(words);
  const none = said({ ...view, month: { ...month, posts: [] } });
  expect(none).toContain("Nothing was published for this month.");
  const unread = markup(<ObjectionContent id="0e" {...{ view, agreed: null, livePost: null }} />);
  expect(unread).toContain("This page cannot show the terms of this partnership");
});

it("shows no terms of another request and no part that the terms no longer have", () => {
  expect(said({ ...VIEW, request: "08".repeat(16) })).toContain("This page cannot show the terms");
  const without = said({ ...VIEW, index: null });
  expect(without).toContain("The part no longer stands in the terms");
  expect(without).not.toContain("The harbour at dawn");
});

it("asks about a month without a word about drafts, which a month does not have", () => {
  const client = {} as unknown as StaffClient;
  const form = (of: "month" | "part") =>
    markup(<DecideForm {...{ client, id: "0e", of, onDone: () => {}, onFirst: () => {} }} />);
  expect(form("part")).toContain("The part is what both agreed. That also counts for a draft");
  const month = form("month");
  for (const words of ["The month is what both agreed.", "The month is not what both agreed."])
    expect(month).toContain(words);
  for (const words of ["The part", "a draft"]) expect(month).not.toContain(words);
});

it("tells a decision that came too late or too early from one that can be sent again", () => {
  const meant = (code: string, status = 409) => {
    const body = { type: "about:blank", title: null, detail: null, instance: null, pointer: null };
    const rest = { block: null, objects: null, until: null, code };
    return sentOf(new ApiProblem(status, { ...body, ...rest }, {}, new Headers()));
  };
  expect(meant("objection_closed")).toEqual({ kind: "first" });
  expect(meant("objection_waits")).toMatchObject({ refusal: "objections.waits", certain: true });
  expect(meant("invalid_note", 400)).toEqual({ kind: "field", field: "reason" });
  expect(meant("busy", 503)).toEqual({ kind: "lost" });
});

it("takes a reason as long as the hub does", () => {
  expect(["", " \n", "x".repeat(2001), `${"x\n".repeat(61)}x`].filter(reasonFits)).toEqual([]);
  expect(["x", "x".repeat(2000), `${"x\n".repeat(60)}x`].filter(reasonFits)).toHaveLength(3);
});

it("lists the objections before the payments, each with the day its case closes by itself", () => {
  const row = {
    ...{ id: "0e".repeat(16), objected_at: START, answer_by: START + 7 * DAY, answered: false },
    decide_by: START + 30 * DAY,
  };
  mockLists.mockReturnValue({
    left: { current: null },
    objections: { kind: "ready", full: false, rows: [row] },
    cases: { kind: "ready", full: false, rows: [] },
  });
  const page = markup(<PaymentCases />);
  expect(page).toContain("Without a decision by Feb 26, 2027, 8:00 AM, the money goes back");
  expect(page.indexOf('data-testid="objections"')).toBeGreaterThan(0);
  expect(page.indexOf('data-testid="objections"')).toBeLessThan(
    page.indexOf('data-testid="payments-empty"'),
  );
});
