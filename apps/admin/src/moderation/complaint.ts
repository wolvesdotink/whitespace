// A moderator's decision of a complaint, as pure functions: the outcomes
// the form offers, the body it sends, what the question before it says,
// and what the hub's answer means for the form. The rules are those of
// section 8.4 of docs/protocol/moderation.md.

import type { ApiError, components } from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import {
  type Draft,
  explanationFits,
  type Field,
  type Format,
  fieldAt,
  offersDelisting,
  removalOf,
  type Sent,
  sentWith,
  unseenOf,
} from "./decision";
import type { Stage } from "./form";
import {
  type CaseView,
  type Decision,
  fieldValues,
  type Kind,
  kindOf,
  lacksMessages,
  numbersOf,
  removedKind,
  reversedOf,
  type Shown,
} from "./words";

export type ComplaintSummary = components["schemas"]["ComplaintSummary"];
export type ComplaintView = components["schemas"]["ComplaintView"];
export type ComplaintDecision = components["schemas"]["ComplaintDecisionView"];
export type NewComplaintDecision = components["schemas"]["NewComplaintDecision"];
export type ComplaintOutcome = components["schemas"]["ComplaintOutcome"];
export type Party = components["schemas"]["Party"];

/** A part of the complaint's form that a sentence can stand at: the reasons, or a field of the case's form. */
export type ComplaintField = Field | "reasons";

/**
 * What `reversed` does on a complaint, read from the case, by the same
 * rules for every kind: `lift` serves the removed content again
 * (the complaint of its author, its writer, or an owner of the profile or the organisation), and
 * `give_topic` gives the post its topic back, `give_area` its place, `take_mark` takes the mark of an
 * advertisement off; `remove` removes it, with the
 * members of a removal (a reporter's complaint against no action that no
 * complaint reversed yet); `repeat` removes nothing more, since an earlier
 * complaint reversed the same decision and removed the content;
 * `not_built` cannot be sent (a reporter's complaint against a removal,
 * or against a decision this version has no word for); `unknown` is a
 * case of a kind this version cannot show, whose complaints it does not
 * decide.
 */
export type Reversal =
  | "lift"
  | "give_topic"
  | "give_area"
  | "take_mark"
  | "remove"
  | "repeat"
  | "not_built"
  | "unknown";

/** What `reversed` does on a complaint of `party` in the case `view`. */
export function reversalOf(view: CaseView, party: Party): Reversal {
  if (kindOf(view.content) === null) return "unknown";
  switch (party) {
    case "author": {
      const outcome = view.decision?.outcome;
      if (outcome === "topic_removed") return "give_topic";
      if (outcome === "area_removed") return "give_area";
      return outcome === "marked_as_ad" ? "take_mark" : "lift";
    }
    case "reporter": {
      // Read as a string, see `wordFor` in words.ts.
      const outcome: string | undefined = view.decision?.outcome;
      if (outcome !== "no_action") return "not_built";
      return reversedOf(view) ? "repeat" : "remove";
    }
  }
}

/**
 * Whether `outcome` of a complaint of `party` lifts what the decision of
 * `view` said of unfounded reports. Neither the answer nor the case says whose
 * report that is, so the page then reads the case again.
 */
export function liftsUnfounded(view: CaseView, party: Party, outcome: string): boolean {
  if (outcome === "unfounded_lifted") return true;
  const stands = view.reports.some(({ unfounded: said }) => said != null && said.lifted_at == null);
  return outcome === "reversed" && party === "reporter" && stands;
}

/** What a decision did to the account of the content's author, which a reversal ends, unless a moderator ended it before. */
export type Sanction = "suspension" | "closing" | null;

export function sanctionOf(decision: Decision | null): Sanction {
  if (decision?.account_closed != null) return "closing";
  const ended = decision?.suspension_end != null;
  return decision?.suspended_until == null || ended ? null : "suspension";
}

/** A body the question was asked about, with what `reversed` did on the complaint then. */
export interface Asked {
  readonly body: NewComplaintDecision;
  readonly reversal: Reversal;
}

