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
  /** The new ones. */
  | { readonly kind: "replaced" }
  /** The old ones: the hub can no longer record the change. */
  | { readonly kind: "expired" }
  /** Neither: another device replaced the words. */
  | { readonly kind: "elsewhere" }
  /** Another window of this browser replaces the words. This one sent nothing. */
  | { readonly kind: "other_window" }
  /**
   * Nobody knows yet. `refused`: the hub did not take the change as it was,
   * so the person types both phrases once more. Otherwise `problem` is why
   * there is no answer, if the app knows.
   */
  | { readonly kind: "waiting"; readonly refused: boolean; readonly problem: Problem | null };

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
  if (result.ok) return { kind: "replaced" };
  switch (result.step) {
    case "replaced_here":
      return { kind: "replaced" };
    case "replaced_elsewhere":
      return { kind: "elsewhere" };
    case "expired":
      return { kind: "expired" };
    case "waiting": {
      const problem = result.error === null ? null : problemOf(result.error, "signed");
      const refused = problem !== null && !PASSING.includes(problem.kind);
      return { kind: "waiting", refused, problem: refused ? null : problem };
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
  /** What the person has not read yet. `waiting` stays until an answer comes. */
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
      if (answer !== null) this.#take<NotSent>(answer);
      // Another window has the answer, and said it there.
      else if (this.#snapshot.said?.kind === "waiting") this.#set({ said: null });
      const read = await this.#api.readReplacements().catch(() => null);
      // Without an answer the next look asks again.
      if (read?.ok) this.#set({ seen: read.value });
    });

  /** What the person needs to see before the steps, or `null` if `said` says it. */
  prepare = async (): Promise<Ready | NotSent | null> => {
    await this.look();
    const { said } = this.#snapshot;
    // While a change waits, only its refusal is a reason to sign another one.
    if (said !== null && !(said.kind === "waiting" && said.refused)) return null;
    return this.#next(async () =>
      this.#take<Ready | NotSent>(await this.#api.replacement.prepare()),
    );
  };

  /** Why nothing was sent, or `null` if `said` says what became of it. */
  replace = async (change: Parameters<ReplacementApi["replace"]>[0]): Promise<NotSent | null> => {
    const waited = this.#snapshot.said?.kind === "waiting";
    const notSent = await this.#next(async () => {
      const answer = await this.#api.replacement.replace(change);
      // The old words were right a moment ago, and the new ones are the app's own unless a
      // change waited. If they are wrong now, another window's change waits or counts.
      const theirs =
        answer.kind === "other_window" ||
        (answer.kind === "words" && (answer.which === "old" || !waited));
      // The words that waited are this change's words too, so the look below decides.
      if (waited && theirs) return null;
      return this.#take<NotSent>(theirs ? { kind: "other_window" } : answer);
    });
    if (waited || this.#snapshot.said?.kind === "replaced") await this.look();
    return notSent;
  };

  /** The person read it. The notice of the same replacement then has nothing to add. */
  dismiss = (): void => {
    const { said, seen } = this.#snapshot;
    if (said?.kind === "replaced" || said?.kind === "elsewhere") {
      const dismissed = this.#api.dismissedStorage();
      const ids = (seen?.kept ?? []).map(replacedId);
      dismissed.write([...new Set([...(dismissed.read() ?? []), ...ids])]);
    }
    this.#set({ said: null });
  };

  /** Keeps what became of a change, and passes on the rest. */
  #take<T extends Ready | NotSent>(answer: T | Settled): T | null {
    if (!isSettled(answer)) return answer;
    this.#set({ said: answer });
    if (answer.kind === "replaced") this.#changed();
    return null;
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
  ["replaced", "expired", "elsewhere", "other_window", "waiting"].includes(answer.kind);
