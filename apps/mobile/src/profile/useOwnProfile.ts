import { useCallback, useEffect, useRef, useState } from "react";
import type { AccountApi, OwnNumbers, OwnProfile } from "../session/controller";
import type { Problem } from "../session/problems";

export type Loaded<T> =
  | { readonly kind: "loading" }
  | { readonly kind: "ready"; readonly value: T }
  | { readonly kind: "error"; readonly problem: Problem };

const LOADING = { kind: "loading" } as const;

/**
 * Loads the signed-in account's profile and its own numbers, after the
 * screen has drawn. Each part loads and fails on its own. Answers that
 * arrive after a newer request started are dropped. The posts are the
 * account's `ownPosts` list, which the composer adds to.
 */
export function useOwnProfile(api: AccountApi) {
  const [profile, setProfile] = useState<Loaded<OwnProfile | null>>(LOADING);
  const [numbers, setNumbers] = useState<Loaded<OwnNumbers>>(LOADING);
  const generation = useRef(0);
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);

  const loadHeader = useCallback(async () => {
    const mine = ++generation.current;
    const current = () => live.current && generation.current === mine;
    const [read, own] = await Promise.all([api.readProfile(), api.readOwnNumbers()]);
    if (!current()) return;
    setProfile(
      read.ok ? { kind: "ready", value: read.value } : { kind: "error", problem: read.problem },
    );
    setNumbers(
      own.ok ? { kind: "ready", value: own.value } : { kind: "error", problem: own.problem },
    );
  }, [api]);

  const retryHeader = useCallback(() => {
    setProfile(LOADING);
    void loadHeader();
  }, [loadHeader]);

  return { profile, numbers, loadHeader, retryHeader };
}
