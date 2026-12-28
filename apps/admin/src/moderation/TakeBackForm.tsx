// The button and the form that take a decision back without a complaint. What
// the moderator writes lives in its state only.

import type { StaffClient } from "@whitespace/crypto";
import { Panel, PillButton, Text, TextField, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useText } from "../i18n";
import { explanationFits } from "./decision";
import { SendControls, useSending } from "./form";
import { takeBackQuestionOf, takeBackSentOf } from "./takeBack";
import { type CaseView, type Decision, type Kind, reasonsHintOf, when } from "./words";

export function TakeBackForm({
  client,
  view,
  kind,
  onTakenBack,
}: {
  client: StaffClient;
  view: CaseView;
  kind: Kind;
  onTakenBack: (decision: Decision) => void;
}) {
  const t = useText();
  const intl = useIntl();
  const [open, setOpen] = useState(false);
  const [reasons, setReasons] = useState("");
  const [wrong, setWrong] = useState(false);
  const title = useRef<ComponentRef<typeof View>>(null);
  const sending = useSending(
    (body: { reasons: string }, signal) => client.takeBack(view.case_id, body, signal),
    takeBackSentOf,
    { done: onTakenBack, first: () => undefined, field: () => setWrong(true) },
  );
  useEffect(() => {
    if (open) webElement(title.current)?.focus();
  }, [open]);
  if (!open) {
    return (
      <View style={{ alignItems: "flex-start" }}>
        <PillButton label={t("take_back.title")} onPress={() => setOpen(true)} />
      </View>
    );
  }
  return (
    <Panel gap="lg">
      <View ref={title} tabIndex={-1}>
        <Text variant="title" level={3}>
          {t("take_back.title")}
        </Text>
      </View>
      <TextField
        label={t("take_back.reasons")}
        hint={`${t("take_back.reasons_hint")} ${t(reasonsHintOf(kind, "author"))}`}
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
        question={() => takeBackQuestionOf(t, view, kind, (seconds) => when(intl, seconds))}
        words={{
          submit: "take_back.submit",
          confirm: "take_back.confirm",
          sending: "take_back.sending",
          lost: "take_back.lost",
        }}
        values={{}}
        onSubmit={() => (explanationFits(reasons) ? sending.ask({ reasons }) : setWrong(true))}
      />
    </Panel>
  );
}
