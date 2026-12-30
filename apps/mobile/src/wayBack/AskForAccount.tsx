import type { OwnWayBack } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { type ComponentRef, type ReactNode, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { Platform, type TextInput, View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus, focusField, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import type { Outcome } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import type { Found, WayBackApi } from "./api";
import { useWhose } from "./useWhose";

type At =
  | { readonly step: "look" | "address" }
  | { readonly step: "which"; readonly found: readonly Found[] }
  | { readonly step: "before"; readonly account: Found; readonly found: readonly Found[] }
  /** Somebody else asked before, and the link that stops it is on its way. */
  | { readonly step: "taken" };

/**
 * The way to a request: other ways in first, then the address and its code,
 * the account, and what it costs. Only the last press asks for the account.
 */
export function AskForAccount({
  api,
  own,
  onBegun,
  onBack,
}: {
  api: WayBackApi;
  own: readonly OwnWayBack[];
  onBegun: () => void;
  onBack: () => void;
}) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const whose = useWhose();
  const [at, setAt] = useState<At>({ step: "look" });
  const [typed, setTyped] = useState("");
  const [code, setCode] = useState("");
  const [asksCode, setAsksCode] = useState(false);
  const [mailed, setMailed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  /** A second code that is wrong is told like the first. */
  const [faults, setFaults] = useState(0);
  const running = useRef(false);
  const head = useRef<FocusTarget>(null);
  const codeField = useRef<ComponentRef<typeof TextInput>>(null);
  const stood = useRef<At["step"] | null>(null);
  const { step } = at;
  useEffect(() => {
    if (busy) return;
    if (step === "address" && asksCode) focusField(codeField.current);
    else if (stood.current !== step) focus(head.current);
    // The button that was off while it worked lost the focus.
    else refocus(head.current);
    stood.current = step;
  }, [step, asksCode, busy]);

  const address = typed.trim();
  const proof = { address, code: code.replace(/\s/g, "") };
  const run = async <T,>(act: () => Promise<Outcome<T>>, then: (value: T) => void) => {
    // A second press can come before the button is off.
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setProblem(null);
    const answer = await act();
    running.current = false;
    setBusy(false);
    if (answer.ok) return then(answer.value);
    setProblem(answer.problem);
    setFaults((count) => count + 1);
    // The code ends while somebody reads. A new one goes to the same address.
    if (answer.problem.kind === "email") setAt({ step: "address" });
  };
  const mail = () => {
    setCode("");
    setMailed(false);
    const language = intl.locale.startsWith("de") ? "de" : "en";
    return run(
      () => api.askCode(address, language),
      () => {
        setAsksCode(true);
        setMailed(true);
      },
    );
  };
  const find = () =>
    run(
      () => api.accounts(proof),
      (found) => setAt({ step: "which", found }),
    );
  // The other one may have ended since. Then the person can choose the account.
  const sendLink = ({ account }: Found) =>
    run(
      () => api.sendLinks(proof),
      (found) => {
        const runs = found.some((one) => one.account === account && one.running);
        setAt(runs ? { step: "taken" } : { step: "which", found });
      },
    );
  const begin = (account: Found) =>
    run(
      () => api.begin(account, proof),
      (value) => (value === "began" ? onBegun() : setAt({ step: "taken" })),
    );
  const go = (next: At) => () => {
    setProblem(null);
    setAt(next);
  };

  // What is wrong in a field. Without addresses at the hub no field is.
  const fault = problem?.kind === "email" && problem.why !== "unavailable" ? problem.why : null;
  const error = (here: boolean) =>
    problem !== null && fault !== null && here
      ? { error: intl.formatMessage({ id: messageOf(problem).id }), errorKey: faults }
      : {};
  const page = (back: () => void, title: string, children: ReactNode, actions?: ReactNode) => (
    <ActionScreen testID="way-back" back={back} backDisabled={busy} actions={actions}>
      <View ref={head} tabIndex={-1}>
        <Text variant="headline" level={1}>
          {title}
        </Text>
      </View>
      {problem !== null && fault === null && <ProblemNotice problem={problem} />}
      {children}
    </ActionScreen>
  );

  switch (at.step) {
    case "look":
      return page(
        onBack,
        say("wayBack.title"),
        <>
          <Text>{say("wayBack.look")}</Text>
          <Text>{say("wayBack.slow")}</Text>
        </>,
        <PillButton label={say("wayBack.none")} onPress={go({ step: "address" })} />,
      );
    case "address":
      return page(
        go({ step: "look" }),
        say("wayBack.title"),
        <>
          <Text>{say("wayBack.address")}</Text>
          <TextField
            testID="way-back-address"
            label={say("email.field")}
            value={typed}
            onChangeText={(next) => {
              setTyped(next);
              setAsksCode(false);
              setProblem(null);
            }}
            inputMode="email"
            autoCapitalize="none"
            autoComplete="email"
            autoCorrect={false}
            spellCheck={false}
            disabled={busy}
            {...error(fault === "invalid")}
          />
          {asksCode && (
            <>
              {mailed && (
                <Text role="alert">
                  {intl.formatMessage({ id: "wayBack.sent" }, { address: isolate(address) })}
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
                {...error(fault !== "invalid")}
              />
              <PillButton label={say("email.again")} onPress={() => void mail()} disabled={busy} />
            </>
          )}
        </>,
        <PillButton
          variant="primary"
          label={say(busy ? "email.working" : asksCode ? "wayBack.next" : "wayBack.send")}
          onPress={() => void (asksCode ? find() : mail())}
          disabled={busy || address === "" || (asksCode && proof.code.length !== 8)}
        />,
      );
    case "which":
      return page(
        go({ step: "address" }),
        say("wayBack.which"),
        at.found.map((account) => {
          const isOwn = own.some((request) => request.account === account.account);
          const taken = account.running && !isOwn;
          return (
            <Panel key={account.account} gap="lg">
              <Text variant="label">{whose(account.handle)}</Text>
              {!account.way_back && <Text>{say("wayBack.off")}</Text>}
              {account.way_back && taken && <Text>{say("wayBack.taken")}</Text>}
              {account.way_back && (
                <PillButton
                  label={say(taken ? "wayBack.link" : "wayBack.choose")}
                  onPress={
                    taken
                      ? () => void sendLink(account)
                      : go({ step: "before", account, found: at.found })
                  }
                  disabled={busy}
                />
              )}
            </Panel>
          );
        }),
      );
    case "before":
      return page(
        go({ step: "which", found: at.found }),
        intl.formatMessage({ id: "wayBack.askFor" }, { whose: whose(at.account.handle) }),
        <>
          <Text>{say("wayBack.when")}</Text>
          <Text>{say("wayBack.back")}</Text>
          <Text>{say("wayBack.gone")}</Text>
          <Text>{say(Platform.OS === "web" ? "wayBack.browser" : "wayBack.app")}</Text>
        </>,
        <PillButton
          variant="primary"
          label={say(busy ? "email.working" : "wayBack.begin")}
          onPress={() => void begin(at.account)}
          disabled={busy}
        />,
      );
    case "taken":
      return page(
        onBack,
        say("wayBack.title"),
        <Text role="alert">{say("wayBack.linkSent")}</Text>,
      );
  }
}
