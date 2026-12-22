// How far a new account got through onboarding on this device, and why a
// sign-out ended on this device alone. It holds no secret and nothing about
// what the person viewed: only the account id and one step or one reason.

import type { KeyValue } from "../stories/opened";

/**
 * The recovery phrase has no step here: the account record says whether
 * this device still has it, and the session asks for as long as it does.
 */
export type OnboardingStep = "profile" | "done";

/**
 * Why this device signed out without a sign-out the hub recorded. After a
 * sign-out, the hub answered 410 `account_deleted` or 404
 * `unknown_account`. After a deletion the person asked for on this device,
 * the hub answered that it deleted the account (`deletion_accepted`) or
 * that it does not have it (`deletion_unknown`). Every one of these answers
 * is unsigned, so the app knows only what the hub said.
 */
export type GoneReason =
  | "account_deleted"
  | "unknown_account"
  | "deletion_accepted"
  | "deletion_unknown";

/** How the session of an account this device just left ended: by a sign-out, or as the hub answered. */
export type Ended = "signed_out" | GoneReason;

export interface ProgressStore {
  /** The step for `account`, or `null` if none is stored for it. */
  get(account: string): OnboardingStep | null;
  set(account: string, step: OnboardingStep): void;
  /** Why the sign-out of `account` ended on this device alone, or `null` for an ordinary one. */
  gone(account: string): GoneReason | null;
  /** Keeps why the sign-out of `account` ended on this device alone. It replaces the step. */
  setGone(account: string, reason: GoneReason): void;
  /**
   * Forgets the step or reason of `account`. That of another account stays:
   * a late answer for an account another tab already replaced must not
   * touch the new account's onboarding.
   */
  clear(account: string): void;
}

type Entry =
  | { readonly account: string; readonly step: OnboardingStep }
  | { readonly account: string; readonly gone: GoneReason };

const STEPS: readonly OnboardingStep[] = ["profile", "done"];
const REASONS: readonly GoneReason[] = [
  "account_deleted",
  "unknown_account",
  "deletion_accepted",
  "deletion_unknown",
];
const KEY = "whitespace.onboarding";

function isStep(value: unknown): value is OnboardingStep {
  return STEPS.some((step) => step === value);
}

/** Whether `value` is a reason, as another tab or the storage names it. */
export function isReason(value: unknown): value is GoneReason {
  return REASONS.some((reason) => reason === value);
}

function stepOf(entry: Entry | null, account: string): OnboardingStep | null {
  return entry !== null && entry.account === account && "step" in entry ? entry.step : null;
}

function goneOf(entry: Entry | null, account: string): GoneReason | null {
  return entry !== null && entry.account === account && "gone" in entry ? entry.gone : null;
}

/** Keeps the step in memory, for tests and platforms without storage. */
export function memoryProgress(): ProgressStore {
  let stored: Entry | null = null;
  return {
    get: (account) => stepOf(stored, account),
    set: (account, step) => {
      stored = { account, step };
    },
    gone: (account) => goneOf(stored, account),
    setGone: (account, gone) => {
      stored = { account, gone };
    },
    clear: (account) => {
      if (stored?.account === account) stored = null;
    },
  };
}

/**
 * Keeps the step in the browser's local storage, or the store of the phone
 * builds with the same methods. If the storage cannot be
 * read or written, onboarding still works for this page and starts from the
 * account's own state after a reload. A reason that could not be written
 * is lost on a reload, and the signed-out screen falls back to its ordinary
 * text, which is written to stay true for a deleted account.
 */
export function localStorageProgress(storage: KeyValue): ProgressStore {
  const fallback = memoryProgress();
  // After a refused write the storage still holds the entry before it, so
  // the memory copy is the newer one for the rest of the page.
  let refused = false;
  /** The stored entry; `undefined` if the storage refused, `null` if it holds none that reads. */
  const read = (): Entry | null | undefined => {
    if (refused) return undefined;
    try {
      const raw = storage.getItem(KEY);
      return raw === null ? undefined : entryIn(raw);
    } catch {
      return undefined;
    }
  };
  const write = (entry: Entry) => {
    try {
      storage.setItem(KEY, JSON.stringify(entry));
      refused = false;
    } catch {
      // The memory copy keeps it for this page.
      refused = true;
    }
  };
  return {
    get(account) {
      const entry = read();
      return entry === undefined ? fallback.get(account) : stepOf(entry, account);
    },
    set(account, step) {
      fallback.set(account, step);
      write({ account, step });
    },
    gone(account) {
      const entry = read();
      return entry === undefined ? fallback.gone(account) : goneOf(entry, account);
    },
    setGone(account, gone) {
      fallback.setGone(account, gone);
      write({ account, gone });
    },
    clear(account) {
      fallback.clear(account);
      try {
        const raw = storage.getItem(KEY);
        if (raw !== null && accountIn(raw) === account) storage.removeItem(KEY);
      } catch {
        // Nothing to keep.
      }
    },
  };
}

/** The entry a stored value holds, or `null` if it does not read. */
function entryIn(raw: string): Entry | null {
  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) return null;
    const account = accountOf(parsed);
    if (account === undefined) return null;
    if ("step" in parsed && isStep(parsed.step)) return { account, step: parsed.step };
    if ("gone" in parsed && isReason(parsed.gone)) return { account, gone: parsed.gone };
    return null;
  } catch {
    return null;
  }
}

/** The account a parsed value names, or `undefined` if it names none. */
function accountOf(parsed: unknown): string | undefined {
  return typeof parsed === "object" &&
    parsed !== null &&
    "account" in parsed &&
    typeof parsed.account === "string"
    ? parsed.account
    : undefined;
}

/** The account a stored value names, or `undefined` if it does not read. */
function accountIn(raw: string): string | undefined {
  try {
    return accountOf(JSON.parse(raw));
  } catch {
    return undefined;
  }
}
