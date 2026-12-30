import { PillButton, Text } from "@whitespace/ui";
import { useCallback, useEffect, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import type { AccountApi } from "../session/controller";
import type { PageKind } from "../session/problems";
import { storesFor } from "../state/accountStores";
import type { BlockStore } from "../state/blocks";
import type { FollowStore } from "../state/follows";

/** What `store` knows about `account`, as it changes. */
export function useStateOf<S>(
  store: { subscribe: FollowStore["subscribe"]; get(account: string): S },
  account: string,
): S {
  const read = useCallback(() => store.get(account), [store, account]);
  return useSyncExternalStore(store.subscribe, read, read);
}

/**
 * Why the follow or block state could not be read or changed, across the
 * whole width. It goes before the row that holds the control: beside the
 * buttons the sentence would be a column a word wide, or run off the screen.
 */
export function StateNotice({
  store,
  account,
}: {
  store: FollowStore | BlockStore;
  account: string;
}) {
  const intl = useIntl();
  const state = useStateOf<ReturnType<typeof store.get>>(store, account);
  if (state.kind === "loading" || state.problem === null) return null;
  return (
    <View style={{ width: "100%" }}>
      <ProblemNotice
        problem={state.problem}
        {...(state.kind === "error" && {
          action: {
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void store.retry(account),
          },
        })}
      />
    </View>
  );
}

/**
 * Follows another account or stops following it. The state comes from the
 * account's `FollowStore`, which this control keeps while it shows.
 * Unfollowing asks nothing first: following again is one tap away. The
 * button shows the result, and the announcer tells it to screen readers.
 * `StateNotice` says what failed.
 */
export function FollowControl({
  api,
  account,
  name,
  page,
}: {
  api: AccountApi;
  account: string;
  name: string;
  /** What `account` is, unless a person. */
  page?: PageKind | undefined;
}) {
  const intl = useIntl();
  const { followStore: store, announcer } = storesFor(api);
  useEffect(() => store.watch(account), [store, account]);
  const state = useStateOf(store, account);

  switch (state.kind) {
    case "loading":
      return (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "follow.checking" })}
        </Text>
      );
    case "error":
      return null;
    case "ready": {
      const { on, busy } = state;
      const change = async () => {
        if (!(await store.change(account, !on, page))) return;
        announcer.say(on ? "follow.youUnfollowed" : "follow.youFollow", { name: isolate(name) });
      };
      return (
        <View style={{ flexGrow: 1, maxWidth: "100%" }} testID="follow-control">
          <PillButton
            variant={on ? "soft" : "primary"}
            label={intl.formatMessage({
              id: busy
                ? on
                  ? "follow.unfollowing"
                  : "follow.following"
                : on
                  ? "follow.unfollow"
                  : "follow.follow",
            })}
            disabled={busy}
            onPress={() => void change()}
          />
        </View>
      );
    }
  }
}