/**
 * Whether the question open in `stage` was asked while `reversed` did
 * something other than `reversal`: its words and its body no longer fit
 * the case, so the form goes back to its fields.
 */
export function askedBefore(stage: Stage<Asked>, reversal: Reversal): boolean {
  return stage.kind === "asking" && stage.body.reversal !== reversal;
}

/**
 * The outcomes the form offers for a complaint about `content` whose reversal
 * does `reversal`; none, and no form, for `unknown`. No reversal warns for
 * messages that the page does not have. `unfounded` says that the decision calls
 * the complainant's report so, which can be lifted while the decision stands.
 */
export function outcomesFor(
  reversal: Reversal,
  content: Shown,
  unfounded = false,
): readonly ComplaintOutcome[] {
  switch (reversal) {
    case "unknown":
      return [];
    case "not_built":
      return ["upheld"];
    case "lift":
    case "give_topic":
    case "give_area":
    case "take_mark":
    case "remove":
    case "repeat": {
      const outcomes: readonly ComplaintOutcome[] = unfounded
        ? ["upheld", "unfounded_lifted", "reversed"]
        : ["upheld", "reversed"];
      const warns = reversal !== "remove" || !lacksMessages(content);
      return warns ? outcomes : outcomes.filter((outcome) => outcome !== "reversed");
    }
  }
}

/**
 * The body for what the moderator chose and wrote, or the fields that
 * break a rule of section 8.4. A reversal that removes `content` holds the
 * members of `removal`, by the rules of a case's removal.
 */
export function complaintBodyOf(
  outcome: ComplaintOutcome | null,
  reasons: string,
  reversal: Reversal,
  removal: Draft,
  content: Shown,
  unfounded = false,
):
  | { readonly ok: true; readonly body: NewComplaintDecision }
  | { readonly ok: false; readonly fields: ComplaintField[] } {
  const fields: ComplaintField[] = [];
  if (outcome === null || !outcomesFor(reversal, content, unfounded).includes(outcome))
    fields.push("outcome");
  const removing =
    outcome === "reversed" && reversal === "remove" ? removalOf(removal, content) : null;
  if (removing?.ok === false) fields.push(...removing.fields);
  if (!explanationFits(reasons)) fields.push("reasons");
  if (fields.length > 0 || outcome === null) return { ok: false, fields };
  if (removing?.ok === true)
    return { ok: true, body: { outcome, reasons, removal: removing.removal } };
  return { ok: true, body: { outcome, reasons } };
}

/**
 * What the moderator has not seen of the content, in the words of the case's
 * form (`unseenOf`), when the decision as chosen takes its media
 * off the platform, which this page cannot undo; otherwise, and while the
 * read runs, `null`.
 */
export function complaintUnseenOf(
  t: Format,
  outcome: ComplaintOutcome | null,
  reversal: Reversal,
  removal: Draft,
  content: Shown,
): string | null {
  const delists =
    outcome === "reversed" &&
    reversal === "remove" &&
    removal.ground === "illegal" &&
    removal.delist &&
    offersDelisting(content);
  return delists ? unseenOf(t, content) : null;
}

/**
 * What the question before the decision says: what happens to the content
 * of `kind`, that a reversal ends the `sanction` of the case's decision,
 * the suspension or the closing of the author's account, that the moderator made that decision
 * themselves when `firstModerator`, and that it is final.
 */
export function complaintQuestionOf(
  t: Format,
  body: NewComplaintDecision,
  party: Party,
  reversal: Reversal,
  firstModerator: boolean,
  kind: Kind,
  sanction: Sanction,
): string {
  const parts = [happens(t, body, party, reversal, kind)];
  if (sanction !== null && body.outcome === "reversed" && reversal === "lift")
    parts.push(t(`complaint.question_reversed_${sanction}`, { kind }));
  if (body.removal?.terrorist === true) parts.push(t("decide.question_terrorist"));
  if (firstModerator) parts.push(t("complaint.question_first"));
  parts.push(t("complaint.question_once"));
  return parts.join(" ");
}

