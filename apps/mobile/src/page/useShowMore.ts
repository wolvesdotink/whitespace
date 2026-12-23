import { type RefObject, useEffect, useRef, useState } from "react";
import { type FocusTarget, refocus } from "../components/focus";
import type { PagedList } from "../state/pagedList";

/**
 * "Show more" for a list that a screen draws without `Timeline`. The button
 * leaves the screen while its page is read, so on the web focus falls to
 * the page: it then goes to the first new row, or to the last row when the
 * page brought none. Focus that the person moved meanwhile stays, and a
 * failed page moves none. Each row takes `rowRef` of its id as its ref.
 */
export function useShowMore<T extends { readonly id: string }>(
  list: PagedList<T, unknown>,
): {
  readonly showMore: () => void;
  readonly rowRef: (id: string) => RefObject<FocusTarget | null> | undefined;
} {
  const row = useRef<FocusTarget>(null);
  // A new object for each page, also when it lands on the same row.
  const [landing, setLanding] = useState<{ readonly id: string } | null>(null);
  useEffect(() => {
    if (landing !== null) refocus(row.current);
  }, [landing]);
  return {
    showMore: () => {
      const before = list.getSnapshot().items.length;
      void list.loadMore().then(() => {
        const { items, more } = list.getSnapshot();
        const target = items[before] ?? items.at(-1);
        if (more.kind !== "error" && target !== undefined) setLanding({ id: target.id });
      });
    },
    rowRef: (id) => (id === landing?.id ? row : undefined),
  };
}
