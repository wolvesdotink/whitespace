import { useEffect, useState } from "react";
import { type AccountApi, type Story, storyStopsAt } from "../session/controller";

/**
 * The stories of `stories` that still show by `api.storyTime`, in their
 * order. The screen draws again when the first of them stops, also while
 * it is on screen, so no ended story stays. A device clock that is behind
 * at that moment only moves the check on: it runs again when the clock
 * has caught up.
 */
export function useShownStories(api: AccountApi, stories: readonly Story[]): readonly Story[] {
  const [check, setCheck] = useState(0);
  const time = api.storyTime();
  const shown = stories.filter((story) => time < storyStopsAt(story));
  const next = Math.min(...shown.map(storyStopsAt));
  // biome-ignore lint/correctness/useExhaustiveDependencies: `check` schedules the next check.
  useEffect(() => {
    if (!Number.isFinite(next)) return;
    const timer = setTimeout(() => setCheck((n) => n + 1), (next - time) * 1000);
    return () => clearTimeout(timer);
  }, [next, time, check]);
  return shown;
}

/**
 * Whether `account` has a story that verified and still shows, from one
 * read when the screen opens. A read that fails shows nothing, as an
 * account without stories does. Leaving the screen stops the read.
 */
export function useHasStories(api: AccountApi, account: string): boolean {
  const [stories, setStories] = useState<readonly Story[]>([]);
  useEffect(() => {
    const stop = new AbortController();
    void api.readStories(account, stop.signal).then((answer) => {
      if (answer.ok && !stop.signal.aborted) setStories(answer.value.stories);
    });
    return () => stop.abort();
  }, [api, account]);
  return useShownStories(api, stories).length > 0;
}
