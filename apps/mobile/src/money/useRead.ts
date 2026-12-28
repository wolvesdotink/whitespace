import { useFocusEffect } from "expo-router";
import { useCallback, useEffect, useRef, useState } from "react";
import { AppState } from "react-native";
import type { Outcome } from "../session/controller";
import { isBlocked, onceUnblocked } from "../state/afterBlock";

/**
 * What `read` answered last, or `null` before that, and a function that reads
 * again and answers the same. It reads at once and, unless `front` is false, each time the app
 * comes back to the front, as from the provider's page in the browser. An
 * answer that a later read overtook is dropped. What a block of this device
 * refused is read again once that is over.
 */
export function useRead<T>(read: () => Promise<Outcome<T>>, front = true) {
  const [answer, setAnswer] = useState<Outcome<T> | null>(null);
  const last = useRef(0);
  const again = useCallback(
    async function run() {
      last.current += 1;
      const own = last.current;
      const next = await read();
      if (own !== last.current) return next;
      setAnswer(next);
      if (isBlocked(next)) {
        onceUnblocked(() => {
          if (own === last.current) void run();
        });
      }
      return next;
    },
    [read],
  );
  useEffect(() => {
    void again();
    const back = AppState.addEventListener("change", (state) => {
      if (front && state === "active") void again();
    });
    return () => {
      back.remove();
      last.current += 1;
    };
  }, [again, front]);
  return [answer, again] as const;
}

/** Reads `again` each time the person comes back to the screen from another one, such as a form. */
export function useReadOnReturn(again: () => Promise<unknown>) {
  const opened = useRef(false);
  useFocusEffect(
    useCallback(() => {
      if (opened.current) void again();
      opened.current = true;
    }, [again]),
  );
}
