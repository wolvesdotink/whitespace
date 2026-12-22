// The Costs section: a form that enters one cost entry at a time through
// POST /costs/entries. The entry lives in the form's state alone and goes
// with the screen; nothing reaches storage, the address or a cache.

import type { StaffClient } from "@whitespace/crypto";
import { Notice, Panel, PillButton, Text, TextField, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, type RefObject, useEffect, useRef, useState } from "react";
import { type Pressable, type TextInput, View } from "react-native";
import {
  bodyOf,
  CATEGORIES,
  CURRENCIES,
  type Draft,
  EMPTY_DRAFT,
  type Field,
  missingOf,
  type NewEntry,
  questionOf,
  sentOf,
} from "../costs/entry";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { Choice } from "../moderation/form";
import { Heading } from "../screens/Heading";
import { readsMeAgain } from "../staff/refusal";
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

type Stage =
  | {
      readonly kind: "editing";
      readonly fieldErrors: FieldErrors;
      readonly refusal: string | null;
    }
  | { readonly kind: "asking"; readonly body: NewEntry }
  | { readonly kind: "sending"; readonly body: NewEntry; readonly asked: boolean }
  | { readonly kind: "lost"; readonly body: NewEntry; readonly refusal: string | null };

/** The sentence under each field that has one. */
type FieldErrors = Partial<Record<Field, string>>;

const EDITING: Stage = { kind: "editing", fieldErrors: {}, refusal: null };

type Input = ComponentRef<typeof TextInput>;

type SuccessKind = "costs.added" | "costs.already" | null;

function CostsForm({ client }: { client: StaffClient }) {
  const t = useText();
  const theme = useTheme();
  const { announce, readMe } = useDevice();
  const [draft, setDraft] = useState<Draft>(EMPTY_DRAFT);
  const [stage, setStage] = useState<Stage>(EDITING);
  const [success, setSuccess] = useState<SuccessKind>(null);
  const question = useRef<ComponentRef<typeof View>>(null);
  const button = useRef<ComponentRef<typeof Pressable>>(null);
  const idField = useRef<Input>(null);
  const monthField = useRef<Input>(null);
  const correctsField = useRef<Input>(null);
  const amountField = useRef<Input>(null);
  const toButton = useRef(false);
  const toField = useRef<Field | null>(null);
  const sending = useRef(false);
  const abort = useRef(new AbortController());
  useEffect(() => () => abort.current.abort(), []);
  useEffect(() => {
    if (stage.kind === "asking") webElement(question.current)?.focus();
    else if (toButton.current) webElement(button.current)?.focus();
    else if (toField.current !== null) {
      const inputs: Partial<Record<Field, RefObject<Input | null>>> = {
        id: idField,
        month: monthField,
        corrects: correctsField,
        amount: amountField,
      };
      webElement(inputs[toField.current]?.current)?.focus();
    }
    toButton.current = false;
    toField.current = null;
  }, [stage]);

  const locked = stage.kind !== "editing";

  const change = (next: Partial<Draft>) => {
    setDraft({ ...draft, ...next });
    setSuccess(null);
    if (stage !== EDITING && stage.kind === "editing") setStage(EDITING);
  };

  const ask = () => {
    setSuccess(null);
    const missing = missingOf(draft);
    const first = missing[0];
    if (first !== undefined) {
      // Every empty field says so, and focus goes to the first of them.
      const required = t("costs.required");
      toField.current = first;
      setStage({
        kind: "editing",
        fieldErrors: Object.fromEntries(missing.map((field) => [field, required])),
        refusal: null,
      });
      return;
    }
    setStage({ kind: "asking", body: bodyOf(draft) });
  };

  const send = async (body: NewEntry, asked: boolean) => {
    if (sending.current) return;
    sending.current = true;
    setStage({ kind: "sending", body, asked });
    const answer = await client.enterCosts([body], abort.current.signal).finally(() => {
      sending.current = false;
    });
    if (abort.current.signal.aborted) return;
    if (answer.ok) {
      const wasAlready = answer.data.added === 0;
      const key = wasAlready ? "costs.already" : "costs.added";
      announce(key);
      setSuccess(key);
      setDraft(EMPTY_DRAFT);
      toField.current = "id";
      setStage(EDITING);
      return;
    }
    const sent = sentOf(answer.error);
    toButton.current = true;
    switch (sent.kind) {
      case "lost":
        return setStage({ kind: "lost", body, refusal: null });
      case "field":
        return setStage({
          kind: "editing",
          fieldErrors: { [sent.field]: t(sent.message) },
          refusal: null,
        });
      case "conflict":
        return setStage({
          kind: "editing",
          fieldErrors: { id: t(sent.message) },
          refusal: null,
        });
      case "refused":
        if (readsMeAgain(sent.refusal)) void readMe();
        return setStage(
          asked
            ? { kind: "editing", fieldErrors: {}, refusal: t(sent.refusal) }
            : { kind: "lost", body, refusal: t(sent.refusal) },
        );
    }
  };

  const kept = stage.kind === "lost" || (stage.kind === "sending" && !stage.asked);
  const showQuestion = stage.kind === "asking" || (stage.kind === "sending" && stage.asked);

  const fieldProps = (field: Field): { error: string } | Record<string, never> => {
    const error = stage.kind === "editing" ? stage.fieldErrors[field] : undefined;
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
                error={fieldProps("category").error}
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
            hint={t("costs.field.amount_hint")}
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
            error={fieldProps("currency").error}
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
          {kept && <Notice text={t("costs.lost")} />}
          {(stage.kind === "editing" || stage.kind === "lost") && stage.refusal !== null && (
            <Notice text={stage.refusal} />
          )}
          {showQuestion ? (
            <View style={{ gap: theme.space.md }}>
              <View ref={question} tabIndex={-1}>
                <Text role="alert">{questionOf(t, stage.body)}</Text>
              </View>
              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
                <PillButton
                  label={t("costs.cancel")}
                  disabled={stage.kind === "sending"}
                  onPress={() => {
                    toButton.current = true;
                    setStage(EDITING);
                  }}
                />
                <PillButton
                  variant="primary"
                  label={t(stage.kind === "sending" ? "costs.sending" : "costs.confirm")}
                  disabled={stage.kind === "sending"}
                  onPress={() => void send(stage.body, true)}
                />
              </View>
            </View>
          ) : (
            <View style={{ alignItems: "flex-start" }}>
              <PillButton
                ref={button}
                variant="primary"
                label={t(
                  stage.kind === "sending"
                    ? "costs.sending"
                    : kept
                      ? "costs.retry"
                      : "costs.submit",
                )}
                disabled={stage.kind === "sending"}
                onPress={() => (stage.kind === "lost" ? void send(stage.body, false) : ask())}
              />
            </View>
          )}
        </View>
      </Panel>
    </>
  );
}
