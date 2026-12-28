// The sentences of one statement of reasons (moderation protocol section 6),
// in the order article 17(3) lists its facts, with the redress a client
// MUST show beside each statement.

import type { components } from "@whitespace/api-client";
import type { MessageId } from "@whitespace/i18n";
import { isolate } from "../i18n/isolate";
import type { ReviewStatement, Statement } from "../session/controller";
import { isTopic } from "../topics/topics";
import type { ComplaintState } from "./lodgeComplaint";

type Rule = components["schemas"]["ReportCategory"];
type Reason = components["schemas"]["CommentReason"];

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
  readonly complaint: ComplaintText | null;
  /** The ways to contest the decision outside the platform. */
  readonly redress: readonly Line[];
  /** False when a value has no words in this version, which then says so. */
  readonly complete: boolean;
};

/**
 * What `statement` removed, for the one decision this version has words
 * for: a post, a comment, a story, a profile, the page of an organisation or a
 * project, the picture of such a page alone, or what the account wrote in a
 * request to work together; null for any other. Every sentence about the removal and the content itself, and the read of the content, depend on it. The sentences take it as the value `content`.
 */
export function removedContent(
  statement: Statement,
):
  | "post"
  | "comment"
  | "story"
  | "profile"
  | "organisation"
  | "project"
  | "picture"
  | "request"
  | null {
  // Read as strings: a newer hub may send what the generated types do not name.
  const outcome: string = statement.outcome;
  const kind: string = statement.content.kind;
  if (outcome !== "removed") return null;
  switch (kind) {
    case "post":
    case "comment":
    case "story":
    case "profile":
    case "request":
      return kind;
    case "organisation":
    case "project":
      return statement.withheld_fields?.includes("picture") ? "picture" : kind;
    default:
      return null;
  }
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
  unlabelled_ad: "statements.rule.unlabelled_ad",
  other: "statements.rule.other",
};

function isRule(value: string): value is Rule {
  return Object.hasOwn(RULES, value);
}

/** The words for each reason of the review, a rule of the comment guideline. */
export const REASONS: Readonly<Record<Reason, MessageId>> = {
  personal_attack: "comments.reason.personal_attack",
  mockery: "comments.reason.mockery",
  demeaning_language: "comments.reason.demeaning_language",
  threat: "comments.reason.threat",
  sexual_remark: "comments.reason.sexual_remark",
};

