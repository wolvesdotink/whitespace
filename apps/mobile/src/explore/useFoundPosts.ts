import { useCallback, useState } from "react";
import type { AccountApi, SearchOrder } from "../session/controller";
import { entryAuthor, entryList, storesFor, useLeaveOut } from "../state/accountStores";
import { type SearchText, useFoundList } from "../state/useFoundList";

const SAID = { found: "postSearch.announce", empty: "postSearch.emptyAnnounce" } as const;

/** The posts with the words of `search`, in the order the person chooses. Without one, none. */
export function useFoundPosts(api: AccountApi, search: SearchText | null) {
  const { announcer, blockStore } = storesFor(api);
  const [order, setOrder] = useState<SearchOrder>("newest");
  const make = useCallback(
    (signal: AbortSignal) =>
      entryList(
        api,
        (cursor) => api.searchPosts(search?.query ?? "", order, cursor, signal),
        blockStore,
      ),
    [api, blockStore, search, order],
  );
  const list = useFoundList(announcer, make, SAID, search !== null);
  useLeaveOut(blockStore, list, entryAuthor);
  return { list, order, setOrder };
}
