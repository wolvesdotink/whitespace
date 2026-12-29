import type {
  CollaborationTerms,
  TermsPart,
  TermsRead,
  TermsSide,
  TermsVersion,
  VerifiedFigures,
} from "@whitespace/crypto";
import type { AccountApi, Outcome } from "../session/controller";
import type { PartDraft, PartMoney, Partnership, PartnershipMonth, PartObjection } from "./api";
import { readShown, type Shown } from "./TermsScreen";
import { sameWords } from "./TermsText";
import { today } from "./termsDraft";

/** A part of the terms that hold, with how far it is. */
export type PartShown = {
  readonly part: TermsPart;
  /** The last day that counts, in days since 1970: the bank of whoever paid can move the one in the terms. */
  readonly lastDay: number;
  /** Who pays for the parts with a price. */
  readonly payment: CollaborationTerms["payment"];
  /** Its place in the terms that hold, from 0. */
  readonly at: number;
  /** Whether the side that reads delivers it. */
  readonly isOwn: boolean;
  /** The account of the side that delivers it, hex. */
  readonly author: string;
  /** How many more times the terms let the other side ask for changes. */
  readonly rounds: number;
  /** Where its money is, or `null` without a price. */
  readonly money: PartMoney | null;
  /** What the hub calls it, or `null` without a price. */
  readonly key: string | null;
  /** Until when the side that reads can object to it once it is live, in seconds, otherwise `null`. */
  readonly objectUntil: number | null;
  readonly objection: PartObjection | null;
  /** Its drafts, the newest first. */
  readonly drafts: readonly PartDraft[];
  /** The numbers that the hub signed for the newest, `null` without a record. */
  readonly figures: VerifiedFigures | "unverified" | null;
};

/** A paid month of a partnership, to which the side that pays can object as to a part. */
export type MonthShown = Omit<
  PartShown,
  "part" | "lastDay" | "payment" | "at" | "author" | "figures"
> & {
  readonly month: PartnershipMonth;
};

export type PartnershipShown = {
  /** Where it stands, by the hub's word. */
  readonly stand: Partnership;
  readonly terms: CollaborationTerms & Pick<Monthly, "monthly" | "payment">;
  /** Whether the side that reads pays for it. */
  readonly isPayer: boolean;
  readonly months: readonly MonthShown[];
};

type Monthly = { [K in "monthly" | "payment"]: NonNullable<CollaborationTerms[K]> };

export type PartsShown = {
  readonly shown: Shown;
  /** The version that holds, or `null` while none does. */
  readonly holds: number | null;
  /**
   * Whether only the hub says that the reader's own organisation signed that
   * version, because the account that signed is deleted. The hub could make that
   * up, so nothing here gives anything away until somebody signs again.
   */
  readonly isUnproven: boolean;
  /** The sides whose signature of them nobody can check, because the account that signed is deleted. */
  readonly signersGone: readonly TermsSide[];
  /**
   * Who signed that version for each side, and the date of the signer's way back
   * by mail while readers have to be told of it. `null` while none holds. Every
   * page that acts on the terms draws `SignersCameBack`.
   */
  readonly signed: Pick<TermsVersion, "signers" | "cameBackAt"> | null;
  /** Whether the hub is open for paid work. */
  readonly isOpen: boolean;
  /** In how many days a draft is answered. */
  readonly answerDays: number;
  /** None for a partnership: what a month owes is no part to submit a draft for. */
  readonly parts: readonly PartShown[];
  /** The partnership whose terms hold, or `null` if they are of parts. */
  readonly partnership: PartnershipShown | null;
};

export const SIDES = ["first", "second"] as const;
const otherOf = (side: TermsSide) => (side === "first" ? "second" : "first");

/** The version that stands on the hub's word for the reader's own organisation, if it is newer than what holds. */
export function unprovenOf({ holds, side, versions }: TermsRead): number | null {
  const isIt = ({ number, signatures }: TermsVersion) =>
    number > (holds ?? 0) &&
    signatures[side] === "gone" &&
    signatures[otherOf(side)] === "verified";
  const numbers = versions.filter(isIt).map(({ number }) => number);
  return numbers.length === 0 ? null : Math.max(...numbers);
}

/**
 * The parts of the version that holds, as this device verified it, with where
 * the hub says each stands. If the hub speaks of another version, somebody
 * signed one between the two answers, and the terms are read once more.
 */
