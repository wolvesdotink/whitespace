import type { PasskeyQuestion } from "@whitespace/crypto/passkey";
import { usePathname } from "expo-router";
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import type { KeyFileApi } from "./passkeys";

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
 * still do the act. An act that asks only later, or not at all, runs in `ask`
 * as a whole: what another act of the app asks is not this page's to close.
 */
export function useQuestion(question: PasskeyQuestion | undefined) {
  // An act that was called off can end after the next one began.
  const mine = useRef(0);
  const isAsked = useIsAsked(question) && mine.current > 0;
  const close = useCallback(() => {
    if (mine.current > 0) question?.close();
  }, [question]);
  const page = usePathname();
  // biome-ignore lint/correctness/useExhaustiveDependencies: the page is what ends it.
  useEffect(() => close, [close, page]);
  const ask = async <T>(use: () => Promise<T>): Promise<T> => {
    mine.current += 1;
    try {
      return await use();
    } finally {
      mine.current -= 1;
    }
  };
  return { ask, isAsked, close };
}

const NO_FILE = { ok: false, problem: { kind: "key_file", why: "dismissed" } } as const;

/**
 * `useQuestion` for a key file. No page can close the dialog itself, and some
 * browsers do not say that somebody else did. So `close` ends the question
 * for the act, as the next one does, and what the person still chooses is
 * dropped.
 */
export function useFileQuestion(keyFile: KeyFileApi | undefined) {
  const end = useRef(() => {});
  const [isAsked, setAsked] = useState(false);
  const close = useCallback(() => end.current(), []);
  const page = usePathname();
  // biome-ignore lint/correctness/useExhaustiveDependencies: the page is what ends it.
  useEffect(() => close, [close, page]);
  const choose: KeyFileApi["open"] = async () => {
    if (keyFile === undefined) return NO_FILE;
    // Its dialog can still be open behind the new one.
    end.current();
    let isOver = false;
    let stop = () => {};
    const over = new Promise<typeof NO_FILE>((resolve) => {
      stop = () => {
        isOver = true;
        resolve(NO_FILE);
      };
    });
    end.current = stop;
    const opened = keyFile.open().then((answer) => {
      if (isOver && answer.ok) answer.value.secret.fill(0);
      return answer;
    });
    setAsked(true);
    try {
      return await Promise.race([over, opened]);
    } finally {
      if (end.current === stop) setAsked(false);
    }
  };
  return { choose, isAsked, close };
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
