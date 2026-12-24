// The form that acts on a payment: one of the actions the hub allows now,
// a reason and a question. What the member writes lives in its state only.

import type { StaffClient } from "@whitespace/crypto";
import { Panel, Text, TextField, webElement } from "@whitespace/ui";
import { type ComponentRef, useRef, useState } from "react";
import { useIntl } from "react-intl";
import type { TextInput } from "react-native";
import { useText } from "../i18n";
import { fits } from "../moderation/decision";
import { Choice, SendControls, useSending } from "../moderation/form";
import {
  actionLabel,
  inputOf,
  type PaymentAction,
  type PaymentActionInput,
  type PaymentView,
  questionOf,
  sentOf,
  wordsFor,
} from "./words";

/** How long the hub lets a reason be. */
const LONGEST_REASON = 500;

export function ActionForm({
  client,
  payment,
  view,
  onDone,
  onFirst,
}: {
  client: StaffClient;
  payment: string;
  view: PaymentView;
  onDone: (view: PaymentView) => void;
  /** The payment changed meanwhile, so the hub did nothing. */
  onFirst: () => void;
}) {
  const t = useText();
  const intl = useIntl();
  const [chosen, setChosen] = useState<PaymentAction | null>(null);
  const [reason, setReason] = useState("");
  const [wrong, setWrong] = useState(false);
  const field = useRef<ComponentRef<typeof TextInput>>(null);
  const sending = useSending(
    (body: PaymentActionInput, signal) => client.actOnPayment(payment, body, signal),
    sentOf,
    { done: onDone, first: onFirst, field: () => undefined },
  );
  const locked = sending.stage.kind !== "editing";
  // A new read of the payment can end what was chosen, but not what was sent.
  const action = chosen !== null && (locked || view.possible.includes(chosen)) ? chosen : null;
  const label = action && actionLabel(action);
  const words = wordsFor(view);
  const options = view.possible.flatMap((value) => {
    const id = actionLabel(value);
    return id === null
      ? []
      : [{ value, label: t(id, words), hint: t(`payments.does.${value}`, words) }];
  });
  if (options.length === 0 && !locked) {
    const none = view.possible.length === 0;
    return <Text>{t(none ? "payments.nothing_possible" : "payments.action_unknown")}</Text>;
  }
  return (
    <Panel gap="lg">
      <Text variant="title" level={2}>
        {t("payments.act_title")}
      </Text>
      <Choice
        label={t("payments.act_label")}
        options={options}
        chosen={action}
        onChoose={(next) => {
          setChosen(next);
          // What was written is the reason of the other action.
          if (next !== action) setReason("");
          setWrong(false);
          sending.clear();
        }}
        error={undefined}
        disabled={locked}
      />
      {action !== null && label !== null && (
        <>
          <TextField
            ref={field}
            label={t("payments.reason")}
            hint={t("payments.reason_hint")}
            {...(wrong && { error: t("payments.reason_missing") })}
            value={reason}
            onChangeText={(text) => {
              setReason(text);
              setWrong(false);
              sending.clear();
            }}
            multiline
            disabled={locked}
          />
          <SendControls
            sending={sending}
            question={(body) => questionOf(intl, view, body.action)}
            words={{
              submit: "payments.submit",
              confirm: label,
              sending: "payments.sending",
              lost: "payments.lost",
            }}
            values={words}
            onSubmit={() => {
              if (fits(reason, LONGEST_REASON)) return sending.ask(inputOf(action, reason));
              setWrong(true);
              webElement(field.current)?.focus();
            }}
          />
        </>
      )}
    </Panel>
  );
}
