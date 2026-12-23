import type { CollaborationTerms, TermsPart, TermsSide } from "@whitespace/crypto";
import { graphemes } from "@whitespace/ui";
import { constructText } from "../session/controller";
import type { TermsInput } from "./api";
import { samePart } from "./TermsText";

const DAY = 86_400_000;

/**
 * What the sides may agree on (collaborations protocol, section 6, and the
 * module's README). The hub checks it all again and has the last word.
 */
export const LIMITS = {
  answerDays: [3, 14],
  changeRounds: [0, 5],
  publicDays: [0, 365],
  /** How far ahead a last day may lie. */
  days: [0, 366],
  title: 60,
  agreed: 2000,
  note: 500,
  part: 500,
  parts: 10,
} as const;

export type PartDraft = Pick<TermsPart, "kind" | "by" | "shows"> & {
  /** Tells the parts of one draft apart. */
  readonly key: number;
  /** In how many days it goes live, as typed. */
  readonly days: string;
  /** The day that came of it, which stays when midnight passes. */
  readonly lastDay: number | null;
};

/** A version of the terms while somebody writes it. Numbers are the text of their fields. */
export type TermsDraft = {
  /** The number of the version it began with, 0 without one. */
  readonly base: number;
  readonly title: string;
  readonly owner: TermsSide;
  readonly answerDays: string;
  readonly changeRounds: string;
  readonly publicDays: string;
  readonly figures: boolean;
  readonly agreed: string;
  readonly note: string;
  readonly parts: readonly PartDraft[];
};

/** Today as the terms count days: in UTC, since 1970-01-01. */
export const today = () => Math.floor(Date.now() / DAY);

/** When `day` ends, which is at midnight in UTC, wherever the reader is. */
export const endOf = (day: number) => new Date((day + 1) * DAY);

export const newPart = (key: number, by: TermsSide): PartDraft => ({
  key,
  kind: "post",
  by,
  shows: "",
  days: "",
  lastDay: null,
});

/** A draft that begins with the words of `terms`, or with those of the request. */
export function draftOf(terms: CollaborationTerms | null, title: string, side: TermsSide) {
  const now = today();
  const draft: TermsDraft = {
    base: terms?.number ?? 0,
    title: terms?.title ?? title,
    owner: terms?.owner ?? "first",
    answerDays: String(terms?.answerDays ?? 7),
    changeRounds: String(terms?.changeRounds ?? 2),
    publicDays: String(terms?.publicDays ?? 90),
    figures: terms?.sharesFigures ?? true,
    agreed: terms?.agreed ?? "",
    note: "",
    parts: terms?.parts.map((part, key) => ({
      ...part,
      key,
      days: part.lastDay < now ? "" : String(part.lastDay - now),
    })) ?? [newPart(0, side)],
  };
  return draft;
}

/** The day that `text`, a number of days from now, means, or `null`. */
export function dayIn(text: string): number | null {
  const days = numberIn(text, LIMITS.days);
  return days === null ? null : today() + days;
}

/** The whole number in `text`, or `null` if it is none or outside of `range`. */
export function numberIn(text: string, [least, most]: readonly [number, number]): number | null {
  const number = /^\d{1,3}$/.test(text.trim()) ? Number(text) : null;
  return number !== null && number >= least && number <= most ? number : null;
}

export const isTooLong = (text: string, most: number) =>
  graphemes(constructText(text)).length > most;

/** Whether the last day of `part` has passed, and it is no part that `held`, the terms that hold, has as it is. */
export function isLate({ lastDay, ...part }: PartDraft, held: CollaborationTerms | null): boolean {
  if (lastDay === null || lastDay >= today()) return false;
  const kept = { ...part, lastDay, shows: constructText(part.shows) };
  return !held?.parts.some((other) => samePart(kept, other));
}

/**
 * What the hub takes for `draft` as version `number`, or `null` while
 * something is missing or outside its limits. `held` are the terms that hold:
 * a part of theirs may stay after its last day, and their owner stays.
 */
export function inputOf(
  draft: TermsDraft,
  number: number,
  held: CollaborationTerms | null,
): TermsInput | null {
  const hasPost = draft.parts.some(({ kind }) => kind === "post");
  const answerDays = numberIn(draft.answerDays, LIMITS.answerDays);
  const changeRounds = numberIn(draft.changeRounds, LIMITS.changeRounds);
  // The days say nothing about a story, so the form does not ask for them.
  const publicDays = hasPost ? numberIn(draft.publicDays, LIMITS.publicDays) : 0;
  if (answerDays === null || changeRounds === null || publicDays === null) return null;
  const { title, agreed, note } = draft;
  if (constructText(title) === "" || isTooLong(title, LIMITS.title)) return null;
  if (isTooLong(agreed, LIMITS.agreed) || isTooLong(note, LIMITS.note)) return null;
  const parts: TermsInput["parts"] = [];
  for (const part of draft.parts) {
    const { kind, by, shows, lastDay } = part;
    if (constructText(shows) === "" || isTooLong(shows, LIMITS.part)) return null;
    if (lastDay === null || isLate(part, held)) return null;
    parts.push({ kind, by, last_day: lastDay, shows });
  }
  return {
    number,
    owner: held?.owner ?? draft.owner,
    answer_days: answerDays,
    change_rounds: changeRounds,
    public_days: publicDays,
    shares_figures: draft.figures,
    title,
    agreed,
    parts,
    note,
  };
}
