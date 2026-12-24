import { useCallback, useMemo, useState } from "react";
import type { FeedEntry } from "../state/accountStores";
import { runsOf } from "./rules";

/** A run as the feed shows it: closed, only its newest post stands there. */
export type ShownRun = {
  readonly closed: boolean;
  /** How many more posts of the run the feed holds, as far as its pages are read. */
  readonly others: number;
  readonly toggle: () => void;
};

type Shown = {
  readonly entries: readonly FeedEntry[];
  readonly seen: string | null;
  /** The posts behind the card of a closed run. */
  readonly hidden: ReadonlySet<string>;
};

/**
 * The posts of the feed that stand there by themselves, and the runs, each
 * under the id of its newest post. A run starts closed. One that grows, or
 * gets a newer first post, stays as it was. If posts that stood there by
 * themselves become a run with the next page, it is open: nothing leaves
 * from under the eyes of who reads it.
 */
export function useRuns(
  entries: readonly FeedEntry[],
  seen: string | null,
): { readonly shown: readonly FeedEntry[]; readonly runs: ReadonlyMap<string, ShownRun> } {
  const [state, setState] = useState<Shown>({ entries: [], seen: null, hidden: new Set() });
  const runs = useMemo(() => runsOf(entries, seen), [entries, seen]);
  let { hidden } = state;
  if (state.entries !== entries || state.seen !== seen) {
    // Setting state while rendering makes React render again at once,
    // before anything below renders, and with no effect.
    hidden = hiddenAfter(runs, state);
    setState({ entries, seen, hidden });
  }
  const toggle = useCallback((others: readonly string[], closed: boolean) => {
    setState((current) => {
      const ids = new Set(current.hidden);
      for (const id of others) closed ? ids.delete(id) : ids.add(id);
      return { ...current, hidden: ids };
    });
  }, []);
  return useMemo(
    () => ({
      shown: entries.filter(({ id }) => !hidden.has(id)),
      runs: new Map(
        runs.map(([newest, ...others]) => {
          const closed = others.some((id) => hidden.has(id));
          return [
            newest,
            { closed, others: others.length, toggle: () => toggle(others, closed) },
          ] as const;
        }),
      ),
    }),
    [entries, hidden, runs, toggle],
  );
}

function hiddenAfter(runs: ReturnType<typeof runsOf>, { entries, hidden }: Shown): Set<string> {
  const stood = new Set(entries.map(({ id }) => id).filter((id) => !hidden.has(id)));
  return new Set(
    runs.flatMap(([newest, ...others]) => {
      const grew = hidden.has(newest) || others.some((id) => hidden.has(id));
      return grew || !others.some((id) => stood.has(id)) ? others : [];
    }),
  );
}
