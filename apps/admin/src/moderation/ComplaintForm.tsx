// The form that decides an open complaint, under the complaint on the
// case screen. What the moderator chooses and writes lives in this
// component's state only, and goes with it, as for the case's form.

import type { StaffClient } from "@whitespace/crypto";
import { Text, TextField, useTheme } from "@whitespace/ui";
import { useState } from "react";
import { View } from "react-native";
import { useText } from "../i18n";
import {
  type Asked,
  askedBefore,
  type ComplaintDecision,
  type ComplaintField,
  type ComplaintOutcome,
  type ComplaintView,
  complaintBodyOf,
  complaintQuestionOf,
  complaintSentOf,
  complaintUnseenOf,
  outcomesFor,
  type Reversal,
  reversalOf,
  type Sanction,
} from "./complaint";
import { Explanation, RemovalFields } from "./DecisionForm";
import { type Draft, EMPTY_DRAFT, FIELD_ERRORS, type Field } from "./decision";
import { Choice, SendControls, useSending } from "./form";
import { type CaseView, reasonsHintOf, type Shown } from "./words";

export function ComplaintForm({
  client,
  complaint,
  content,
  reversal,
  who,
  firstModerator,
  sanction,
  onDecided,
  onFirst,
  readAgain,
}: {
  client: StaffClient;
  complaint: ComplaintView;
  /** What the case names and what the page shows of it. */
  content: Shown;
  /** What `reversed` does on this complaint, from the case read. */
  reversal: Reversal;
  /** Which complaint this is, in words, for the names of its controls. */
  who: string;
  /** Whether the signed-in member made the case's decision. */
  firstModerator: boolean;
  /** What the case's decision did to the author's account. */
  sanction: Sanction;
  onDecided: (decision: ComplaintDecision) => void;
  /** Someone decided the complaint first (`complaint_decided`). */
  onFirst: () => void;
  /** Reads the case again into the page, keeping this form: the new read, or `null` when it failed. */
  readAgain: (signal: AbortSignal) => Promise<CaseView | null>;
}) {
  const t = useText();
  const theme = useTheme();
  const { kind } = content;
  const [outcome, setOutcome] = useState<ComplaintOutcome | null>(null);
  const [reasons, setReasons] = useState("");
  const [removal, setRemoval] = useState<Draft>(EMPTY_DRAFT);
  const [errors, setErrors] = useState<readonly ComplaintField[]>([]);
  const sending = useSending(
    (asked: Asked, signal) => client.decideComplaint(complaint.complaint_id, asked.body, signal),
    (error, asked, signal) =>
      complaintSentOf(error, asked.reversal, async () => {
        const view = await readAgain(signal);
        return view === null ? null : reversalOf(view, complaint.party);
      }),
    { done: onDecided, first: onFirst, field: (field) => setErrors([field]) },
  );
  // Another complaint's decision can change what `reversed` does while the
  // question is open: the form goes back to its fields, as React allows a
  // component to set its own state while it renders.
  if (askedBefore(sending.stage, reversal)) sending.back("complaint.changed");
  const unseen = complaintUnseenOf(t, outcome, reversal, removal, content);
  const edit = (field: ComplaintField) => {
    setErrors(errors.filter((error) => error !== field));
    sending.clear();
  };
  const errorOf = (field: Field) =>
    errors.includes(field) ? t(FIELD_ERRORS[field], { kind }) : undefined;
  const name = (action: string) => t("complaint.name", { action, who });
  const locked = sending.stage.kind !== "editing";
  return (
    <View style={{ gap: theme.space.lg }}>
      <Choice
        label={t("decide.outcome")}
        options={outcomesFor(reversal, content, complaint.unfounded).map((value) => ({
          value,
          label: t(`complaint.${value}`),
        }))}
        chosen={outcome}
        onChoose={(value) => {
          setOutcome(value);
          edit("outcome");
        }}
        error={errorOf("outcome")}
        disabled={locked}
        name={name}
      />
      {reversal === "not_built" && (
        <Text variant="caption">{t("complaint.reporter_only", { kind })}</Text>
      )}
      {reversal === "repeat" && <Text variant="caption">{t("complaint.repeat", { kind })}</Text>}
      {outcome === "reversed" && reversal === "remove" && (
        <>
          <RemovalFields
            content={content}
            draft={removal}
            change={(next, field) => {
              setRemoval({ ...removal, ...next });
              edit(field);
            }}
            errorOf={errorOf}
            locked={locked}
            name={name}
          />
          <Explanation
            content={content}
            draft={{ ...removal, outcome: "removed" }}
            change={(next) => {
              setRemoval({ ...removal, ...next });
              edit("explanation");
            }}
            error={errorOf("explanation")}
            locked={locked}
          />
        </>
      )}
      <TextField
        label={t("complaint.reasons")}
        hint={t(reasonsHintOf(kind, complaint.party))}
        {...(errors.includes("reasons") && { error: t("complaint.error.reasons") })}
        value={reasons}
        onChangeText={(text) => {
          setReasons(text);
          edit("reasons");
        }}
        multiline
        disabled={locked}
      />
      {unseen !== null && <Text testID="unseen">{unseen}</Text>}
      <SendControls
        sending={sending}
        question={(asked) =>
          complaintQuestionOf(
            t,
            asked.body,
            complaint.party,
            asked.reversal,
            firstModerator,
            kind,
            sanction,
          )
        }
        words={{
          submit: "decide.submit",
          confirm: "complaint.confirm",
          sending: "decide.sending",
          lost: "complaint.lost",
        }}
        values={{ kind }}
        name={name}
        onSubmit={() => {
          const checked = complaintBodyOf(
            outcome,
            reasons,
            reversal,
            removal,
            content,
            complaint.unfounded,
          );
          if (!checked.ok) return setErrors(checked.fields);
          setErrors([]);
          sending.ask({ body: checked.body, reversal });
        }}
      />
    </View>
  );
}
