import type { CollaborationTerms, TermsPart, VerifiedFigures } from "@whitespace/crypto";
import type { AccountApi, Outcome } from "../session/controller";
import type { PartDraft, PartMoney } from "./api";
import { readShown, type Shown } from "./TermsScreen";
import { samePart } from "./TermsText";
import { today } from "./termsDraft";

/** A part of the terms that hold, with how far it is. */
export type PartShown = {
  readonly part: TermsPart;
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
  /** Its drafts, the newest first. */
  readonly drafts: readonly PartDraft[];
  /** The numbers that the hub signed for the newest, `null` without a record. */
  readonly figures: VerifiedFigures | "unverified" | null;
};

export type PartsShown = {
  readonly shown: Shown;
  /** The version that holds, or `null` while none does. */
  readonly holds: number | null;
  /** Whether the hub is open for paid work. */
  readonly isOpen: boolean;
  /** In how many days a draft is answered. */
  readonly answerDays: number;
  readonly parts: readonly PartShown[];
};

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
    const { holds, side, versions } = read.value;
    const terms = versions.find(({ number }) => number === holds)?.terms ?? null;
    if ((stand.value.holds ?? null) !== holds) continue;
    const { verifyFigures } = api.collaborations;
    const parts = (terms?.parts ?? []).map((part, at): PartShown => {
      const { drafts = [], money = null } = stand.value.parts[at] ?? {};
      const author = terms?.accounts[part.by] ?? "";
      const [newest] = drafts;
      const record = newest?.figures_record ?? null;
      const asked = drafts.filter(({ answer }) => answer === "changes").length;
      return {
        part,
        payment: terms?.payment ?? null,
        at,
        isOwn: part.by === side,
        author,
        rounds: Math.max(0, (terms?.changeRounds ?? 0) - asked),
        money,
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
        isOpen: stand.value.paid_work_open,
        answerDays: terms?.answerDays ?? 0,
        parts,
      },
    };
  }
  return { ok: false, problem: { kind: "collaboration", code: "terms_changed" } };
}

/** Whether the last day of the part is over, so that nobody submits another draft. */
export const isLate = ({ part }: PartShown) => part.lastDay < today();

/** For how many days after its approval a draft keeps its part open. The hub has it as `DAYS_TO_PUBLISH`. */
const DAYS_TO_PUBLISH = 3;

/** Whether the newest draft still waits for its answer or was approved just now, which keeps the money. */
export function isHeldByDraft({ drafts: [newest] }: PartShown): boolean {
  if (newest === undefined) return false;
  if (newest.answer == null) return true;
  const until = (newest.answered_at ?? 0) + DAYS_TO_PUBLISH * 86_400;
  return newest.answer !== "changes" && until * 1000 > Date.now();
}

/** Whether its author can publish `draft`: the other side approved it, and it is not public. */
export const isApproved = ({ answer, live_at }: PartDraft): boolean =>
  (answer === "approved" || answer === "approved_by_silence") && live_at == null;

/** What names the part at `at` in every version of the terms: its words, and which one of several alike. */
export function partKey(request: string, parts: readonly PartShown[], at: number): string {
  const part = parts[at]?.part;
  const alike = parts.slice(0, at).filter((other) => part && samePart(other.part, part)).length;
  return JSON.stringify([request, part?.kind, part?.by, part?.lastDay, part?.shows, alike]);
}
