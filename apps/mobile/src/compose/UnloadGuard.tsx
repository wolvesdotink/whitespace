import { useEffect } from "react";
import { Platform } from "react-native";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { unfinished } from "../state/draft";

/**
 * Asks the browser to confirm before the tab closes or reloads while the
 * composer holds unfinished work (`unfinished` of the draft store): a
 * pending post, which lives in this tab's memory only (app README,
 * "Decisions"), so a closed tab can neither send it again nor give it up;
 * or the text or photos of a new post. Browsers show their own words, and
 * may skip the question. It renders nothing, and does nothing on the native
 * platforms.
 */
export function UnloadGuard({ api }: { api: AccountApi }) {
  const ask = unfinished(useSnapshot(storesFor(api).draft));
  useEffect(() => {
    if (Platform.OS !== "web" || !ask) return;
    const confirm = (event: BeforeUnloadEvent) => {
      event.preventDefault();
    };
    window.addEventListener("beforeunload", confirm);
    return () => window.removeEventListener("beforeunload", confirm);
  }, [ask]);
  return null;
}
