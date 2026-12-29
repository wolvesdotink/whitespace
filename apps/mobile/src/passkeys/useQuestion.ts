import type { PasskeyQuestion } from "@whitespace/crypto/passkey";
import { usePathname } from "expo-router";
import { useCallback, useEffect, useRef, useSyncExternalStore } from "react";

const never = () => () => {};

/** Whether the system asks for a passkey now. Somebody without one takes another way meanwhile. */
export function useIsAsked(question: PasskeyQuestion | undefined): boolean {
  const isOpen = () => question?.isOpen() ?? false;
  return useSyncExternalStore(question?.subscribe ?? never, isOpen, isOpen);
}

/**
 * The question that one act of a page asks. It ends with `close`, and once
 * another page is in front, which leaves this one in its place below: a
 * question can stay open over the page that comes next, and its answer would
 * still do the act.
 */
export function useQuestion(question: PasskeyQuestion | undefined) {
  const isMine = useRef(false);
  const isAsked = useIsAsked(question) && isMine.current;
  const close = useCallback(() => {
    if (isMine.current) question?.close();
  }, [question]);
  const page = usePathname();
  // biome-ignore lint/correctness/useExhaustiveDependencies: the page is what ends it.
  useEffect(() => close, [close, page]);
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

/**
 * Runs one act at a time. A second press that comes before the page has drawn
 * the button as busy does nothing.
 */
export function useOneAtATime() {
  const running = useRef(false);
  return useCallback(async (act: () => Promise<unknown>): Promise<void> => {
    if (running.current) return;
    running.current = true;
    try {
      await act();
    } finally {
      running.current = false;
    }
  }, []);
}
