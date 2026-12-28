// What the page of an objection says about its part and what it sends, as pure
// functions of the hub's answers. An answer to a draft is taken as a string,
// since a newer hub can send one this version has no words for.

import type { ApiError, components } from "@whitespace/api-client";
import {
  type CollaborationTerms,
  fromBase64,
  type TermsPart,
  type WhitespaceCrypto,
} from "@whitespace/crypto";
import type { IntlShape } from "react-intl";
import { fits, type Sent, sentWith } from "../moderation/decision";
import { when } from "../moderation/words";

export type ObjectionCase = components["schemas"]["CollaborationObjectionCase"];
export type Outcome = components["schemas"]["CollaborationOutcome"];
export type ObjectionMonth = components["schemas"]["CollaborationObjectionMonth"];
type ObjectionDraft = ObjectionCase["drafts"][number];

/** The terms that hold and the part of them that the objection is about. */
export interface Agreed {
  readonly terms: CollaborationTerms;
  /** `null` for a part that stands in them no more. */
  readonly part: TermsPart | null;
}

/** What the exact bytes of the terms in `view` say, or `null` without any this version can read. */
export function agreedIn(crypto: WhitespaceCrypto, view: ObjectionCase): Agreed | null {
  if (view.terms == null) return null;
  try {
    const terms = crypto.readTerms(fromBase64(view.terms.terms));
    if (terms.requestText !== view.request) return null;
    return { terms, part: view.index == null ? null : (terms.parts[view.index] ?? null) };
  } catch {
    return null;
  }
}

/** The account of the side that paid and of the one that delivers, `null` for one that was deleted. */
export function sidesOf({ payer, first, second }: ObjectionCase) {
  const [pays, delivers] = payer === "first" ? [first, second] : [second, first];
  return { pays: pays ?? null, delivers: delivers ?? null };
}

/** Where the money stands: decided, gone back by itself, or until when somebody can decide. */
export function stateOf(intl: IntlShape, { objection, can_decide }: ObjectionCase): string {
  const { answer_by, decide_by, decision } = objection;
  if (decision != null) {
    const { outcome, decided_at } = decision;
    return intl.formatMessage(
      { id: "objections.decided" },
      { outcome, date: when(intl, decided_at) },
    );
  }
  if (decide_by == null) return intl.formatMessage({ id: "objections.over" });
  return intl.formatMessage(
    { id: can_decide ? "objections.decide_by" : "objections.answer_first" },
    { until: when(intl, answer_by), date: when(intl, decide_by) },
  );
}

/** What the other side made of a draft, and until when it can say so. */
export function answerTo(intl: IntlShape, { draft }: ObjectionDraft): string {
  return intl.formatMessage(
    { id: "objections.draft_answer" },
    {
      answer: draft.answer ?? "none",
      date: when(intl, draft.answered_at ?? draft.answer_by),
    },
  );
}

/** How a draft went live: the hub names one time for both where it withheld it from the start. */
export const liveOf = ({ draft }: ObjectionDraft) =>
  draft.gone_at != null && draft.gone_at === draft.live_at
    ? "objections.draft_withheld"
    : "objections.draft_live";

/** The post that a part became, also if it is gone by now, or `null`. A story keeps its words here. */
export function livePostOf({ drafts }: ObjectionCase, agreed: Agreed | null): string | null {
  const live = drafts.find(({ draft }) => draft.live_at != null);
  if (live === undefined || live.story != null || agreed?.part?.kind === "story") return null;
  return live.draft.id;
}

/** Which words of a draft the hub has, and what of it this page cannot show. */
export function shownOf(
  draft: ObjectionDraft,
  livePost: string | null,
):
  | "objections.draft_is_post"
  | "objections.draft_gone"
  | "objections.draft_story"
  | "objections.draft_unseen" {
  if (draft.draft.id === livePost) return "objections.draft_is_post";
  if (draft.words == null) return "objections.draft_gone";
  return draft.draft.live_at == null ? "objections.draft_unseen" : "objections.draft_story";
}

/** How long the hub lets the reason be, and in how many lines. */
const LONGEST_REASON = 2000;
const MOST_BREAKS = 60;

/** Whether the hub takes `reason`. Its `invalid_note` stays the last word. */
export const reasonFits = (reason: string): boolean =>
  fits(reason, LONGEST_REASON) && reason.trim().split("\n").length <= MOST_BREAKS + 1;

/** What the hub's answer to a decision means: `first` once nobody can decide any more. */
export function sentOf(error: ApiError): Sent<"reason"> {
  return sentWith(error, (problem) => {
    if (problem.is("objection_closed")) return { kind: "first" };
    if (problem.is("invalid_note")) return { kind: "field", field: "reason" };
    if (problem.is("objection_not_found"))
      return { kind: "refused", refusal: "objections.not_found", certain: true };
    return problem.is("objection_waits")
      ? { kind: "refused", refusal: "objections.waits", certain: true }
      : null;
  });
}
