// The Costs section: a form that enters one cost entry at a time through
// POST /costs/entries. The entry lives in the form's state alone and goes
// with the screen; nothing reaches storage, the address or a cache.

import type { StaffClient } from "@whitespace/crypto";
import { Notice, Panel, PillButton, Text, TextField, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { View } from "react-native";
import {
  bodyOf,
  CATEGORIES,
  CURRENCIES,
  type Draft,
  EMPTY_DRAFT,
  type Field,
  questionOf,
  sentOf,
} from "../costs/entry";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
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
      <Heading>{t("costs.title")}</Heading>
      {!allowed ? <Text>{t("costs.not_in_role")}</Text> : <CostsForm client={step.client} />}
    </>
  );
}

type Stage =
  | {
      readonly kind: "editing";
      readonly fieldError: FieldError | null;
      readonly refusal: string | null;
    }
  | { readonly kind: "asking"; readonly body: ReturnType<typeof bodyOf>; readonly draft: Draft }
  | {
      readonly kind: "sending";
      readonly body: ReturnType<typeof bodyOf>;
      readonly draft: Draft;
      readonly asked: boolean;
    }
  | {
      readonly kind: "lost";
      readonly body: ReturnType<typeof bodyOf>;
      readonly draft: Draft;
      readonly refusal: string | null;
    };

interface FieldError {
  readonly field: Field;
  readonly message: string;
}

