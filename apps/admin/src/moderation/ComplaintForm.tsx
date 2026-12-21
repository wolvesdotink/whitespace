// The form that decides an open complaint, under the complaint on the
// case screen. What the moderator chooses and writes lives in this
// component's state only, and goes with it, as for the case's form.

import type { PostRead, StaffClient } from "@whitespace/crypto";
import { Text, TextField, useTheme } from "@whitespace/ui";
import { useState } from "react";
import { View } from "react-native";
import { useText } from "../i18n";
import {
  type ComplaintDecision,
  type ComplaintField,
  type ComplaintOutcome,
  type ComplaintView,
  complaintBodyOf,
  complaintQuestionOf,
  complaintSentOf,
  type NewComplaintDecision,
  outcomesFor,
  type Reversal,
} from "./complaint";
import { RemovalFields } from "./DecisionForm";
import { type Draft, EMPTY_DRAFT, FIELD_ERRORS, type Field } from "./decision";
import { Choice, SendControls, useSending } from "./form";

export function ComplaintForm({
  client,
  complaint,
  reversal,
  post,
  seen,
  who,
  firstModerator,
  onDecided,
  onFirst,
}: {
  client: StaffClient;
  complaint: ComplaintView;
  /** What `reversed` does on this complaint, from the case read. */
  reversal: Reversal;
  /** The read of the reported post, `null` while it runs. */
  post: PostRead | null;
  /** How many of the post's images showed in this visit of the case. */
  seen: number;
  /** Which complaint this is, in words, for the names of its controls. */
  who: string;
  /** Whether the signed-in member made the case's decision. */
  firstModerator: boolean;
  onDecided: (decision: ComplaintDecision) => void;
  /** Someone decided the complaint first (`complaint_decided`). */
  onFirst: () => void;
}) {
  const t = useText();
  const theme = useTheme();
  const [outcome, setOutcome] = useState<ComplaintOutcome | null>(null);
  const [reasons, setReasons] = useState("");
  const [removal, setRemoval] = useState<Draft>(EMPTY_DRAFT);
  const [errors, setErrors] = useState<readonly ComplaintField[]>([]);
  const sending = useSending(
    (body: NewComplaintDecision, signal) =>
      client.decideComplaint(complaint.complaint_id, body, signal),
    (error) => complaintSentOf(error, reversal),
    { done: onDecided, first: onFirst, field: (field) => setErrors([field]) },
  );
  const edit = (field: ComplaintField) => {
    setErrors(errors.filter((error) => error !== field));
    sending.clear();
  };
  const errorOf = (field: Field) => (errors.includes(field) ? t(FIELD_ERRORS[field]) : undefined);
  const explanationError = errorOf("explanation");
  const name = (action: string) => t("complaint.name", { action, who });
  const locked = sending.stage.kind !== "editing";
  return (
    <View style={{ gap: theme.space.lg }}>
      <Choice
        label={t("decide.outcome")}
        options={outcomesFor(reversal).map((value) => ({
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
      {reversal === "not_built" && <Text variant="caption">{t("complaint.reporter_only")}</Text>}
      {reversal === "repeat" && <Text variant="caption">{t("complaint.repeat")}</Text>}
      {outcome === "reversed" && reversal === "remove" && (
        <>
          <RemovalFields
            draft={removal}
            change={(next, field) => {
              setRemoval({ ...removal, ...next });
              edit(field);
            }}
            errorOf={errorOf}
            locked={locked}
            post={post}
            seen={seen}
            name={name}
          />
          <TextField
            label={t("complaint.explanation")}
            hint={t("decide.explanation_hint")}
            {...(explanationError !== undefined && { error: explanationError })}
            value={removal.explanation}
            onChangeText={(explanation) => {
              setRemoval({ ...removal, explanation });
              edit("explanation");
            }}
            multiline
            disabled={locked}
          />
        </>
      )}
      <TextField
        label={t("complaint.reasons")}
        hint={t("decide.explanation_hint")}
        {...(errors.includes("reasons") && { error: t("complaint.error.reasons") })}
        value={reasons}
        onChangeText={(text) => {
          setReasons(text);
          edit("reasons");
        }}
        multiline
        disabled={locked}
      />
      <SendControls
        sending={sending}
        question={(body) => complaintQuestionOf(t, body, complaint.party, reversal, firstModerator)}
        words={{ submit: "decide.submit", confirm: "complaint.confirm", lost: "complaint.lost" }}
        name={name}
        onSubmit={() => {
          const checked = complaintBodyOf(outcome, reasons, reversal, removal);
          if (!checked.ok) return setErrors(checked.fields);
          setErrors([]);
          sending.ask(checked.body);
        }}
      />
    </View>
  );
}
