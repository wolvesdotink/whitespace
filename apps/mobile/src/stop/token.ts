import type { Href } from "expo-router";
import { useSyncExternalStore } from "react";

/** Where the link in a mail about a way back leads, with its token behind the `#`. */
export const STOP_PATH = "/stop" satisfies Href;

let token: string | null = null;
const listeners = new Set<() => void>();

/**
 * Takes the token out of the page's address and its entry in the history.
 * It stays in the memory of this page alone, so a reload forgets it.
 */
function take(): void {
  if (location.pathname.replace(/\/$/, "") !== STOP_PATH || location.hash.length < 2) return;
  token = location.hash.slice(1);
  history.replaceState(history.state, "", STOP_PATH);
  for (const listener of listeners) listener();
}

// Only a browser has the address. This listener stands before the router's,
// for a link that is opened in a tab where the page is open already.
if (typeof document !== "undefined") {
  take();
  addEventListener("popstate", take);
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** The token of the stop link that this page was opened with last, or null. */
export function useStopToken(): string | null {
  return useSyncExternalStore(subscribe, () => token);
}
