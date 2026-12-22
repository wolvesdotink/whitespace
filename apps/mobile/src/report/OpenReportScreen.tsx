import type { MessageId } from "@whitespace/i18n";
import { IconButton, Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { legalHref } from "../legal/routes";
import { useLinkTo } from "../navigation/useLinkTo";
import { reportHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { ReportPanel } from "../reports/ReportsScreen";
import type { ReportEntry } from "../reports/reports";
import type { Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { useAccountApi } from "../session/SessionProvider";
import {
  type Addressed,
  findContent,
  newRequestId,
  readOpenReport,
  sendOpenReport,
} from "./openReport";
import { ReportScreen } from "./ReportScreen";

/**
 * Reports content by its address without an account, and reads with the
 * code of an earlier report what became of it. What the person enters lives
 * in memory while the page is open.
 */
export function OpenReportScreen() {
  const intl = useIntl();
  const router = useRouter();
  const leave = useLeave();
  const linkTo = useLinkTo();
  const signedIn = useAccountApi() !== null;
  const [form, setForm] = useState<{ subject: Addressed; requestId: string } | null>(null);
  const [entry, setEntry] = useState<ReportEntry | null>(null);
  if (form !== null) {
    return (
      <ReportScreen
        api={{ reportPost: (report) => sendOpenReport(report, form.requestId) }}
        subject={form.subject}
        onLeave={() => setForm(null)}
      />
    );
  }
  const report = (subject: Addressed) => setForm({ subject, requestId: newRequestId() });
  const reportSigned = (subject: Addressed) => {
    if (subject.kind === "profile") report(subject);
    else router.push(reportHref(subject.post, "comment" in subject ? subject.comment : undefined));
  };
  return (
    <ActionScreen testID="open-report">
      <IconButton icon="back" label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "openReport.title" })}
      </Text>
      <Ask
        words="address"
        ask={findContent}
        answers={[
          ...(signedIn ? [["openReport.signed", reportSigned] as const] : []),
          ["openReport.next", report],
        ]}
        note={signedIn ? "openReport.signedIn" : "openReport.intro"}
      />
      <Ask
        words="code"
        ask={(code) => {
          setEntry(null);
          return readOpenReport(code);
        }}
        answers={[["openReport.read", setEntry]]}
        note="openReport.codeIntro"
      />
      <View aria-live="polite">
        {entry !== null && (
          <ReportPanel entry={entry}>
            <Text>{intl.formatMessage({ id: "openReport.complain" })}</Text>
            <PillButton
              label={intl.formatMessage({ id: "legal.contact" })}
              {...linkTo(legalHref("contact"))}
            />
          </ReportPanel>
        )}
      </View>
    </ActionScreen>
  );
}

/** One field whose text the hub is asked about, with a button for each thing to do with the answer. */
function Ask<T>({
  words,
  ask,
  answers,
  note,
}: {
  words: "address" | "code";
  ask: (text: string) => Promise<Outcome<T | null>>;
  answers: readonly (readonly [MessageId, (found: T) => void])[];
  note: MessageId;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [text, setText] = useState("");
  const [state, setState] = useState<"open" | "asking" | "nothing" | Problem>("open");
  const send = async (found: (value: T) => void) => {
    if (state === "asking") return;
    setState("asking");
    const answer = await ask(text);
    setState(!answer.ok ? answer.problem : answer.value === null ? "nothing" : "open");
    if (answer.ok && answer.value !== null) found(answer.value);
  };
  return (
    <Panel gap="lg">
      <Text>{intl.formatMessage({ id: note })}</Text>
      <TextField
        testID={`open-report-${words}`}
        label={intl.formatMessage({ id: `openReport.${words}` })}
        hint={intl.formatMessage({ id: `openReport.${words}Hint` })}
        value={text}
        onChangeText={(next) => {
          setText(next);
          setState("open");
        }}
        {...(state === "nothing" && {
          error: intl.formatMessage({ id: `openReport.${words}Nothing` }),
        })}
        autoComplete="off"
        autoCapitalize="none"
        autoCorrect={false}
        spellCheck={false}
        disabled={state === "asking"}
      />
      {typeof state === "object" && <ProblemNotice problem={state} />}
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        {answers.map(([label, found]) => (
          <PillButton
            key={label}
            label={intl.formatMessage({ id: label })}
            disabled={text.trim() === ""}
            onPress={() => void send(found)}
          />
        ))}
      </View>
    </Panel>
  );
}
