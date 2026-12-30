import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text, TextField } from "@whitespace/ui";
import { type ComponentRef, type ReactNode, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { type TextInput, View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus, focusField, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import type { Outcome } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import type { WayBackApi } from "./api";
import { useWhose } from "./useWhose";

/** A request with which this device can take the account now. */
export interface Ready {
  readonly account: string;
  readonly handle: string | null;
  /** Where the code goes. The new key to the account signs for the same one. */
  readonly address: string;
}

/** The last step, from day 14 on: what is lost for good with it, and then the code. */
export function TakeBack({
  api,
  ready: { account, handle, address },
  onTaken,
  onNotNow,
  onBack,
}: {
  api: WayBackApi;
  ready: Ready;
  /** The account is stored on this device. */
  onTaken: () => void;
  /** The request does not run any more, or cannot end yet. */
  onNotNow: () => void;
  onBack: () => void;
}) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const title = intl.formatMessage({ id: "takeBack.title" }, { whose: useWhose()(handle) });
  const [asksCode, setAsksCode] = useState(false);
  const [mailed, setMailed] = useState(false);
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [faults, setFaults] = useState(0);
  const running = useRef(false);
  const head = useRef<FocusTarget>(null);
  const codeField = useRef<ComponentRef<typeof TextInput>>(null);
  const stood = useRef(false);
  useEffect(() => {
    if (busy) return;
    if (asksCode) focusField(codeField.current);
    else if (!stood.current) focus(head.current);
    // The button that was off while it worked lost the focus.
    else refocus(head.current);
    stood.current = !asksCode;
  }, [asksCode, busy]);

  const digits = code.replace(/\s/g, "");
  const run = async (act: () => Promise<Outcome<"done" | "not_now">>, then: () => void) => {
    // A second press can come before the button is off.
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setProblem(null);
    const answer = await act();
    running.current = false;
    setBusy(false);
    if (answer.ok) return answer.value === "done" ? then() : onNotNow();
    setProblem(answer.problem);
    setFaults((count) => count + 1);
  };
  const mail = () => {
    setCode("");
    setMailed(false);
    return run(
      () => api.askLastCode(account),
      () => {
        setAsksCode(true);
        setMailed(true);
      },
    );
  };
  const take = () => run(() => api.finish(account, { address, code: digits }), onTaken);

  const wrong = asksCode && problem?.kind === "email" ? problem : null;
  const page = (back: () => void, children: ReactNode, actions: ReactNode) => (
    <ActionScreen testID="way-back" back={back} backDisabled={busy} actions={actions}>
      <View ref={head} tabIndex={-1}>
        <Text variant="headline" level={1}>
          {title}
        </Text>
      </View>
      {problem !== null && wrong === null && <ProblemNotice problem={problem} />}
      {children}
    </ActionScreen>
  );
  if (!asksCode) {
    return page(
      onBack,
      <>
        <Text>{say("takeBack.gone")}</Text>
        <Text>{say("takeBack.look")}</Text>
        <Text>{intl.formatMessage({ id: "takeBack.address" }, { address: isolate(address) })}</Text>
      </>,
      <PillButton
        label={say(busy ? "email.working" : "wayBack.send")}
        onPress={() => void mail()}
        disabled={busy}
      />,
    );
  }
  return page(
    () => {
      setProblem(null);
      setAsksCode(false);
    },
    <>
      {mailed && (
        <Text role="alert">
          {intl.formatMessage({ id: "email.sent" }, { address: isolate(address) })}
        </Text>
      )}
      <TextField
        ref={codeField}
        testID="way-back-code"
        label={say("email.code")}
        value={code}
        onChangeText={setCode}
        inputMode="numeric"
        autoComplete="one-time-code"
        disabled={busy}
        {...(wrong && {
          error: intl.formatMessage({ id: messageOf(wrong).id }),
          errorKey: faults,
        })}
      />
      <PillButton label={say("email.again")} onPress={() => void mail()} disabled={busy} />
      <Text>{say("takeBack.last")}</Text>
    </>,
    <PillButton
      variant="primary"
      label={say(busy ? "email.working" : "takeBack.take")}
      onPress={() => void take()}
      disabled={busy || digits.length !== 8}
    />,
  );
}
