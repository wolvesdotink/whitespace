import { useCallback, useEffect, useRef } from "react";

/**
 * The signal of the exchange that a page has under way. Another one, and
 * leaving the page, end the one before.
 */
export function useExchange(): () => AbortSignal {
  const current = useRef<AbortController>(null);
  useEffect(() => () => current.current?.abort(), []);
  return useCallback(() => {
    current.current?.abort();
    current.current = new AbortController();
    return current.current.signal;
  }, []);
}