function isReason(value: string): value is Reason {
  return Object.hasOwn(REASONS, value);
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

/** Where a complaint to the platform stands, in words. */
export type ComplaintText = {
  readonly lines: readonly Line[];
  /**
   * The moderator's reasons for a decided complaint, plain text exactly as
   * written, shown after the first line; null for any other state.
   */
  readonly reasons: string | null;
  /** Said after the reasons. */
  readonly after: readonly Line[];
};

/**
 * Where a complaint to the platform stands, in the words section 8.2 of
 * the moderation protocol allows: no last day, no promise of when or how
 * it is decided; once decided, the outcome, the reasons and that the
 * decision of the complaint is final, never a second complaint and never
 * automated means. When somebody else's complaint reversed the decision at
 * `reversedAt` after this one was upheld, that comes last. Null for a state or
 * an outcome this version has no words for. The one place for these words, for the author and the
 * reporter alike.
 */
export function complaintText(
  complaint: ComplaintState,
  reversedAt: number | null,
): ComplaintText | null {
  const only = (line: Line): ComplaintText => ({ lines: [line], reasons: null, after: [] });
  // A newer hub may send a state the generated types do not name: it falls through.
  switch (complaint.state) {
    case "not_available":
      return only({ id: "statements.complaintNotAvailable" });
    case "possible":
      return only({ id: "statements.complaintPossible" });
    case "lodged":
      return only({
        id: "statements.complaintLodged",
        values: { date: dateOf(complaint.lodged_at) },
      });
    case "decided": {
      const outcome: string = complaint.outcome;
      const id: MessageId | null =
        outcome === "upheld"
          ? "statements.complaintUpheld"
          : outcome === "reversed"
            ? "statements.complaintReversed"
            : outcome === "unfounded_lifted"
              ? "statements.complaintUnfoundedLifted"
              : null;
      if (id === null) return null;
      return {
        lines: [{ id, values: { date: dateOf(complaint.decided_at) } }],
        reasons: complaint.reasons,
        after: [
          { id: "statements.complaintFinal" },
          ...(outcome !== "reversed" && reversedAt !== null
            ? [
                {
                  id: "reports.reversedBesideAnswer",
                  values: { date: dateOf(reversedAt) },
                } as const,
              ]
            : []),
        ],
      };
    }
  }
  return null;
}

/**
 * Whether every member of `record` is one this version has words for, or
 * null or false, which say nothing happened. A member a newer hub adds,
 * such as the one that said a decision was reversed, may change what the
 * others mean, so a text with another member says it is not whole.
 */
export function onlyKnownMembers(record: object, known: ReadonlySet<string>): boolean {
  return Object.entries(record).every(
    ([member, value]) => known.has(member) || value === null || value === false,
  );
}

/** The members of a statement this version has words for (section 6). */
const STATEMENT_MEMBERS: ReadonlySet<string> = new Set([
  "case_id",
  "content",
  "published_at",
  "outcome",
  "reach",
  "ends_at",
  "suspended_until",
  "suspension_end",
  "counted_removals",
  "account_closed",
  "decided_at",
  "started_by",
  "automated",
  "ground",
  "law",
  "rule",
  "explanation",
  "media_delisted",
  "terrorist",
  "kept_until",
  "profile",
  "withheld_nothing",
  "withheld_fields",
  "topic",
  "area",
  "organisation",
  "project",
  "request",
  "messages",
  "complaint",
  "reversed_at",
  "taken_back",
  "orders",
  "review",
]);

/** The members of a statement about a comment the review did not publish, and those of its `review`. */
const REVIEW_MEMBERS: ReadonlySet<string> = new Set([
  ...["comment_id", "post_id", "review", "complaint"],
  ...["outcome", "reason", "decided_at"],
]);

export type ReviewText = {
  /** What became of the comment, when, and why. */
  readonly decision: readonly Line[];
  /** That a program and no person read it, and that no report started it. */
  readonly facts: readonly Line[];
  /** Where asking a person stands, or null for a state without words. */
  readonly complaint: Line | null;
  readonly redress: readonly Line[];
  /** False when a value has no words in this version, which then says so. */
  readonly complete: boolean;
};

/**
 * The sentences about a comment the review did not publish (moderation
 * protocol section 6). `unreviewable` is no finding: it names no rule and
 * says that nothing was found. A comment that is gone has no reach any
 * more, and nobody can look at it again.
 */
export function reviewText(statement: ReviewStatement): ReviewText {
  // Read as strings: a newer hub may send what the generated types do not name.
  const outcome: string = statement.review.outcome;
  const reason = statement.review.reason ?? null;
  const { complaint } = statement;
  const known = [
    onlyKnownMembers(statement, REVIEW_MEMBERS),
    onlyKnownMembers(statement.review, REVIEW_MEMBERS),
  ];
  const decision: Line[] = [];
  const facts: Line[] = [];
  const named = outcome === "held" || outcome === "rephrase" || outcome === "unreviewable";
  known.push(named);
  if (named) {
    const date = dateOf(statement.review.decided_at);
    decision.push({ id: "statements.review.unpublished", values: { outcome, date } });
    if (complaint.state !== "not_available") {
      decision.push({ id: "statements.review.reach", values: { outcome } });
    }
    if (outcome === "unreviewable") {
      decision.push({ id: "statements.review.notJudged" });
    } else if (reason !== null && isReason(reason)) {
      decision.push({ id: "statements.review.rule", values: { reason } }, { id: REASONS[reason] });
    } else {
      known.push(false);
    }
    facts.push({ id: "statements.review.automated", values: { outcome } });
  }
  const asked = askedText(complaint);
  known.push(asked !== null);
  return { decision, facts, complaint: asked, redress: REDRESS, complete: known.every(Boolean) };
}

/** Where asking a person to look at the comment stands: it is the one complaint about its review. */
function askedText(complaint: ComplaintState): Line | null {
  switch (complaint.state) {
    case "possible":
      return { id: "statements.review.askPossible" };
    case "lodged":
      return { id: "statements.review.asked", values: { date: dateOf(complaint.lodged_at) } };
    case "not_available":
      return { id: "statements.review.gone" };
    // An entry leaves the list once a person decided.
    case "decided":
      return null;
  }
  return null;
}

/** Where the complaint about `statement` stands. Nobody complains about a decision that staff took back. */
const complaintOf = (statement: Statement): ComplaintText | null =>
  statement.taken_back != null && statement.complaint.state === "not_available"
    ? { lines: [{ id: "statements.complaintTakenBack" }], reasons: null, after: [] }
    : complaintText(statement.complaint, statement.reversed_at ?? null);

/** That staff took the decision back by themselves, and why. */
const takenBack = ({ taken_back }: Statement): readonly Line[] =>
  taken_back == null
    ? []
    : [{ id: "statements.takenBack", values: { reasons: isolate(taken_back.reasons) } }];

/** What the review had decided before a person looked, or null for a value without words. */
function reviewedText({ outcome, reason, decided_at }: ReviewStatement["review"]): Line | null {
  const why = outcome === "unreviewable" ? outcome : (reason ?? "");
  if (why !== "unreviewable" && !isReason(why)) return null;
  return { id: "statements.review.before", values: { why, date: dateOf(decided_at) } };
}

/**
 * The sentences of `statement`. A value without words leaves its sentence
 * out and marks the text incomplete; it never stands for another value.
 *
 * A reversed removal (section 6, `reversed_at`) says first that it was
 * reversed and no longer applies, and the reasons of the staff if they took it
 * back by themselves. It does not say that others see the content:
 * its author may have deleted it, or another case may hold it, which the read
 * does not tell. Then it says what the decision was: what stays true keeps
 * its words, its reach turns
 * to the past, and its duration goes, since the reversal ended it. Photos
 * a removal delisted stay off, and the text says so. A comment has no
 * photos, so its statement says nothing of them, nor does one of a reversed
 * removal that kept them. A story names the time it was published, since the
 * text cannot show it, and is removed until its own end, whatever the hub's
 * null in `ends_at` says of the decision. A
 * removal of a story that had ended, or of other content that was gone, says
 * that it changed nothing, and has no reach and no duration. A
 * profile has no photos either. Its statement names each part that was
 * removed, or says that none was, and its owner can replace each at any time.
 * The page of an organisation or a project has none either, and no change of
 * its owners brings it back. A decision about its picture alone leaves the page
 * as it is, and it can have another one. Nor has a request to work together, whose removal
 * ends the writing for both sides. A warning for messages removed no message, and
 * its statement says so while it stands. It can have delisted their photos, as a
 * removal does.
 * A suspension of the author has a sentence of its own, with its end, which a
 * reversal or a moderator turns to the past, and another for what it rests on
 * while the decision stands: an earlier removal of illegal content, or
 * repeated breaches, with how many earlier removals counted. So has closing the account, with what it
 * rests on. Terrorist content says so. Until when the hub keeps a copy, and for
 * whom, stands with that and with a known picture of child abuse.
 */
export function statementText(statement: Statement): StatementText {
  // Read as strings: a newer hub may send what the generated types do not name.
  const reach: string = statement.reach;
  const ground: string | null = statement.ground ?? null;
  const startedBy: string = statement.started_by;
  const outcome: string = statement.outcome;
  const reversedAt = statement.reversed_at ?? null;
  const known: boolean[] = [onlyKnownMembers(statement, STATEMENT_MEMBERS)];
  const decision: Line[] = [];
  const facts: Line[] = [];

  // An appeal's decision: one sentence for each outcome.
  if (outcome === "appeal_upheld" || outcome === "appeal_rejected") {
    const id: MessageId =
      outcome === "appeal_upheld" ? "statements.appealUpheld" : "statements.appealRejected";
    decision.push({ id, values: { date: dateOf(statement.decided_at) } });
    if (statement.review != null) {
      const before = reviewedText(statement.review);
      known.push(before !== null);
      if (before !== null) decision.push(before);
    }
    known.push(startedBy === "appeal");
    if (startedBy === "appeal") facts.push({ id: "statements.startedByAppeal" });
    const complaint = complaintText(statement.complaint, reversedAt);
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

  if (outcome === "topic_removed") return topicText(statement, known.every(Boolean));
  if (outcome === "area_removed") return areaText(statement, known.every(Boolean));
  if (outcome === "marked_as_ad") return markText(statement, known.every(Boolean));

  const warned = outcome === "warned" && statement.content.kind === "messages";
  const at = warned ? "messages" : removedContent(statement);
  known.push(at !== null);
  known.push(["report", "scan", "order"].includes(startedBy));
  if (startedBy === "report") facts.push({ id: "statements.startedByReport" });
  if (startedBy === "scan") facts.push({ id: "statements.startedByScan" });
  if (startedBy === "order") facts.push(startedByOrder(statement));
  known.push((statement.orders ?? []).every(knownOrder));
  // Every other sentence of the decision speaks of the content at fault, so none
  // of them stands for a content without words or another outcome.
  if (at !== null) {
    const content = at;
    const parts: readonly string[] = statement.withheld_fields ?? [];
    const nothing = warned || statement.withheld_nothing === true;
    const removedSome = content === "profile" ? parts.length > 0 : !nothing;
    if (reversedAt !== null) {
      decision.push({ id: "statements.reversed", values: { date: dateOf(reversedAt), content } });
      decision.push(...takenBack(statement));
      if (removedSome) decision.push({ id: "statements.reversedPost", values: { content } });
    }
    const date = dateOf(statement.decided_at);
    if (content === "messages") {
      decision.push({ id: "statements.warned", values: { date } });
    } else if (content !== "profile") {
      const id = removedSome ? "statements.removed" : "statements.removedGone";
      decision.push({ id, values: { date, content } });
      const published = statement.published_at ?? null;
      if (content === "story" && published !== null) {
        decision.push({ id: "statements.storyPublished", values: { date: dateOf(published) } });
      }
    } else if (removedSome) {
      for (const field of parts) {
        const named = [
          "handle",
          "display_name",
          "bio",
          "goal",
          "links",
          "title",
          "legal_notice",
          "picture",
        ].includes(field);
        known.push(named);
        if (named) decision.push({ id: "statements.removedField", values: { date, field } });
      }
    } else {
      decision.push({ id: "statements.removedNothing", values: { date } });
    }
    known.push(reach === "platform");
    if (reach === "platform" && removedSome) {
      decision.push({
        id: reversedAt === null ? "statements.reachPlatform" : "statements.reachPlatformWas",
      });
    }
    const ends = statement.ends_at ?? null;
    if (reversedAt === null && removedSome) {
      decision.push(
        ends === null
          ? { id: content === "story" ? "statements.storyEnd" : "statements.noEnd" }
          : { id: "statements.endsAt", values: { date: dateOf(ends) } },
      );
    }
    const suspendedUntil = statement.suspended_until ?? null;
    const end = statement.suspension_end ?? null;
    if (suspendedUntil !== null && end !== null) {
      const [date, ended] = [dateOf(suspendedUntil), dateOf(end.ended_at)];
      const values = { date, ended, reasons: isolate(end.reasons) };
      decision.push({ id: "statements.suspensionEnded", values });
    } else if (suspendedUntil !== null) {
      decision.push({
        id: reversedAt === null ? "statements.suspendedUntil" : "statements.suspendedWas",
        values: { date: dateOf(suspendedUntil) },
      });
    }
    const count = statement.counted_removals ?? null;
    if (suspendedUntil !== null && reversedAt === null) {
      decision.push(
        count === null
          ? { id: "statements.priorWarning" }
          : { id: "statements.repeatedBreaches", values: { count } },
      );
    }
    const closed: string | null = statement.account_closed ?? null;
    if (closed !== null) {
      known.push(closed === "after_suspension" || closed === "grave");
      decision.push({
        id: reversedAt === null ? "statements.accountClosed" : "statements.accountClosedWas",
        values: { basis: closed },
      });
    }
    if (warned && reversedAt === null && suspendedUntil === null && closed === null) {
      decision.push({ id: "statements.warningCounts" });
    }
    const law = statement.law ?? null;
    const rule: string | null = statement.rule ?? null;
    if (ground === "illegal" && law !== null) {
      decision.push({ id: "statements.illegal", values: { law: isolate(law), content } });
      if (statement.terrorist) decision.push({ id: "statements.terrorist" });
    } else if (ground === "guideline" && rule !== null && isRule(rule)) {
      decision.push({ id: RULES[rule], values: { content } });
    } else {
      known.push(false);
    }
    facts.push({
      id: statement.automated ? "statements.automated" : "statements.byPerson",
      values: { content },
    });
    if (warned) {
      if (statement.media_delisted) {
        facts.push({ id: "statements.messagePhotosDelisted" });
        if (reversedAt !== null) facts.push({ id: "statements.messagePhotosStayOff" });
      }
    } else if (content !== "post" && content !== "story") {
      known.push(!statement.media_delisted);
      if (content === "profile" && removedSome && reversedAt === null && closed === null) {
        const handle = parts.includes("handle") ? "yes" : "no";
        facts.push({ id: "statements.profileWayBack", values: { handle } });
      }
      if (content === "organisation" && reversedAt === null) {
        facts.push({ id: "statements.organisationWayBack" });
      }
      if (content === "project" && reversedAt === null) {
        facts.push({ id: "statements.projectWayBack" });
      }
      if (content === "picture" && reversedAt === null && removedSome) {
        facts.push({ id: "statements.pictureWayBack" });
      }
      if (content === "request" && reversedAt === null && removedSome) {
        facts.push({ id: "statements.requestWayBack" });
      }
    } else {
      if (statement.media_delisted) {
        facts.push({ id: "statements.mediaDelisted" });
        if (reversedAt !== null) facts.push({ id: "statements.reversedMediaStaysOff" });
      } else if (reversedAt === null && removedSome) {
        facts.push({ id: "statements.mediaKept", values: { content } });
      }
      if (content === "story" && reversedAt === null) {
        facts.push({ id: "statements.storyNotShown" });
      }
    }
    const keptUntil = statement.kept_until ?? null;
    if (keptUntil !== null) {
      const ordered = (statement.orders ?? []).some(({ order }) => order.kind === "terrorist");
      // Without either, a list of known pictures of child abuse knew what was removed.
      const id = statement.terrorist || ordered ? "statements.kept" : "statements.keptMatch";
      facts.push({ id, values: { date: dateOf(keptUntil) } });
    }
  }
  const complaint = complaintOf(statement);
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

type StatementOrder = NonNullable<Statement["orders"]>[number];

/** Whether every value of an order has words in this version. */
const knownOrder = ({ order, ended }: StatementOrder) =>
  ["terrorist", "content"].includes(order.kind) &&
  [undefined, null, "withdrawn", "violation_found"].includes(ended);

/**
 * The sentences of an order of an authority that names the content: which it is
 * and what it rests on, for one of another country against terrorist content
 * that our own authority can examine it, and that it no longer holds.
 */
export function orderLines({ order, ended, ended_at }: StatementOrder): readonly Line[] {
  return [
    {
      id: "statements.order",
      values: {
        kind: order.kind,
        date: dateOf(order.received_at),
        authority: isolate(order.authority),
        country: order.country,
        reference: isolate(order.reference),
        law: isolate(order.legal_basis),
      },
    },
    ...(order.cross_border && order.kind === "terrorist" && ended == null
      ? [{ id: "statements.orderExamination" } as const]
      : []),
    ...(ended != null && ended_at != null
      ? [{ id: "statements.orderEnded", values: { ended, date: dateOf(ended_at) } } as const]
      : []),
  ];
}

/**
 * The sentences of a statement about a topic taken off a post, `whole` unless
 * it has members without words: that the post stays, and what the author can
 * do. The page shows which topic it was and the way to the post.
 */
const topicText = (statement: Statement, whole: boolean) =>
  stayingText(statement, whole && isTopic(statement.topic), "topic", {
    reversed: "statements.topicReversed",
    decided: "statements.topicRemoved",
    stays: "statements.topicStays",
  });

/** The same about a place, which the statement does not name once it left the list. */
const areaText = (statement: Statement, whole: boolean) =>
  stayingText(statement, whole, "area", {
    reversed: "statements.areaReversed",
    decided: "statements.areaRemoved",
    stays: "statements.areaStays",
  });

/** The same about the platform's mark on a post or a story that lacks its author's label. */
function markText(statement: Statement, whole: boolean): StatementText {
  const { kind } = statement.content;
  return stayingText(statement, whole && (kind === "post" || kind === "story"), kind, {
    reversed: "statements.markReversed",
    decided: "statements.markedAsAd",
    stays: "statements.markStays",
  });
}

/**
 * What started a case that an order opened. The statement names none when the
 * letter was forged, or the order was over before the decision.
 */
const startedByOrder = ({ orders }: Statement): Line =>
  (orders ?? []).length > 0
    ? { id: "statements.startedByOrder" }
    : { id: "statements.startedByLetter" };

/** The sentences of a statement about `content` of a post or a story that stays, `whole` unless a part has no words. */
function stayingText(
  statement: Statement,
  whole: boolean,
  content: string,
  words: Readonly<Record<"reversed" | "decided" | "stays", MessageId>>,
): StatementText {
  const reversedAt = statement.reversed_at ?? null;
  const rule = statement.rule ?? null;
  const complaint = complaintOf(statement);
  const known = [whole, complaint !== null, rule !== null];
  // Read as a string: a newer hub can say another word.
  const startedBy: string = statement.started_by;
  known.push(["report", "order"].includes(startedBy), statement.reach === "platform");
  return {
    decision: [
      ...(reversedAt === null
        ? []
        : [{ id: words.reversed, values: { date: dateOf(reversedAt), content } }]),
      ...takenBack(statement),
      { id: words.decided, values: { date: dateOf(statement.decided_at), content } },
      ...(reversedAt === null
        ? [{ id: words.stays, values: { content } }, { id: "statements.topicReach" } as const]
        : []),
      ...(rule === null ? [] : [{ id: RULES[rule], values: { content } }]),
    ],
    explanation: statement.explanation,
    facts: [
      startedBy === "order" ? startedByOrder(statement) : { id: "statements.startedByReport" },
      {
        id: statement.automated ? "statements.automated" : "statements.byPerson",
        values: { content },
      },
    ],
    complaint,
    redress: REDRESS,
    complete: known.every(Boolean),
  };
}

/** The sentences that speak of the reader's own content or complaint, as they stand about an organisation's. */
const IN_VOICE: Partial<Record<MessageId, MessageId>> = {
  "statements.removed": "statements.voice.removed",
  "statements.topicRemoved": "statements.voice.topicRemoved",
  "statements.areaRemoved": "statements.voice.areaRemoved",
  "statements.markedAsAd": "statements.voice.markedAsAd",
  "statements.removedGone": "statements.voice.removedGone",
  "statements.reversedPost": "statements.voice.reversed",
  "statements.requestWayBack": "statements.voice.requestWayBack",
  "statements.complaintNotAvailable": "statements.voice.complaintNotAvailable",
  "statements.complaintLodged": "statements.voice.complaintLodged",
  "statements.complaintUpheld": "statements.voice.complaintUpheld",
  "statements.complaintReversed": "statements.voice.complaintReversed",
  "statements.complaintFinal": "statements.voice.complaintFinal",
  "reports.unfounded": "reports.voice.unfounded",
  "reports.unfoundedLifted": "reports.voice.unfoundedLifted",
};

/** `lines` for the members of the organisation they are about. */
export const linesInVoice = (lines: readonly Line[]): readonly Line[] =>
  lines.map((line) => ({ ...line, id: IN_VOICE[line.id] ?? line.id }));

/** The same for a complaint: the members have one together. */
export const complaintInVoice = (complaint: ComplaintText | null): ComplaintText | null =>
  complaint && {
    ...complaint,
    lines: linesInVoice(complaint.lines),
    after: linesInVoice(complaint.after),
  };

/** `text` for the members of the organisation whose content it is about. */
export const inVoice = (text: StatementText): StatementText => ({
  ...text,
  decision: linesInVoice(text.decision),
  facts: linesInVoice(text.facts),
  complaint: complaintInVoice(text.complaint),
});
