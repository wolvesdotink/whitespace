// A cost entry as the form builds it, the body sent, the confirmation
// question, and what the hub's answer means. The hub's rules own what an
// entry may hold: the app checks presence of the fields a person must
// fill (id, amount, month of a cost, corrects of a correction) and how the
// amount is written, and no other rule. The amount stays text, so no
// number ever holds it.

import type { ApiError, components } from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { type Format, type Sent, sentWith } from "../moderation/decision";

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

const FIELDS = ["id", "month", "category", "amount", "currency", "note", "corrects"] as const;

/** A field the hub's refusal can name with its pointer. */
export type Field = (typeof FIELDS)[number];

/** The body for one entry from a draft without `errorsOf`. A comma in the amount becomes the hub's point. */
export function bodyOf(draft: Draft): NewEntry {
  const amount = draft.amount.trim().replace(",", ".");
  if (draft.kind === "cost") {
    return {
      id: draft.id,
      month: draft.month,
      category: draft.category,
      amount,
      currency: draft.currency,
      ...(draft.note !== "" && { note: draft.note }),
    };
  }
  return {
    id: draft.id,
    corrects: draft.corrects,
    amount,
    currency: draft.currency,
    ...(draft.note !== "" && { note: draft.note }),
  };
}

/** What the confirmation question says: the entry in words, from the body sent. */
export function questionOf(t: Format, body: NewEntry): string {
  const { id, month, corrects, amount, currency, note } = body;
  const category = CATEGORIES.find((known) => known === body.category);
  const entry =
    month != null && category !== undefined
      ? t("costs.question_cost", {
          id,
          month,
          category: t(`costs.cat.${category}`),
          amount,
          currency,
        })
      : t("costs.question_correction", { id, corrects: corrects ?? "", amount, currency });
  const noted = note == null ? [] : [noteLine(t, note)];
  return [entry, ...noted, t("costs.question_once")].join(" ");
}

/** The sentence that shows a note. It ends in one full stop, whether or not the note has its own. */
export function noteLine(t: Format, note: string): string {
  return t("costs.question_note", { note: note.replace(/\.$/, "") });
}

type Required = "id" | "month" | "corrects" | "amount";

/** An amount as people write it: two digits, as every currency here has, after its one point or comma, so neither can group thousands. */
const AMOUNT = /^-?\d+[.,]\d{2}$/;

/** The sentence at each field that stops the question, in the form's order: a required one left blank, and an amount the hub cannot read. */
export function errorsOf(d: Draft): [Required, AdminMessageId][] {
  const required: [Required, string][] = [
    ["id", d.id],
    d.kind === "cost" ? ["month", d.month] : ["corrects", d.corrects],
    ["amount", d.amount],
  ];
  return required.flatMap(([field, value]): [Required, AdminMessageId][] => {
    if (value.trim() === "") return [[field, "costs.required"]];
    const unread = field === "amount" && !AMOUNT.test(value.trim());
    return unread ? [[field, "costs.error.amount"]] : [];
  });
}

/**
 * What the hub's answer to one entry means: `first` is an entry the ledger
 * holds under this id with other values.
 */
export function sentOf(error: ApiError): Sent<Field> {
  return sentWith(error, (problem) => {
    if (problem.is("entry_conflict")) return { kind: "first" };
    if (!problem.is("invalid_entry")) return null;
    const { pointer } = problem.read();
    const field = FIELDS.find((name) => pointer === `/entries/0/${name}`);
    return field === undefined ? null : { kind: "field", field };
  });
}
