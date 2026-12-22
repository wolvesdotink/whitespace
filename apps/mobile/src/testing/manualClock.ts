// The clock of the draft stores for their tests: it stands still until the
// test moves it.

import type { DraftClock } from "../state/draft";

/** A clock the test moves by hand, with the timers the store set. */
export function manualClock() {
  let now = 1_800_000_000_000;
  let timers: { at: number; run: () => void }[] = [];
  const clock: DraftClock = {
    now: () => now,
    after: (ms, run) => {
      const timer = { at: now + ms, run };
      timers.push(timer);
      return () => {
        timers = timers.filter((other) => other !== timer);
      };
    },
  };
  return {
    clock,
    /** The waits of the timers that are set, from now, in milliseconds. */
    pending: () => timers.map((timer) => timer.at - now),
    /** Moves the clock by `ms` and runs each timer that falls due. */
    async advance(ms: number) {
      now += ms;
      const due = timers.filter((timer) => timer.at <= now);
      timers = timers.filter((timer) => timer.at > now);
      for (const timer of due) timer.run();
      await flush();
    },
  };
}

/** Lets what waits on settled promises run. */
export const flush = async () => {
  for (let i = 0; i < 20; i += 1) await Promise.resolve();
};