export async function readParts(
  api: AccountApi,
  request: string,
  organisation: string | null,
): Promise<Outcome<PartsShown>> {
  for (let tries = 0; tries < 2; tries += 1) {
    const [read, stand] = await Promise.all([
      readShown(api, request, organisation),
      api.collaborations.of(organisation).readParts(request),
    ]);
    if (!read.ok) return read;
    if (!stand.ok) return stand;
    const { side, versions } = read.value;
    const unproven = unprovenOf(read.value);
    const holds = unproven ?? read.value.holds;
    const held = versions.find(({ number }) => number === holds) ?? null;
    const terms = held?.terms ?? null;
    const agreed = versions.find(({ number }) => number === stand.value.holds);
    if (agreed?.signatures.first === "gone" && agreed.signatures.second === "gone")
      return { ok: false, problem: { kind: "collaboration", code: "signers_gone" } };
    if ((stand.value.holds ?? null) !== holds) continue;
    const { verifyFigures } = api.collaborations;
    let partnership: PartnershipShown | null = null;
    if (terms !== null && terms.monthly !== null && terms.payment !== null) {
      const { monthly, payment } = terms;
      const now = await api.collaborations.of(organisation).readPartnership(request);
      if (!now.ok) return now;
      if (now.value.holds !== holds) continue;
      const isPayer = payment.payer === side;
      const months = now.value.months.map((month) => monthOf(month, isPayer));
      partnership = { stand: now.value, terms: { ...terms, monthly, payment }, isPayer, months };
    }
    const parts = (partnership === null ? (terms?.parts ?? []) : []).map((part, at): PartShown => {
      const {
        drafts = [],
        money = null,
        key = null,
        object_until: objectUntil = null,
        objection = null,
        last_day: moved = null,
      } = stand.value.parts[at] ?? {};
      const author = terms?.accounts[part.by] ?? "";
      const [newest] = drafts;
      const record = newest?.figures_record ?? null;
      const asked = drafts.filter(({ answer }) => answer === "changes").length;
      return {
        part,
        lastDay: moved ?? part.lastDay,
        payment: terms?.payment ?? null,
        at,
        isOwn: part.by === side,
        author,
        rounds: Math.max(0, (terms?.changeRounds ?? 0) - asked),
        money,
        key,
        objectUntil,
        objection,
        drafts,
        figures:
          newest === undefined || record === null
            ? null
            : (verifyFigures({ draft: newest.id, author, record }) ?? "unverified"),
      };
    });
    return {
      ok: true,
      value: {
        shown: read.value,
        holds,
        isUnproven: unproven !== null,
        signersGone: SIDES.filter((of) => held?.signatures[of] === "gone"),
        signed: held,
        isOpen: stand.value.paid_work_open,
        answerDays: terms?.answerDays ?? 0,
        parts,
        partnership,
      },
    };
  }
  return { ok: false, problem: { kind: "collaboration", code: "terms_changed" } };
}

const monthOf = (month: PartnershipMonth, isPayer: boolean): MonthShown => ({
  month,
  isOwn: !isPayer,
  money: month.money,
  key: month.id,
  objectUntil: isPayer ? (month.confirm_by ?? null) : null,
  objection: month.objection ?? null,
  rounds: 0,
  drafts: [],
});

/**
 * Whether the other side is a person whose account is deleted. Whoever signed
 * for an organisation can go without it.
 */
export function isOtherDeleted({ shown: { side, organisations }, signersGone }: PartsShown) {
  const other = otherOf(side);
  return signersGone.includes(other) && !organisations[other];
}

/** Whether somebody is there whom the reader can pay by terms that their side really signed. */
export const canBePaid = (read: PartsShown) =>
  !read.isUnproven && !isOtherDeleted(read) && isThere(read.shown);

/** Whether the other side has a name. The hub hides the drafts of an account that is gone. */
export const isThere = ({ other }: Shown) =>
  other !== null && (other.page?.name != null || other.byline.kind === "profile");

/** Whether `month` is over. The hub knows its end a few minutes after the payment. */
export const isMonthOver = ({ ends_at }: PartnershipMonth) =>
  ends_at != null && ends_at * 1000 <= Date.now();

/** Whether the last day of the part is over, so that nobody submits another draft. */
export const isLate = ({ lastDay }: PartShown) => lastDay < today();

/** For how many days after its approval a draft keeps its part open. The hub has it as `DAYS_TO_PUBLISH`. */
const DAYS_TO_PUBLISH = 3;

/** Whether the newest draft still waits for its answer or was approved just now, which keeps the money. */
export function isHeldByDraft({ drafts: [newest] }: PartShown): boolean {
  if (newest === undefined) return false;
  if (newest.answer == null) return true;
  const until = (newest.answered_at ?? 0) + DAYS_TO_PUBLISH * 86_400;
  return newest.answer !== "changes" && until * 1000 > Date.now();
}

/**
 * Whether the side that reads paid for the part and can object to it: to one
 * that is live, for as long as the hub says, or to a draft that waits, once it
 * can ask for no more changes.
 */
export function mayObject({
  isOwn,
  money,
  objectUntil,
  rounds,
  drafts,
}: PartShown | MonthShown): boolean {
  if (objectUntil !== null) return objectUntil * 1000 > Date.now();
  const [newest] = drafts;
  const isWaiting = newest !== undefined && newest.answer == null && newest.live_at == null;
  return !isOwn && (money === "paid" || money === "disputed") && rounds === 0 && isWaiting;
}

/** Whether the side that reads delivers the part and can still answer the objection to it. */
export const mayAnswer = ({ isOwn, money, objection }: PartShown | MonthShown): boolean =>
  isOwn &&
  money === "objected" &&
  objection !== null &&
  objection.stated_at == null &&
  objection.answer_by * 1000 > Date.now();

/** Whether its author can publish `draft`: the other side approved it, and it is not public. */
export const isApproved = ({ answer, live_at }: PartDraft): boolean =>
  (answer === "approved" || answer === "approved_by_silence") && live_at == null;

/** What names the part at `at` in every version of the terms: its words, and which one of several alike. */
export function partKey(
  request: string,
  parts: readonly Pick<PartShown, "part">[],
  at: number,
): string {
  const part = parts[at]?.part;
  const alike = parts.slice(0, at).filter((other) => part && sameWords(other.part, part)).length;
  return JSON.stringify([request, part?.kind, part?.by, part?.lastDay, part?.shows, alike]);
}
