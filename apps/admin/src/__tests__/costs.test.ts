import { ApiNetworkError, ApiProblem, ApiResponseError } from "@whitespace/api-client";
import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import { createIntl } from "react-intl";
import openapi from "../../../../api/openapi.json";
import { bodyOf, CATEGORIES, type Draft, errorsOf, questionOf, sentOf } from "../costs/entry";
import type { Format } from "../moderation/decision";

const intl = createIntl({ locale: "en", messages: ADMIN_MESSAGES.en });
const t: Format = (id, values) => intl.formatMessage({ id }, values);

const COST: Draft = {
  kind: "cost",
  id: "2026-11-servers",
  month: "2026-11",
  category: "infrastructure",
  amount: "182.40",
  currency: "EUR",
  note: "invoice R-4711",
  corrects: "",
};

const CORRECTION: Draft = {
  kind: "correction",
  id: "2026-11-servers-credit",
  month: "",
  category: "infrastructure",
  amount: "-20.00",
  currency: "EUR",
  note: "credit note G-12",
  corrects: "2026-11-servers",
};

test("a cost entry body holds the amount with the hub's point, typed with either", () => {
  const body = bodyOf(COST);
  expect(bodyOf({ ...COST, amount: " 182,40 " })).toEqual(body);
  expect(body).toEqual({
    id: "2026-11-servers",
    month: "2026-11",
    category: "infrastructure",
    amount: "182.40",
    currency: "EUR",
    note: "invoice R-4711",
  });
});

test("a correction body holds the corrects field and the amount as typed", () => {
  const body = bodyOf(CORRECTION);
  expect(body).toEqual({
    id: "2026-11-servers-credit",
    corrects: "2026-11-servers",
    amount: "-20.00",
    currency: "EUR",
    note: "credit note G-12",
  });
});

const ONCE =
  "A cost entry cannot be changed or deleted. To correct a mistake, enter a second entry.";

test("the question names the id, month, category, amount, currency and note", () => {
  const question = `Enter 2026-11-servers: a cost of 182.40 EUR for 2026-11, category Infrastructure? Note: invoice R-4711. ${ONCE}`;
  expect(questionOf(t, bodyOf(COST))).toBe(question);
  // A note's own full stop ends the sentence.
  expect(questionOf(t, bodyOf({ ...COST, note: "invoice R-4711." }))).toBe(question);
});

test("the question of a correction names the id and corrected entry", () => {
  expect(questionOf(t, bodyOf(CORRECTION))).toBe(
    `Enter 2026-11-servers-credit: a correction of -20.00 EUR for the entry 2026-11-servers? Note: credit note G-12. ${ONCE}`,
  );
});

test("the question without a note leaves it out", () => {
  expect(questionOf(t, bodyOf({ ...COST, note: "" }))).toBe(
    `Enter 2026-11-servers: a cost of 182.40 EUR for 2026-11, category Infrastructure? ${ONCE}`,
  );
});

test("every required field that is empty or blank is asked for, in the form's order", () => {
  const missingOf = (draft: Draft) =>
    errorsOf(draft).map(([field, error]) => (error === "costs.required" ? field : error));
  expect(missingOf({ ...COST, id: "", month: " ", amount: "\t" })).toEqual([
    "id",
    "month",
    "amount",
  ]);
  expect(missingOf({ ...CORRECTION, corrects: "", amount: "" })).toEqual(["corrects", "amount"]);
  // A cost needs no corrected entry and a correction no month; a note is never required.
  expect(missingOf({ ...COST, note: "" })).toEqual([]);
  expect(missingOf(CORRECTION)).toEqual([]);
});

test.each([
  ["182.40", true],
  ["182,40", true],
  ["-20,00", true],
  ["182", false],
  ["182.4", false],
  ["1.234", false],
  ["1.234,56", false],
  ["1,234.56", false],
  ["182,40 EUR", false],
])("an amount written %s is taken before the question: %s", (amount, taken) => {
  expect(errorsOf({ ...COST, amount })).toEqual(taken ? [] : [["amount", "costs.error.amount"]]);
});

function problem(status: number, code: string | null, pointer: string | null = null): ApiProblem {
  return new ApiProblem(
    status,
    {
      type: "about:blank",
      title: null,
      detail: null,
      instance: null,
      pointer,
      block: null,
      objects: null,
      code,
    },
    {},
    new Headers(),
  );
}

test.each<[string, ApiProblem | ApiNetworkError | ApiResponseError, ReturnType<typeof sentOf>]>([
  ["no answer", new ApiNetworkError(false), { kind: "lost" }],
  [
    "a response that is not a problem",
    new ApiResponseError(500, "not_a_problem", new Headers()),
    { kind: "lost" },
  ],
  ["a 5xx with no known code", problem(500, null), { kind: "lost" }],
  ...(["id", "month", "category", "amount", "currency", "note", "corrects"] as const).map(
    (field): [string, ApiProblem, ReturnType<typeof sentOf>] => [
      `invalid_entry at ${field}`,
      problem(422, "invalid_entry", `/entries/0/${field}`),
      { kind: "field", field },
    ],
  ),
  [
    "invalid_entry with unknown pointer",
    problem(422, "invalid_entry", "/entries/0/unknown_field"),
    { kind: "refused", refusal: "refusal.other" },
  ],
  ["entry_conflict", problem(409, "entry_conflict", "/entries/0/id"), { kind: "first" }],
  ["malformed", problem(400, "malformed"), { kind: "refused", refusal: "refusal.other" }],
  [
    "missing_permission",
    problem(403, "missing_permission"),
    { kind: "refused", refusal: "refusal.missing_permission" },
  ],
])("the hub's %s", (_, error, expected) => {
  expect(sentOf(error)).toEqual(expected);
});

test("every category from the hub is in the form, each with its message in both languages", () => {
  expect([...CATEGORIES]).toEqual(openapi.components.schemas.Category.enum);
  const missing = (["en", "de"] as const).flatMap((locale) => {
    const messages: Record<string, string | undefined> = ADMIN_MESSAGES[locale];
    return CATEGORIES.filter((cat) => (messages[`costs.cat.${cat}`] ?? "") === "").map(
      (cat) => `${locale}: costs.cat.${cat}`,
    );
  });
  expect(missing).toEqual([]);
});
