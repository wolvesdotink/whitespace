// A cost entry as the form builds it, the body sent, the confirmation
// question, and what the hub's answer means. The hub's rules own what an
// entry may hold: the app checks presence of the fields a person must
// fill (id, amount, month of a cost, corrects of a correction) and no
// other rule. The amount is typed as text and sent as typed, so no
// number ever holds it.

import type { components } from "@whitespace/api-client";
import {
  type ApiError,
  type ApiProblem,
  costProblemCodes,
  knownCode,
  staffProblemCodes,
} from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { type Refusal, refusalOf } from "../staff/refusal";

export type NewEntry = components["schemas"]["NewEntry"];

/** The categories the hub accepts, in the order the public read lists them. */
export const CATEGORIES = [
  "infrastructure",
  "comment_review",
  "payment_fees",
  "app_store_fees",
  "salaries",
  "other",
] as const;

export type Category = (typeof CATEGORIES)[number];

/** The currencies the hub accepts. */
export const CURRENCIES = ["EUR", "USD", "GBP", "CHF"] as const;

export type Currency = (typeof CURRENCIES)[number];

/** Whether the person enters a cost or a correction. */
export type EntryKind = "cost" | "correction";

/** What the person has typed so far. */
export interface Draft {
  readonly kind: EntryKind;
  readonly id: string;
  readonly month: string;
  readonly category: Category;
  readonly amount: string;
  readonly currency: Currency;
  readonly note: string;
  readonly corrects: string;
}

export const EMPTY_DRAFT: Draft = {
  kind: "cost",
  id: "",
  month: "",
  category: "infrastructure",
  amount: "",
  currency: "EUR",
  note: "",
  corrects: "",
};

/** A field the hub's refusal can name with its pointer. */
export type Field = "id" | "month" | "category" | "amount" | "currency" | "note" | "corrects";

/** The body for one entry from a draft. The amount is sent as typed. */
export function bodyOf(draft: Draft): NewEntry {
  if (draft.kind === "cost") {
    return {
      id: draft.id,
      month: draft.month,
      category: draft.category,
      amount: draft.amount,
      currency: draft.currency,
      ...(draft.note !== "" && { note: draft.note }),
    };
  }
  return {
    id: draft.id,
    corrects: draft.corrects,
    amount: draft.amount,
    currency: draft.currency,
    ...(draft.note !== "" && { note: draft.note }),
  };
}

type T = (id: AdminMessageId, values?: Record<string, string | number>) => string;
function categoryName(t: T, raw: string | null | undefined): string {
  const cat = CATEGORIES.find((c) => c === raw);
  return cat !== undefined ? t(`costs.cat.${cat}`) : String(raw);
}

/** What the confirmation question says: the entry in words, from the body sent. */
export function questionOf(t: T, body: NewEntry): string {
  const parts: string[] = [];
  const month = "month" in body ? body.month : undefined;
  if (month !== undefined && month !== null) {
    parts.push(
      t("costs.question_cost", {
        id: body.id,
        month,
        category: categoryName(t, body.category),
        amount: body.amount,
        currency: body.currency,
      }),
    );
  } else {
    parts.push(
      t("costs.question_correction", {
        id: body.id,
        corrects: String(("corrects" in body ? body.corrects : "") ?? ""),
        amount: body.amount,
        currency: body.currency,
      }),
    );
  }
  if (body.note != null) parts.push(t("costs.question_note", { note: body.note }));
  parts.push(t("costs.question_once"));
  return parts.join(" ");
}

/** What the hub's answer to entering costs means for the form. */
export type Sent =
  | { readonly kind: "lost" }
  | { readonly kind: "field"; readonly field: Field; readonly message: AdminMessageId }
  | { readonly kind: "conflict"; readonly message: AdminMessageId }
  | { readonly kind: "refused"; readonly refusal: Refusal };

/** The field and sentence for each pointer name the hub can send. */
const FIELDS: Record<string, { field: Field; message: AdminMessageId }> = {
  id: { field: "id", message: "costs.error.id" },
  month: { field: "month", message: "costs.error.month" },
  category: { field: "category", message: "costs.error.category" },
  amount: { field: "amount", message: "costs.error.amount" },
  currency: { field: "currency", message: "costs.error.currency" },
  note: { field: "note", message: "costs.error.note" },
  corrects: { field: "corrects", message: "costs.error.corrects" },
};

/** The field and message a pointer names, such as `/entries/0/month`. */
function fieldMessageOf(pointer: string | null): { field: Field; message: AdminMessageId } | null {
  if (pointer === null) return null;
  const match = /^\/entries\/\d+\/(\w+)$/.exec(pointer);
  if (match === null) return null;
  return FIELDS[match[1] ?? ""] ?? null;
}

/** The required fields that are empty or hold only blanks, in the form's order. */
export function missingOf(d: Draft): Field[] {
  const required: [Field, string][] = [
    ["id", d.id],
    d.kind === "cost" ? ["month", d.month] : ["corrects", d.corrects],
    ["amount", d.amount],
  ];
  return required.filter(([, value]) => value.trim() === "").map(([field]) => field);
}

export function sentOf(error: ApiError): Sent {
  if (error.kind === "network" || error.kind === "response") return { kind: "lost" };
  if (error.kind === "problem") return problemSent(error);
  return { kind: "refused", refusal: refusalOf(error) };
}

function problemSent(problem: ApiProblem): Sent {
  const cost = knownCode(problem, costProblemCodes);
  if (cost === "invalid_entry") {
    const found = fieldMessageOf(problem.read().pointer);
    if (found !== null) return { kind: "field", ...found };
    return { kind: "refused", refusal: "refusal.other" };
  }
  if (cost === "entry_conflict") {
    return { kind: "conflict", message: "costs.error.conflict" };
  }
  if (cost === "malformed") {
    return { kind: "refused", refusal: "refusal.other" };
  }
  const staff = knownCode(problem, staffProblemCodes);
  if (staff !== null) return { kind: "refused", refusal: refusalOf(problem) };
  if (problem.status >= 500) return { kind: "lost" };
  return { kind: "refused", refusal: refusalOf(problem) };
}
