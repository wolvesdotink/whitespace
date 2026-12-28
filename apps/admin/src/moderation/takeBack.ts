// Which decisions a member can take back without a complaint, what that ends,
// in words, and what the hub's answer means.

import type { ApiError } from "@whitespace/api-client";
import { reversalOf, reversedWords, sanctionOf } from "./complaint";
import { type Format, type Sent, sentWith } from "./decision";
import { type CaseView, type Kind, reversedOf } from "./words";

/** The member who is signed in. */
export interface Member {
  readonly staff: string;
  readonly owner: boolean;
}

/**
 * Whether `me` can take back the decision of `view`: one that restricts its
 * author and holds, while no order that names the content holds and no complaint
 * of the author waits. Who made it can until the author complained; an owner can
 * every one, and nobody else one about terrorist content or a known picture.
 */
export function takesBack(view: CaseView, { staff, owner }: Member): boolean {
  const { decision, complaints, orders } = view;
  if (decision == null || reversedOf(view)) return false;
  const grave = decision.terrorist || decision.matched === true;
  // Read as a string, see `wordFor` in words.ts.
  const outcome: string = decision.outcome;
  const restricts =
    outcome === "removed"
      ? grave ||
        decision.withheld ||
        (decision.fields ?? []).length > 0 ||
        decision.suspended_until != null ||
        decision.account_closed != null
      : ["warned", "topic_removed", "area_removed", "marked_as_ad"].includes(outcome);
  const contests = complaints.filter(({ party }) => party === "author");
  if (!restricts || contests.some((complaint) => complaint.decision == null)) return false;
  if (orders.some(({ ended, not_an_order }) => ended == null && !not_an_order)) return false;
  return owner || (decision.staff === staff && !grave && contests.length === 0);
}

/**
 * What taking back the decision of `view`, on content of `kind`, does: what
 * comes back at once, for whom, what does not, and who has to hear of it.
 * `when` gives a time in words.
 */
export function takeBackQuestionOf(
  t: Format,
  view: CaseView,
  kind: Kind,
  when: (seconds: number) => string,
): string {
  const decision = view.decision ?? null;
  const reversal = reversalOf(view, "author");
  const parts = [reversedWords(t, reversal, kind, "staff")];
  const sanction = reversal === "lift" ? sanctionOf(decision) : null;
  if (sanction !== null) parts.push(t(`complaint.question_reversed_${sanction}`, { kind }));
  if (decision?.untold_until != null)
    parts.push(t("take_back.question_later", { until: when(decision.untold_until) }));
  if (decision?.terrorist || decision?.matched === true) parts.push(t("take_back.question_copy"));
  const told = (view.crime_reports ?? []).map(({ report }) => report.reported_at);
  if (told.length > 0)
    parts.push(t("take_back.question_police", { told: when(Math.max(...told)) }));
  if (view.reports.length > 0 && !decision?.silent) parts.push(t("take_back.question_reporters"));
  parts.push(t("take_back.question_once"));
  return parts.join(" ");
}

/** What the hub's answer to a decision that somebody takes back means. */
export function takeBackSentOf(error: ApiError): Sent<"reasons"> {
  return sentWith(error, (problem) => {
    // The hub gives one that the same member took back for the same reasons
    // back before it looks for these, so each says that nothing changed.
    for (const code of [
      "nothing_to_take_back",
      "complaint_open",
      "order_holds",
      "owner_only",
      "busy",
    ] as const) {
      if (problem.is(code)) return { kind: "refused", refusal: `take_back.${code}`, certain: true };
    }
    return problem.is("invalid_decision") ? { kind: "field", field: "reasons" } : null;
  });
}
