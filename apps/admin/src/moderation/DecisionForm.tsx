// The form that decides an open case. What the moderator chooses and types
// lives in this component's state only, and goes with it: leaving the case
// drops it, and nothing of it reaches storage, the address or a cache.

import type { PostRead, StaffClient } from "@whitespace/crypto";
import {
  Checkbox,
  Notice,
  Panel,
  PillButton,
  Text,
  TextField,
  useTheme,
  webElement,
} from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { type Pressable, View } from "react-native";
import { useText } from "../i18n";
import type { Refusal } from "../staff/refusal";
import {
  bodyOf,
  type Draft,
  EMPTY_DRAFT,
  FIELD_ERRORS,
  type Field,
  GROUNDS,
  type NewDecision,
  OUTCOMES,
  questionOf,
  RULES,
  sentOf,
  unseenOf,
} from "./decision";
import { type Decision, postParts } from "./words";

/**
 * Where the decision stands. `lost` keeps the body sent without an answer:
 * the hub may hold it, and it gives the same moderator who sends the same
 * body again the first decision back, so the fields stay as sent and "Try
 * again" sends that body.
 */
type Stage =
  | { readonly kind: "editing"; readonly refusal: Refusal | null }
  | { readonly kind: "asking"; readonly body: NewDecision }
  | { readonly kind: "sending"; readonly body: NewDecision; readonly asked: boolean }
  | { readonly kind: "lost"; readonly body: NewDecision; readonly refusal: Refusal | null };

