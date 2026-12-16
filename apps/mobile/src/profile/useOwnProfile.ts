import { useCallback, useEffect, useRef, useState } from "react";
import type { AccountApi, OwnNumbers, OwnPost, OwnProfile } from "../session/controller";
import type { Problem } from "../session/problems";

export type Loaded<T> =
  | { readonly kind: "loading" }
  | { readonly kind: "ready"; readonly value: T }
  | { readonly kind: "error"; readonly problem: Problem };

export type PostsState = {
  readonly first: Loaded<null>;
  readonly items: readonly OwnPost[];
  readonly next: string | null;
  readonly more:
    | { readonly kind: "idle" | "loading" | "end" }
    | { readonly kind: "error"; readonly problem: Problem };
};

const LOADING = { kind: "loading" } as const;
const NO_POSTS: PostsState = { first: LOADING, items: [], next: null, more: { kind: "end" } };

/**
 * Loads the signed-in account's profile, its own numbers and its posts,
 * after the screen has drawn. Each part loads and fails on its own, so a
 * slow timeline does not hold back the header. Answers that arrive after a
 * newer request started are dropped.
 */
export function useOwnProfile(api: AccountApi) {
  const [profile, setProfile] = useState<Loaded<OwnProfile | null>>(LOADING);
  const [numbers, setNumbers] = useState<Loaded<OwnNumbers>>(LOADING);
  const [posts, setPosts] = useState<PostsState>(NO_POSTS);
  const [refreshing, setRefreshing] = useState(false);
  const generation = useRef({ header: 0, posts: 0 });
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);

  const loadHeader = useCallback(async () => {
    const mine = ++generation.current.header;
    const current = () => live.current && generation.current.header === mine;
    const [read, own] = await Promise.all([api.readProfile(), api.readOwnNumbers()]);
    if (!current()) return;
    setProfile(
      read.ok ? { kind: "ready", value: read.value } : { kind: "error", problem: read.problem },
    );
    setNumbers(
      own.ok ? { kind: "ready", value: own.value } : { kind: "error", problem: own.problem },
    );
  }, [api]);

  const loadFirstPage = useCallback(async () => {
    const mine = ++generation.current.posts;
    const answer = await api.readPosts(null);
    if (!live.current || generation.current.posts !== mine) return;
    setPosts(
      answer.ok
        ? {
            first: { kind: "ready", value: null },
            items: answer.value.posts,
            next: answer.value.nextCursor,
            more: { kind: answer.value.nextCursor === null ? "end" : "idle" },
          }
        : { ...NO_POSTS, first: { kind: "error", problem: answer.problem } },
    );
  }, [api]);

  const loadMore = useCallback(async () => {
    const cursor = posts.next;
    if (cursor === null || posts.more.kind === "loading") return;
    const mine = generation.current.posts;
    setPosts((current) => ({ ...current, more: { kind: "loading" } }));
    const answer = await api.readPosts(cursor);
    if (!live.current || generation.current.posts !== mine) return;
    setPosts((current) =>
      answer.ok
        ? {
            ...current,
            // A post can move to the next page while the list is read; it
            // shows once.
            items: [
              ...current.items,
              ...answer.value.posts.filter(
                (post) => !current.items.some((seen) => seen.id === post.id),
              ),
            ],
            next: answer.value.nextCursor,
            more: { kind: answer.value.nextCursor === null ? "end" : "idle" },
          }
        : { ...current, more: { kind: "error", problem: answer.problem } },
    );
  }, [api, posts.next, posts.more.kind]);

  const refresh = useCallback(async () => {
    setRefreshing(true);
    await Promise.all([loadHeader(), loadFirstPage()]);
    if (live.current) setRefreshing(false);
  }, [loadHeader, loadFirstPage]);

  const retryHeader = useCallback(() => {
    setProfile(LOADING);
    void loadHeader();
  }, [loadHeader]);

  const retryPosts = useCallback(() => {
    setPosts(NO_POSTS);
    void loadFirstPage();
  }, [loadFirstPage]);

  return {
    profile,
    numbers,
    posts,
    refreshing,
    loadHeader,
    loadFirstPage,
    loadMore,
    refresh,
    retryHeader,
    retryPosts,
  };
}
