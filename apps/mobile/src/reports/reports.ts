// The account's own reports and what became of each (moderation protocol
// section 7), in the sentences article 16(5) and (6) of the Digital
// Services Act ask the platform to tell a reporter, with the redress.

import type { MessageId } from "@whitespace/i18n";
import type { Href } from "expo-router";
import { organisationPageHref } from "../organisations/routes";
import { commentsHref } from "../people/routes";
import { projectPageHref } from "../projects/routes";
import type { Subject } from "../report/report";
import type { AccountApi, Outcome, OwnReport } from "../session/controller";
import type { Byline } from "../state/accountStores";
import { newestFirst, type Page } from "../state/pagedList";
import type { LodgedComplaint } from "../statements/lodgeComplaint";
import {
  type ComplaintText,
  complaintInVoice,
  complaintText,
  dateOf,
  type Line,
  linesInVoice,
  onlyKnownMembers,
  REDRESS,
} from "../statements/sentences";

export type ReportEntry = {
  /** The report id. */
  readonly id: string;
  readonly report: OwnReport;
  /** The profile that was reported, or of who sent the reported messages, as it is now, while the hub shows one. */
  readonly profile?: { readonly account: string; readonly byline: Byline };
};

/** `entry` once the hub took the complaint about its decision. */
export function withComplaint(entry: ReportEntry, complaint: LodgedComplaint): ReportEntry {
  const { decision } = entry.report;
  if (decision == null) return entry;
  return { ...entry, report: { ...entry.report, decision: { ...decision, complaint } } };
}

/** What `report` names. */
export function subjectOf(report: OwnReport): Subject {
  if ("about" in report) {
    return { kind: "messages", account: report.account ?? "", conversation: null };
  }
  if ("story_id" in report) return { kind: "story", story: report.story_id };
  if ("organisation_id" in report) {
    return { kind: "organisation", organisation: report.organisation_id };
  }
  if ("project_id" in report) return { kind: "project", project: report.project_id };
  if ("collaboration_request_id" in report) {
    return { kind: "request", request: report.collaboration_request_id };
  }
  // Without its account once the hub deleted it, which "" stands for.
  if (!("post_id" in report)) return { kind: "profile", account: report.account ?? "" };
  const comment = report.comment_id ?? null;
  return comment === null
    ? { kind: "post", post: report.post_id }
    : { kind: "comment", post: report.post_id, comment };
}

/** Whether a removal that nobody reversed holds, by the decision or in its place. */
function isRemoved({ decision }: OwnReport): boolean {
  const removes = (of: { outcome: string; reversed_at?: number | null } | null | undefined) =>
    of != null && of.outcome === "removed" && of.reversed_at == null;
  return removes(decision) || removes(decision?.replaced_by);
}

/**
 * The way to what `report` named, or null once Whitespace removed it. A story
 * and a request to work together have no address of their own, and the name of a person is the link to
 * a profile and to who sent messages. If its author
 * deleted it, the page says so: asking the hub first would take one request
 * for each report.
 */
export function linkOf(report: OwnReport): { label: MessageId; href: Href } | null {
  if (isRemoved(report)) return null;
  const subject = subjectOf(report);
  switch (subject.kind) {
    case "post":
      return { label: "reports.openPost", href: commentsHref(subject.post) };
    case "comment":
      return { label: "comments.open", href: commentsHref(subject.post) };
    case "organisation":
      return {
        label: "reports.openOrganisation",
        href: organisationPageHref(subject.organisation),
      };
    case "project":
      return { label: "reports.openProject", href: projectPageHref(subject.project) };
    case "story":
    case "profile":
    case "request":
    case "messages":
      return null;
  }
}

/**
 * Reads one page of the reports of the account, or of `organisation`, of posts, comments, stories,
 * profiles, organisations, projects, requests to work together and messages, as one list
 * in the hub's order, newest first and by report id within a second, each account with its name.
 */
export async function readReportsPage(
  api: AccountApi,
  cursor: string | null,
  bylinesOf: (accounts: readonly string[]) => Promise<ReadonlyMap<string, Byline>>,
  organisation?: string,
): Promise<Outcome<Page<ReportEntry>>> {
  const answer = await api.readReports(cursor, organisation);
  if (!answer.ok) return answer;
  const { nextCursor, ...lists } = answer.value;
  const all = Object.values(lists);
  const bylines = await bylinesOf(all.flat().flatMap((report) => accountIn(report) ?? []));
  const items = newestFirst(
    all,
    (report) => report.received_at,
    (report) => report.report_id,
  ).map((report): ReportEntry => {
    const account = accountIn(report);
    const byline = bylines.get(account ?? "");
    return {
      id: report.report_id,
      report,
      ...(account !== null && byline?.kind === "profile" && { profile: { account, byline } }),
    };
  });
  return { ok: true, value: { items, nextCursor } };
}

