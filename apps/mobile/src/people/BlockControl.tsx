import { PillButton, useTheme } from "@whitespace/ui";
import { useCallback, useEffect, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import type { BlockStore } from "../state/blocks";

/**
 * Blocks another account or lifts the block. Blocking asks first and says
 * what a block does. Unblocking asks nothing.
 */
export function BlockControl({
  store,
  account,
  handle,
  name,
  api,
}: {
  store: BlockStore;
  account: string;
  handle: string;
  name: string;
  api: AccountApi;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const { announcer } = storesFor(api);
  useEffect(() => store.watch(account), [store, account]);
  const read = useCallback(() => store.get(account), [store, account]);
  const state = useSyncExternalStore(store.subscribe, read, read);
  const { confirming, ask, cancel, trigger } = useConfirmation();

  if (state.kind === "loading") return null;

  if (state.kind === "error") {
    return (
      <ProblemNotice
        problem={state.problem}
        action={{
          label: intl.formatMessage({ id: "common.tryAgain" }),
          onPress: () => void store.retry(account),
        }}
      />
    );
  }

  const blocked = state.on;

  return (
    // In the page's bar, a row, the question wraps only within a width.
    <View style={{ gap: theme.space.sm, maxWidth: "100%" }} testID="block-control">
      {state.problem !== null && <ProblemNotice problem={state.problem} />}
      {confirming ? (
        <Confirm
          question={intl.formatMessage({ id: "block.confirm" }, { handle: isolate(handle) })}
          confirmLabel={intl.formatMessage({ id: "block.block" })}
          cancelLabel={intl.formatMessage({ id: "common.cancel" })}
          onConfirm={() => {
            void store.change(account, true).then((result) => {
              cancel();
              if (result.ok) announcer.say("block.blocked", { name: isolate(name) });
            });
          }}
          onCancel={cancel}
          busy={state.busy}
        />
      ) : (
        <PillButton
          ref={trigger}
          label={intl.formatMessage({
            id: state.busy
              ? blocked
                ? "block.unblocking"
                : "block.blocking"
              : blocked
                ? "block.unblock"
                : "block.block",
          })}
          disabled={state.busy}
          onPress={() => {
            if (blocked) {
              void store.change(account, false).then((result) => {
                if (result.ok) announcer.say("block.unblocked", { name: isolate(name) });
              });
            } else ask();
          }}
        />
      )}
    </View>
  );
}
