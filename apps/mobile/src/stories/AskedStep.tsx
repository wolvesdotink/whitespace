import { PillButton } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { Outcome } from "../session/controller";
import type { Problem } from "../session/problems";

type Running =
  | { readonly kind: "idle" }
  | { readonly kind: "running" }
  | { readonly kind: "failed"; readonly problem: Problem };

/**
 * A step about a story, with the question of `Confirm` in its button's
 * place, as an own post's menu asks. In the viewer
 * `onAsk` pauses, so the story stays while the question shows. A failure says why,
 * and puts focus on "Try again".
 */
export function AskedStep({
  label,
  question,
  onAsk,
  onGo,
}: {
  label: string;
  question: string;
  onAsk?: () => void;
  onGo: () => Promise<Outcome<unknown>>;
}) {
  const intl = useIntl();
  const [state, setState] = useState<Running>({ kind: "idle" });
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const retry = useRef<FocusTarget>(null);
  const failed = state.kind === "failed";
  useEffect(() => {
    if (failed) refocus(retry.current);
  }, [failed]);
  const go = async () => {
    setState({ kind: "running" });
    const result = await onGo();
    // On success this control leaves the screen, with what it was about or without it.
    if (!result.ok) setState({ kind: "failed", problem: result.problem });
  };
  if (state.kind === "failed") {
    return (
      <ProblemNotice
        problem={state.problem}
        action={{
          label: intl.formatMessage({ id: "common.tryAgain" }),
          onPress: () => void go(),
          ref: retry,
        }}
      />
    );
  }
  return confirming ? (
    <Confirm
      question={question}
      confirmLabel={label}
      cancelLabel={intl.formatMessage({ id: "common.cancel" })}
      onConfirm={() => void go()}
      onCancel={cancel}
      busy={state.kind === "running"}
    />
  ) : (
    <View style={{ flexDirection: "row" }}>
      <PillButton
        ref={trigger}
        label={label}
        onPress={() => {
          onAsk?.();
          ask();
        }}
      />
    </View>
  );
}
