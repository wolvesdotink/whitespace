import { IconButton, PillButton, useTheme } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ProblemNotice } from "../components/ProblemNotice";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { Problem } from "../session/problems";

type MenuState =
  | { readonly kind: "closed" }
  | { readonly kind: "open" }
  | { readonly kind: "deleting" }
  | { readonly kind: "failed"; readonly problem: Problem };

export type PostMenuProps = {
  /** Deletes the post at the hub. The caller takes it out of its lists once the hub did. */
  onDelete: () => Promise<{ ok: true } | { ok: false; problem: Problem }>;
};

/**
 * The menu of one of the account's own posts. Its one item deletes the
 * post, after a question in place of the button, as `Confirm` asks: a
 * deleted post cannot come back, and its id is never published again.
 */
export function PostMenu({ onDelete }: PostMenuProps) {
  const intl = useIntl();
  const theme = useTheme();
  const [state, setState] = useState<MenuState>({ kind: "closed" });
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const open = state.kind !== "closed";

  const remove = async () => {
    setState({ kind: "deleting" });
    const result = await onDelete();
    // On success the post leaves the list, and this menu with it.
    if (!result.ok) setState({ kind: "failed", problem: result.problem });
  };

  let content: React.ReactElement | null = null;
  switch (state.kind) {
    case "closed":
      break;
    case "open":
    case "deleting":
      content = confirming ? (
        <Confirm
          question={intl.formatMessage({ id: "postMenu.confirm" })}
          confirmLabel={intl.formatMessage({ id: "postMenu.delete" })}
          cancelLabel={intl.formatMessage({ id: "common.cancel" })}
          onConfirm={() => void remove()}
          onCancel={cancel}
          busy={state.kind === "deleting"}
        />
      ) : (
        <View style={{ flexDirection: "row" }}>
          <PillButton
            ref={trigger}
            label={intl.formatMessage({ id: "postMenu.delete" })}
            onPress={ask}
          />
        </View>
      );
      break;
    case "failed":
      content = (
        <ProblemNotice
          problem={state.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void remove(),
          }}
        />
      );
      break;
  }

  return (
    <>
      <IconButton
        icon="more"
        label={intl.formatMessage({ id: "postMenu.label" })}
        expanded={open}
        onPress={() => {
          if (open) cancel();
          setState(open ? { kind: "closed" } : { kind: "open" });
        }}
      />
      {content !== null && (
        <View style={{ width: "100%", gap: theme.space.sm }} testID="post-menu">
          {content}
        </View>
      )}
    </>
  );
}
