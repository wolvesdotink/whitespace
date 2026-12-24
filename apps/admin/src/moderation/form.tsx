// What the forms that send something final once share: a case's decision, a
// complaint's and a cost entry. Each sends one body, after a question, keeps
// the body as sent after a lost answer so "Try again" sends the same body,
// and tells what the hub holds already from a refusal.

import type { ApiError, ApiFailure } from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { Notice, PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, type RefObject, useEffect, useId, useRef, useState } from "react";
import { type Pressable, View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { readsMeAgain } from "../staff/refusal";
import type { Sent } from "./decision";

/**
 * Where the decision stands. `lost` keeps the body sent without an answer:
 * the hub may hold it, and it gives the same moderator who sends the same
 * body again the first decision back, so the fields stay as sent and "Try
 * again" sends that body.
 */
export type Stage<B> =
  | { readonly kind: "editing"; readonly refusal: AdminMessageId | null }
  | { readonly kind: "asking"; readonly body: B }
  | { readonly kind: "sending"; readonly body: B; readonly asked: boolean }
  | { readonly kind: "lost"; readonly body: B; readonly refusal: AdminMessageId | null };

export interface Sending<B> {
  readonly stage: Stage<B>;
  /** Opens the question for `body`, which the form has checked. */
  ask(body: B): void;
  /** Drops a refusal shown, once the moderator changes the form. */
  clear(): void;
  /** Closes the question, with `refusal` above the fields when it no longer fits the case. */
  back(refusal: AdminMessageId | null): void;
  /** Empties the form after an answer; the form itself says where focus goes. */
  reset(): void;
  /** Sends one request at a time: a second call while one is out does nothing. */
  send(body: B, asked: boolean): Promise<void>;
  readonly question: RefObject<ComponentRef<typeof View> | null>;
  readonly button: RefObject<ComponentRef<typeof Pressable> | null>;
  /** The button of a refusal's way out, which takes focus in place of `button` while it shows. */
  readonly wayOut: RefObject<ComponentRef<typeof Pressable> | null>;
}

export function useSending<B, F, D>(
  request: (
    body: B,
    signal: AbortSignal,
  ) => Promise<{ readonly ok: true; readonly data: D } | ApiFailure>,
  /** What a failure means for the form, given the body sent; it may read again first. */
  meaning: (error: ApiError, body: B, signal: AbortSignal) => Sent<F> | Promise<Sent<F>>,
  on: {
    readonly done: (data: D) => void;
    /** The hub holds another: `case_closed`, `complaint_decided` or `entry_conflict`. */
    readonly first: () => void;
    readonly field: (field: F) => void;
  },
): Sending<B> {
  const { readMe } = useDevice();
  const [stage, setStage] = useState<Stage<B>>({ kind: "editing", refusal: null });
  const question = useRef<ComponentRef<typeof View>>(null);
  const button = useRef<ComponentRef<typeof Pressable>>(null);
  const wayOut = useRef<ComponentRef<typeof Pressable>>(null);
  // Set when the button that decides is to take focus once it shows again.
  const toButton = useRef(false);
  // A second press can arrive before the disabled button is drawn.
  const out = useRef(false);
  const abort = useRef(new AbortController());
  useEffect(() => () => abort.current.abort(), []);
  useEffect(() => {
    if (stage.kind === "asking") webElement(question.current)?.focus();
    else if (toButton.current) webElement(wayOut.current ?? button.current)?.focus();
    toButton.current = false;
  }, [stage]);

  const send = async (body: B, asked: boolean) => {
    if (out.current) return;
    out.current = true;
    setStage({ kind: "sending", body, asked });
    const answer = await request(body, abort.current.signal).finally(() => {
      out.current = false;
    });
    if (abort.current.signal.aborted) return;
    if (answer.ok) return on.done(answer.data);
    const sent = await meaning(answer.error, body, abort.current.signal);
    if (abort.current.signal.aborted) return;
    toButton.current = true;
    switch (sent.kind) {
      case "lost":
        return setStage({ kind: "lost", body, refusal: null });
      case "first":
        return on.first();
      case "field":
        on.field(sent.field);
        return setStage({ kind: "editing", refusal: null });
      case "refused":
        if (readsMeAgain(sent.refusal)) void readMe();
        // A retry after a lost answer keeps the body: the first try may stand.
        // A refusal that proves the case is still open (`certain`) returns to
        // editing even on a retry, so the moderator can choose another outcome.
        return setStage(
          asked || sent.certain === true
            ? { kind: "editing", refusal: sent.refusal }
            : { kind: "lost", body, refusal: sent.refusal },
        );
    }
  };
  return {
    stage,
    ask: (body) => setStage({ kind: "asking", body }),
    clear: () => {
      if (stage.kind === "editing" && stage.refusal !== null)
        setStage({ kind: "editing", refusal: null });
    },
    back: (refusal) => {
      toButton.current = true;
      setStage({ kind: "editing", refusal });
    },
    reset: () => setStage({ kind: "editing", refusal: null }),
    send,
    question,
    button,
    wayOut,
  };
}

/** The words of a form's buttons and of its lost answer. */
export interface SendWords {
  readonly submit: AdminMessageId;
  readonly cancel?: AdminMessageId;
  readonly confirm: AdminMessageId;
  readonly sending: AdminMessageId;
  readonly lost: AdminMessageId;
}

/**
 * The end of a form: the lost answer and a refusal, then either the button
 * that checks the form and asks, or the question with its two buttons.
 * `name` gives each button the name screen readers hear, and a refusal's
 * sentence is formatted with `values` and followed by its `wayOut`, if any.
 */
export function SendControls<B>({
  sending,
  question,
  words,
  values,
  wayOut,
  name = (label) => label,
  onSubmit,
}: {
  sending: Sending<B>;
  question: (body: B) => string;
  words: SendWords;
  values: Record<string, string>;
  wayOut?: (refusal: AdminMessageId) => { label: string; onPress: () => void } | null;
  name?: (label: string) => string;
  /** Checks the form and calls `sending.ask` with its body. */
  onSubmit: () => void;
}) {
  const t = useText();
  const theme = useTheme();
  const { stage } = sending;
  const kept = stage.kind === "lost" || (stage.kind === "sending" && !stage.asked);
  const button = (label: string) => ({ label, name: name(label) });
  const refusal = stage.kind === "editing" || stage.kind === "lost" ? stage.refusal : null;
  const way = refusal === null ? null : wayOut?.(refusal);
  return (
    <>
      {kept && <Notice text={t(words.lost)} />}
      {refusal !== null && (
        <Notice
          text={t(refusal, values)}
          {...(way != null && { action: { ...way, ref: sending.wayOut } })}
        />
      )}
      {stage.kind === "asking" || (stage.kind === "sending" && stage.asked) ? (
        <View style={{ gap: theme.space.md }}>
          <View ref={sending.question} tabIndex={-1}>
            <Text role="alert">{question(stage.body)}</Text>
          </View>
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
            <PillButton
              {...button(t(words.cancel ?? "decide.cancel"))}
              disabled={stage.kind === "sending"}
              onPress={() => sending.back(null)}
            />
            <PillButton
              variant="primary"
              {...button(t(stage.kind === "sending" ? words.sending : words.confirm))}
              disabled={stage.kind === "sending"}
              onPress={() => void sending.send(stage.body, true)}
            />
          </View>
        </View>
      ) : (
        <View style={{ alignItems: "flex-start" }}>
          <PillButton
            ref={sending.button}
            variant="primary"
            {...button(
              t(stage.kind === "sending" ? words.sending : kept ? "decide.retry" : words.submit),
            )}
            disabled={stage.kind === "sending"}
            onPress={() =>
              stage.kind === "lost" ? void sending.send(stage.body, false) : onSubmit()
            }
          />
        </View>
      )}
    </>
  );
}

/**
 * One choice among a few, as a group of pill buttons of which the chosen
 * one is pressed and drawn filled, as the photo frames of the composer do.
 * An option's hint stands below its button, which screen readers read with it.
 */
export function Choice<T extends string>({
  label,
  options,
  chosen,
  onChoose,
  error,
  disabled,
  name = (text) => text,
}: {
  label: string;
  options: readonly {
    readonly value: T;
    readonly label: string;
    readonly hint?: string | null;
  }[];
  chosen: T | null;
  onChoose: (value: T) => void;
  error: string | undefined;
  disabled: boolean;
  /** The name screen readers hear for the group and each option. */
  name?: (text: string) => string;
}) {
  const theme = useTheme();
  const id = useId();
  // A line for each option, so that every hint stands right below its own button.
  const hinted = options.some(({ hint }) => hint != null);
  return (
    <View role="group" aria-label={name(label)} style={{ gap: theme.space.xs }}>
      <Text variant="label">{label}</Text>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        {options.map((option) => (
          <View
            key={option.value}
            style={{
              maxWidth: "100%",
              alignItems: "flex-start",
              gap: theme.space.xs,
              ...(hinted && { width: "100%" }),
            }}
          >
            <PillButton
              label={option.label}
              name={name(option.label)}
              variant={option.value === chosen ? "primary" : "outline"}
              active={option.value === chosen}
              disabled={disabled}
              {...(option.hint != null && { describedBy: `${id}-${option.value}` })}
              onPress={() => onChoose(option.value)}
            />
            {option.hint != null && (
              <Text variant="caption" tone="muted" nativeID={`${id}-${option.value}`}>
                {option.hint}
              </Text>
            )}
          </View>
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
