// The form that ends a suspension before its time, under the decision that
// made it. What the moderator writes lives in its state only.

import type { StaffClient } from "@whitespace/crypto";
import { Panel, Text, TextField } from "@whitespace/ui";
import { useState } from "react";
import { useText } from "../i18n";
import { endSentOf, explanationFits } from "./decision";
import { SendControls, useSending } from "./form";
import { type Decision, type Kind, reasonsHintOf } from "./words";

export function SuspensionEndForm({
  client,
  caseId,
  kind,
  onEnded,
}: {
  client: StaffClient;
  caseId: string;
  kind: Kind | null;
  onEnded: (decision: Decision) => void;
}) {
  const t = useText();
  const [reasons, setReasons] = useState("");
  const [wrong, setWrong] = useState(false);
  const sending = useSending(
    (body: { reasons: string }, signal) => client.endSuspension(caseId, body, signal),
    endSentOf,
    { done: onEnded, first: () => undefined, field: () => setWrong(true) },
  );
  return (
    <Panel gap="lg">
      <Text variant="title" level={3}>
        {t("suspension.end")}
      </Text>
      <TextField
        label={t("suspension.reasons")}
        hint={t(reasonsHintOf(kind, "author"))}
        {...(wrong && { error: t("complaint.error.reasons") })}
        value={reasons}
        onChangeText={(text) => {
          setReasons(text);
          setWrong(false);
          sending.clear();
        }}
        multiline
        disabled={sending.stage.kind !== "editing"}
      />
      <SendControls
        sending={sending}
        question={() => t("suspension.question")}
        words={{
          submit: "suspension.end",
          confirm: "suspension.confirm",
          sending: "suspension.sending",
          lost: "suspension.lost",
        }}
        values={{}}
        onSubmit={() => (explanationFits(reasons) ? sending.ask({ reasons }) : setWrong(true))}
      />
    </Panel>
  );
}
