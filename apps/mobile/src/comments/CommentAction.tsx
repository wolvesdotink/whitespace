import type { MessageId } from "@whitespace/i18n";
import { PillButton } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { Problem } from "../session/problems";

/** What an action on a comment at the hub ended with. */
export type ActionResult = { ok: true } | { ok: false; problem: Problem };

/** Whether trying the action again can help. */
function canRetry(problem: Problem): boolean {
  switch (problem.kind) {
    case "appeal_gone":
    case "account_deleted":
    case "device_not_accepted":
      return false;
    default:
      return true;
  }
}

/**
 * A button that acts on one comment at the hub. `labels` says its words
 * and, with `values`, its name for screen readers. With `question`, it
 * asks first in place of the button, as `Confirm` does. On success the
 * caller takes the button off the screen, and moves focus and announces.
 * A refusal shows in place of the button, with "Try again" unless that
 * cannot help, and gets focus, as a failed deletion in `PostMenu` does.
 */
export function CommentAction({
  labels,
  values,
  question,
  run,
  testID,
}: {
  labels: { readonly label: MessageId; readonly name: MessageId };
  values: Record<string, string | Date>;
  question?: MessageId;
  run: () => Promise<ActionResult>;
  testID?: string;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const [running, setRunning] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const landing = useRef<FocusTarget>(null);
  useEffect(() => {
    if (problem !== null) refocus(landing.current);
  }, [problem]);
  const act = async () => {
    setProblem(null);
    setRunning(true);
    const result = await run();
    if (result.ok) return;
    setProblem(result.problem);
    setRunning(false);
  };
  const label = intl.formatMessage({ id: labels.label });
  if (problem !== null) {
    const retry = {
      label: intl.formatMessage({ id: "common.tryAgain" }),
      onPress: () => void act(),
      ref: landing,
    };
    return canRetry(problem) ? (
      <View style={{ width: "100%" }}>
        <ProblemNotice problem={problem} action={retry} />
      </View>
    ) : (
      <View ref={landing} tabIndex={-1} style={{ width: "100%" }}>
        <ProblemNotice problem={problem} />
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
          busy={running}
        />
      </View>
    );
  }
  return (
    <PillButton
      ref={trigger}
      {...(testID !== undefined && { testID })}
      label={label}
      name={intl.formatMessage({ id: labels.name }, values)}
      disabled={running}
      onPress={question === undefined ? () => void act() : ask}
    />
  );
}
