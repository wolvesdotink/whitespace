import { useEffect, useState } from "react";
import { AppState } from "react-native";

/** Whether the app or the browser tab shows: not while it is in the background. */
export function useAppShows(): boolean {
  const [shows, setShows] = useState(AppState.currentState !== "background");
  useEffect(() => {
    const change = AppState.addEventListener("change", (state) => setShows(state !== "background"));
    return () => change.remove();
  }, []);
  return shows;
}
