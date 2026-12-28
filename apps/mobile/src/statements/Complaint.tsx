import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { COMPLAINT_MAX, complaintRoomOf } from "../compose/rules";
import { useFormGuard, useUnloadGuard } from "../compose/UnloadGuard";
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

/** Where the text waits for the person to come back to the page. */
export type KeptText = {
  readonly read: () => string;
  readonly write: (text: string) => void;
  /** What the form says about how long it waits. */
  readonly note?: MessageId;
};

/** Where focus goes once the form's state changed. */
type Landing = "button" | "field" | "send" | "sentence" | "gone";

/**
 * Where the complaint to the platform stands, and, while the person can
 * lodge one, the button that opens the form in place under it. Closing the
 * form keeps the text. With `kept` so does leaving the page, and the form is
 * open when the person comes back. Without it the text goes with the page, as
 * the form says before anything is sent.
 */
export function Complaint({
  lodge,
  complaint,
  name,
  onLodged,
  text: said,
  kept,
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
  kept?: KeptText;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [text, setTyped] = useState(() => kept?.read() ?? "");
  const setText = (next: string) => {
    setTyped(next);
    kept?.write(next);
  };
  const [form, setForm] = useState<Form>(
    text === "" ? { kind: "closed" } : { kind: "open", problem: null },
  );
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
  useEffect(() => {
    // Lodged on another device, or decided: nobody can send this text any more.
    if (!possible) kept?.write("");
  }, [possible, kept]);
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
          stays={kept !== undefined}
          note={kept === undefined ? "complaint.memory" : kept.note}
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
  stays,
  note,
}: {
  form: Extract<Form, { kind: "open" | "sending" }>;
  text: string;
  onText: (text: string) => void;
  onSend: () => void;
  onCancel: () => void;
  keep: (target: Landing) => (view: FocusTarget | null) => void;
  gap: number;
  stays: boolean;
  note: MessageId | undefined;
}) {
  const intl = useIntl();
  const typed = text.trim() !== "";
  useUnloadGuard(typed);
  useFormGuard(typed && !stays);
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
      {note !== undefined && (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: note })}
        </Text>
      )}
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
