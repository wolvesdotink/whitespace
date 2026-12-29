import type { SignedAddress } from "@whitespace/crypto";
import { usePathname } from "expo-router";
import { useEffect, useRef, useState } from "react";
import { useStep } from "../passkeys/useChange";
import { useOwnKey } from "../passkeys/useOwnKey";
import { useQuestion } from "../passkeys/useQuestion";
import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import type { EmailChange } from "./email";

/** Another device changed the address since the page read it, or the key to the account. */
export const isOvertaken = (problem: Problem): boolean =>
  problem.kind === "email" && problem.why === "changed";

/** The hub never takes what the key signed. After any other answer it still may. */
export const isRefused = (problem: Problem): boolean =>
  problem.kind === "email" && ["changed", "invalid", "too_new"].includes(problem.why);

const LEFT = { ok: false, problem: { kind: "unexpected" } } as const;

/**
 * One change of the address: the key to the account, then the hub. What the key
 * signed stays here, with the salt that only the hub may have, until the hub
 * took it or the person leaves the page, also for one that opens over it. So a
 * wrong code and a lost answer cost no second touch. `holdsKey`: this device
 * still has the key, so at most the lock of the phone asks.
 */
export function useSigned(api: AccountApi, holdsKey: boolean) {
  const { busy, problem, setProblem, during } = useStep();
  const key = useOwnKey(api, { problem, busy });
  const locked = useQuestion(api.screenLock?.question);
  const [signed, setSigned] = useState<SignedAddress | null>(null);
  /** How often the person left. What the key signs for an act from before that counts no more. */
  const left = useRef(0);
  const drop = () => {
    left.current += 1;
    setSigned(null);
    key.drop();
    setProblem(null);
  };
  const leave = useRef(drop);
  leave.current = drop;
  const page = usePathname();
  // biome-ignore lint/correctness/useExhaustiveDependencies: the page is what ends it.
  useEffect(() => () => leave.current(), [page]);
  /** The sheet opens at once, so call it straight from a press. */
  const sign = async (change: EmailChange): Promise<Outcome<SignedAddress>> => {
    const before = left.current;
    const answer = await locked.ask(() =>
      during(async () => {
        const from = holdsKey ? ({ ok: true, value: null } as const) : await key.take();
        if (!from.ok) return from;
        const made = await api.email.sign(from.value, change);
        if (before !== left.current) return LEFT;
        if (made.ok) {
          setSigned(made.value);
          key.drop();
        }
        return made;
      }),
    );
    // Nobody waits for the reason any more.
    if (before !== left.current) setProblem(null);
    return answer;
  };
  /** Tells the hub, which may say that what is signed will never count. */
  const tell = (run: () => Promise<Outcome<null>>): Promise<Outcome<null>> =>
    during(async () => {
      const told = await run();
      if (!told.ok && isRefused(told.problem)) setSigned(null);
      return told;
    });
  return {
    ...{ busy, problem, signed, drop, sign, tell },
    confirm: holdsKey ? {} : key.confirm,
    by: holdsKey || key.byWords || key.byFile ? "words" : "passkey",
    /** What to say above the question, unless the field for the words says it. */
    shown: busy || (!holdsKey && key.told) ? null : problem,
  };
}
