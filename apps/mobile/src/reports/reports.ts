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

/** Reads one page of the account's reports. */
export async function readReportsPage(
  api: AccountApi,
  cursor: string | null,
): Promise<Outcome<Page<ReportEntry>>> {
  const answer = await api.readReports(cursor);
  if (!answer.ok) return answer;
  const { reports, nextCursor } = answer.value;
  const items = reports.map((report) => ({ id: report.report_id, report }));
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
]);

/**
 * The sentences of `report`. A value without words leaves its sentence out
 * and marks the text incomplete; it never stands for another value. The
 * hub sends no reasons to a reporter, so no sentence says why. A reversed
 * decision says first that it was reversed and no longer applies, and
 * nothing of who complained or why (section 7); then what it was.
 */
export function reportText(report: OwnReport): ReportText {
  const decision = report.decision ?? null;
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
  if (outcome === "no_action") {
    status.push({ id: "reports.noAction", values: { date } });
  } else if (outcome === "removed") {
    status.push({ id: "reports.removed", values: { date } });
    if (ground === "illegal") status.push({ id: "reports.illegal" });
    else if (ground === "guideline") status.push({ id: "reports.guideline" });
    else known.push(false);
  } else {
    known.push(false);
  }
  status.push({ id: decision.automated ? "reports.automated" : "reports.byPerson" });
  const complaint = complaintText(decision.complaint);
  known.push(complaint !== null);
  return { status, complaint, redress: REDRESS, complete: known.every(Boolean) };
}
