import type { MessageId } from "@whitespace/i18n";
import { Icon, Panel, PillButton, Text } from "@whitespace/ui";
import { useCallback, useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { Confirm } from "../onboarding/Confirm";
import { useHiddenInSwitcher } from "../onboarding/switcher";
import type { Problem } from "../session/problems";
import type { Codes, NewDeviceAsks } from "./approval";
import { CodePicture } from "./CodePicture";
import { Scanner } from "./Scanner";
import { useExchange } from "./useExchange";

type At =
  | { readonly kind: "waiting" | "scan" }
  | { readonly kind: "code"; readonly text: string }
  | { readonly kind: "digits"; readonly digits: string }
  | {
      readonly kind: "whose";
      readonly handle: string | null;
      readonly answer: (own: boolean) => void;
    }
  | { readonly kind: "failed"; readonly problem: Problem };

/**
 * Signs this device in with the help of one that is signed in. It shows a code
 * for the other one, or scans that of a computer without a camera and then
 * shows six digits to type there. At the end the person says whether the
 * account is theirs: somebody who saw the code can answer with one of their
 * own. Leaving the page ends it at once.
 */
export function SignInByDevice({
  codes,
  onSignIn,
  onBack,
}: {
  codes: Codes;
  /** Resolves why nobody was signed in, or `null` once the session has moved on. */
  onSignIn: (asks: NewDeviceAsks) => Promise<Problem | null>;
  onBack: () => void;
}) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const exchange = useExchange();
  const [at, setAt] = useState<At>({ kind: "waiting" });
  const [trouble, setTrouble] = useState<Problem | null>(null);
  const start = useCallback(
    async (code: string | null) => {
      const signal = exchange();
      const show = (next: At) => {
        if (!signal.aborted) setAt(next);
      };
      show({ kind: "waiting" });
      setTrouble(null);
      const problem = await onSignIn({
        code,
        signal,
        showCode: ({ text }) => show({ kind: "code", text }),
        showDigits: (digits) => show({ kind: "digits", digits }),
        confirm: ({ handle }) =>
          new Promise((resolve) => {
            const answer = (own: boolean) => {
              show({ kind: "waiting" });
              resolve(own);
            };
            show({ kind: "whose", handle, answer });
          }),
        onTrouble: (why) => {
          if (!signal.aborted) setTrouble(why);
        },
      });
      if (problem !== null) show({ kind: "failed", problem });
    },
    [exchange, onSignIn],
  );
  useEffect(() => void start(null), [start]);
  const scan = () => {
    exchange();
    setTrouble(null);
    setAt({ kind: "scan" });
  };
  const scanInstead = <PillButton label={say("approval.scanInstead")} onPress={scan} />;
  const showCode = (label: MessageId) => (
    <PillButton label={say(label)} onPress={() => void start(null)} />
  );
  return (
    <ActionScreen
      testID="sign-in-by-device"
      back={onBack}
      {...(at.kind === "whose"
        ? {
            actions: (
              <Confirm
                question={
                  at.handle === null
                    ? say("approval.whoseUnnamed")
                    : intl.formatMessage(
                        { id: "approval.whose" },
                        { handle: isolate(`@${at.handle}`) },
                      )
                }
                confirmLabel={say("approval.mine")}
                cancelLabel={say("approval.notMine")}
                onConfirm={() => at.answer(true)}
                onCancel={() => at.answer(false)}
              />
            ),
          }
        : at.kind === "code"
          ? { actions: scanInstead }
          : at.kind === "scan"
            ? { actions: showCode("approval.showInstead") }
            : at.kind === "failed" && {
                actions: (
                  <>
                    {scanInstead}
                    {showCode("approval.newCode")}
                  </>
                ),
              })}
    >
      <Panel gap="lg">
        <Icon name="key" decorative />
        <Text variant="headline" level={1}>
          {say("approval.useTitle")}
        </Text>
        {at.kind === "failed" && <ProblemNotice problem={at.problem} />}
        {at.kind === "waiting" && (
          <>
            <Text aria-live="polite">{say("approval.waiting")}</Text>
            <Text tone="muted">{say("approval.leaveNew")}</Text>
          </>
        )}
        {at.kind === "code" && (
          <>
            <Text>{say("approval.useShow")}</Text>
            <CodePicture codes={codes} text={at.text} />
            <Text tone="muted">{say("approval.secret")}</Text>
          </>
        )}
        {at.kind === "scan" && (
          <>
            <Text>{say("approval.useScan")}</Text>
            <Scanner codes={codes} onCode={(text) => void start(text)} />
          </>
        )}
        {at.kind === "digits" && <Digits digits={at.digits} />}
        {trouble !== null && at.kind !== "failed" && <ProblemNotice problem={trouble} />}
      </Panel>
    </ActionScreen>
  );
}

function Digits({ digits }: { digits: string }) {
  const intl = useIntl();
  useHiddenInSwitcher();
  return (
    <>
      <Text>{intl.formatMessage({ id: "approval.digits" })}</Text>
      {/* With spaces, so that a screen reader says each one. */}
      <Text variant="title" align="center" role="alert" testID="approval-digits">
        {[...digits].join(" ")}
      </Text>
      <Text>{intl.formatMessage({ id: "approval.digitsThen" })}</Text>
    </>
  );
}
