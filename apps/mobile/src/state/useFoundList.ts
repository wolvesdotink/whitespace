import type { MessageId } from "@whitespace/i18n";
import { useEffect, useMemo } from "react";
import type { Announcer } from "./announcer";
import type { PagedList } from "./pagedList";

/** What a person searched for. Each press of the button makes a new one, also for the same words. */
export type SearchText = { readonly query: string };

/**
 * The list that `make` makes, read at once and announced, or while `on` is
 * false a list that nothing reads. When `make` changes or the screen goes,
 * its request ends and nothing is said of it.
 */
export function useFoundList<T extends { readonly id: string }>(
  announcer: Announcer,
  make: (signal: AbortSignal) => PagedList<T>,
  said: { readonly found: MessageId; readonly empty: MessageId },
  on = true,
): PagedList<T> {
  const { stop, list } = useMemo(() => {
    const stop = new AbortController();
    return { stop, list: make(stop.signal) };
  }, [make]);
  useEffect(() => {
    if (!on) return;
    void list.load().then(() => {
      const { first, items } = list.getSnapshot();
      if (stop.signal.aborted || first.kind !== "ready") return;
      announcer.say(items.length === 0 ? said.empty : said.found);
    });
    return () => stop.abort();
  }, [on, list, stop, announcer, said]);
  return list;
}
