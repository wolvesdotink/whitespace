// Making a new key for the account on this device (identity protocol section
// 6.5), by a passkey or by new recovery words: what each result means for the
// person, and what became of the change this device sent, for as long as the
// person has not read it.

import type { KeyFrom, PreparationResult, ReplaceRootKeyResult } from "@whitespace/crypto";
import { MESSAGES_OFFERED } from "../messages/offered";
import { HeldWords } from "../onboarding/heldWords";
import type { Passkey } from "../passkeys/passkeys";
import type { AccountApi } from "../session/controller";
import { type Problem, problemOf, problemOfOwnKey, problemOfSignIn } from "../session/problems";
import { type Device, type Replacements, replacedId } from "./devices";

export const REPLACE_PATH = "/new-recovery-words";

/**
 * What opens the account, after this device stored a change. `byPasskey`: the
 * new key came with no words, so there is no paper and the passkeys that the
 * person chose open it. The words below are then the passkeys. `addressUnread`:
 * the new key said nothing of the account's email address, if it has one.
 */
export type Settled = { readonly byPasskey?: true; readonly addressUnread?: true } /**
 * The new ones. `at` is when this device's change was signed, or `null` if
 * nobody here read it. `behind`: as far as the app knows, the old ones open
 * some backup of the messages too.
 */ & (
  | { readonly kind: "replaced"; readonly at: number | null; readonly behind?: true }
  /** The old ones: the hub can no longer record the change. */
  | { readonly kind: "expired" }
  /** Neither: another device replaced the words, or another window that is done. */
  | { readonly kind: "elsewhere" }
  /** Another window of this browser replaces the words. This one sent nothing. */
  | { readonly kind: "other_window" }
  /** Nobody knows yet. `problem` is why there is no answer, if the app knows. */
  | { readonly kind: "waiting"; readonly problem: Problem | null }
  /** Nobody knows, and the hub did not take the change as it was: the person types both phrases again. */
  | { readonly kind: "refused" }
);

/** Why this device sent no change. What counted before still does. */
export type NotSent =
  | { readonly kind: "too_new"; readonly until: number }
  | { readonly kind: "too_many" | "list_changed" | "words_used" }
  /** Backups of the messages from before the last new key may be lost with this one. */
  | { readonly kind: "backups_lost" }
  | { readonly kind: "words"; readonly which: "old" | "new"; readonly problem: Problem }
  | { readonly kind: "problem"; readonly problem: Problem };

/** What the person chooses from. `held`: this device still has the old words, so nobody types them. */
export type Ready = {
  readonly kind: "ready";
  readonly devices: readonly Device[];
  readonly passkeys: readonly Passkey[];
  readonly held: boolean;
};

export type ReplacementApi = {
  prepare(): Promise<Ready | Settled | NotSent>;
  /** What is wrong with the old words as typed, or `null`. */
  check(phrase: string): Promise<Problem | null>;
  /** New words, which nothing stores. */
  fresh(): string;
  replace(change: Change): Promise<Settled | NotSent>;
  /** Sends a stored change again. `null` if none is stored, and then it asks nobody. */
  resume(): Promise<Settled | NotSent | null>;
  /**
   * Changes the backups of the keys before to the one that counts, which
   * `from` opens, or `null` for the key that this device holds.
   */
  reseal(from: KeyFrom | null): Promise<Resealed>;
};

export type Change = {
  /** The words, or the passkey as it was used. `null` for the words this device holds. */
  readonly from: KeyFrom | null;
  /** The new words, or `null` for a key that only the passkeys that stay open. */
  readonly fresh: string | null;
  /** The other devices that stay, and the passkeys. */
  readonly keep: readonly Device[];
  readonly keepPasskeys: readonly Passkey[];
  /** The person read `backups_lost` and goes on. */
  readonly loseBackups?: boolean;
};

/** Whether backups are left that an earlier key opens, or what is wrong. */
export type Resealed = { readonly behind: boolean } | { readonly problem: Problem };

/** Typing the phrases again changes nothing about these answers of the hub. */
const PASSING = ["unreachable", "server", "clock", "rate_limited", "device_not_accepted"];

/**
 * The new words count. `left` is how many backups of the messages the old ones
 * open too. Unless the hub said none, the person can change them.
 */
function replaced(at: number | null, left?: number): Settled {
  return { kind: "replaced", at, ...(MESSAGES_OFFERED && left !== 0 && { behind: true }) };
}

