// The limits of a version of the terms, which the app checks before it sends
// one: what is taken, and the next value that is not.

import type { CollaborationTerms } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { createIntl } from "react-intl";
import { draftOf, inputOf, pricesBeyond, type TermsDraft } from "../collaborations/termsDraft";

/** Today in the terms, January 10, 2027. */
const TODAY = 20_828;
const TERMS: CollaborationTerms = {
  termsIdText: "",
  requestText: "1".repeat(32),
  number: 1,
  accounts: { first: "b".repeat(32), second: "a".repeat(32) },
  owner: "second",
  answerDays: 3,
  changeRounds: 1,
  publicDays: 30,
  sharesFigures: false,
  title: "Night Shift",
  agreed: "",
  parts: [
    { kind: "post", by: "first", lastDay: TODAY + 6, shows: "The loft at night.", price: null },
  ],
  payment: null,
  monthly: null,
};

beforeEach(() => {
  jest.spyOn(Date, "now").mockReturnValue((TODAY + 0.5) * 86_400_000);
});
afterEach(() => jest.restoreAllMocks());

/** The second side is an organisation, so it pays for what the first delivers. */
const begun = (locale: "en" | "de" = "en", terms = TERMS) =>
  draftOf(terms, "", "second", ["second"], createIntl({ locale, messages: MESSAGES[locale] }));
const with_ = (changes: Partial<TermsDraft>) => inputOf({ ...begun(), ...changes }, 2, null);
const monthly = (changes: Partial<TermsDraft>) => ({
  ...{ isMonthly: true, fee: "300", lastDays: "", lastStart: null },
  ...changes,
});
const part = (changes: object) => ({
  parts: begun().parts.map((one) => ({ ...one, ...changes })),
});
it.each<[string, Partial<TermsDraft>, Partial<TermsDraft>]>([
  ["days to answer", { answerDays: "14" }, { answerDays: "15" }],
  ["fewest days to answer", { answerDays: "3" }, { answerDays: "2" }],
  ["rounds", { changeRounds: "5" }, { changeRounds: "6" }],
  ["public days", { publicDays: "365" }, { publicDays: "366" }],
  ["whole numbers", { publicDays: "0" }, { publicDays: "1.5" }],
  ["a title", { title: "ä".repeat(60) }, { title: "ä".repeat(61) }],
  ["some title", { title: "a" }, { title: " " }],
  ["what else", { agreed: "a".repeat(2000) }, { agreed: "a".repeat(2001) }],
  ["a note", { note: "a".repeat(500) }, { note: "a".repeat(501) }],
  ["what a part shows", part({ shows: "a".repeat(500) }), part({ shows: "a".repeat(501) })],
  ["some words of a part", part({ shows: "a" }), part({ shows: "\n" })],
  ["a day", part({ lastDay: TODAY }), part({ lastDay: null })],
  ["a day to come", part({ lastDay: TODAY }), part({ lastDay: TODAY - 1 })],
  ["the least price", part({ price: "10" }), part({ price: "9.99" })],
  ["the highest price", part({ price: "2000" }), part({ price: "2000,01" })],
  ["a price that is one", part({ price: " " }), part({ price: "1.000" })],
  ["the least fee", monthly({ fee: "10" }), monthly({ fee: "9.99" })],
  ["the highest fee", monthly({ fee: "2000" }), monthly({ fee: "" })],
  ["a last month", monthly({ lastStart: TODAY }), monthly({ lastStart: TODAY - 1 })],
  ["a last month that is a day", monthly({}), monthly({ lastStart: undefined })],
  ["words of a month", monthly({}), monthly(part({ shows: "" }))],
])("holds the form to its limits: %s", (_, taken, refused_) => {
  expect(with_(taken)).not.toBeNull();
  expect(with_(refused_)).toBeNull();
});

it.each(["en", "de"] as const)(
  "keeps the prices of the terms that hold, also of a part whose day is over: %s",
  (locale) => {
    const prices = [1250, 200_000, 40_050];
    const [first] = TERMS.parts;
    if (first === undefined) throw new Error("no part");
    const payment = { payer: "second", commissionRate: 500 } as const;
    const terms = {
      ...TERMS,
      parts: prices.map((price, at) => ({ ...first, price, lastDay: TODAY - 1 + at })),
      payment,
    };
    const input = inputOf(begun(locale, terms), 2, terms);
    expect(input?.parts.map(({ price }) => price)).toEqual(prices);
    expect(input?.payer).toBe("second");
  },
);

it("writes the terms of a partnership again as they are, also after the last month began", () => {
  const terms: CollaborationTerms = {
    ...{ ...TERMS, answerDays: 0, changeRounds: 0 },
    parts: [{ kind: "post", by: "first", lastDay: 0, shows: "A walk.", price: null }],
    payment: { payer: "second", commissionRate: 500 },
    monthly: { fee: 30_050, lastStart: TODAY - 1 },
  };
  const kept = inputOf(begun("de", terms), 2, terms);
  expect(kept).toMatchObject({
    ...{ owner: "second", payer: "second", answer_days: 0, change_rounds: 0, public_days: 30 },
    monthly: { fee: 30_050, last_start: TODAY - 1 },
    parts: [{ kind: "post", by: "first", last_day: 0, shows: "A walk." }],
  });
  // Whoever replaces them with another fee hears which one goes.
  const other = inputOf({ ...begun("de", terms), fee: "10" }, 2, terms);
  expect([kept, other].map((input) => input && pricesBeyond(terms, input))).toEqual([[], [30_050]]);
});
