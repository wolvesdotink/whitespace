import { Notice, Text } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { AppState } from "react-native";
import { ProblemNotice } from "../components/ProblemNotice";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import type { ConversationStore, MessagesSnapshot } from "./store";

/**
 * The conversations, for a page with the name of `account`, or of nobody
 * beside those the account writes with. The hub is asked for new messages while
 * the page is in `front`: on top, in an app or a tab that shows.
 */
export function useConversations(api: AccountApi, account: string | null) {
  const store = storesFor(api).conversations;
  const focused = useIsFocused();
  const [shows, setShows] = useState(AppState.currentState !== "background");
  useEffect(() => {
    const change = AppState.addEventListener("change", (state) => setShows(state !== "background"));
    return () => change.remove();
  }, []);
  const front = focused && shows;
  useEffect(() => (front ? store.watch(account) : undefined), [store, account, front]);
  return { store, front, ...useSnapshot(store) };
}

/** That the messages load, why they did not, or why the hub was not reached. */
export function OpeningState({
  store,
  phase,
  problem,
}: Pick<MessagesSnapshot, "phase" | "problem"> & { store: ConversationStore }) {
  const intl = useIntl();
  const again = {
    label: intl.formatMessage({ id: "common.tryAgain" }),
    onPress: () => void store.look(),
  };
  switch (phase) {
    case "loading":
      return (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "messages.loading" })}
        </Text>
      );
    case "failed":
      return (
        <Notice
          testID="messages-failed"
          text={intl.formatMessage({ id: "messages.failed" })}
          action={again}
        />
      );
    case "ready":
      return problem === null ? null : <ProblemNotice problem={problem} action={again} />;
  }
}
