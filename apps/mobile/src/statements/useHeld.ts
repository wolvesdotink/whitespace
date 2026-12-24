import { useFocusEffect } from "expo-router";
import { useCallback, useState } from "react";
import type { AccountApi, HeldEntry } from "../session/controller";

/**
 * What of this account, or of `organisation`, nobody else sees until a person
 * checked it, read each time the screen comes into view. Empty when nothing
 * waits, and when the hub does not say.
 */
export function useHeld(api: AccountApi, organisation?: string): readonly HeldEntry[] {
  const [held, setHeld] = useState<readonly HeldEntry[]>([]);
  useFocusEffect(
    useCallback(() => {
      let live = true;
      void api.readHeld(organisation).then((read) => {
        if (live) setHeld(read.ok ? read.value : []);
      });
      return () => {
        live = false;
      };
    }, [api, organisation]),
  );
  return held;
}
