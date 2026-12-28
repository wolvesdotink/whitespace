import type { Outcome } from "../session/controller";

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

/** With the session its reads end. */
export function forgetRefused(): void {
  refused.clear();
}
