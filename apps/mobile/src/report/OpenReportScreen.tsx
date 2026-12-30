import { Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { useLocalSearchParams } from "expo-router";
import { Fragment, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { SecretKeyboard } from "../components/SecretKeyboard";
import { useLeave } from "../people/useLeave";
import { ReportPanel } from "../reports/ReportsScreen";
import { withComplaint } from "../reports/reports";
import type { Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import {
  type Addressed,
  type CodedReport,
  findContent,
  newRequestId,
  readOpenReport,
  sendOpenComplaint,
  sendOpenReport,
} from "./openReport";
import { ReportScreen } from "./ReportScreen";

/**
 * Reports content by its address without an account, and reads with the
 * code of an earlier report what became of it and complains about the
 * decision. What the person enters lives in memory while the page is open.
 */
export function OpenReportScreen() {
  const intl = useIntl();
  const leave = useLeave();
  const { address } = useLocalSearchParams<{ address?: string }>();
  const [form, setForm] = useState<{ subject: Addressed; requestId: string } | null>(null);
  const [found, setFound] = useState<CodedReport | null>(null);
  const heading = useRef<FocusTarget>(null);
  const opened = useRef(false);
  useEffect(() => {
    if (form !== null) opened.current = true;
    else if (opened.current) focus(heading.current);
  }, [form]);
  if (form !== null) {
    return (
      <ReportScreen
        api={{ reportPost: (report) => sendOpenReport(report, form.requestId) }}
        subject={form.subject}
        lostWords="openReport.lost"
        onLeave={() => setForm(null)}
      />
    );
  }
  return (
    <ActionScreen testID="open-report" back={leave}>
      <View ref={heading} tabIndex={-1}>
        <Text variant="headline" level={1}>
          {intl.formatMessage({ id: "openReport.title" })}
        </Text>
      </View>
      <Ask
        words="address"
        {...(typeof address === "string" && { given: address })}
        ask={findContent}
        onFound={(subject) => setForm({ subject, requestId: newRequestId() })}
      />
      <Ask
        words="code"
        ask={(code) => {
          setFound(null);
          return readOpenReport(code);
        }}
        onFound={setFound}
      />
      <View aria-live="polite">
        {found !== null && (
          <ReportPanel
            key={found.entry.id}
            entry={found.entry}
            lodge={(explanation) => sendOpenComplaint(found.code, explanation)}
            // Another code may have been asked about since the complaint left.
            onLodged={(complaint) =>
              setFound((now) =>
                now?.code === found.code
                  ? { ...now, entry: withComplaint(now.entry, complaint) }
                  : now,
              )
            }
          />
        )}
      </View>
    </ActionScreen>
  );
}

/** One field whose text the hub is asked about, with the button that asks. */
function Ask<T>({
  words,
  given = "",
  ask,
  onFound,
}: {
  words: "address" | "code";
  /** What the field holds at first, from the link that led here. */
  given?: string;
  ask: (text: string) => Promise<Outcome<T | null>>;
  onFound: (found: T) => void;
}) {
  const intl = useIntl();
  // Whoever has the code reads the report.
  const Kind = words === "code" ? SecretKeyboard : Fragment;
  const [text, setText] = useState(given);
  const [state, setState] = useState<"open" | "asking" | "nothing" | Problem>("open");
  const button = useRef<FocusTarget>(null);
  const asked = useRef(false);
  useEffect(() => {
    // The button turns off while it asks, so focus may have fallen to the page.
    if (asked.current && state !== "asking") refocus(button.current);
  }, [state]);
  const send = async () => {
    asked.current = true;
    setState("asking");
    const answer = await ask(text);
    setState(!answer.ok ? answer.problem : answer.value === null ? "nothing" : "open");
    if (answer.ok && answer.value !== null) onFound(answer.value);
  };
  return (
    <Panel gap="lg">
      <Text>{intl.formatMessage({ id: `openReport.${words}Intro` })}</Text>
      <Kind>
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
          {...(words === "address" && { inputMode: "url" })}
          autoComplete="off"
          autoCapitalize="none"
          autoCorrect={false}
          spellCheck={false}
          disabled={state === "asking"}
        />
      </Kind>
      {typeof state === "object" && <ProblemNotice problem={state} />}
      <View style={{ flexDirection: "row" }}>
        <PillButton
          ref={button}
          label={intl.formatMessage({ id: `openReport.${words}Send` })}
          disabled={text.trim() === "" || state === "asking"}
          onPress={() => void send()}
        />
      </View>
    </Panel>
  );
}
