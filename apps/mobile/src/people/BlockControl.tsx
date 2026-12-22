import { PillButton, useTheme } from "@whitespace/ui";
import { useCallback, useEffect, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { BlockStore } from "../state/blocks";

/**
 * Blocks another account or lifts the block. Blocking asks first: a block
 * ends the follows in both directions. Unblocking asks nothing.
 */
export function BlockControl({
  store,
  account,
  handle,
}: {
  store: BlockStore;
  account: string;
  handle: string;
}) {
  const intl = useIntl();
  const theme = useTheme();
  useEffect(() => store.watch(account), [store, account]);
  const read = useCallback(() => store.get(account), [store, account]);
  const state = useSyncExternalStore(store.subscribe, read, read);
  const { confirming, ask, cancel, trigger } = useConfirmation();

  if (state.kind === "loading" || state.kind === "error") return null;

  const blocked = state.on;

  return (
    <View style={{ gap: theme.space.sm }} testID="block-control">
      {state.problem !== null && <ProblemNotice problem={state.problem} />}
      {confirming ? (
        <Confirm
          question={intl.formatMessage(
            { id: "block.confirm" },
            { handle: isolate(handle) },
          )}
          confirmLabel={intl.formatMessage({ id: "block.block" })}
          cancelLabel={intl.formatMessage({ id: "common.cancel" })}
          onConfirm={() => {
            cancel();
            void store.change(account, true);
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
            if (blocked) void store.change(account, false);
            else ask();
          }}
        />
      )}
    </View>
  );
}
