// A moderator's decision of a complaint, as pure functions: the outcomes
// the form offers, the body it sends, what the question before it says,
// and what the hub's answer means for the form. The rules are those of
// section 8.4 of docs/protocol/moderation.md.

import type { ApiError, components } from "@whitespace/api-client";
import { explanationFits, type Format, type Sent, sentWith } from "./decision";

export type ComplaintSummary = components["schemas"]["ComplaintSummary"];
export type ComplaintView = components["schemas"]["ComplaintView"];
export type ComplaintDecision = components["schemas"]["ComplaintDecisionView"];
export type NewComplaintDecision = components["schemas"]["NewComplaintDecision"];
export type ComplaintOutcome = components["schemas"]["ComplaintOutcome"];
export type Party = components["schemas"]["Party"];

/** A part of the complaint's form that a sentence can stand at. */
export type ComplaintField = "outcome" | "reasons";

/**
 * The outcomes the hub takes for a complaint of `party`. It refuses
 * `reversed` on a reporter's complaint (`reversal_not_built`), so the form
 * does not offer it.
 */
export function outcomesFor(party: Party): readonly ComplaintOutcome[] {
  switch (party) {
    case "author":
      return ["upheld", "reversed"];
    case "reporter":
      return ["upheld"];
  }
}

/** The body for what the moderator chose and wrote, or the fields that break a rule of section 8.4. */
export function complaintBodyOf(
  outcome: ComplaintOutcome | null,
  reasons: string,
):
  | { readonly ok: true; readonly body: NewComplaintDecision }
  | { readonly ok: false; readonly fields: ComplaintField[] } {
  const fields: ComplaintField[] = [];
  if (outcome === null) fields.push("outcome");
  if (!explanationFits(reasons)) fields.push("reasons");
  if (fields.length > 0 || outcome === null) return { ok: false, fields };
  return { ok: true, body: { outcome, reasons } };
}

/**
 * What the question before the decision says: what happens, that the
 * moderator made the case's decision themselves when `firstModerator`,
 * and that it is final.
 */
export function complaintQuestionOf(
  t: Format,
  body: NewComplaintDecision,
  party: Party,
  firstModerator: boolean,
): string {
  const parts = [
    body.outcome === "reversed"
      ? t("complaint.question_reversed")
      : t("complaint.question_upheld", { party }),
  ];
  if (firstModerator) parts.push(t("complaint.question_first"));
  parts.push(t("complaint.question_once"));
  return parts.join(" ");
}

/** What the hub's answer to a complaint's decision means. `complaint_decided` is a decision made first. */
export function complaintSentOf(error: ApiError): Sent<ComplaintField> {
  return sentWith(error, (problem) => {
    if (problem.is("complaint_decided")) return { kind: "first" };
    if (problem.is("invalid_decision") && problem.read().pointer === "/reasons") {
      return { kind: "field", field: "reasons" };
    }
    return null;
  });
}