/** The account whose profile or messages `report` named, or null for other content and a deleted account. */
function accountIn(report: OwnReport): string | null {
  const subject = subjectOf(report);
  return "account" in subject && subject.account !== "" ? subject.account : null;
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

/** `text` for the owners and admins of the organisation that reported. */
export const reportInVoice = (text: ReportText): ReportText => ({
  ...text,
  status: linesInVoice(text.status),
  complaint: complaintInVoice(text.complaint),
});

/** The members of a decision this version has words for (section 7). */
const KNOWN_MEMBERS: ReadonlySet<string> = new Set([
  "decided_at",
  "outcome",
  "ground",
  "automated",
  "complaint",
  "reversed_at",
  "replaced_by",
  "unfounded",
]);

/** The outcome that finds `content` at fault: nobody takes messages back, so their sender is warned. */
const faultOf = (content: Subject["kind"]) => (content === "messages" ? "warned" : "removed");

/** The members of the removal that replaced a decision (section 7, `replaced_by`). */
const REPLACING_MEMBERS: ReadonlySet<string> = new Set([
  "outcome",
  "ground",
  "decided_at",
  "reversed_at",
]);

/**
 * Adds the sentence for the ground of a removal or a warning; false for a ground without
 * words. The one in place of a reversed decision has sentences of its
 * own, which say "the removal": "the decision" in that entry is the one
 * that was reversed. `content` names what was removed.
 */
function sayGround(
  lines: Line[],
  ground: string | null,
  replacing: boolean,
  content: Subject["kind"],
): boolean {
  if (ground === "illegal") {
    lines.push({
      id: replacing ? "reports.replacedIllegal" : "reports.illegal",
      values: { content },
    });
  } else if (ground === "guideline") {
    lines.push({
      id: replacing ? "reports.replacedGuideline" : "reports.guideline",
      values: { content },
    });
  } else return false;
  return true;
}

/**
 * The sentences of `report`, whose values name what it reported as
 * `content`. A value without words leaves its sentence out and marks the text incomplete; it never stands for another value. The
 * hub sends no reasons to a reporter, so no sentence says why. A reversed
 * decision says first that it was reversed and no longer applies, and
 * nothing of who complained or why (section 7); then the removal that
 * holds in its place, if any, and whether that was reversed too; then
 * what it was. The sentences of a complaint of the reader's that upheld a
 * decision someone reversed end with the reversal, so "the decision
 * stands" is not their last word; the redress follows them.
 */
export function reportText(report: OwnReport, now: number): ReportText {
  const decision = report.decision ?? null;
  const content = subjectOf(report).kind;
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
  if (replacing !== null) {
    known.push(onlyKnownMembers(replacing, REPLACING_MEMBERS));
    const replacingOutcome: string = replacing.outcome;
    if (replacingOutcome === faultOf(content)) {
      status.push({
        id: "reports.replaced",
        values: { date: dateOf(replacing.decided_at), content },
      });
      known.push(sayGround(status, replacing.ground ?? null, true, content));
      const replacingReversedAt = replacing.reversed_at ?? null;
      if (replacingReversedAt !== null) {
        status.push({
          id: "reports.replacedReversed",
          values: { date: dateOf(replacingReversedAt), content },
        });
      }
    } else {
      known.push(false);
    }
  }
  if (outcome === "no_action") {
    status.push({ id: "reports.noAction", values: { date, content } });
  } else if (outcome === "topic_removed") {
    status.push({ id: "reports.topicRemoved", values: { date } });
    status.push({ id: "reports.guideline", values: { content: "topic" } });
  } else if (outcome === "area_removed") {
    status.push({ id: "reports.areaRemoved", values: { date } });
    status.push({ id: "reports.guideline", values: { content: "area" } });
  } else if (outcome === "marked_as_ad") {
    status.push({ id: "reports.markedAsAd", values: { date, content } });
    status.push({ id: "reports.guideline", values: { content } });
  } else if (outcome === faultOf(content)) {
    status.push({ id: "reports.removed", values: { date, content } });
    known.push(sayGround(status, ground, false, content));
  } else {
    known.push(false);
  }
  status.push({ id: decision.automated ? "reports.automated" : "reports.byPerson" });
  const unfounded = decision.unfounded ?? null;
  if (unfounded !== null) {
    const { until, lifted_at: lifted } = unfounded;
    const said: string = unfounded.measure;
    known.push(["counted", "warned", "set_aside"].includes(said));
    const measure = until != null && until <= now ? `${said}_over` : said;
    if (lifted != null) {
      status.push({ id: "reports.unfoundedLifted", values: { date: dateOf(lifted) } });
    } else {
      status.push({ id: "reports.unfounded", values: { measure, until: dateOf(until ?? 0) } });
      // Only a complaint not made yet contests it (section 8.2).
      if (decision.complaint.state === "possible") status.push({ id: "reports.unfoundedContest" });
    }
  }
  const complaint = complaintText(decision.complaint, reversedAt);
  known.push(complaint !== null);
  return { status, complaint, redress: REDRESS, complete: known.every(Boolean) };
}
