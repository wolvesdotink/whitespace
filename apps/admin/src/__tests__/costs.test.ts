import { ApiNetworkError, ApiProblem, ApiResponseError } from "@whitespace/api-client";
import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import openapi from "../../../../api/openapi.json";
import { bodyOf, CATEGORIES, type Draft, missingOf, questionOf, sentOf } from "../costs/entry";

function t(id: string, values?: Record<string, string | number>): string {
  let text = id;
  if (values !== undefined) {
    for (const [key, value] of Object.entries(values)) {
      text += ` ${key}=${String(value)}`;
    }
  }
  return text;
}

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

test("a cost entry body holds the amount as typed", () => {
  const body = bodyOf(COST);
  expect(body).toEqual({
    id: "2026-11-servers",
    month: "2026-11",
    category: "infrastructure",
    amount: "182.40",
    currency: "EUR",
    note: "invoice R-4711",
  });
  expect(typeof body.amount).toBe("string");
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
  expect(body).not.toHaveProperty("month");
  expect(body).not.toHaveProperty("category");
  expect(typeof body.amount).toBe("string");
});

test("a cost without a note leaves the note out", () => {
  const body = bodyOf({ ...COST, note: "" });
  expect(body).not.toHaveProperty("note");
});

test("the question names the id, month, category, amount, currency and note", () => {
  const body = bodyOf(COST);
  const text = questionOf(t, body);
  expect(text).toContain("costs.question_cost");
  expect(text).toContain("id=2026-11-servers");
  expect(text).toContain("month=2026-11");
  expect(text).toContain("category=costs.cat.infrastructure");
  expect(text).toContain("amount=182.40");
  expect(text).toContain("currency=EUR");
  expect(text).toContain("costs.question_note");
  expect(text).toContain("note=invoice R-4711");
  expect(text).toContain("costs.question_once");
});

test("the question of a correction names the id and corrected entry", () => {
  const body = bodyOf(CORRECTION);
  const text = questionOf(t, body);
  expect(text).toContain("costs.question_correction");
  expect(text).toContain("id=2026-11-servers-credit");
  expect(text).toContain("corrects=2026-11-servers");
  expect(text).toContain("amount=-20.00");
});

test("the question without a note leaves it out", () => {
  const body = bodyOf({ ...COST, note: "" });
  const text = questionOf(t, body);
  expect(text).not.toContain("costs.question_note");
});

test("missingOf returns the first empty required field", () => {
  expect(missingOf({ ...COST, id: "" })).toBe("id");
  expect(missingOf({ ...COST, month: "" })).toBe("month");
  expect(missingOf({ ...COST, amount: "" })).toBe("amount");
  expect(missingOf({ ...CORRECTION, id: "" })).toBe("id");
  expect(missingOf({ ...CORRECTION, corrects: "" })).toBe("corrects");
  expect(missingOf({ ...CORRECTION, amount: "" })).toBe("amount");
  expect(missingOf(COST)).toBeNull();
  expect(missingOf(CORRECTION)).toBeNull();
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

const refusalCases: [
  string,
  ApiProblem | ApiNetworkError | ApiResponseError,
  ReturnType<typeof sentOf>,
][] = [
  ["no answer", new ApiNetworkError(false), { kind: "lost" }],
  [
    "a response that is not a problem",
    new ApiResponseError(500, "not_a_problem", new Headers()),
    { kind: "lost" },
  ],
  ["a 5xx with no known code", problem(500, null), { kind: "lost" }],
  [
    "invalid_entry at /entries/0/month",
    problem(422, "invalid_entry", "/entries/0/month"),
    { kind: "field", field: "month", message: "costs.error.month" },
  ],
  [
    "invalid_entry at /entries/0/amount",
    problem(422, "invalid_entry", "/entries/0/amount"),
    { kind: "field", field: "amount", message: "costs.error.amount" },
  ],
  [
    "invalid_entry at /entries/0/currency",
    problem(422, "invalid_entry", "/entries/0/currency"),
    { kind: "field", field: "currency", message: "costs.error.currency" },
  ],
  [
    "invalid_entry at /entries/0/id",
    problem(422, "invalid_entry", "/entries/0/id"),
    { kind: "field", field: "id", message: "costs.error.id" },
  ],
  [
    "invalid_entry at /entries/0/note",
    problem(422, "invalid_entry", "/entries/0/note"),
    { kind: "field", field: "note", message: "costs.error.note" },
  ],
  [
    "invalid_entry at /entries/0/corrects",
    problem(422, "invalid_entry", "/entries/0/corrects"),
    { kind: "field", field: "corrects", message: "costs.error.corrects" },
  ],
  [
    "invalid_entry at /entries/0/category",
    problem(422, "invalid_entry", "/entries/0/category"),
    { kind: "field", field: "category", message: "costs.error.category" },
  ],
  [
    "entry_conflict",
    problem(409, "entry_conflict", "/entries/0"),
    { kind: "conflict", message: "costs.error.conflict" },
  ],
  ["malformed", problem(400, "malformed"), { kind: "refused", refusal: "refusal.other" }],
  ["not_staff", problem(401, "not_staff"), { kind: "refused", refusal: "refusal.not_staff" }],
  [
    "missing_permission",
    problem(403, "missing_permission"),
    { kind: "refused", refusal: "refusal.missing_permission" },
  ],
  [
    "rate_limited",
    problem(429, "rate_limited"),
    { kind: "refused", refusal: "refusal.rate_limited" },
  ],
  [
    "invalid_entry with unknown pointer",
    problem(422, "invalid_entry", "/entries/0/unknown_field"),
    { kind: "refused", refusal: "refusal.other" },
  ],
  [
    "invalid_entry with no pointer",
    problem(422, "invalid_entry"),
    { kind: "refused", refusal: "refusal.other" },
  ],
];

test.each(refusalCases)("the hub's %s", (_, error, expected) => {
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
