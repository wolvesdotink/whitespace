import type { MessageId } from "@whitespace/i18n";
import { PillButton } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { Problem } from "../session/problems";

/**
 * A button that acts on another account's comment at the hub, named with
 * its writer, as `labels` says. With `question`, it asks first in place of
 * the button, as `Confirm` does. On success the caller takes the comment
 * out of its list, and this button with it. A refusal shows in place of
 * the button with "Try again", which gets focus, as a failed deletion in
 * `PostMenu` does.
 */
export function CommentAction({
  labels,
  writer,
  question,
  run,
}: {
  labels: { readonly label: MessageId; readonly name: MessageId };
  writer: string;
  question?: MessageId;
  run: () => Promise<{ ok: true } | { ok: false; problem: Problem }>;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const [state, setState] = useState<
    { kind: "idle" } | { kind: "running" } | { kind: "failed"; problem: Problem }
  >({ kind: "idle" });
  const retry = useRef<FocusTarget>(null);
  const failed = state.kind === "failed";
  useEffect(() => {
    if (failed) refocus(retry.current);
  }, [failed]);
  const act = async () => {
    setState({ kind: "running" });
    const result = await run();
    if (!result.ok) setState({ kind: "failed", problem: result.problem });
  };
  const label = intl.formatMessage({ id: labels.label });
  if (state.kind === "failed") {
    return (
      <View style={{ width: "100%" }}>
        <ProblemNotice
          problem={state.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void act(),
            ref: retry,
          }}
        />
      </View>
    );
  }
  if (question !== undefined && confirming) {
    return (
      <View style={{ width: "100%" }}>
        <Confirm
          question={intl.formatMessage({ id: question })}
          confirmLabel={label}
          cancelLabel={intl.formatMessage({ id: "common.cancel" })}
          onConfirm={() => void act()}
          onCancel={cancel}
          busy={state.kind === "running"}
        />
      </View>
    );
  }
  return (
    <PillButton
      ref={trigger}
      label={label}
      name={intl.formatMessage({ id: labels.name }, { name: isolate(writer) })}
      disabled={state.kind === "running"}
      onPress={question === undefined ? () => void act() : ask}
    />
  );
}
