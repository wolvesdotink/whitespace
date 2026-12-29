// The question by which a phone checks that its owner holds it: face, finger
// or the code of the screen. It comes before each act with the key to the
// account that this device still holds itself. The key is not tied to the
// lock: whoever turned the lock off would lose the one copy there is
// (docs/decisions/0016-sign-in.md, section 1).

import { type PasskeyQuestion, passkeyQuestion } from "@whitespace/crypto/passkey";

/** `cannot`: the phone has no screen lock. `no`: it asked, and nobody confirmed. */
export type LockAnswer = "yes" | "no" | "cannot";

/** The part of the native module `WhitespaceVault` that asks (apps/mobile/modules/vault). */
export type LockModule = {
  hasLock(): boolean;
  ask(title: string): Promise<LockAnswer>;
  /** Closes the question that is open, and does nothing without one. */
  closeQuestion(): void;
};

export interface ScreenLock {
  /** Whether the phone has no screen lock now, so that nothing can ask. A page with such an act says so. */
  isMissing(): boolean;
  /** The question that `ask` opens. Once closed it counts as `no`, whatever comes after. */
  readonly question: PasskeyQuestion;
  ask(): Promise<LockAnswer>;
}

/** Nobody confirmed that the phone's owner holds it, so the act did not begin. */
export class NotConfirmedError extends Error {
  override readonly name = "NotConfirmedError";
}

/** The lock of this phone. `title` is what the system's question says it is for. */
export function phoneLock(module: LockModule, title: () => string): ScreenLock {
  const { question, asking } = passkeyQuestion(() => module.closeQuestion());
  return {
    question,
    isMissing: () => !module.hasLock(),
    ask: async () => {
      try {
        const given = await asking(async () => ({ answer: await module.ask(title()) }));
        return "answer" in given ? given.answer : "no";
      } catch {
        return "no";
      }
    },
  };
}
