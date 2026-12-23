import { IconButton, Panel, PillButton, Text } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import type { TextInput } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { messageOf, type Problem } from "../session/problems";
import { PhraseField } from "./PhraseField";

/**
 * Signs in to an existing account with its recovery phrase alone. What is
 * wrong with the words shows at their field, and the focus moves there. The
 * field keeps its text until the screen closes.
 */
export function SignIn({
  onSignIn,
  onBack,
}: {
  /** Resolves why nobody was signed in, or `null` once the session has moved on. */
  onSignIn: (phrase: string) => Promise<Problem | null>;
  onBack: () => void;
}) {
  const intl = useIntl();
  const [phrase, setPhrase] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const field = useRef<ComponentRef<typeof TextInput>>(null);
  const running = useRef(false);
  const why = problem?.kind === "sign_in" ? problem.why : problem?.kind;
  const atWords = why === "phrase" || why === "phrase_replaced" || why === "no_account";
  useEffect(() => {
    if (problem !== null && atWords) field.current?.focus();
  }, [problem, atWords]);
  const error =
    problem === null
      ? {}
      : { error: intl.formatMessage({ id: messageOf(problem).id }, messageOf(problem).values) };
  const submit = async () => {
    // A second press can come before the button is disabled.
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setProblem(null);
    setProblem(await onSignIn(phrase));
    setBusy(false);
    running.current = false;
  };
  return (
    <ActionScreen
      testID="sign-in"
      actions={
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: busy ? "signIn.busy" : "signIn.submit" })}
          onPress={() => void submit()}
          disabled={busy || phrase.trim() === ""}
        />
      }
    >
      <IconButton
        icon="back"
        label={intl.formatMessage({ id: "common.back" })}
        onPress={onBack}
        disabled={busy}
      />
      <Panel gap="lg">
        <Text variant="title" level={1}>
          {intl.formatMessage({ id: "signIn.title" })}
        </Text>
        <Text>{intl.formatMessage({ id: "signIn.body" })}</Text>
        <PhraseField
          ref={field}
          value={phrase}
          onChangeText={setPhrase}
          {...(atWords && error)}
          disabled={busy}
        />
        {problem !== null && !atWords && <ProblemNotice problem={problem} />}
      </Panel>
    </ActionScreen>
  );
}
