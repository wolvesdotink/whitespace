// A moderator's decision of a case, as pure functions: the body the form
// sends for what the moderator chose, what the question before it says,
// what the hub's refusal means for the form, and what the moderator was
// not shown of the post. The rules are those of section 4 of
// docs/protocol/moderation.md.

import {
  type ApiError,
  type ApiProblem,
  type components,
  knownCode,
  moderationProblemCodes,
} from "@whitespace/api-client";
import type { PostRead } from "@whitespace/crypto";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { refusalOf } from "../staff/refusal";
import { type CommentShown, type Kind, postParts } from "./words";

export type NewDecision = components["schemas"]["NewDecision"];
export type NewRemoval = components["schemas"]["NewRemoval"];
export type Outcome = components["schemas"]["Outcome"];
export type Ground = components["schemas"]["Ground"];
export type Rule = components["schemas"]["ReportCategory"];

/** The outcomes a report case offers. */
export const REPORT_OUTCOMES = ["no_action", "removed"] as const satisfies readonly Outcome[];
/** The outcomes an appeal case offers. */
export const APPEAL_OUTCOMES = [
  "appeal_upheld",
  "appeal_rejected",
] as const satisfies readonly Outcome[];
/** The outcomes, grounds and rules the form offers, in the protocol's order. */
export const OUTCOMES = REPORT_OUTCOMES;
export const GROUNDS = ["illegal", "guideline"] as const satisfies readonly Ground[];
export const RULES = [
  "violence_or_threat",
  "harassment",
  "hate",
  "sexual_content",
  "child_sexual_abuse",
  "self_harm",
  "fraud",
  "intellectual_property",
  "privacy",
  "spam",
  "other",
] as const satisfies readonly Rule[];

/**
 * The hub's limits of section 4, counted in characters (code points) as
 * the hub counts them. Neither the generated client nor
 * `@whitespace/crypto` exports them, so they live here, and the hub's
 * refusal with its pointer stays the last word.
 */
export const EXPLANATION_MAX = 2000;
export const LAW_MAX = 200;

/** What the moderator has chosen and typed so far. */
export interface Draft {
  readonly outcome: Outcome | null;
  readonly ground: Ground | null;
  readonly law: string;
  readonly rule: Rule | null;
  readonly delist: boolean;
  readonly explanation: string;
}

export const EMPTY_DRAFT: Draft = {
  outcome: null,
  ground: null,
  law: "",
  rule: null,
  delist: false,
  explanation: "",
};

/** A part of the form that a sentence can stand at. */
export type Field = "outcome" | "ground" | "law" | "rule" | "delist_media" | "explanation";

/** The sentence at each field, for the form's own check and for the hub's pointer alike. */
export const FIELD_ERRORS = {
  outcome: "decide.error.outcome",
  ground: "decide.error.ground",
  law: "decide.error.law",
  rule: "decide.error.rule",
  delist_media: "decide.error.delist_media",
  explanation: "decide.error.explanation",
} as const satisfies Record<Field, AdminMessageId>;

const CONTROL = /\p{Cc}/u;
const CONTROL_BUT_LINES = /[^\P{Cc}\n\t]/u;
const SEPARATOR = /[\u2028\u2029]/;

function fits(text: string, max: number): boolean {
  return text.trim() !== "" && [...text].length <= max;
}

/** Whether `text` keeps the rule of a decision's explanation, which a complaint's reasons share. */
export function explanationFits(text: string): boolean {
  return fits(text, EXPLANATION_MAX) && !CONTROL_BUT_LINES.test(text);
}

/** The outcomes the form offers for a case that `startedBy` started, or none for an unknown kind. */
export function caseOutcomesFor(startedBy: string, kind: string | null = null): readonly Outcome[] {
  if (startedBy === "appeal") return kind === "comment" ? APPEAL_OUTCOMES : [];
  if (startedBy === "report") return REPORT_OUTCOMES;
  return [];
}

/** Whether `outcome` is an appeal outcome, which takes only an explanation. */
function isAppealOutcome(outcome: string): boolean {
  return outcome === "appeal_upheld" || outcome === "appeal_rejected";
}

/** The hint that says what an appeal outcome does, as a message id, or `null` for a report outcome. */
export function outcomeHintOf(outcome: Outcome): AdminMessageId | null {
  if (outcome === "appeal_upheld") return "decide.outcome_appeal_upheld_hint";
  if (outcome === "appeal_rejected") return "decide.outcome_appeal_rejected_hint";
  return null;
}

/**
 * The body for `draft` on content of `kind`, holding only the members its
 * outcome and ground take, since the hub refuses a member that does not
 * belong: a comment has no media, so its removal never holds
 * `delist_media`. An appeal outcome takes only an explanation. Or the
 * fields that break a rule of section 4.
 */
export function bodyOf(
  draft: Draft,
  kind: Kind,
):
  | { readonly ok: true; readonly body: NewDecision }
  | { readonly ok: false; readonly fields: Field[] } {
  const fields: Field[] = [];
  const { outcome, ground, rule, law, explanation } = draft;
  if (outcome === null) fields.push("outcome");
  if (outcome === "removed" && ground === null) fields.push("ground");
  const lawOk = fits(law, LAW_MAX) && !CONTROL.test(law) && !SEPARATOR.test(law);
  if (outcome === "removed" && ground === "illegal" && !lawOk) fields.push("law");
  if (outcome === "removed" && ground === "guideline" && rule === null) fields.push("rule");
  if (!explanationFits(explanation)) fields.push("explanation");
  if (fields.length > 0 || outcome === null) return { ok: false, fields };
  if (isAppealOutcome(outcome)) return { ok: true, body: { outcome, explanation } };
  if (outcome === "no_action") return { ok: true, body: { outcome, explanation } };
  if (ground === "illegal") {
    const delist = kind === "post" ? { delist_media: draft.delist } : {};
    return { ok: true, body: { outcome, ground, law, ...delist, explanation } };
  }
  return { ok: true, body: { outcome, ground, rule, explanation } };
}

