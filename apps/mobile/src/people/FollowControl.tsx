import { PillButton, Text, useTheme } from "@whitespace/ui";
import { useCallback, useEffect, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import type { FollowStore } from "../state/follows";

/**
 * Follows another account or stops following it. The state comes from the
 * account's `FollowStore`, which this control keeps while it shows.
 * Unfollowing asks nothing first: following again is one tap away.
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
  const read = useCallback(() => store.get(account), [store, account]);
  const state = useSyncExternalStore(store.subscribe, read, read);

  switch (state.kind) {
    case "loading":
      return (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "follow.checking" })}
        </Text>
      );
    case "error":
      return (
        <ProblemNotice
          problem={state.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void store.retry(account),
          }}
        />
      );
    case "ready":
      return (
        <View style={{ flex: 1, minWidth: 0, gap: theme.space.sm }} testID="follow-control">
          {state.problem !== null && <ProblemNotice problem={state.problem} />}
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              flexWrap: "wrap",
              gap: theme.space.sm,
            }}
          >
            {state.on && (
              <View style={{ flexGrow: 1, flexShrink: 1, minWidth: 0 }}>
                <Text>
                  {intl.formatMessage({ id: "follow.youFollow" }, { name: isolate(name) })}
                </Text>
              </View>
            )}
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