/** What the end of a decision against the author gives back, whether a complaint is right or staff end it by themselves. */
export function reversedWords(
  t: Format,
  reversal: Reversal,
  kind: Kind,
  by: "staff" | "complaint",
): string {
  switch (reversal) {
    case "give_topic":
      return t("complaint.question_topic");
    case "give_area":
      return t("complaint.question_area");
    case "take_mark":
      return t("complaint.question_mark", { kind });
    default:
      return t("complaint.question_reversed", { kind, by });
  }
}

function happens(
  t: Format,
  body: NewComplaintDecision,
  party: Party,
  reversal: Reversal,
  kind: Kind,
): string {
  if (body.outcome === "upheld") {
    return reversal === "repeat"
      ? t("complaint.question_upheld_repeat", { kind })
      : t("complaint.question_upheld", { party, kind });
  }
  if (body.outcome === "unfounded_lifted") return t("complaint.question_unfounded_lifted");
  switch (reversal) {
    case "lift":
    case "give_topic":
    case "give_area":
    case "take_mark":
      return reversedWords(t, reversal, kind, "complaint");
    case "remove":
      return t("complaint.question_removal", {
        kind: removedKind(kind, body.removal?.fields),
        delist: body.removal?.delist_media === true ? "yes" : "no",
        ...fieldValues(t, body.removal?.fields ?? []),
        ...numbersOf(body.removal?.messages ?? []),
      });
    case "repeat":
      return t("complaint.question_repeat", { kind });
    case "not_built":
      return t("complaint.reporter_only", { kind });
    case "unknown":
      return t("case.about_unknown");
  }
}

/**
 * What the hub's answer to a complaint's decision means, for a body sent
 * while `reversed` did `reversal`. `complaint_decided` is a decision made
 * first, and `busy` changed nothing. `reversal_not_built` on a repeat says
 * that the removal an earlier complaint made was reversed. On a reversal
 * with a removal, the page's read cannot tell the two causes of
 * `reversal_not_built` apart, and `invalid_decision` at `/removal` says
 * that another complaint reversed the decision since, or that an order of an
 * authority names the content now. Then `readAgain`
 * reads the case once, giving what `reversed` does by that read or `null`
 * when it failed, and the sentence is the one true of the case as read
 * again, or that the case changed. `own_decision` reads it too, for the names
 * of who can decide the complaint, which then stand in place of the form.
 */
export async function complaintSentOf(
  error: ApiError,
  reversal: Reversal,
  readAgain: () => Promise<Reversal | null>,
): Promise<Sent<ComplaintField>> {
  const refused = (refusal: AdminMessageId): Sent<ComplaintField> => ({ kind: "refused", refusal });
  if (error.kind === "problem" && error.is("own_decision")) {
    await readAgain();
    return refused("complaint.own_decision");
  }
  const sent = sentWith<ComplaintField>(error, (problem) => {
    if (problem.is("complaint_decided")) return { kind: "first" };
    if (problem.is("busy")) {
      return { kind: "refused", refusal: "complaint.busy", certain: true };
    }
    if (problem.is("reversal_not_built") && reversal === "repeat") {
      return refused("complaint.not_built_reversed");
    }
    if (!problem.is("invalid_decision")) return null;
    const pointer = problem.read().pointer;
    if (pointer === "/reasons") return { kind: "field", field: "reasons" };
    const field = fieldAt(pointer, "/removal");
    return field === null ? null : { kind: "field", field };
  });
  const notBuilt = error.kind === "problem" && error.is("reversal_not_built");
  const removedSince =
    error.kind === "problem" && error.is("invalid_decision") && error.read().pointer === "/removal";
  if (reversal !== "remove" || !(notBuilt || removedSince)) return sent;
  const now = await readAgain();
  if (now === null) return refused("complaint.unread");
  // Another complaint is not why, so an order of an authority joined the content's open case.
  if (now === "remove")
    return refused(notBuilt ? "complaint.not_built_standing" : "complaint.ordered");
  if (now === "repeat" && notBuilt) return refused("complaint.not_built_reversed");
  return refused("complaint.changed");
}
