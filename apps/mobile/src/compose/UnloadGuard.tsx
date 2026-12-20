import { useEffect } from "react";
import { Platform } from "react-native";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";

/**
 * Asks the browser to confirm before the tab closes or reloads while a post
 * is on its way: while a run of `publishPost` is under way, waits for the
 * next one, or keeps a post the hub may hold, and while the app gives one
 * up. The pending post lives in this tab's memory only (app README,
 * "Decisions"), so a closed tab can neither send it again nor give it up.
 * Browsers show their own words, and may skip the question. It renders
 * nothing, and does nothing on the native platforms.
 */
export function UnloadGuard({ api }: { api: AccountApi }) {
  const { kind } = useSnapshot(storesFor(api).draft).publishing;
  const unfinished = kind !== "open" && kind !== "published";
  useEffect(() => {
    if (Platform.OS !== "web" || !unfinished) return;
    const ask = (event: BeforeUnloadEvent) => {
      event.preventDefault();
    };
    window.addEventListener("beforeunload", ask);
    return () => window.removeEventListener("beforeunload", ask);
  }, [unfinished]);
  return null;
}
