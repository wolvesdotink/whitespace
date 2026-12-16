import { useRouter } from "expo-router";
import { useCallback } from "react";

/** Goes back, or to the home tab when there is nothing to go back to, as after opening a link. */
export function useLeave(): () => void {
  const router = useRouter();
  return useCallback(() => {
    if (router.canGoBack()) router.back();
    else router.replace("/");
  }, [router]);
}
