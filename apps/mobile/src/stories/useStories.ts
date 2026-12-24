import { useFocusEffect } from "expo-router";
import { useCallback, useEffect, useState } from "react";
import { AppState } from "react-native";
import { type AccountApi, type Story, storyStopsAt } from "../session/controller";

/** The longest time between two checks of which stories still show. */
const LONGEST_WAIT_MS = 60_000;

/**
 * The stories of `stories` that still show by `api.storyTime`, in their
 * order. The screen draws again when the first of them stops, also while
 * it is on screen, so no ended story stays. A device clock that is behind
 * at that moment only moves the check on: it runs again when the clock
 * has caught up. A timer stands still while the device sleeps, so the
 * check also runs when the app comes back to the front, and at the latest
 * a minute after the last one.
 */
export function useShownStories(api: AccountApi, stories: readonly Story[]): readonly Story[] {
  const [check, setCheck] = useState(0);
  const time = api.storyTime();
  const shown = stories.filter((story) => time < storyStopsAt(story));
  const next = Math.min(...shown.map(storyStopsAt));
  // biome-ignore lint/correctness/useExhaustiveDependencies: `check` schedules the next check.
  useEffect(() => {
    if (!Number.isFinite(next)) return;
    const again = () => setCheck((n) => n + 1);
    const timer = setTimeout(again, Math.min((next - time) * 1000, LONGEST_WAIT_MS));
    const awake = AppState.addEventListener("change", (state) => {
      if (state === "active") again();
    });
    return () => {
      clearTimeout(timer);
      awake.remove();
    };
  }, [next, time, check]);
  return shown;
}

/**
 * The stories of the signed-in account and of `account` that still show, for
 * the lines of a conversation that answer one. Read once, as the page opens and
 * whether or not a line answers a story: a read for such a line would tell the
 * hub what the message is, which it cannot read.
 */
export function useStoriesOfBoth(api: AccountApi, account: string): readonly Story[] {
  const [stories, setStories] = useState<readonly Story[]>([]);
  useEffect(() => {
    const stop = new AbortController();
    const reads = [api.account, account].map((one) => api.readStories(one, stop.signal));
    void Promise.all(reads).then((answers) => {
      if (stop.signal.aborted) return;
      setStories(answers.flatMap((answer) => (answer.ok ? answer.value.stories : [])));
    });
    return () => stop.abort();
  }, [api, account]);
  return useShownStories(api, stories);
}

/**
 * Whether `account` has a story that verified and still shows. A read
 * that fails shows nothing, as an account without stories does. Leaving
 * the screen stops the read.
 *
 * The signed-in account's own page reads each time it comes into view,
 * so a story published or deleted on a screen over it shows when the
 * person comes back. Any other account's page reads once, when it opens:
 * a second read on coming back from that account's stories or from a
 * post would tell the hub how long the person looked (principle 3).
 */
export function useHasStories(api: AccountApi, account: string): boolean {
  const [stories, setStories] = useState<readonly Story[]>([]);
  const own = account === api.account;
  const read = useCallback(() => {
    const stop = new AbortController();
    void api.readStories(account, stop.signal).then((answer) => {
      if (answer.ok) setStories(answer.value.stories);
    });
    return () => stop.abort();
  }, [api, account]);
  useFocusEffect(useCallback(() => (own ? read() : undefined), [own, read]));
  useEffect(() => (own ? undefined : read()), [own, read]);
  return useShownStories(api, stories).length > 0;
}
