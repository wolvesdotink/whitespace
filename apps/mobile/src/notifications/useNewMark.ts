import { useEffect, useSyncExternalStore } from "react";
import { AppState } from "react-native";
import type { TabName } from "../navigation/tabs";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";

/** Its list is read unsigned: a signed request beside it would name its reader. */
const UNSIGNED: TabName = "explore";

/**
 * Whether the tab bar marks something new. It asks the hub once when the
 * bar first shows, when `tab` changes and when the app comes to the front,
 * and never while Explore shows.
 */
export function useNewMark(api: AccountApi | null, tab: string | undefined): boolean {
  const mark = api === null ? null : storesFor(api).newNotifications;
  useEffect(() => {
    if (mark === null || tab === undefined || tab === UNSIGNED) return;
    void mark.check();
    const front = AppState.addEventListener("change", (state) => {
      if (state === "active") void mark.check();
    });
    return () => front.remove();
  }, [mark, tab]);
  return useSyncExternalStore(mark?.subscribe ?? noSubscription, mark?.getSnapshot ?? nothingNew);
}

const noSubscription = () => () => {};
const nothingNew = () => false;