function CostsForm({ client }: { client: StaffClient }) {
  const t = useText();
  const theme = useTheme();
  const { announce, readMe } = useDevice();
  const [draft, setDraft] = useState<Draft>(EMPTY_DRAFT);
  const [stage, setStage] = useState<Stage>({ kind: "editing", fieldError: null, refusal: null });
  const question = useRef<ComponentRef<typeof View>>(null);
  const button = useRef<ComponentRef<typeof View>>(null);
  const idField = useRef<ComponentRef<typeof View>>(null);
  const toButton = useRef(false);
  const toId = useRef(false);
  const abort = useRef(new AbortController());
  useEffect(() => () => abort.current.abort(), []);
  useEffect(() => {
    if (stage.kind === "asking") webElement(question.current)?.focus();
    else if (toButton.current) webElement(button.current)?.focus();
    else if (toId.current) webElement(idField.current)?.focus();
    toButton.current = false;
    toId.current = false;
  }, [stage]);

  const locked = stage.kind !== "editing";

  const change = (next: Partial<Draft>) => {
    setDraft({ ...draft, ...next });
    if (stage.kind === "editing" && (stage.fieldError !== null || stage.refusal !== null))
      setStage({ kind: "editing", fieldError: null, refusal: null });
  };

  const ask = () => {
    const body = bodyOf(draft);
    setStage({ kind: "asking", body, draft });
  };

  const send = async (body: ReturnType<typeof bodyOf>, d: Draft, asked: boolean) => {
    setStage({ kind: "sending", body, draft: d, asked });
    const answer = await client.enterCosts([body], abort.current.signal);
    if (abort.current.signal.aborted) return;
    if (answer.ok) {
      const wasAlready = answer.data.added === 0;
      if (wasAlready) {
        announce("costs.already");
      } else {
        announce("costs.added");
      }
      setDraft(EMPTY_DRAFT);
      toId.current = true;
      setStage({ kind: "editing", fieldError: null, refusal: null });
      return;
    }
    const sent = sentOf(answer.error);
    toButton.current = true;
    switch (sent.kind) {
      case "added":
      case "already":
        return;
      case "lost":
        return setStage({ kind: "lost", body, draft: d, refusal: null });
      case "field":
        return setStage({
          kind: "editing",
          fieldError: { field: sent.field, message: t(sent.message) },
          refusal: null,
        });
      case "conflict":
        return setStage({
          kind: "editing",
          fieldError: { field: "id", message: t(sent.message) },
          refusal: null,
        });
      case "refused":
        if (readsMeAgain(sent.refusal)) void readMe();
        return setStage(
          asked
            ? { kind: "editing", fieldError: null, refusal: t(sent.refusal) }
            : { kind: "lost", body, draft: d, refusal: t(sent.refusal) },
        );
    }
  };

  const kept = stage.kind === "lost" || (stage.kind === "sending" && !stage.asked);
  const showQuestion = stage.kind === "asking" || (stage.kind === "sending" && stage.asked);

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
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
            {(["cost", "correction"] as const).map((k) => (
              <PillButton
                key={k}
                active={draft.kind === k}
                label={t(`costs.kind.${k}`)}
                disabled={locked}
                onPress={() => change({ kind: k })}
              />
            ))}
          </View>
          <View ref={idField} tabIndex={-1}>
            <TextField
              testID="costs-id"
              label={t("costs.field.id")}
              hint={t("costs.field.id_hint")}
              value={draft.id}
              onChangeText={(id) => change({ id })}
              autoCapitalize="none"
              autoCorrect={false}
              disabled={locked}
              {...(stage.kind === "editing" &&
                stage.fieldError?.field === "id" && {
                  error: stage.fieldError.message,
                })}
            />
          </View>
          {draft.kind === "cost" ? (
            <>
              <TextField
                testID="costs-month"
                label={t("costs.field.month")}
                hint={t("costs.field.month_hint")}
                value={draft.month}
                onChangeText={(month) => change({ month })}
                autoCapitalize="none"
                autoCorrect={false}
                disabled={locked}
                {...(stage.kind === "editing" &&
                  stage.fieldError?.field === "month" && {
                    error: stage.fieldError.message,
                  })}
              />
              <View style={{ gap: theme.space.xs }}>
                <Text tone="muted">{t("costs.field.category")}</Text>
                <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
                  {CATEGORIES.map((cat) => (
                    <PillButton
                      key={cat}
                      active={draft.category === cat}
                      label={t(`costs.cat.${cat}`)}
                      disabled={locked}
                      onPress={() => change({ category: cat })}
                    />
                  ))}
                </View>
                {stage.kind === "editing" && stage.fieldError?.field === "category" && (
                  <Notice text={stage.fieldError.message} />
                )}
              </View>
            </>
          ) : (
            <TextField
              testID="costs-corrects"
              label={t("costs.field.corrects")}
              hint={t("costs.field.corrects_hint")}
              value={draft.corrects}
              onChangeText={(corrects) => change({ corrects })}
              autoCapitalize="none"
              autoCorrect={false}
              disabled={locked}
              {...(stage.kind === "editing" &&
                stage.fieldError?.field === "corrects" && {
                  error: stage.fieldError.message,
                })}
            />
          )}
          <TextField
            testID="costs-amount"
            label={t("costs.field.amount")}
            hint={t("costs.field.amount_hint")}
            value={draft.amount}
            onChangeText={(amount) => change({ amount })}
            autoCapitalize="none"
            autoCorrect={false}
            disabled={locked}
            {...(stage.kind === "editing" &&
              stage.fieldError?.field === "amount" && {
                error: stage.fieldError.message,
              })}
          />
          <View style={{ gap: theme.space.xs }}>
            <Text tone="muted">{t("costs.field.currency")}</Text>
            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
              {CURRENCIES.map((cur) => (
                <PillButton
                  key={cur}
                  active={draft.currency === cur}
                  label={cur}
                  disabled={locked}
                  onPress={() => change({ currency: cur })}
                />
              ))}
            </View>
            {stage.kind === "editing" && stage.fieldError?.field === "currency" && (
              <Notice text={stage.fieldError.message} />
            )}
          </View>
          <TextField
            testID="costs-note"
            label={t("costs.field.note")}
            hint={t("costs.field.note_hint")}
            value={draft.note}
            onChangeText={(note) => change({ note })}
            disabled={locked}
            multiline
            {...(stage.kind === "editing" &&
              stage.fieldError?.field === "note" && {
                error: stage.fieldError.message,
              })}
          />
          {kept && <Notice text={t("costs.lost")} />}
          {stage.kind === "editing" && stage.refusal !== null && <Notice text={stage.refusal} />}
          {showQuestion ? (
            <View style={{ gap: theme.space.md }}>
              <View ref={question} tabIndex={-1}>
                <Text role="alert">
                  {questionOf(t, stage.kind === "asking" ? stage.draft : stage.draft)}
                </Text>
              </View>
              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
                <PillButton
                  label={t("costs.cancel")}
                  disabled={stage.kind === "sending"}
                  onPress={() => {
                    toButton.current = true;
                    setStage({ kind: "editing", fieldError: null, refusal: null });
                  }}
                />
                <PillButton
                  variant="primary"
                  label={t(stage.kind === "sending" ? "costs.sending" : "costs.confirm")}
                  disabled={stage.kind === "sending"}
                  onPress={() => void send(stage.body, stage.draft, true)}
                />
              </View>
            </View>
          ) : (
            <View ref={button} tabIndex={-1} style={{ alignItems: "flex-start" }}>
              <PillButton
                variant="primary"
                label={t(
                  stage.kind === "sending"
                    ? "costs.sending"
                    : kept
                      ? "costs.retry"
                      : "costs.submit",
                )}
                disabled={stage.kind === "sending"}
                onPress={() =>
                  stage.kind === "lost" ? void send(stage.body, stage.draft, false) : ask()
                }
              />
            </View>
          )}
        </View>
      </Panel>
    </>
  );
}
