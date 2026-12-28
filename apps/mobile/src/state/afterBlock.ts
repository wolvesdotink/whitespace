import type { Outcome } from "../session/controller";
import type { Problem } from "../session/problems";

/** What a block of this device refused, each as what asks for it again. */
const refused = new Set<() => void>();

/** Whether the hub refused it because another device of the account blocked this one. */
export function isBlocked(answer: Outcome<unknown>): boolean {
  return !answer.ok && answer.problem.kind === "device_paused";
}

/** Runs `again` once, when the block of this device is over. */
export function onceUnblocked(again: () => void): void {
  refused.add(again);
}

/** The hub takes this device's requests again. */
export function unblocked(): void {
  const all = [...refused];
  refused.clear();
  for (const again of all) again();
}

/** The keys of `entries` that say this device is blocked, in place of a state or under one. */
export function blockedKeys(
  entries: ReadonlyMap<string, { readonly kind: string; readonly problem?: Problem | null }>,
): string[] {
  return [...entries].flatMap(([key, { problem }]) =>
    problem?.kind === "device_paused" ? [key] : [],
  );
}

/** With the session its reads end. */
export function forgetRefused(): void {
  refused.clear();
}
