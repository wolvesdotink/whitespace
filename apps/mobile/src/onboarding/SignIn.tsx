import { IconButton, Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import type { TextInput } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { messageOf, type Problem } from "../session/problems";
import { PhraseField } from "./PhraseField";

/**
 * Signs in to an existing account with its handle and recovery phrase. What
 * went wrong shows at the field that has to change, and the focus moves
 * there. Both fields keep their text until the screen closes.
 */
export function SignIn({
  onSignIn,
  onBack,
}: {
  /** Resolves why nobody was signed in, or `null` once the session has moved on. */
  onSignIn: (handle: string, phrase: string) => Promise<Problem | null>;
  onBack: () => void;
}) {
  const intl = useIntl();
  const [handle, setHandle] = useState("");
  const [phrase, setPhrase] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const handleField = useRef<ComponentRef<typeof TextInput>>(null);
  const phraseField = useRef<ComponentRef<typeof TextInput>>(null);
  const running = useRef(false);
  const why = problem?.kind === "sign_in" ? problem.why : problem?.kind;
  const at =
    why === "no_account"
      ? "handle"
      : why === "phrase" || why === "other_root_key"
        ? "phrase"
        : null;
  useEffect(() => {
    if (problem === null) return;
    if (at === "handle") handleField.current?.focus();
    if (at === "phrase") phraseField.current?.focus();
  }, [problem, at]);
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
    setProblem(await onSignIn(handle, phrase));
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
          disabled={busy || handle.trim() === "" || phrase.trim() === ""}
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
        <TextField
          ref={handleField}
          testID="sign-in-handle"
          label={intl.formatMessage({ id: "profileForm.handle" })}
          value={handle}
          onChangeText={setHandle}
          {...(at === "handle" && error)}
          autoCapitalize="none"
          autoComplete="username"
          autoCorrect={false}
          spellCheck={false}
          disabled={busy}
        />
        <PhraseField
          ref={phraseField}
          value={phrase}
          onChangeText={setPhrase}
          {...(at === "phrase" && error)}
          disabled={busy}
        />
        {problem !== null && at === null && <ProblemNotice problem={problem} />}
      </Panel>
    </ActionScreen>
  );
}
