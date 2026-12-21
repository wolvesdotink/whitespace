// The account's own reports and what became of each (moderation protocol
// section 7), in the sentences article 16(5) and (6) of the Digital
// Services Act ask the platform to tell a reporter, with the redress.

import type { AccountApi, Outcome, OwnReport } from "../session/controller";
import type { Page } from "../state/pagedList";
import {
  type ComplaintText,
  complaintText,
  dateOf,
  type Line,
  onlyKnownMembers,
  REDRESS,
} from "../statements/sentences";

export type ReportEntry = {
  /** The report id. */
  readonly id: string;
  readonly report: OwnReport;
};

/** The comment `report` names, or null for a report of a post. */
export function commentOf(report: OwnReport): string | null {
  return report.comment_id ?? null;
}

/**
 * Reads one page of the account's reports of posts and of comments, as one
 * list in the hub's order, newest first and by report id within a second.
 * The hub cuts one page from both lists and its cursor follows the last of
 * both, so the page merged is in order with the pages before and after.
 */
export async function readReportsPage(
  api: AccountApi,
  cursor: string | null,
): Promise<Outcome<Page<ReportEntry>>> {
  const answer = await api.readReports(cursor);
  if (!answer.ok) return answer;
  const { reports, commentReports, nextCursor } = answer.value;
  const items = [...reports, ...commentReports]
    .sort(
      (a, b) =>
        b.received_at - a.received_at ||
        (a.report_id < b.report_id ? 1 : a.report_id > b.report_id ? -1 : 0),
    )
    .map((report) => ({ id: report.report_id, report }));
  return { ok: true, value: { items, nextCursor } };
}

export type ReportText = {
  /** Where the report stands: not yet decided, or what was decided, when and by whom. */
  readonly status: readonly Line[];
  /** Where a complaint to the platform stands; null while open or for a state without words. */
  readonly complaint: ComplaintText | null;
  /** The ways to contest the decision outside the platform; none while open. */
  readonly redress: readonly Line[];
  /** False when a value has no words in this version, which then says so. */
  readonly complete: boolean;
};

/** The members of a decision this version has words for (section 7). */
const KNOWN_MEMBERS: ReadonlySet<string> = new Set([
  "decided_at",
  "outcome",
  "ground",
  "automated",
  "complaint",
  "reversed_at",
  "replaced_by",
]);

/** The members of the removal that replaced a decision (section 7, `replaced_by`). */
const REPLACING_MEMBERS: ReadonlySet<string> = new Set([
  "outcome",
  "ground",
  "decided_at",
  "reversed_at",
]);

/**
 * Adds the sentence for the ground of a removal; false for a ground without
 * words. The removal in place of a reversed decision has sentences of its
 * own, which say "the removal": "the decision" in that entry is the one
 * that was reversed.
 */
function sayGround(lines: Line[], ground: string | null, replacing: boolean): boolean {
  if (ground === "illegal") {
    lines.push({ id: replacing ? "reports.replacedIllegal" : "reports.illegal" });
  } else if (ground === "guideline") {
    lines.push({ id: replacing ? "reports.replacedGuideline" : "reports.guideline" });
  } else return false;
  return true;
}

/**
 * The sentences of `report`, of a post or of a comment. This version has
 * words for no action on a comment only: the hub cannot remove a comment
 * yet, so a removal of one, or one in place of a reversed decision, is a
 * value without words. A value without words leaves its sentence out
 * and marks the text incomplete; it never stands for another value. The
 * hub sends no reasons to a reporter, so no sentence says why. A reversed
 * decision says first that it was reversed and no longer applies, and
 * nothing of who complained or why (section 7); then the removal that
 * holds in its place, if any, and whether that was reversed too; then
 * what it was. The sentences of a complaint of the reader's that upheld a
 * decision someone reversed end with the reversal, so "the decision
 * stands" is not their last word; the redress follows them.
 */
export function reportText(report: OwnReport): ReportText {
  const decision = report.decision ?? null;
  const ofComment = commentOf(report) !== null;
  if (decision === null) {
    return { status: [{ id: "reports.open" }], complaint: null, redress: [], complete: true };
  }
  // Read as strings: a newer hub may send what the generated types do not name.
  const outcome: string = decision.outcome;
  const ground: string | null = decision.ground ?? null;
  const date = dateOf(decision.decided_at);
  const known: boolean[] = [onlyKnownMembers(decision, KNOWN_MEMBERS)];
  const status: Line[] = [];
  const reversedAt = decision.reversed_at ?? null;
  if (reversedAt !== null) {
    status.push({ id: "reports.reversed", values: { date: dateOf(reversedAt) } });
  }
  const replacing = decision.replaced_by ?? null;
  if (replacing !== null && ofComment) {
    known.push(false);
  } else if (replacing !== null) {
    known.push(onlyKnownMembers(replacing, REPLACING_MEMBERS));
    const replacingOutcome: string = replacing.outcome;
    if (replacingOutcome === "removed") {
      status.push({ id: "reports.replaced", values: { date: dateOf(replacing.decided_at) } });
      known.push(sayGround(status, replacing.ground ?? null, true));
      const replacingReversedAt = replacing.reversed_at ?? null;
      if (replacingReversedAt !== null) {
        status.push({
          id: "reports.replacedReversed",
          values: { date: dateOf(replacingReversedAt) },
        });
      }
    } else {
      known.push(false);
    }
  }
  if (outcome === "no_action") {
    status.push({
      id: ofComment ? "reports.commentNoAction" : "reports.noAction",
      values: { date },
    });
  } else if (outcome === "removed" && !ofComment) {
    status.push({ id: "reports.removed", values: { date } });
    known.push(sayGround(status, ground, false));
  } else {
    known.push(false);
  }
  status.push({ id: decision.automated ? "reports.automated" : "reports.byPerson" });
  const said = complaintText(decision.complaint);
  known.push(said !== null);
  const own = decision.complaint;
  const upheldThenReversed =
    reversedAt !== null && own.state === "decided" && own.outcome === "upheld";
  const complaint: ComplaintText | null =
    said !== null && upheldThenReversed
      ? {
          ...said,
          after: [
            ...said.after,
            { id: "reports.reversedBesideAnswer", values: { date: dateOf(reversedAt) } },
          ],
        }
      : said;
  return { status, complaint, redress: REDRESS, complete: known.every(Boolean) };
}