export function answerOf(
  result: Exclude<PreparationResult, { ok: true }> | ReplaceRootKeyResult,
): Settled | NotSent {
  const answer = meaningOf(result);
  if (!isSettled(answer)) return answer;
  return {
    ...answer,
    ...("only_openers" in result && result.only_openers && { byPasskey: true }),
    ...("address_unread" in result && result.address_unread && { addressUnread: true }),
  };
}

function meaningOf(
  result: Exclude<PreparationResult, { ok: true }> | ReplaceRootKeyResult,
): Settled | NotSent {
  if (result.ok) return replaced(result.at, result.backups?.behind);
  switch (result.step) {
    case "replaced_here":
      return replaced(result.at);
    case "replaced_elsewhere":
      return { kind: "elsewhere" };
    case "expired":
      return { kind: "expired" };
    case "waiting": {
      const problem = result.error === null ? null : problemOf(result.error, "signed");
      if (problem !== null && !PASSING.includes(problem.kind)) return { kind: "refused" };
      return { kind: "waiting", problem };
    }
    case "too_new":
      return { kind: "too_new", until: result.until };
    case "too_many_changes":
      return { kind: "too_many" };
    case "list_mismatch":
      return { kind: "list_changed" };
    case "earlier_backups_closed":
      return { kind: "backups_lost" };
    case "new_phrase_used":
      return { kind: "words_used" };
    case "phrase":
    case "other_root_key":
      return { kind: "words", which: result.which, problem: problemOfSignIn(result) };
    case "read":
      return { kind: "problem", problem: problemOf(result.error, "signed") };
    case "unverified":
      return { kind: "problem", problem: { kind: "sign_in", why: "unverified" } };
    case "closed":
    case "other_account":
      return { kind: "problem", problem: problemOfOwnKey(result) };
    case "not_chosen":
    case "opener_left_out":
      return { kind: "problem", problem: { kind: "passkey", why: "not_chosen" } };
    case "opener_known":
      return { kind: "problem", problem: { kind: "passkey", why: "already_there" } };
    case "opener_ends":
      return { kind: "problem", problem: { kind: "passkey", why: "not_ticked" } };
    case "not_signed_in":
      return { kind: "problem", problem: { kind: "unexpected" } };
  }
}

type Snapshot = {
  /** What the person has not read yet. `waiting` and `refused` stay until an answer comes. */
  readonly said: Settled | null;
  /** The replacements that the directory shows, once a read of them came through. */
  readonly seen: Replacements | null;
};

/**
 * Owns what the app knows of the replacements of the words, so leaving the
 * page of one loses nothing. `changed` reads again what a change leaves of the
 * devices and passkeys, before `said` says anything: the person chose that, so
 * it must not come as news once they read it.
 */
export class ReplacementStore {
  #snapshot: Snapshot = { said: null, seen: null };
  /** One call at a time: a late answer to an older one would take back a newer. */
  #turn: Promise<unknown> = Promise.resolve();
  readonly #listeners = new Set<() => void>();
  readonly #api: AccountApi;
  readonly #changed: () => Promise<void>;
  /** The new words of a change that left backups behind. */
  readonly #words = new HeldWords();

  constructor(api: AccountApi, changed: () => Promise<void>) {
    this.#api = api;
    this.#changed = changed;
  }

