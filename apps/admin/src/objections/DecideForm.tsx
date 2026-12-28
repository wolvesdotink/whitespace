// The form that decides an objection: which side gets the money, a reason and a
// question. What the member writes lives in its state only.

import type { components } from "@whitespace/api-client";
import type { StaffClient } from "@whitespace/crypto";
import { Panel, Text, TextField, webElement } from "@whitespace/ui";
import { type ComponentRef, useRef, useState } from "react";
import type { TextInput } from "react-native";
import { useText } from "../i18n";
import { Choice, SendControls, useSending } from "../moderation/form";
import { type Outcome, reasonFits, sentOf } from "./words";

const OUTCOMES = ["released", "returned"] as const satisfies readonly Outcome[];

export function DecideForm({
  client,
  id,
  of,
  onDone,
  onFirst,
}: {
  client: StaffClient;
  id: string;
  /** What the objection is about. */
  of: "month" | "part";
  onDone: () => void;
  /** Somebody decided or the money went back meanwhile, so this decision does not count. */
  onFirst: () => void;
}) {
  const t = useText();
  const [outcome, setOutcome] = useState<Outcome | null>(null);
  const [reason, setReason] = useState("");
  const [wrong, setWrong] = useState<"outcome" | "reason" | null>(null);
  const field = useRef<ComponentRef<typeof TextInput>>(null);
  const refuse = () => {
    setWrong("reason");
    webElement(field.current)?.focus();
  };
  const sending = useSending(
    (body: components["schemas"]["CollaborationDecisionInput"], signal) =>
      client.decideObjection(id, body, signal),
    sentOf,
    { done: onDone, first: onFirst, field: refuse },
  );
  const locked = sending.stage.kind !== "editing";
  return (
    <Panel gap="lg">
      <Text variant="title" level={2}>
        {t("objections.decide_title")}
      </Text>
      <Choice
        label={t("objections.outcome")}
        options={OUTCOMES.map((value) => ({
          value,
          label: t(`objections.do.${value}`),
          hint: t(`objections.does.${value}`, { of }),
        }))}
        chosen={outcome}
        onChoose={(next) => {
          setOutcome(next);
          setWrong(null);
          sending.clear();
        }}
        error={wrong === "outcome" ? t("objections.outcome_missing") : undefined}
        disabled={locked}
      />
      <TextField
        ref={field}
        label={t("objections.reason")}
        hint={t("objections.reason_hint")}
        {...(wrong === "reason" && { error: t("objections.reason_wrong") })}
        value={reason}
        onChangeText={(text) => {
          setReason(text);
          setWrong(null);
          sending.clear();
        }}
        multiline
        disabled={locked}
      />
      <SendControls
        sending={sending}
        question={(body) => t("objections.ask", { outcome: body.outcome })}
        words={{
          submit: "payments.submit",
          confirm: outcome === "released" ? "objections.do.released" : "objections.do.returned",
          sending: "payments.sending",
          lost: "payments.lost",
        }}
        values={{}}
        onSubmit={() => {
          if (outcome === null) return setWrong("outcome");
          if (!reasonFits(reason)) return refuse();
          sending.ask({ outcome, reason });
        }}
      />
    </Panel>
  );
}
