import { ApiNetworkError, ApiProblem, ApiResponseError } from "@whitespace/api-client";
import {
  bodyOf,
  CATEGORIES,
  CURRENCIES,
  type Draft,
  questionOf,
  sentOf,
} from "../costs/entry";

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

test("the question names the month, category, amount, currency and note", () => {
  const text = questionOf(t, COST);
  expect(text).toContain("costs.question_cost");
  expect(text).toContain("month=2026-11");
  expect(text).toContain("amount=182.40");
  expect(text).toContain("currency=EUR");
  expect(text).toContain("costs.question_note");
  expect(text).toContain("note=invoice R-4711");
  expect(text).toContain("costs.question_once");
});

test("the question of a correction names the corrected entry", () => {
  const text = questionOf(t, CORRECTION);
  expect(text).toContain("costs.question_correction");
  expect(text).toContain("corrects=2026-11-servers");
  expect(text).toContain("amount=-20.00");
});

test("the question without a note leaves it out", () => {
  const text = questionOf(t, { ...COST, note: "" });
  expect(text).not.toContain("costs.question_note");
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
  string,
  string | null,
][] = [
  ["no answer", new ApiNetworkError(false), "lost", null],
  [
    "a response that is not a problem",
    new ApiResponseError(500, "not_a_problem", new Headers()),
    "lost",
    null,
  ],
  ["a 5xx with no known code", problem(500, null), "lost", null],
  [
    "invalid_entry at /entries/0/month",
    problem(422, "invalid_entry", "/entries/0/month"),
    "field",
    "month",
  ],
  [
    "invalid_entry at /entries/0/amount",
    problem(422, "invalid_entry", "/entries/0/amount"),
    "field",
    "amount",
  ],
  [
    "invalid_entry at /entries/0/currency",
    problem(422, "invalid_entry", "/entries/0/currency"),
    "field",
    "currency",
  ],
  ["invalid_entry at /entries/0/id", problem(422, "invalid_entry", "/entries/0/id"), "field", "id"],
  [
    "invalid_entry at /entries/0/note",
    problem(422, "invalid_entry", "/entries/0/note"),
    "field",
    "note",
  ],
  [
    "invalid_entry at /entries/0/corrects",
    problem(422, "invalid_entry", "/entries/0/corrects"),
    "field",
    "corrects",
  ],
  [
    "invalid_entry at /entries/0/category",
    problem(422, "invalid_entry", "/entries/0/category"),
    "field",
    "category",
  ],
  ["entry_conflict", problem(409, "entry_conflict", "/entries/0"), "conflict", null],
  ["malformed", problem(400, "malformed"), "refused", null],
  ["not_staff", problem(401, "not_staff"), "refused", null],
  ["missing_permission", problem(403, "missing_permission"), "refused", null],
];

test.each(refusalCases)("the hub's %s is a %s", (_, error, kind, field) => {
  const sent = sentOf(error);
  expect(sent.kind).toBe(kind);
  if (kind === "field" && "field" in sent) {
    expect(sent.field).toBe(field);
  }
});

test("every category from the costs module is in the form", () => {
  const expected = [
    "infrastructure",
    "comment_review",
    "payment_fees",
    "app_store_fees",
    "salaries",
    "other",
  ];
  expect([...CATEGORIES]).toEqual(expected);
});

test("the form offers the four currencies", () => {
  expect([...CURRENCIES]).toEqual(["EUR", "USD", "GBP", "CHF"]);
});
