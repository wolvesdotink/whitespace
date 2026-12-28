import type { PasskeyQuestion } from "@whitespace/crypto/passkey";
import { useCallback, useEffect, useRef, useSyncExternalStore } from "react";

const never = () => () => {};

/** Whether the system asks for a passkey now. Somebody without one takes another way meanwhile. */
export function useIsAsked(question: PasskeyQuestion | undefined): boolean {
  const isOpen = () => question?.isOpen() ?? false;
  return useSyncExternalStore(question?.subscribe ?? never, isOpen, isOpen);
}

/**
 * The question that one act of a page asks. It ends with `close`, and with
 * the page: on a phone a question can stay open over the page that comes
 * next, and its answer would still do the act.
 */
export function useQuestion(question: PasskeyQuestion | undefined) {
  const isMine = useRef(false);
  const isAsked = useIsAsked(question) && isMine.current;
  const close = useCallback(() => {
    if (isMine.current) question?.close();
  }, [question]);
  useEffect(() => close, [close]);
  const ask = async <T>(use: () => Promise<T>): Promise<T> => {
    isMine.current = true;
    try {
      return await use();
    } finally {
      isMine.current = false;
    }
  };
  return { ask, isAsked, close };
}
