import { useIsFocused } from "expo-router";
import { useEffect } from "react";
import { useAppShows } from "../components/useAppShows";
import type { AccountApi, SeenKind } from "../session/controller";
import { storesFor } from "../state/accountStores";

/**
 * Takes the post or the story `id`, which fills the screen that calls this,
 * for seen while the person has the screen in front of them. Without an `api`
 * or an `id` it does nothing: a visitor reports nothing, and nobody reports
 * what is their own.
 */
export function useSeen(api: AccountApi | undefined, kind: SeenKind, id: string | undefined): void {
  const focused = useIsFocused();
  const front = useAppShows() && focused;
  useEffect(() => {
    if (front && api !== undefined && id !== undefined) storesFor(api).seen.saw(kind, id);
  }, [front, api, kind, id]);
}
