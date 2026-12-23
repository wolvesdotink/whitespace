// The Costs section: a form that enters one cost entry at a time through
// POST /costs/entries, above the ledger's entries of a month. The entry
// lives in the form's state alone and goes with the screen; nothing
// reaches storage, the address or a cache.

import type { StaffClient } from "@whitespace/crypto";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { Panel, Text, TextField, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { type TextInput, View } from "react-native";
import {
  bodyOf,
  CATEGORIES,
  CURRENCIES,
  type Draft,
  EMPTY_DRAFT,
  errorsOf,
  type Field,
  type NewEntry,
  questionOf,
  sentOf,
} from "../costs/entry";
import { MonthEntries } from "../costs/MonthEntries";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { Choice, SendControls, useSending } from "../moderation/form";
import { Heading } from "../screens/Heading";
import { sectionsFor } from "../staff/sections";

export default function Costs() {
  const t = useText();
  const { step } = useDevice();
  if (step.kind !== "signed_in") return null;
  const allowed = sectionsFor(step.me.permissions).some((section) => section.href === "/costs");
  return (
    <>
      <Heading key={String(allowed)}>{t("costs.title")}</Heading>
      {!allowed ? <Text>{t("costs.not_in_role")}</Text> : <CostsForm client={step.client} />}
    </>
  );
}

type Input = ComponentRef<typeof TextInput>;

function CostsForm({ client }: { client: StaffClient }) {
  const t = useText();
  const theme = useTheme();
  const { announce } = useDevice();
  const [draft, setDraft] = useState<Draft>(EMPTY_DRAFT);
  /** The sentence under each field that has one. */
  const [errors, setErrors] = useState<Partial<Record<Field, AdminMessageId>>>({});
  /** What became of the entry sent last. */
  const [success, setSuccess] = useState<"costs.added" | "costs.already" | null>(null);
  /** The month listed: first the running one, by UTC as the ledger's days. */
  const [shown, setShown] = useState(() => ({ month: new Date().toISOString().slice(0, 7) }));
  const idField = useRef<Input>(null);
  const monthField = useRef<Input>(null);
  const correctsField = useRef<Input>(null);
  const amountField = useRef<Input>(null);
  // The first wrong field, which takes focus once its sentence stands under it.
  const toField = useRef<Input>(null);
  const sending = useSending(
    (body: NewEntry, signal) => client.enterCosts([body], signal),
    sentOf,
    {
      done: ({ added }) => {
        const key = added === 0 ? "costs.already" : "costs.added";
        announce(key);
        setSuccess(key);
        // A correction names no month. Another one may be shown since it was sent.
        setShown((now) => ({ month: draft.kind === "cost" ? draft.month : now.month }));
        setDraft(EMPTY_DRAFT);
        sending.reset();
      },
      first: () => {
        setErrors({ id: "costs.error.conflict" });
        sending.back(null);
      },
      field: (field) => setErrors({ [field]: `costs.error.${field}` }),
    },
  );
  // After an entry the empty form is for the next one, which starts at its id.
  useEffect(() => {
    if (success !== null) webElement(idField.current)?.focus();
  }, [success]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: runs when the sentences are drawn
  useEffect(() => {
    webElement(toField.current)?.focus();
    toField.current = null;
  }, [errors]);

  const locked = sending.stage.kind !== "editing";

  const change = (next: Partial<Draft>) => {
    setDraft({ ...draft, ...next });
    setSuccess(null);
    setErrors({});
    sending.clear();
  };

  const correct = (id: string) => {
    change({ kind: "correction", corrects: id });
    webElement(idField.current)?.focus();
  };

  const ask = () => {
    setSuccess(null);
    const found = errorsOf(draft);
    const first = found[0]?.[0];
    setErrors(Object.fromEntries(found));
    if (first === undefined) return sending.ask(bodyOf(draft));
    const inputs = { id: idField, month: monthField, corrects: correctsField, amount: amountField };
    toField.current = inputs[first].current;
  };

  const errorOf = (field: Field) => {
    const error = errors[field];
    return error === undefined ? undefined : t(error);
  };
  const fieldProps = (field: Field) => {
    const error = errorOf(field);
    return error === undefined ? {} : { error };
  };

  return (
    <>
      <Panel>
        <Text>{t("costs.intro")}</Text>
        <Text>{t("costs.public_months")}</Text>
      </Panel>
      <Panel>
        <View style={{ gap: theme.space.lg }}>
          <Text variant="title" level={2}>
            {t("costs.form_title")}
          </Text>
          <Choice
            label={t("costs.kind_label")}
            options={(["cost", "correction"] as const).map((k) => ({
              value: k,
              label: t(`costs.kind.${k}`),
            }))}
            chosen={draft.kind}
            onChoose={(k) => change({ kind: k })}
            error={undefined}
            disabled={locked}
          />
          <TextField
            ref={idField}
            testID="costs-id"
            label={t("costs.field.id")}
            hint={t("costs.field.id_hint")}
            value={draft.id}
            onChangeText={(id) => change({ id })}
            autoCapitalize="none"
            autoCorrect={false}
            disabled={locked}
            {...fieldProps("id")}
          />
          {draft.kind === "cost" ? (
            <>
              <TextField
                ref={monthField}
                testID="costs-month"
                label={t("costs.field.month")}
                hint={t("costs.field.month_hint")}
                value={draft.month}
                onChangeText={(month) => change({ month })}
                autoCapitalize="none"
                autoCorrect={false}
                disabled={locked}
                {...fieldProps("month")}
              />
              <Choice
                label={t("costs.field.category")}
                options={CATEGORIES.map((cat) => ({
                  value: cat,
                  label: t(`costs.cat.${cat}`),
                }))}
                chosen={draft.category}
                onChoose={(cat) => change({ category: cat })}
                error={errorOf("category")}
                disabled={locked}
              />
            </>
          ) : (
            <TextField
              ref={correctsField}
              testID="costs-corrects"
              label={t("costs.field.corrects")}
              hint={t("costs.field.corrects_hint")}
              value={draft.corrects}
              onChangeText={(corrects) => change({ corrects })}
              autoCapitalize="none"
              autoCorrect={false}
              disabled={locked}
              {...fieldProps("corrects")}
            />
          )}
          <TextField
            ref={amountField}
            testID="costs-amount"
            label={t("costs.field.amount")}
            hint={t(
              draft.kind === "cost" ? "costs.field.amount_hint" : "costs.field.difference_hint",
            )}
            value={draft.amount}
            onChangeText={(amount) => change({ amount })}
            autoCapitalize="none"
            autoCorrect={false}
            disabled={locked}
            {...fieldProps("amount")}
          />
          <Choice
            label={t("costs.field.currency")}
            options={CURRENCIES.map((cur) => ({
              value: cur,
              label: cur,
            }))}
            chosen={draft.currency}
            onChoose={(cur) => change({ currency: cur })}
            error={errorOf("currency")}
            disabled={locked}
          />
          <TextField
            testID="costs-note"
            label={t("costs.field.note")}
            hint={t("costs.field.note_hint")}
            value={draft.note}
            onChangeText={(note) => change({ note })}
            disabled={locked}
            {...fieldProps("note")}
          />
          {success !== null && <Text testID="costs-success">{t(success)}</Text>}
          <SendControls
            sending={sending}
            question={(body) => questionOf(t, body)}
            words={{
              submit: "costs.submit",
              confirm: "costs.confirm",
              sending: "costs.sending",
              lost: "costs.lost",
            }}
            values={{}}
            onSubmit={ask}
          />
        </View>
      </Panel>
      <MonthEntries
        client={client}
        shown={shown}
        onShow={(month) => setShown({ month })}
        onCorrect={correct}
        locked={locked}
      />
    </>
  );
}
