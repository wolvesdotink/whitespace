import { PillButton, Text, useTheme } from "@whitespace/ui";
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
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
 * line beside the button is a polite live region, so the result of a
 * change is read out. `StateNotice` says what failed.
 */
export function FollowControl({
  store,
  account,
  name,
}: {
  store: FollowStore;
  account: string;
  name: string;
}) {
  const intl = useIntl();
  const theme = useTheme();
  useEffect(() => store.watch(account), [store, account]);
  const state = useStateOf(store, account);
  // Whether the hub took an unfollow while this control showed, so that a
  // line says so: an unfollow leaves nothing else to read.
  const [unfollowed, setUnfollowed] = useState(false);
  useEffect(
    () =>
      store.onChange((changed, on) => {
        if (changed === account) setUnfollowed(!on);
      }),
    [store, account],
  );

  switch (state.kind) {
    case "loading":
      return (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "follow.checking" })}
        </Text>
      );
    case "error":
      return null;
    case "ready":
      return (
        <View style={{ flex: 1, minWidth: 0 }} testID="follow-control">
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              flexWrap: "wrap",
              gap: theme.space.sm,
            }}
          >
            <View
              style={{ flexGrow: 1, flexShrink: 1, minWidth: 0 }}
              aria-live="polite"
              testID="follow-line"
            >
              {(state.on || unfollowed) && (
                <Text>
                  {intl.formatMessage(
                    { id: state.on ? "follow.youFollow" : "follow.youUnfollowed" },
                    { name: isolate(name) },
                  )}
                </Text>
              )}
            </View>
            <PillButton
              variant={state.on ? "outline" : "primary"}
              label={intl.formatMessage({
                id: state.busy
                  ? state.on
                    ? "follow.unfollowing"
                    : "follow.following"
                  : state.on
                    ? "follow.unfollow"
                    : "follow.follow",
              })}
              disabled={state.busy}
              onPress={() => void store.change(account, !state.on)}
            />
          </View>
        </View>
      );
  }
}
