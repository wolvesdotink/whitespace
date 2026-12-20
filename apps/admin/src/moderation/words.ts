// What the moderation screens say about a case, as pure functions of the
// hub's answers, so the logic has cases of its own without a browser.

import type { components } from "@whitespace/api-client";
import type { PostRead } from "@whitespace/crypto";
import { ADMIN_MESSAGES, type AdminMessageId } from "@whitespace/i18n/admin";
import type { IntlShape } from "react-intl";
import { type Refusal, refusalOf } from "../staff/refusal";

export type CaseSummary = components["schemas"]["CaseSummary"];
export type CaseView = components["schemas"]["CaseView"];
export type Decision = components["schemas"]["DecisionView"];

/** A time of the hub, seconds since the Unix epoch, in the reader's words. */
export function when(intl: IntlShape, seconds: number): string {
  return intl.formatDate(seconds * 1000, { dateStyle: "medium", timeStyle: "short" });
}

/** What a row of the queue says: when the case opened, how many reports, whether one says illegal. */
export function caseRow(intl: IntlShape, summary: CaseSummary): string {
  const id = summary.illegal ? "moderation.row_illegal" : "moderation.row";
  return intl.formatMessage(
    { id },
    { opened: when(intl, summary.opened_at), count: summary.report_count },
  );
}

/**
 * The message for a closed-set value of the hub, such as a category, as
 * `prefix.value`, or `null` for a value this version does not know. The
 * value is taken as a string: api/openapi.json names these sets by their
 * Rust variants (`Illegal`), while the hub sends `illegal`.
 */
export function wordFor(
  prefix: "category" | "ground" | "outcome",
  value: string,
): AdminMessageId | null {
  const id = `${prefix}.${value}`;
  return isMessageId(id) ? id : null;
}

function isMessageId(id: string): id is AdminMessageId {
  return Object.hasOwn(ADMIN_MESSAGES.en, id);
}

/**
 * The sentence that stands in place of the post, or `null` when the post
 * verified and shows. The hub answers a deleted and a withheld post alike;
 * only a removal decided in this case tells them apart.
 */
export function postNotice(
  read: PostRead,
  decision: Decision | null,
): AdminMessageId | Refusal | null {
  switch (read.kind) {
    case "verified":
      return null;
    case "not_found":
      return outcomeOf(decision) === "removed" ? "case.post_withheld" : "case.post_not_found";
    case "unverified":
      return "case.post_unverified";
    case "failed":
      return refusalOf(read.error);
  }
}

function outcomeOf(decision: Decision | null): string | null {
  return decision === null ? null : decision.outcome;
}

/**
 * Characters that change how the text around them reads without showing:
 * controls, and the bidirectional marks, embeddings, overrides and
 * isolates. Tab and line feed are kept as they are.
 */
const HIDDEN = /[\p{Cc}\p{Bidi_Control}]/gu;

/**
 * `text` from a report or a post, made safe to show as plain text: each
 * hidden character becomes a visible `[U+XXXX]`, so a moderator sees it is
 * there and it cannot turn the text, or the app's words beside it, around.
 */
export function plain(text: string): string {
  return text.replace(HIDDEN, (char) =>
    char === "\t" || char === "\n"
      ? char
      : `[U+${(char.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, "0")}]`,
  );
}
