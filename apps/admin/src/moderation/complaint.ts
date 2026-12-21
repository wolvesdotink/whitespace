// A moderator's decision of a complaint, as pure functions: the outcomes
// the form offers, the body it sends, what the question before it says,
// and what the hub's answer means for the form. The rules are those of
// section 8.4 of docs/protocol/moderation.md.

import type { ApiError, components } from "@whitespace/api-client";
import {
  type Draft,
  explanationFits,
  type Field,
  type Format,
  fieldAt,
  removalOf,
  type Sent,
  sentWith,
} from "./decision";
import { type CaseView, reversedOf } from "./words";

export type ComplaintSummary = components["schemas"]["ComplaintSummary"];
export type ComplaintView = components["schemas"]["ComplaintView"];
export type ComplaintDecision = components["schemas"]["ComplaintDecisionView"];
export type NewComplaintDecision = components["schemas"]["NewComplaintDecision"];
export type ComplaintOutcome = components["schemas"]["ComplaintOutcome"];
export type Party = components["schemas"]["Party"];

/** A part of the complaint's form that a sentence can stand at: the reasons, or a field of the case's form. */
export type ComplaintField = Field | "reasons";

/**
 * What `reversed` does on a complaint, read from the case: `lift` serves
 * the removed post again (the author's complaint); `remove` removes the
 * post, with the members of a removal (a reporter's complaint against no
 * action that no complaint reversed yet); `repeat` removes nothing more,
 * since an earlier complaint reversed the same decision and removed the
 * post; `not_built` cannot be sent (a reporter's complaint against a
 * removal, or against a decision this version has no word for).
 */
export type Reversal = "lift" | "remove" | "repeat" | "not_built";

/** What `reversed` does on a complaint of `party` in the case `view`. */
export function reversalOf(view: CaseView, party: Party): Reversal {
  switch (party) {
    case "author":
      return "lift";
    case "reporter": {
      // Read as a string, see `wordFor` in words.ts.
      const outcome: string | undefined = view.decision?.outcome;
      if (outcome !== "no_action") return "not_built";
      return reversedOf(view) ? "repeat" : "remove";
    }
  }
}

/** The outcomes the form offers for a complaint whose reversal does `reversal`. */
export function outcomesFor(reversal: Reversal): readonly ComplaintOutcome[] {
  return reversal === "not_built" ? ["upheld"] : ["upheld", "reversed"];
}

/**
 * The body for what the moderator chose and wrote, or the fields that
 * break a rule of section 8.4. A reversal that removes the post holds the
 * members of `removal`, by the rules of a case's removal.
 */
export function complaintBodyOf(
  outcome: ComplaintOutcome | null,
  reasons: string,
  reversal: Reversal,
  removal: Draft,
):
  | { readonly ok: true; readonly body: NewComplaintDecision }
  | { readonly ok: false; readonly fields: ComplaintField[] } {
  const fields: ComplaintField[] = [];
  if (outcome === null || (outcome === "reversed" && reversal === "not_built")) {
    fields.push("outcome");
  }
  const removing = outcome === "reversed" && reversal === "remove" ? removalOf(removal) : null;
  if (removing?.ok === false) fields.push(...removing.fields);
  if (!explanationFits(reasons)) fields.push("reasons");
  if (fields.length > 0 || outcome === null) return { ok: false, fields };
  if (removing?.ok === true)
    return { ok: true, body: { outcome, reasons, removal: removing.removal } };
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
  reversal: Reversal,
  firstModerator: boolean,
): string {
  const parts = [happens(t, body, party, reversal)];
  if (firstModerator) parts.push(t("complaint.question_first"));
  parts.push(t("complaint.question_once"));
  return parts.join(" ");
}

function happens(t: Format, body: NewComplaintDecision, party: Party, reversal: Reversal): string {
  if (body.outcome === "upheld") {
    return reversal === "repeat"
      ? t("complaint.question_upheld_repeat")
      : t("complaint.question_upheld", { party });
  }
  switch (reversal) {
    case "lift":
      return t("complaint.question_reversed");
    case "remove":
      return t("complaint.question_removal", {
        delist: body.removal?.delist_media === true ? "yes" : "no",
      });
    case "repeat":
      return t("complaint.question_repeat");
    case "not_built":
      return t("complaint.reporter_only");
  }
}

/**
 * What the hub's answer to a complaint's decision means, for a complaint
 * whose reversal does `reversal`. `complaint_decided` is a decision made
 * first. `reversal_not_built` on a removal says that another case's
 * removal withholds the post, on a repeat that the removal an earlier
 * complaint made was reversed. `busy` changed nothing.
 */
export function complaintSentOf(error: ApiError, reversal: Reversal): Sent<ComplaintField> {
  return sentWith(error, (problem) => {
    if (problem.is("complaint_decided")) return { kind: "first" };
    if (problem.is("busy")) return { kind: "refused", refusal: "complaint.busy" };
    if (problem.is("reversal_not_built") && reversal === "remove") {
      return { kind: "refused", refusal: "complaint.not_built_standing" };
    }
    if (problem.is("reversal_not_built") && reversal === "repeat") {
      return { kind: "refused", refusal: "complaint.not_built_reversed" };
    }
    if (!problem.is("invalid_decision")) return null;
    const pointer = problem.read().pointer;
    if (pointer === "/reasons") return { kind: "field", field: "reasons" };
    const field = fieldAt(pointer, "/removal");
    return field === null ? null : { kind: "field", field };
  });
}
