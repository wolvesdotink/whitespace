// The form that decides an open case. What the moderator chooses and types
// lives in this component's state only, and goes with it: leaving the case
// drops it, and nothing of it reaches storage, the address or a cache.

import type { PostRead, StaffClient } from "@whitespace/crypto";
import { Checkbox, Panel, Text, TextField, useTheme } from "@whitespace/ui";
import { useState } from "react";
import { View } from "react-native";
import { useText } from "../i18n";
import {
  bodyOf,
  caseOutcomesFor,
  commentUnseenOf,
  type Draft,
  EMPTY_DRAFT,
  FIELD_ERRORS,
  type Field,
  GROUNDS,
  outcomeHintOf,
  questionOf,
  RULES,
  sentOf,
  unseenOf,
} from "./decision";
import { Choice, SendControls, useSending } from "./form";
import { type CommentShown, type Decision, type Kind, postParts } from "./words";

export function DecisionForm({
  client,
  caseId,
  kind,
  startedBy,
  post,
  seen,
  comment,
  onDecided,
  onClosedFirst,
}: {
  client: StaffClient;
  caseId: string;
  /** What the case names. */
  kind: Kind;
  /** What started the case: `report` or `appeal`. */
  startedBy: string;
  /** The read of the reported post, `null` while it runs or for a case that names no post. */
  post: PostRead | null;
  /** How many of the post's images showed in this visit of the case. */
  seen: number;
  /** What the page shows of the reported comment, `null` while it is read or for a case of a post. */
  comment: CommentShown | null;
  onDecided: (decision: Decision) => void;
  /** Another moderator decided first (`case_closed`). */
  onClosedFirst: () => void;
}) {
  const t = useText();
  const theme = useTheme();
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
    const checked = bodyOf(draft, kind);
    if (!checked.ok) return setErrors(checked.fields);
    setErrors([]);
    sending.ask(checked.body);
  };

  const outcomes = caseOutcomesFor(startedBy, kind);
  const locked = sending.stage.kind !== "editing";
  const errorOf = (field: Field) =>
    errors.includes(field) ? t(FIELD_ERRORS[field], { kind }) : undefined;
  const unseen =
    kind === "comment"
      ? commentUnseenOf(t, comment)
      : post === null
        ? null
        : unseenOf(t, post, seen);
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
              hint: outcomeHintOf(value),
            }))}
            chosen={outcome}
            onChoose={(value) => change({ outcome: value }, "outcome")}
            error={errorOf("outcome")}
            disabled={locked}
          />
          {outcome === "removed" && (
            <RemovalFields
              kind={kind}
              draft={draft}
              change={change}
              errorOf={errorOf}
              locked={locked}
              post={post}
              seen={seen}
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
 * What a removal of content of `kind` takes beyond its explanation: the
 * ground, then the law and, for a post, whether the media goes, or the
 * rule. The case's form and a complaint's reversal with a removal ask for
 * it alike; each holds `draft` and its errors. `name` gives each choice
 * the name screen readers hear.
 */
export function RemovalFields({
  kind,
  draft,
  change,
  errorOf,
  locked,
  post,
  seen,
  name = (text) => text,
}: {
  kind: Kind;
  draft: Draft;
  change: (next: Partial<Draft>, field: Field) => void;
  errorOf: (field: Field) => string | undefined;
  locked: boolean;
  /** The read of the reported post, `null` while it runs. */
  post: PostRead | null;
  /** How many of the post's images showed in this visit of the case. */
  seen: number;
  name?: (text: string) => string;
}) {
  const t = useText();
  const theme = useTheme();
  const images = post?.kind === "verified" ? postParts(post.post.blocks).images : 0;
  const unseenImages = Math.max(images - seen, 0);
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
          {kind === "post" && (
            <View style={{ gap: theme.space.xs }}>
              <Checkbox
                label={t("decide.delist")}
                checked={draft.delist}
                onChange={(delist) => change({ delist }, "delist_media")}
                disabled={locked}
              />
              <Text variant="caption">{t("decide.delist_facts")}</Text>
              {unseenImages > 0 && (
                <Text variant="caption">{t("decide.delist_unseen", { count: unseenImages })}</Text>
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
