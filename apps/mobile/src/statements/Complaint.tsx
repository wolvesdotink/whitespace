import { PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { COMPLAINT_MAX, complaintRoomOf } from "../compose/rules";
import { useUnloadGuard } from "../compose/UnloadGuard";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { mayHaveArrived, messageOf, type Problem } from "../session/problems";
import { say, UNKNOWN_LANGUAGE } from "./DecisionsPage";
import {
  type ComplaintState,
  type Lodge,
  type LodgedComplaint,
  lodgeComplaint,
} from "./lodgeComplaint";
import type { ComplaintText } from "./sentences";

/** Where the form stands. The decision's complaint state is its list's, not the form's. */
type Form =
  | { readonly kind: "closed" }
  | { readonly kind: "open"; readonly problem: Problem | null }
  | { readonly kind: "sending" }
  /** The hub takes no complaint about this decision from this person. */
  | { readonly kind: "gone" };

/** Where focus goes once the form's state changed. */
type Landing = "button" | "field" | "send" | "sentence" | "gone";

/**
 * Where the complaint to the platform stands, and, while the person can
 * lodge one, the button that opens the form in place under it. The text
 * lives here, in memory, while the page is open: closing the form keeps
 * it, and leaving the page drops it, as the form says before anything is
 * sent.
 */
export function Complaint({
  lodge,
  complaint,
  name,
  onLodged,
  text: said,
}: {
  lodge: Lodge;
  complaint: ComplaintState;
  /**
   * The button's name for screen readers and speech input: its label and
   * what tells this decision apart from the others on the page.
   */
  name: string;
  /** Puts the confirmed complaint where the page keeps the decision. */
  onLodged: (complaint: LodgedComplaint) => void;
  /** Where the complaint stands in words, or null for a state without words. */
  text: ComplaintText | null;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [text, setText] = useState("");
  const [form, setForm] = useState<Form>({ kind: "closed" });
  const views = useRef<Partial<Record<Landing, FocusTarget | null>>>({});
  const keep = (target: Landing) => (view: FocusTarget | null) => {
    views.current[target] = view;
  };
  const landing = useRef<Landing | null>(null);
  useEffect(() => {
    if (form.kind === "sending") return;
    const target = landing.current;
    landing.current = null;
    if (target === null) return;
    const view = views.current[target] ?? null;
    // After a refusal focus stays where the person put it, unless it fell
    // to the page with the button that turned off.
    if (target === "send") refocus(view);
    else focus(view);
  }, [form]);

  const move = (target: Landing, next: Form) => {
    landing.current = target;
    setForm(next);
  };
  const send = async () => {
    if (form.kind !== "open") return;
    setForm({ kind: "sending" });
    const answer = await lodgeComplaint(lodge, text, onLodged);
    if (answer.ok) {
      setText("");
      move("sentence", { kind: "closed" });
      return;
    }
    const { problem } = answer;
    if (problem.kind === "decision_gone") {
      // The sentence that takes focus says it; no announcement repeats it.
      setText("");
      move("gone", { kind: "gone" });
      return;
    }
    move(problem.kind === "complaint_text" ? "field" : "send", { kind: "open", problem });
  };

  const possible = complaint.state === "possible";
  return (
    <>
      {said !== null && (
        <View
          ref={keep("sentence")}
          tabIndex={-1}
          testID="statement-complaint"
          style={{ gap: theme.space.md }}
        >
          {said.lines.map((line) => (
            <Text key={line.id}>{say(intl, line)}</Text>
          ))}
          {said.reasons !== null && (
            <>
              <Text tone="muted">
                {intl.formatMessage({ id: "statements.complaintReasonsLabel" })}
              </Text>
              <Text {...UNKNOWN_LANGUAGE} testID="complaint-reasons">
                {said.reasons}
              </Text>
            </>
          )}
          {said.after.map((line) => (
            <Text key={line.id}>{say(intl, line)}</Text>
          ))}
        </View>
      )}
      {form.kind === "gone" && (
        <View ref={keep("gone")} tabIndex={-1}>
          <Text>{intl.formatMessage({ id: "complaint.error.gone" })}</Text>
        </View>
      )}
      {possible && form.kind === "closed" && (
        <View style={{ flexDirection: "row" }}>
          <PillButton
            ref={keep("button")}
            label={intl.formatMessage({ id: NAMED_LABELS.complain.label })}
            name={name}
            onPress={() => move("field", { kind: "open", problem: null })}
          />
        </View>
      )}
      {possible && (form.kind === "open" || form.kind === "sending") && (
        <ComplaintForm
          form={form}
          text={text}
          onText={(next) => {
            setText(next);
            // A refusal of the text ends with the text; a lost answer stays said.
            if (form.kind === "open" && form.problem?.kind === "complaint_text") {
              setForm({ kind: "open", problem: null });
            }
          }}
          onSend={() => void send()}
          onCancel={() => move("button", { kind: "closed" })}
          keep={keep}
          gap={theme.space.sm}
        />
      )}
    </>
  );
}

function ComplaintForm({
  form,
  text,
  onText,
  onSend,
  onCancel,
  keep,
  gap,
}: {
  form: Extract<Form, { kind: "open" | "sending" }>;
  text: string;
  onText: (text: string) => void;
  onSend: () => void;
  onCancel: () => void;
  keep: (target: Landing) => (view: FocusTarget | null) => void;
  gap: number;
}) {
  const intl = useIntl();
  useUnloadGuard(text.trim() !== "");
  const sending = form.kind === "sending";
  const problem = form.kind === "open" ? form.problem : null;
  const lost = problem !== null && mayHaveArrived(problem);
  const room = complaintRoomOf(text);
  const error =
    problem?.kind === "complaint_text"
      ? intl.formatMessage(messageOf(problem))
      : room.kind === "over"
        ? intl.formatMessage({ id: "complaint.over" }, { over: room.over })
        : undefined;
  const hint =
    room.kind === "left"
      ? intl.formatMessage({ id: "compose.left" }, { left: room.left })
      : intl.formatMessage({ id: "complaint.hint" }, { max: COMPLAINT_MAX });
  return (
    // Off, so that a page that reads a report out as it arrives does not read out each key typed.
    <View style={{ gap }} testID="complaint-form" aria-live="off">
      <Text>{intl.formatMessage({ id: "complaint.intro" })}</Text>
      <Text>{intl.formatMessage({ id: "complaint.waits" })}</Text>
      <TextField
        ref={keep("field")}
        testID="complaint-text"
        label={intl.formatMessage({ id: "complaint.label" })}
        value={text}
        onChangeText={onText}
        multiline
        disabled={sending}
        hint={hint}
        {...(error !== undefined && { error })}
      />
      {problem !== null && problem.kind !== "complaint_text" && (
        <ProblemNotice problem={problem} testID="complaint-problem" />
      )}
      {lost && <Text>{intl.formatMessage({ id: "complaint.lost" })}</Text>}
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: "complaint.memory" })}
      </Text>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap }}>
        <PillButton
          ref={keep("send")}
          variant="primary"
          label={intl.formatMessage({
            id: sending ? "complaint.sending" : lost ? "common.tryAgain" : "complaint.send",
          })}
          disabled={sending || room.kind === "empty" || room.kind === "over"}
          onPress={onSend}
        />
        <PillButton
          label={intl.formatMessage({ id: "common.cancel" })}
          disabled={sending}
          onPress={onCancel}
        />
      </View>
    </View>
  );
}
