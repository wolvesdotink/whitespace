// Replacing the recovery words on this device (identity protocol section
// 6.5): what each result means for the person, and what became of the change
// this device sent, for as long as the person has not read it.

import type { PreparationResult, ReplacePhraseResult } from "@whitespace/crypto";
import type { AccountApi } from "../session/controller";
import { type Problem, problemOf, problemOfSignIn } from "../session/problems";
import { type Device, type Replacements, replacedId } from "./devices";

export const REPLACE_PATH = "/new-recovery-words";

/** Which words count, after this device stored a change. */
export type Settled =
  /** The new ones. `at` is when this device's change was signed, or `null` if nobody here read it. */
  | { readonly kind: "replaced"; readonly at: number | null }
  /** The old ones: the hub can no longer record the change. */
  | { readonly kind: "expired" }
  /** Neither: another device replaced the words, or another window that is done. */
  | { readonly kind: "elsewhere" }
  /** Another window of this browser replaces the words. This one sent nothing. */
  | { readonly kind: "other_window" }
  /** Nobody knows yet. `problem` is why there is no answer, if the app knows. */
  | { readonly kind: "waiting"; readonly problem: Problem | null }
  /** Nobody knows, and the hub did not take the change as it was: the person types both phrases again. */
  | { readonly kind: "refused" };

/** Why this device sent no change. What counted before still does. */
export type NotSent =
  | { readonly kind: "too_new"; readonly until: number }
  | { readonly kind: "too_many" | "list_changed" | "words_used" }
  | { readonly kind: "words"; readonly which: "old" | "new"; readonly problem: Problem }
  | { readonly kind: "problem"; readonly problem: Problem };

/** What the person chooses from. `held`: this device still has the old words, so nobody types them. */
export type Ready = {
  readonly kind: "ready";
  readonly devices: readonly Device[];
  readonly held: boolean;
};

export type ReplacementApi = {
  prepare(): Promise<Ready | Settled | NotSent>;
  /** What is wrong with the old words as typed, or `null`. */
  check(phrase: string): Promise<Problem | null>;
  /** New words, which nothing stores. */
  fresh(): string;
  /** `old` is `null` for the words this device holds. */
  replace(change: {
    readonly old: string | null;
    readonly fresh: string;
    readonly keep: readonly Device[];
  }): Promise<Settled | NotSent>;
  /** Sends a stored change again. `null` if none is stored, and then it asks nobody. */
  resume(): Promise<Settled | NotSent | null>;
};

/** Typing the phrases again changes nothing about these answers of the hub. */
const PASSING = ["unreachable", "server", "clock", "rate_limited", "device_not_accepted"];

export function answerOf(
  result: Exclude<PreparationResult, { ok: true }> | ReplacePhraseResult,
): Settled | NotSent {
  if (result.ok) return { kind: "replaced", at: result.at };
  switch (result.step) {
    case "replaced_here":
      return { kind: "replaced", at: result.at };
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
    case "new_phrase_used":
      return { kind: "words_used" };
    case "phrase":
    case "other_root_key":
      return { kind: "words", which: result.which, problem: problemOfSignIn(result) };
    case "read":
      return { kind: "problem", problem: problemOf(result.error, "signed") };
    case "unverified":
      return { kind: "problem", problem: { kind: "sign_in", why: "unverified" } };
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
 * page of one loses nothing. `changed` hears that the devices did.
 */
export class ReplacementStore {
  #snapshot: Snapshot = { said: null, seen: null };
  /** One call at a time: a late answer to an older one would take back a newer. */
  #turn: Promise<unknown> = Promise.resolve();
  readonly #listeners = new Set<() => void>();
  readonly #api: AccountApi;
  readonly #changed: () => void;

  constructor(api: AccountApi, changed: () => void) {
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
      return this.#take(overtaken ? await this.#overtaken(change.fresh, waited) : answer);
    });

  /** What counts after another device or window changed the words under a change to `fresh`. */
  async #overtaken(fresh: string, waited: boolean): Promise<Settled | NotSent> {
    const { resume, check } = this.#api.replacement;
    const stored = await resume();
    // Only a change to the same new words takes the place of one that waits.
    if (stored !== null) return waited || !isSettled(stored) ? stored : { kind: "other_window" };
    const wrong = await check(fresh);
    if (wrong === null) return { kind: "replaced", at: null };
    if (wrong.kind !== "sign_in") return { kind: "problem", problem: wrong };
    if (wrong.why === "other_root_key") return { kind: "elsewhere" };
    return { kind: "words", which: "new", problem: wrong };
  }

  /** The person read it. A notice of what another device did shows from then on. */
  dismiss = (): void => this.#set({ said: null });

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
    await this.#read({ said: answer });
    if (answer.kind === "replaced") this.#changed();
    return null;
  }

  /** Reads the replacements and shows them with `change`. */
  async #read(change: Partial<Snapshot>): Promise<void> {
    const read = await this.#api.readReplacements().catch(() => null);
    // Without an answer the next look asks again.
    this.#set({ ...change, ...(read?.ok && { seen: read.value }) });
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
