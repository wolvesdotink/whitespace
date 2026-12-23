import { type Href, useRouter } from "expo-router";
import { useCallback } from "react";

/**
 * Goes back, or to `above` when there is nothing to go back to, as after
 * opening a link or reloading: the screen that leads here, or the home tab.
 */
export function useLeave(above: Href & string = "/"): () => void {
  const router = useRouter();
  return useCallback(() => {
    if (router.canGoBack()) router.back();
    else router.replace(above);
  }, [router, above]);
}
