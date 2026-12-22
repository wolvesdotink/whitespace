// A cost entry as the form builds it, the body sent, the confirmation
// question, and what the hub's answer means. The hub's rules own what an
// entry may hold: the app checks nothing beyond what a form field's type
// gives for free (a required field, the category as a choice). The amount
// is typed as text and sent as typed, so no number ever holds it.

import {
  type ApiError,
  type ApiProblem,
  knownCode,
  costProblemCodes,
  staffProblemCodes,
} from "@whitespace/api-client";
import type { components } from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { type Refusal, refusalOf } from "../staff/refusal";

type NewEntry = components["schemas"]["NewEntry"];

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
export type Field =
  | "id"
  | "month"
  | "category"
  | "amount"
  | "currency"
  | "note"
  | "corrects";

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

/** What the confirmation question says: the entry in words. */
export function questionOf(
  t: (id: AdminMessageId, values?: Record<string, string | number>) => string,
  draft: Draft,
): string {
  const parts: string[] = [];
  if (draft.kind === "cost") {
    parts.push(
      t("costs.question_cost", {
        month: draft.month,
        category: t(`costs.cat.${draft.category}`),
        amount: draft.amount,
        currency: draft.currency,
      }),
    );
  } else {
    parts.push(
      t("costs.question_correction", {
        corrects: draft.corrects,
        amount: draft.amount,
        currency: draft.currency,
      }),
    );
  }
  if (draft.note !== "") parts.push(t("costs.question_note", { note: draft.note }));
  parts.push(t("costs.question_once"));
  return parts.join(" ");
}

/** What the hub's answer to entering costs means for the form. */
export type Sent =
  | { readonly kind: "added" }
  | { readonly kind: "already" }
  | { readonly kind: "lost" }
  | { readonly kind: "field"; readonly field: Field; readonly message: AdminMessageId }
  | { readonly kind: "conflict"; readonly message: AdminMessageId }
  | { readonly kind: "refused"; readonly refusal: Refusal };

/** The field a pointer names, such as `/entries/0/month`. */
function fieldOf(pointer: string | null): Field | null {
  if (pointer === null) return null;
  const match = /^\/entries\/\d+\/(\w+)$/.exec(pointer);
  if (match === null) return null;
  const name = match[1];
  if (
    name === "id" ||
    name === "month" ||
    name === "category" ||
    name === "amount" ||
    name === "currency" ||
    name === "note" ||
    name === "corrects"
  ) {
    return name;
  }
  return null;
}

/** The sentence for each field a pointer can name. */
const FIELD_MESSAGES: Record<Field, AdminMessageId> = {
  id: "costs.error.id",
  month: "costs.error.month",
  category: "costs.error.category",
  amount: "costs.error.amount",
  currency: "costs.error.currency",
  note: "costs.error.note",
  corrects: "costs.error.corrects",
};

export function sentOf(error: ApiError): Sent {
  if (error.kind === "network" || error.kind === "response") return { kind: "lost" };
  if (error.kind === "problem") return problemSent(error);
  return { kind: "refused", refusal: refusalOf(error) };
}

function problemSent(problem: ApiProblem): Sent {
  const cost = knownCode(problem, costProblemCodes);
  if (cost === "invalid_entry") {
    const field = fieldOf(problem.read().pointer);
    if (field !== null) {
      return { kind: "field", field, message: FIELD_MESSAGES[field] };
    }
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
