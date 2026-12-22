// The form that decides an open case. What the moderator chooses and types
// lives in this component's state only, and goes with it: leaving the case
// drops it, and nothing of it reaches storage, the address or a cache.

import type { StaffClient } from "@whitespace/crypto";
import { Checkbox, Panel, Text, TextField, useTheme } from "@whitespace/ui";
import { useState } from "react";
import { View } from "react-native";
import { useText } from "../i18n";
import {
  bodyOf,
  caseOutcomesFor,
  type Draft,
  EMPTY_DRAFT,
  FIELD_ERRORS,
  type Field,
  GROUNDS,
  offersDelisting,
  outcomeHintOf,
  questionOf,
  RULES,
  sentOf,
  unseenImagesOf,
  unseenOf,
} from "./decision";
import { Choice, SendControls, useSending } from "./form";
import type { Decision, Shown } from "./words";

export function DecisionForm({
  client,
  caseId,
  content,
  startedBy,
  onDecided,
  onClosedFirst,
}: {
  client: StaffClient;
  caseId: string;
  /** What the case names and what the page shows of it. */
  content: Shown;
  /** What started the case: `report` or `appeal`. */
  startedBy: string;
  onDecided: (decision: Decision) => void;
  /** Another moderator decided first (`case_closed`). */
  onClosedFirst: () => void;
}) {
  const t = useText();
  const theme = useTheme();
  const { kind } = content;
  const [draft, setDraft] = useState<Draft>(EMPTY_DRAFT);
  const [errors, setErrors] = useState<readonly Field[]>([]);
  const sending = useSending(
    (body: Parameters<StaffClient["decide"]>[1], signal) => client.decide(caseId, body, signal),
    sentOf,
    { done: onDecided, first: onClosedFirst, field: (field) => setErrors([field]) },
  );

  const change = (next: Partial<Draft>, field: Field) => {
    setDraft({ ...draft, ...next });
    setErrors(errors.filter((error) => error !== field));
    sending.clear();
  };
  const ask = () => {
    const checked = bodyOf(draft, content);
    if (!checked.ok) return setErrors(checked.fields);
    setErrors([]);
    sending.ask(checked.body);
  };

  const outcomes = caseOutcomesFor(startedBy, kind);
  const locked = sending.stage.kind !== "editing";
  const errorOf = (field: Field) =>
    errors.includes(field) ? t(FIELD_ERRORS[field], { kind }) : undefined;
  const unseen = unseenOf(t, content);
  const { outcome } = draft;
  return (
    <>
      <Text variant="title" level={2}>
        {t("decide.title")}
      </Text>
      <Panel>
        <View style={{ gap: theme.space.lg }}>
          <Choice
            label={t("decide.outcome")}
            options={outcomes.map((value) => ({
              value,
              label: t(`decide.outcome_${value}`, { kind }),
              hint: outcomeHintOf(t, value, content),
            }))}
            chosen={outcome}
            onChoose={(value) => change({ outcome: value }, "outcome")}
            error={errorOf("outcome")}
            disabled={locked}
          />
          {outcome === "removed" && (
            <RemovalFields
              content={content}
              draft={draft}
              change={change}
              errorOf={errorOf}
              locked={locked}
            />
          )}
          <TextField
            label={t("decide.explanation")}
            hint={t("decide.explanation_hint")}
            {...(errors.includes("explanation") && { error: t(FIELD_ERRORS.explanation) })}
            value={draft.explanation}
            onChangeText={(explanation) => change({ explanation }, "explanation")}
            multiline
            disabled={locked}
          />
          {unseen !== null && <Text testID="unseen">{unseen}</Text>}
          <SendControls
            sending={sending}
            question={(body) => questionOf(t, body, kind)}
            words={{
              submit: "decide.submit",
              confirm: "decide.confirm",
              sending: "decide.sending",
              lost: "decide.lost",
            }}
            values={{ kind }}
            onSubmit={ask}
          />
        </View>
      </Panel>
    </>
  );
}

/**
 * What a removal of `content` takes beyond its explanation: the ground,
 * then the law and, where there is media to delist, whether it goes, or
 * the rule. The case's form and a complaint's reversal with a removal ask for
 * it alike; each holds `draft` and its errors. `name` gives each choice
 * the name screen readers hear.
 */
export function RemovalFields({
  content,
  draft,
  change,
  errorOf,
  locked,
  name = (text) => text,
}: {
  content: Shown;
  draft: Draft;
  change: (next: Partial<Draft>, field: Field) => void;
  errorOf: (field: Field) => string | undefined;
  locked: boolean;
  name?: (text: string) => string;
}) {
  const t = useText();
  const theme = useTheme();
  const { kind } = content;
  const unseenImages = unseenImagesOf(content);
  const { ground } = draft;
  const lawError = errorOf("law");
  return (
    <>
      <Choice
        label={t("decide.ground")}
        options={GROUNDS.map((value) => ({ value, label: t(`decide.ground_${value}`) }))}
        chosen={ground}
        onChoose={(value) => change({ ground: value }, "ground")}
        error={errorOf("ground") ?? errorOf("delist_media")}
        disabled={locked}
        name={name}
      />
      {ground === "illegal" && (
        <>
          <TextField
            label={t("decide.law", { kind })}
            hint={t("decide.law_hint")}
            {...(lawError !== undefined && { error: lawError })}
            value={draft.law}
            onChangeText={(law) => change({ law }, "law")}
            disabled={locked}
          />
          {offersDelisting(content) && (
            <View style={{ gap: theme.space.xs }}>
              <Checkbox
                label={t("decide.delist", { kind })}
                checked={draft.delist}
                onChange={(delist) => change({ delist }, "delist_media")}
                disabled={locked}
              />
              <Text variant="caption">{t("decide.delist_facts")}</Text>
              {unseenImages > 0 && (
                <Text variant="caption">
                  {t("decide.delist_unseen", { kind, count: unseenImages })}
                </Text>
              )}
            </View>
          )}
        </>
      )}
      {ground === "guideline" && (
        <Choice
          label={t("decide.rule", { kind })}
          options={RULES.map((value) => ({ value, label: t(`category.${value}`) }))}
          chosen={draft.rule}
          onChoose={(rule) => change({ rule }, "rule")}
          error={errorOf("rule")}
          disabled={locked}
          name={name}
        />
      )}
    </>
  );
}
