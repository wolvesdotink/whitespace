// The limits of a version of the terms, which the app checks before it sends
// one: what is taken, and the next value that is not.

import type { CollaborationTerms } from "@whitespace/crypto";
import { draftOf, inputOf, type TermsDraft } from "../collaborations/termsDraft";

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
};

beforeEach(() => {
  jest.spyOn(Date, "now").mockReturnValue((TODAY + 0.5) * 86_400_000);
});
afterEach(() => jest.restoreAllMocks());

const with_ = (changes: Partial<TermsDraft>) =>
  inputOf({ ...draftOf(TERMS, "", "second"), ...changes }, 2, null);
const part = (changes: object) => ({
  parts: draftOf(TERMS, "", "second").parts.map((one) => ({ ...one, ...changes })),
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
])("holds the form to its limits: %s", (_, taken, refused_) => {
  expect(with_(taken)).not.toBeNull();
  expect(with_(refused_)).toBeNull();
});