/**
 * The members of a removal for `draft` on content of `kind`, whatever
 * outcome it holds, as a reversal of a reporter's complaint sends them
 * (section 8.4), checked by the rules of a case's removal; or the fields
 * that break one.
 */
export function removalOf(
  draft: Draft,
  kind: Kind,
):
  | { readonly ok: true; readonly removal: NewRemoval }
  | { readonly ok: false; readonly fields: Field[] } {
  const checked = bodyOf({ ...draft, outcome: "removed" }, kind);
  if (!checked.ok) return checked;
  const { outcome: _removed, ...removal } = checked.body;
  return { ok: true, removal };
}

/** Formats an admin message, as `useText` does. */
export type Format = (id: AdminMessageId, values?: Record<string, string | number>) => string;

/** What the question before the decision on content of `kind` says: the decision in words, then that it is final. */
export function questionOf(t: Format, body: NewDecision, kind: Kind): string {
  const { outcome } = body;
  let decision: string;
  if (outcome === "appeal_upheld") {
    decision = t("decide.question_appeal_upheld", { kind });
  } else if (outcome === "appeal_rejected") {
    decision = t("decide.question_appeal_rejected", { kind });
  } else if (outcome === "no_action") {
    decision = t("decide.question_no_action", { kind });
  } else if (body.ground === "guideline") {
    decision = t("decide.question_guideline", {
      kind,
      rule: t(`category.${body.rule ?? "other"}`),
    });
  } else {
    decision = t(
      body.delist_media === true ? "decide.question_delist" : "decide.question_illegal",
      {
        kind,
      },
    );
  }
  return `${decision} ${t("decide.question_once")}`;
}

/** What the hub's answer to a decision means for its form, whose fields are `F`. */
export type Sent<F> =
  /** No answer, or one that is not the hub's: the hub may hold the decision, so a retry sends the same body. */
  | { readonly kind: "lost" }
  /** Decided before: by another moderator, or by this one otherwise. */
  | { readonly kind: "first" }
  /** `invalid_decision` with a pointer the form has a field for. */
  | { readonly kind: "field"; readonly field: F }
  /** Refused, with the sentence the form shows. `certain` means the first try did not stand, so a retry returns to editing. */
  | { readonly kind: "refused"; readonly refusal: AdminMessageId; readonly certain?: true };

/**
 * The meaning of `error` for a decision, given what `own` makes of the
 * hub's problems that are particular to the route.
 */
export function sentWith<F>(
  error: ApiError,
  own: (problem: ApiProblem) => Sent<F> | null,
): Sent<F> {
  // An answer that is no problem document of the hub (a gateway's timeout
  // page, a body that does not parse) says nothing of whether the hub
  // recorded the decision, so it counts as lost, as no answer does. So
  // does a server error with no code this mapping knows, such as the hub's
  // own timeout, which can come after the decision was recorded.
  if (error.kind === "network" || error.kind === "response") return { kind: "lost" };
  if (error.kind === "problem") {
    const meant = own(error);
    if (meant !== null) return meant;
    if (knownCode(error, moderationProblemCodes) === null && error.status >= 500) {
      return { kind: "lost" };
    }
  }
  return { kind: "refused", refusal: refusalOf(error) };
}

const POINTERS = new Map<string | null, Field>([
  ["/explanation", "explanation"],
  ["/ground", "ground"],
  ["/law", "law"],
  ["/rule", "rule"],
  ["/delist_media", "delist_media"],
]);

/** The field a refusal's pointer names, below `prefix`, or `null` for a pointer the form has no field for. */
export function fieldAt(pointer: string | null, prefix = ""): Field | null {
  if (pointer === null || !pointer.startsWith(prefix)) return null;
  return POINTERS.get(pointer.slice(prefix.length)) ?? null;
}

/** What the hub's answer to a case's decision means. `case_closed` is a decision made first. */
export function sentOf(error: ApiError): Sent<Field> {
  return sentWith(error, (problem) => {
    if (problem.is("case_closed")) return { kind: "first" };
    if (problem.is("cannot_publish"))
      return { kind: "refused", refusal: "decide.cannot_publish", certain: true };
    if (!problem.is("invalid_decision")) return null;
    const field = fieldAt(problem.read().pointer);
    return field === null ? null : { kind: "field", field };
  });
}

/**
 * What the moderator decides without having seen here, as one message
 * with its values, or `null` when the post verified and every part of it
 * showed. `seen` counts the images that showed in this visit of the case;
 * one that failed to show counts as not seen.
 */
export function unseenOf(t: Format, post: PostRead, seen: number): string | null {
  if (post.kind !== "verified") return t("decide.unseen_post");
  const { images, unsupported } = postParts(post.post.blocks);
  const unseen = Math.max(images - seen, 0);
  if (unseen === 0 && unsupported === 0) return null;
  return t("decide.unseen_parts", { images: unseen, parts: unsupported });
}

/**
 * What the moderator decides without having read here on a comment's
 * case, and why, or `null` when the comment shows, and while the read
 * runs. A removal may still be sent, as for a post the page could not
 * show: the reports may suffice.
 */
export function commentUnseenOf(t: Format, shown: CommentShown | null): string | null {
  return shown === null || shown.kind === "text"
    ? null
    : t("decide.unseen_comment", { reason: shown.kind });
}
