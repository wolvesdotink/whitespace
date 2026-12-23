import { IconButton, Notice } from "@whitespace/ui";
import {
  type RefObject,
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { pageBehind } from "../components/wayOut";
import { type LikeStore, likeMessageOf } from "../state/likes";
import type { PagedList } from "../state/pagedList";

/**
 * Likes another account's post, or takes the like back: a toggle with a
 * heart, filled while this account likes the post. It shows no number:
 * only the post's author sees how many like it, on its own list.
 *
 * Until the hub said whether this account likes the post, the control shows
 * no state and takes no tap, since "not liked" would be a claim. If the read
 * failed, or a change's answer was lost, it shows the reload icon and a name
 * that says what a tap does then.
 */
export function LikeControl({ store, postId }: { store: LikeStore; postId: string }) {
  const intl = useIntl();
  const read = useCallback(() => store.get(postId), [store, postId]);
  const state = useSyncExternalStore(store.subscribe, read, read);
  const toggle = () => store.toggle(postId);
  switch (state.kind) {
    case "gone":
      return null;
    case "loading":
      return (
        <IconButton
          testID="like-control"
          icon="heart"
          label={intl.formatMessage({ id: "like.checking" })}
          onPress={toggle}
          disabled
        />
      );
    case "unread":
      return (
        <IconButton
          testID="like-control"
          icon="refresh"
          label={intl.formatMessage({ id: "like.unread" })}
          onPress={toggle}
        />
      );
    case "ready": {
      const unsure = state.held === null && state.sending === null;
      const problem = state.problem === null ? null : likeMessageOf(state.problem);
      const way = state.problem === null ? null : pageBehind(state.problem, intl);
      return (
        <>
          {unsure ? (
            <IconButton
              testID="like-control"
              icon="refresh"
              label={intl.formatMessage({ id: state.on ? "like.unsureOn" : "like.unsureOff" })}
              onPress={toggle}
            />
          ) : (
            <IconButton
              testID="like-control"
              icon="heart"
              label={intl.formatMessage({ id: "like.toggle" })}
              active={state.on}
              onPress={toggle}
            />
          )}
          {problem !== null && (
            <View style={{ width: "100%" }} testID="like-problem">
              <Notice
                text={intl.formatMessage({ id: problem.id }, problem.values)}
                {...(way !== null && { action: way })}
              />
            </View>
          )}
        </>
      );
    }
  }
}

/**
 * Tells `store` which posts this screen shows, as long as it shows them, so
 * the store reads what it does not know yet and lets go of what no screen
 * shows any more.
 */
export function useShownPosts(store: LikeStore, postIds: readonly string[]): void {
  const [token] = useState(() => ({}));
  const key = postIds.join(",");
  // biome-ignore lint/correctness/useExhaustiveDependencies: `key` stands for `postIds`, which is a new array on every render.
  useEffect(() => store.show(token, postIds), [store, token, key]);
  useEffect(() => () => store.show(token, []), [store, token]);
}

/**
 * Takes a post that the hub no longer publishes off `list`. Where the list
 * is in view, the focused control left with it, and focus goes to `start`.
 */
export function useDropGone<T extends { readonly id: string }>(
  likes: LikeStore,
  list: PagedList<T>,
  shown: boolean,
  start: RefObject<FocusTarget | null>,
): void {
  const inView = useLatest(shown);
  useEffect(
    () =>
      likes.onGone((postId) => {
        list.filter((post) => post.id !== postId);
        if (inView.current) focus(start.current);
      }),
    [likes, list, inView, start],
  );
}

/** A ref that holds the value of the last render, for a listener that outlives renders. */
export function useLatest<T>(value: T): RefObject<T> {
  const ref = useRef(value);
  ref.current = value;
  return ref;
}
