import type { CollaborationTerms, TermsPart, TermsSide } from "@whitespace/crypto";
import { graphemes } from "@whitespace/ui";
import type { IntlShape } from "react-intl";
import { centsOf, typed } from "../money/amount";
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
  objection: 2000,
  part: 500,
  parts: 10,
  /** In euro cents. */
  price: [1000, 200_000],
} as const;

export type PartDraft = Pick<TermsPart, "kind" | "by" | "shows"> & {
  /** Tells the parts of one draft apart. */
  readonly key: number;
  /** In how many days it goes live, as typed. */
  readonly days: string;
  /** The day that came of it, which stays when midnight passes. */
  readonly lastDay: number | null;
  /** In euros, as typed. Says nothing in a part of the side that pays. */
  readonly price: string;
};

/** What makes a draft a partnership. It stays with the draft while that is about parts. */
type MonthlyDraft = {
  readonly isMonthly: boolean;
  /** What each month costs in euros, as typed. */
  readonly fee: string;
  /** In how many days the last month begins at the latest, as typed. */
  readonly lastDays: string;
  /** The day that came of it, `null` for no end, and `undefined` while it is none. */
  readonly lastStart: number | null | undefined;
};

/** A version of the terms while somebody writes it. Numbers are the text of their fields. */
export type TermsDraft = MonthlyDraft & {
  /** The number of the version it began with, 0 without one. */
  readonly base: number;
  readonly title: string;
  readonly owner: TermsSide;
  /** Who pays for the parts with a price or for each month, `null` if no side is an organisation. */
  readonly payer: TermsSide | null;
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

export const newPart = (key: number, by: TermsSide): PartDraft => ({
  key,
  kind: "post",
  by,
  shows: "",
  days: "",
  lastDay: null,
  price: "",
});

/**
 * A draft that begins with the words of `terms`, or with those of the request.
 * One of `payers`, the sides that are organisations, pays: the other side
 * than the one that writes, if both can.
 */
export function draftOf(
  terms: CollaborationTerms | null,
  title: string,
  side: TermsSide,
  payers: readonly TermsSide[],
  intl: IntlShape,
) {
  const now = today();
  const { fee = null, lastStart = null } = terms?.monthly ?? {};
  const inDays = (day: number | null) => (day === null || day < now ? "" : String(day - now));
  const draft: TermsDraft = {
    isMonthly: fee !== null,
    fee: fee === null ? "" : typed(intl, fee),
    lastDays: inDays(lastStart),
    lastStart,
    base: terms?.number ?? 0,
    title: terms?.title ?? title,
    owner: terms?.owner ?? "first",
    payer: terms?.payment?.payer ?? payers.find((payer) => payer !== side) ?? payers[0] ?? null,
    // A partnership has neither, and says 0.
    answerDays: String(terms?.answerDays || 7),
    changeRounds: String(fee === null ? (terms?.changeRounds ?? 2) : 2),
    publicDays: String(terms?.publicDays ?? 90),
    figures: terms?.sharesFigures ?? true,
    agreed: terms?.agreed ?? "",
    note: "",
    parts: terms?.parts.map((part, key) => ({
      ...part,
      key,
      days: inDays(part.lastDay),
      price: part.price === null ? "" : typed(intl, part.price),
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

/**
 * What `payer` pays for the part, in euro cents: `null` without a price, and
 * `undefined` while what is typed is none that the hub takes.
 */
export function priceOf(
  { by, price }: Pick<PartDraft, "by" | "price">,
  payer: TermsSide | null,
): number | null | undefined {
  return payer === null || by === payer || price.trim() === "" ? null : centsIn(price);
}

/** The euro cents in `text`, or `undefined` if the hub takes no such price or fee. */
export function centsIn(text: string): number | undefined {
  const cents = centsOf(text);
  const [least, most] = LIMITS.price;
  return cents !== null && cents >= least && cents <= most ? cents : undefined;
}

/** Whether no month could begin any more, and `held`, the terms that hold, does not say so already. */
export const startsLate = (
  { lastStart }: Pick<TermsDraft, "lastStart">,
  held: CollaborationTerms | null,
) => lastStart != null && lastStart < today() && lastStart !== held?.monthly?.lastStart;

/** Whether the last day of `part` has passed, and it is no part that `held`, the terms that hold, has as it is. */
export function isLate(
  { lastDay, ...part }: PartDraft,
  payer: TermsSide | null,
  held: CollaborationTerms | null,
): boolean {
  if (lastDay === null || lastDay >= today()) return false;
  const price = priceOf(part, payer) ?? null;
  const kept = { ...part, lastDay, shows: constructText(part.shows), price };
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
  if (draft.isMonthly) return monthlyInputOf(draft, number, held);
  const hasPost = draft.parts.some(({ kind }) => kind === "post");
  const answerDays = numberIn(draft.answerDays, LIMITS.answerDays);
  const changeRounds = numberIn(draft.changeRounds, LIMITS.changeRounds);
  // The days say nothing about a story, so the form does not ask for them.
  const publicDays = hasPost ? numberIn(draft.publicDays, LIMITS.publicDays) : 0;
  if (answerDays === null || changeRounds === null || publicDays === null) return null;
  if (!areWordsTaken(draft)) return null;
  const { title, agreed, note } = draft;
  const parts: TermsInput["parts"] = [];
  for (const part of draft.parts) {
    const { kind, by, shows, lastDay } = part;
    if (constructText(shows) === "" || isTooLong(shows, LIMITS.part)) return null;
    const price = priceOf(part, draft.payer);
    if (lastDay === null || price === undefined || isLate(part, draft.payer, held)) return null;
    parts.push({ kind, by, last_day: lastDay, shows, ...(price !== null && { price }) });
  }
  const isPaid = parts.some(({ price }) => price !== undefined);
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
    ...(isPaid && { payer: draft.payer }),
    note,
  };
}

/** Whether the hub takes the title, what else is agreed and the note. */
const areWordsTaken = ({ title, agreed, note }: TermsDraft) =>
  constructText(title) !== "" &&
  !isTooLong(title, LIMITS.title) &&
  !isTooLong(agreed, LIMITS.agreed) &&
  !isTooLong(note, LIMITS.note);

/**
 * The same for a partnership. What only drafts and a project need is 0 there,
 * or the side that pays (collaborations protocol, section 5.7). Nobody shares
 * numbers in one, since the hub has them for a part alone.
 */
function monthlyInputOf(
  draft: TermsDraft,
  number: number,
  held: CollaborationTerms | null,
): TermsInput | null {
  const { payer, lastStart, title, agreed, note } = draft;
  const fee = centsIn(draft.fee);
  const hasPost = draft.parts.some(({ kind }) => kind === "post");
  const publicDays = hasPost ? numberIn(draft.publicDays, LIMITS.publicDays) : 0;
  if (payer === null || fee === undefined || publicDays === null) return null;
  if (lastStart === undefined || startsLate(draft, held) || !areWordsTaken(draft)) return null;
  const isPartTaken = ({ shows }: PartDraft) =>
    constructText(shows) !== "" && !isTooLong(shows, LIMITS.part);
  if (!draft.parts.every(isPartTaken)) return null;
  const by = payer === "first" ? "second" : "first";
  return {
    number,
    owner: payer,
    answer_days: 0,
    change_rounds: 0,
    public_days: publicDays,
    shares_figures: false,
    title,
    agreed,
    parts: draft.parts.map(({ kind, shows }) => ({ kind, by, last_day: 0, shows })),
    payer,
    monthly: { fee, ...(lastStart !== null && { last_start: lastStart }) },
    note,
  };
}

/**
 * The prices in `terms`, in euro cents, that nobody finds in `input`: there
 * that side gets no such price, or somebody else pays. The fee of a
 * partnership is one.
 */
export function pricesBeyond(
  { parts, payment, monthly }: CollaborationTerms,
  input: TermsInput,
): number[] {
  if (monthly !== null) return input.monthly?.fee === monthly.fee ? [] : [monthly.fee];
  const left = payment?.payer === input.payer ? [...input.parts] : [];
  return parts.flatMap(({ by, price }) => {
    if (price === null) return [];
    const found = left.findIndex((part) => part.by === by && part.price === price);
    if (found >= 0) left.splice(found, 1);
    return found < 0 ? [price] : [];
  });
}
