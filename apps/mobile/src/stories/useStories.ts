import { useFocusEffect } from "expo-router";
import { useCallback, useEffect, useState } from "react";
import { AppState } from "react-native";
import {
  type AccountApi,
  type AccountStories,
  type Outcome,
  type Story,
  storyStopsAt,
} from "../session/controller";
import { storesFor } from "../state/accountStores";
import type { BlockStore } from "../state/blocks";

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
 * The stories in `project` without those of the accounts that the reader
 * blocks: the hub answers this list the same to everybody. While the blocks
 * are not known it answers the problem instead.
 */
export async function readStoriesInProject(
  api: AccountApi,
  project: string,
  member: boolean,
  signal: AbortSignal,
): Promise<Outcome<AccountStories>> {
  const { blockStore } = storesFor(api);
  const problem = await blockStore.known();
  if (problem !== null) return { ok: false, problem };
  const answer = await api.readProjectStories(project, member, signal);
  if (!answer.ok) return answer;
  const stories = answer.value.stories.filter(({ account }) => !blockStore.has(account));
  return { ok: true, value: { ...answer.value, stories } };
}

/**
 * Whether `read` finds a story that verified and still shows. A read
 * that fails shows nothing, as an account without stories does. Leaving
 * the screen stops the read.
 *
 * A page where the account writes reads each time it comes into view, while
 * `again` says so, so a story published or deleted on a screen over it shows when the
 * person comes back. Any other page reads once, when it opens:
 * a second read on coming back from that account's stories or from a
 * post would tell the hub how long the person looked (principle 3).
 */
export function useHasStories(
  api: AccountApi,
  /** The same function while the page is open. */
  from: (signal: AbortSignal) => Promise<Outcome<AccountStories>>,
  /** Whether the account may have changed them since. The same function while the page is open. */
  again: () => boolean,
  /** Where `from` left out who the reader blocks: a block made since takes their stories away too. */
  blocks: Pick<BlockStore, "onChange"> | null = null,
): boolean {
  const [stories, setStories] = useState<readonly Story[]>([]);
  useEffect(
    () =>
      blocks?.onChange((blocked, on) => {
        if (on) setStories((now) => now.filter(({ account }) => account !== blocked));
      }),
    [blocks],
  );
  const read = useCallback(() => {
    const stop = new AbortController();
    void from(stop.signal).then((answer) => {
      if (answer.ok) setStories(answer.value.stories);
    });
    return () => stop.abort();
  }, [from]);
  useFocusEffect(useCallback(() => (again() ? read() : undefined), [again, read]));
  useEffect(() => (again() ? undefined : read()), [again, read]);
  return useShownStories(api, stories).length > 0;
}
