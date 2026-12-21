// The form that decides an open complaint, under the complaint on the
// case screen. What the moderator chooses and writes lives in this
// component's state only, and goes with it, as for the case's form.

import type { StaffClient } from "@whitespace/crypto";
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
} from "./complaint";
import { Choice, SendControls, useSending } from "./form";

export function ComplaintForm({
  client,
  complaint,
  who,
  firstModerator,
  onDecided,
  onFirst,
}: {
  client: StaffClient;
  complaint: ComplaintView;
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
  const [errors, setErrors] = useState<readonly ComplaintField[]>([]);
  const sending = useSending(
    (body: NewComplaintDecision, signal) =>
      client.decideComplaint(complaint.complaint_id, body, signal),
    complaintSentOf,
    { done: onDecided, first: onFirst, field: (field) => setErrors([field]) },
  );
  const edit = (field: ComplaintField) => {
    setErrors(errors.filter((error) => error !== field));
    sending.clear();
  };
  const name = (action: string) => t("complaint.name", { action, who });
  const locked = sending.stage.kind !== "editing";
  return (
    <View style={{ gap: theme.space.lg }}>
      <Choice
        label={t("decide.outcome")}
        options={outcomesFor(complaint.party).map((value) => ({
          value,
          label: t(`complaint.${value}`),
        }))}
        chosen={outcome}
        onChoose={(value) => {
          setOutcome(value);
          edit("outcome");
        }}
        error={errors.includes("outcome") ? t("decide.error.outcome") : undefined}
        disabled={locked}
        name={name}
      />
      {complaint.party === "reporter" && (
        <Text variant="caption">{t("complaint.reporter_only")}</Text>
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
        question={(body) => complaintQuestionOf(t, body, complaint.party, firstModerator)}
        words={{ submit: "decide.submit", confirm: "complaint.confirm", lost: "complaint.lost" }}
        name={name}
        onSubmit={() => {
          const checked = complaintBodyOf(outcome, reasons);
          if (!checked.ok) return setErrors(checked.fields);
          setErrors([]);
          sending.ask(checked.body);
        }}
      />
    </View>
  );
}