  getSnapshot = (): Snapshot => this.#snapshot;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** Sends a stored change again, then reads which replacements there are. */
  look = (): Promise<void> =>
    this.#next(async () => {
      const answer = await this.#api.replacement.resume();
      if (answer !== null && isSettled(answer)) await this.#take(answer);
      // With no change stored, another window has the answer, and said it there.
      else await this.#read(answer === null && this.#waits() ? { said: null } : {});
    });

  /** What the person needs to see before the steps, or `null` if `said` says it. */
  prepare = async (): Promise<Ready | NotSent | null> => {
    await this.look();
    const { said } = this.#snapshot;
    // While a change waits, only its refusal is a reason to sign another one.
    if (said !== null && said.kind !== "refused") return null;
    return this.#next(async () =>
      this.#take<Ready | NotSent>(await this.#api.replacement.prepare()),
    );
  };

  /** Why nothing was sent, or `null` if `said` says what became of it. */
  replace = (change: Parameters<ReplacementApi["replace"]>[0]): Promise<NotSent | null> =>
    this.#next(async () => {
      const waited = this.#waits();
      const answer = await this.#api.replacement.replace(change);
      // The old words were right a moment ago, and the new ones are the app's own unless a
      // change waited. If they are wrong now, somebody else's change counts or waits.
      const overtaken =
        answer.kind === "other_window" ||
        (answer.kind === "words" && (answer.which === "old" || !waited));
      const { fresh } = change;
      const became = overtaken ? await this.#overtaken(fresh, waited) : answer;
      if (became.kind === "replaced" && became.behind && fresh !== null) this.#words.hold(fresh);
      return this.#take(became);
    });

  /** What counts after another device or window changed the words under a change to `fresh`. */
  async #overtaken(fresh: string | null, waited: boolean): Promise<Settled | NotSent> {
    const { resume, check } = this.#api.replacement;
    const stored = await resume();
    // Only a change to the same new words takes the place of one that waits.
    const byPasskey = fresh === null && ({ byPasskey: true } as const);
    const other: Settled = { kind: "other_window", ...byPasskey };
    if (stored !== null) return waited || !isSettled(stored) ? stored : other;
    if (fresh === null) return other;
    const wrong = await check(fresh);
    if (wrong === null) return replaced(null);
    if (wrong.kind !== "sign_in") return { kind: "problem", problem: wrong };
    if (wrong.why === "other_root_key") return { kind: "elsewhere" };
    return { kind: "words", which: "new", problem: wrong };
  }

  /** The person read it. A notice of what another device did shows from then on. */
  dismiss = (): void => {
    this.#words.drop();
    this.#set({ said: null });
  };

  /** The person saw the address since, and changed or confirmed it. */
  addressRead = (): void => {
    const { said } = this.#snapshot;
    if (said === null) return;
    const { addressUnread: _, ...rest } = said;
    this.#set({ said: rest });
  };

  /** Lets go of the words, once the session is over. */
  close(): void {
    this.#words.drop();
  }

  /** The new words, while the app has them for one more `reseal`. */
  held = (): string | null => this.#words.get();

  /**
   * Tries again to change the backups to the new key, which `from` opens, or
   * `null` for the key that this device holds.
   * `behind`: it did what it could, and some are left.
   */
  reseal = (from: KeyFrom | null): Promise<Problem | "behind" | null> =>
    this.#next(async () => {
      const answer = await this.#api.replacement.reseal(from);
      if ("problem" in answer) return answer.problem;
      this.#words.drop();
      if (answer.behind) return "behind";
      const { said } = this.#snapshot;
      if (said?.kind === "replaced") {
        const { behind: _, ...rest } = said;
        this.#set({ said: rest });
      }
      return null;
    });

  /**
   * This device signed its change at `at`, so that one gives no notice here,
   * also after a reload before the person read `said`. Any other replacement
   * is somebody else's and keeps its notice.
   */
  #tellNoMore(at: number): void {
    const storage = this.#api.dismissedStorage();
    storage.write([...new Set([...(storage.read() ?? []), replacedId(at)])]);
  }

  #waits(): boolean {
    const kind = this.#snapshot.said?.kind;
    return kind === "waiting" || kind === "refused";
  }

  /** Keeps what became of a change, and passes on the rest. */
  async #take<T extends Ready | NotSent>(answer: T | Settled): Promise<T | null> {
    if (!isSettled(answer)) return answer;
    if (answer.kind === "replaced" && answer.at !== null) this.#tellNoMore(answer.at);
    await this.#read({ said: answer }, answer.kind === "replaced" ? this.#changed() : undefined);
    return null;
  }

  /** Reads the replacements and shows them with `change`, once `beside` is read too. */
  async #read(change: Partial<Snapshot>, beside?: Promise<void>): Promise<void> {
    const [read] = await Promise.all([this.#api.readReplacements().catch(() => null), beside]);
    // Without an answer the next look asks again. What the hub signed once about
    // the end of this device stays true, so a later read without it takes nothing back.
    const ended = this.#snapshot.seen?.endedByWayBack === true && { endedByWayBack: true as const };
    this.#set({ ...change, ...(read?.ok && { seen: { ...read.value, ...ended } }) });
  }

  #set(change: Partial<Snapshot>): void {
    this.#snapshot = { ...this.#snapshot, ...change };
    for (const listener of this.#listeners) listener();
  }

  #next<T>(run: () => Promise<T>): Promise<T> {
    const result = this.#turn.then(run);
    this.#turn = result.catch(() => {});
    return result;
  }
}

const isSettled = (answer: Ready | Settled | NotSent): answer is Settled =>
  ["replaced", "expired", "elsewhere", "other_window", "waiting", "refused"].includes(answer.kind);
