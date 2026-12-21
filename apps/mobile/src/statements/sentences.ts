// The sentences of one statement of reasons (moderation protocol section 6),
// in the order article 17(3) lists its facts, with the redress a client
// MUST show beside each statement.

import type { components } from "@whitespace/api-client";
import type { MessageId } from "@whitespace/i18n";
import { isolate } from "../i18n/isolate";
import type { Statement } from "../session/controller";
import type { ComplaintState } from "./complaint";

type Rule = components["schemas"]["ReportCategory"];

/** One sentence, by its message id and values. */
export type Line = {
  readonly id: MessageId;
  readonly values?: Readonly<Record<string, string | number | Date>>;
};

export type StatementText = {
  /** What was decided, when, how far it reaches and for how long; then why. */
  readonly decision: readonly Line[];
  /** The moderator's words, plain text exactly as written. */
  readonly explanation: string;
  /** What started the case, whether automated means were used, and the media. */
  readonly facts: readonly Line[];
  /** Where a complaint to the platform stands, or null for a state without words. */
  readonly complaint: Line | null;
  /** The ways to contest the decision outside the platform. */
  readonly redress: readonly Line[];
  /** False when a value has no words in this version, which then says so. */
  readonly complete: boolean;
};

/**
 * Whether `statement` is the one decision this version has words for: a
 * post that was removed. Every sentence about the removal and the post
 * itself, and the read of the post, depend on it.
 */
export function removedPost(statement: Statement): boolean {
  // Read as strings: a newer hub may send what the generated types do not name.
  const outcome: string = statement.outcome;
  const kind: string = statement.content.kind;
  return outcome === "removed" && kind === "post";
}

/**
 * The words for each guideline rule the hub can name, one sentence each so
 * that each language can build it. A rule the hub adds fails the type
 * check here once the API client is generated again.
 */
export const RULES: Readonly<Record<Rule, MessageId>> = {
  violence_or_threat: "statements.rule.violence_or_threat",
  harassment: "statements.rule.harassment",
  hate: "statements.rule.hate",
  sexual_content: "statements.rule.sexual_content",
  child_sexual_abuse: "statements.rule.child_sexual_abuse",
  self_harm: "statements.rule.self_harm",
  fraud: "statements.rule.fraud",
  intellectual_property: "statements.rule.intellectual_property",
  privacy: "statements.rule.privacy",
  spam: "statements.rule.spam",
  other: "statements.rule.other",
};

function isRule(value: string): value is Rule {
  return Object.hasOwn(RULES, value);
}

/**
 * The ways to contest a decision outside the platform, for the author and
 * the reporter alike. Article 21 and the courts are the same for every
 * decision, and the hub sends nothing for them (moderation protocol
 * sections 6, letter f, and 7).
 */
export const REDRESS: readonly Line[] = [
  { id: "statements.disputeBody" },
  { id: "statements.courts" },
];

/** A time in seconds since the Unix epoch, as a date to format. */
export function dateOf(seconds: number): Date {
  return new Date(seconds * 1000);
}

/**
 * Where a complaint to the platform stands, in the words section 8.2 of
 * the moderation protocol allows: no last day, no promise of when or how
 * it is decided. Null for a state this version has no words for. The one
 * place for these words, for the author and the reporter alike.
 */
export function complaintLine(complaint: ComplaintState): Line | null {
  // Read as a string: a newer hub may send a state the generated types do not name.
  const state: string = complaint.state;
  if (complaint.state === "lodged") {
    return { id: "statements.complaintLodged", values: { date: dateOf(complaint.lodged_at) } };
  }
  return state === "possible" ? { id: "statements.complaintPossible" } : null;
}

/**
 * The sentences of `statement`. A value without words leaves its sentence
 * out and marks the text incomplete; it never stands for another value.
 */
export function statementText(statement: Statement): StatementText {
  // Read as strings: a newer hub may send what the generated types do not name.
  const reach: string = statement.reach;
  const ground: string = statement.ground;
  const startedBy: string = statement.started_by;
  const known: boolean[] = [];
  const decision: Line[] = [];
  const removal = removedPost(statement);
  known.push(removal);
  const facts: Line[] = [];
  known.push(startedBy === "report");
  if (startedBy === "report") facts.push({ id: "statements.startedByReport" });
  // Every other sentence of the decision speaks of a removed post, so none
  // of them stands for another content or another outcome.
  if (removal) {
    decision.push({ id: "statements.removed", values: { date: dateOf(statement.decided_at) } });
    known.push(reach === "platform");
    if (reach === "platform") decision.push({ id: "statements.reachPlatform" });
    const ends = statement.ends_at ?? null;
    decision.push(
      ends === null
        ? { id: "statements.noEnd" }
        : { id: "statements.endsAt", values: { date: dateOf(ends) } },
    );
    const law = statement.law ?? null;
    const rule: string | null = statement.rule ?? null;
    if (ground === "illegal" && law !== null) {
      decision.push({ id: "statements.illegal", values: { law: isolate(law) } });
    } else if (ground === "guideline" && rule !== null && isRule(rule)) {
      decision.push({ id: RULES[rule] });
    } else {
      known.push(false);
    }
    facts.push({ id: statement.automated ? "statements.automated" : "statements.byPerson" });
    facts.push({
      id: statement.media_delisted ? "statements.mediaDelisted" : "statements.mediaKept",
    });
  }
  const complaint = complaintLine(statement.complaint);
  known.push(complaint !== null);
  return {
    decision,
    explanation: statement.explanation,
    facts,
    complaint,
    redress: REDRESS,
    complete: known.every(Boolean),
  };
}