export function DecisionForm({
  client,
  caseId,
  post,
  seen,
  onDecided,
  onClosedFirst,
}: {
  client: StaffClient;
  caseId: string;
  /** The read of the reported post, `null` while it runs. */
  post: PostRead | null;
  /** How many of the post's images showed in this visit of the case. */
  seen: number;
  onDecided: (decision: Decision) => void;
  /** Another moderator decided first (`case_closed`). */
  onClosedFirst: () => void;
}) {
  const t = useText();
  const theme = useTheme();
  const [draft, setDraft] = useState<Draft>(EMPTY_DRAFT);
  const [errors, setErrors] = useState<readonly Field[]>([]);
  const [stage, setStage] = useState<Stage>({ kind: "editing", refusal: null });
  const question = useRef<ComponentRef<typeof View>>(null);
  const button = useRef<ComponentRef<typeof Pressable>>(null);
  // Set when the button that decides is to take focus once it shows again.
  const toButton = useRef(false);
  const abort = useRef(new AbortController());
  useEffect(() => () => abort.current.abort(), []);
  useEffect(() => {
    if (stage.kind === "asking") webElement(question.current)?.focus();
    else if (toButton.current) webElement(button.current)?.focus();
    toButton.current = false;
  }, [stage]);

  const change = (next: Partial<Draft>, field: Field) => {
    setDraft({ ...draft, ...next });
    setErrors(errors.filter((error) => error !== field));
    if (stage.kind === "editing" && stage.refusal !== null)
      setStage({ kind: "editing", refusal: null });
  };
  const ask = () => {
    const checked = bodyOf(draft);
    if (!checked.ok) return setErrors(checked.fields);
    setErrors([]);
    setStage({ kind: "asking", body: checked.body });
  };
  const send = async (body: NewDecision, asked: boolean) => {
    setStage({ kind: "sending", body, asked });
    const answer = await client.decide(caseId, body, abort.current.signal);
    if (abort.current.signal.aborted) return;
    if (answer.ok) return onDecided(answer.data);
    const sent = sentOf(answer.error);
    toButton.current = true;
    switch (sent.kind) {
      case "lost":
        return setStage({ kind: "lost", body, refusal: null });
      case "closed":
        return onClosedFirst();
      case "field":
        setErrors([sent.field]);
        return setStage({ kind: "editing", refusal: null });
      case "refused":
        // A retry after a lost answer keeps the body: the first try may stand.
        return setStage(
          asked
            ? { kind: "editing", refusal: sent.refusal }
            : { kind: "lost", body, refusal: sent.refusal },
        );
    }
  };

  const kept = stage.kind === "lost" || (stage.kind === "sending" && !stage.asked);
  const locked = stage.kind !== "editing";
  const errorOf = (field: Field) => (errors.includes(field) ? t(FIELD_ERRORS[field]) : undefined);
  const images = post?.kind === "verified" ? postParts(post.post.blocks).images : 0;
  const unseenImages = Math.max(images - seen, 0);
  const unseen = post === null ? null : unseenOf(t, post, seen);
  const { outcome, ground } = draft;
  return (
    <>
      <Text variant="title" level={2}>
        {t("decide.title")}
      </Text>
      <Panel>
        <View style={{ gap: theme.space.lg }}>
          <Choice
            label={t("decide.outcome")}
            options={OUTCOMES.map((value) => ({ value, label: t(`decide.outcome_${value}`) }))}
            chosen={outcome}
            onChoose={(value) => change({ outcome: value }, "outcome")}
            error={errorOf("outcome")}
            disabled={locked}
          />
          {outcome === "removed" && (
            <Choice
              label={t("decide.ground")}
              options={GROUNDS.map((value) => ({ value, label: t(`decide.ground_${value}`) }))}
              chosen={ground}
              onChoose={(value) => change({ ground: value }, "ground")}
              error={errorOf("ground") ?? errorOf("delist_media")}
              disabled={locked}
            />
          )}
          {outcome === "removed" && ground === "illegal" && (
            <>
              <TextField
                label={t("decide.law")}
                hint={t("decide.law_hint")}
                {...(errors.includes("law") && { error: t(FIELD_ERRORS.law) })}
                value={draft.law}
                onChangeText={(law) => change({ law }, "law")}
                disabled={locked}
              />
              <View style={{ gap: theme.space.xs }}>
                <Checkbox
                  label={t("decide.delist")}
                  checked={draft.delist}
                  onChange={(delist) => change({ delist }, "delist_media")}
                  disabled={locked}
                />
                <Text variant="caption">{t("decide.delist_facts")}</Text>
                {unseenImages > 0 && (
                  <Text variant="caption">
                    {t("decide.delist_unseen", { count: unseenImages })}
                  </Text>
                )}
              </View>
            </>
          )}
          {outcome === "removed" && ground === "guideline" && (
            <Choice
              label={t("decide.rule")}
              options={RULES.map((value) => ({ value, label: t(`category.${value}`) }))}
              chosen={draft.rule}
              onChoose={(rule) => change({ rule }, "rule")}
              error={errorOf("rule")}
              disabled={locked}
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
          {kept && <Notice text={t("decide.lost")} />}
          {(stage.kind === "editing" || stage.kind === "lost") && stage.refusal !== null && (
            <Notice text={t(stage.refusal)} />
          )}
          {stage.kind === "asking" || (stage.kind === "sending" && stage.asked) ? (
            <View style={{ gap: theme.space.md }}>
              <View ref={question} tabIndex={-1}>
                <Text role="alert">{questionOf(t, stage.body)}</Text>
              </View>
              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
                <PillButton
                  label={t("decide.cancel")}
                  disabled={stage.kind === "sending"}
                  onPress={() => {
                    toButton.current = true;
                    setStage({ kind: "editing", refusal: null });
                  }}
                />
                <PillButton
                  variant="primary"
                  label={t(stage.kind === "sending" ? "decide.sending" : "decide.confirm")}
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
                    ? "decide.sending"
                    : kept
                      ? "decide.retry"
                      : "decide.submit",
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

/**
 * One choice among a few, as a group of pill buttons of which the chosen
 * one is pressed and drawn filled, as the photo frames of the composer do.
 */
function Choice<T extends string>({
  label,
  options,
  chosen,
  onChoose,
  error,
  disabled,
}: {
  label: string;
  options: readonly { readonly value: T; readonly label: string }[];
  chosen: T | null;
  onChoose: (value: T) => void;
  error: string | undefined;
  disabled: boolean;
}) {
  const theme = useTheme();
  return (
    <View role="group" aria-label={label} style={{ gap: theme.space.xs }}>
      <Text variant="label">{label}</Text>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        {options.map((option) => (
          <PillButton
            key={option.value}
            label={option.label}
            variant={option.value === chosen ? "primary" : "outline"}
            active={option.value === chosen}
            disabled={disabled}
            onPress={() => onChoose(option.value)}
          />
        ))}
      </View>
      {error !== undefined && (
        <Text variant="caption" role="alert">
          {error}
        </Text>
      )}
    </View>
  );
}
