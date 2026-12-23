import { useCallback, useEffect, useRef, useState } from "react";
import { AppState, Linking, Platform } from "react-native";
import type { Outcome } from "../session/controller";

/**
 * What `read` answered last, or `null` before that, and a function that reads
 * again. It reads at once and each time the app comes back to the front, as
 * from the provider's page in the browser. An answer that a later read
 * overtook is dropped.
 */
export function useRead<T>(read: () => Promise<Outcome<T>>) {
  const [answer, setAnswer] = useState<Outcome<T> | null>(null);
  const last = useRef(0);
  const again = useCallback(async () => {
    last.current += 1;
    const own = last.current;
    const next = await read();
    if (own === last.current) setAnswer(next);
  }, [read]);
  useEffect(() => {
    void again();
    const back = AppState.addEventListener("change", (state) => {
      if (state === "active") void again();
    });
    return () => {
      back.remove();
      last.current += 1;
    };
  }, [again]);
  return [answer, again] as const;
}

/**
 * Leaves for a page of the provider: on the web in this tab, to which the
 * provider sends the browser back, on a phone in its browser. Answers whether
 * the phone opened it.
 */
export async function leaveFor(page: string): Promise<boolean> {
  if (Platform.OS === "web") {
    window.location.assign(page);
    return true;
  }
  return Linking.openURL(page).then(
    () => true,
    () => false,
  );
}
