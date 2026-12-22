import type { MessageId } from "@whitespace/i18n";
import { excerptOf, Notice, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { PostMenu } from "../profile/PostMenu";
import type { AccountApi, OwnComments as Own, OwnComment } from "../session/controller";
import type { Problem } from "../session/problems";
import type { CommentMode } from "./CommentWriter";

/** The account's own comments under a post that are not published, as the hub last listed them. */
export type OwnCommentsState =
  | { readonly kind: "loading" }
  | ({ readonly kind: "ready" } & Own)
  | { readonly kind: "error"; readonly problem: Problem };

const STATES: Record<OwnComment["state"], MessageId> = {
  waiting: "comments.state.waiting",
  rephrase: "comments.state.rephrase",
  held: "comments.state.held",
  unreviewable: "comments.state.unreviewable",
  hidden: "comments.state.hidden",
  unknown: "comments.state.unknown",
};

const REASONS: Record<NonNullable<OwnComment["reason"]>, MessageId> = {
  personal_attack: "comments.reason.personal_attack",
  mockery: "comments.reason.mockery",
  demeaning_language: "comments.reason.demeaning_language",
  threat: "comments.reason.threat",
  sexual_remark: "comments.reason.sexual_remark",
};

/** The start of a comment's text, for a screen reader name. */
function commentLabel(text: string): string {
  return excerptOf(text.replace(/\s+/g, " "), 40);
}

/**
 * The own comments under `post` that are not published. The screen owns
 * them for as long as it is open: read when it opens and by `reload`, as
 * after a send; `remove` takes out one the hub deleted, also from the
 * answer of every read, so a read that was under way does not bring it
 * back. An answer to a read that a newer read replaced is dropped.
 */
export function useOwnComments(api: AccountApi, post: string, signal: AbortSignal) {
  const [state, setState] = useState<OwnCommentsState>({ kind: "loading" });
  const reads = useRef(0);
  const deleted = useRef(new Set<string>());
  const reload = useCallback(async () => {
    reads.current += 1;
    const read = reads.current;
    const answer = await api.readOwnComments(post, signal);
    if (read !== reads.current || signal.aborted) return;
    setState(
      answer.ok
        ? {
            kind: "ready",
            comments: answer.value.comments.filter((comment) => !deleted.current.has(comment.id)),
            failed: answer.value.failed,
          }
        : { kind: "error", problem: answer.problem },
    );
  }, [api, post, signal]);
  useEffect(() => {
    void reload();
  }, [reload]);
  const remove = useCallback((id: string) => {
    deleted.current.add(id);
    setState((current) =>
      current.kind === "ready"
        ? { ...current, comments: current.comments.filter((comment) => comment.id !== id) }
        : current,
    );
  }, []);
  return { state, reload, remove };
}

/**
 * The appeal control for one own comment: a button that asks first, sends
 * to the hub, and shows the result. Follows the pattern of `CommentAction`.
 */
function AppealControl({
  commentId,
  label,
  onAppeal,
}: {
  commentId: string;
  label: string;
  onAppeal: (id: string) => Promise<{ ok: true } | { ok: false; problem: Problem }>;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const [state, setState] = useState<
    { kind: "idle" } | { kind: "running" } | { kind: "failed"; problem: Problem }
  >({ kind: "idle" });
  const retry = useRef<FocusTarget>(null);
  const failed = state.kind === "failed";
  useEffect(() => {
    if (failed) refocus(retry.current);
  }, [failed]);
  const act = async () => {
    setState({ kind: "running" });
    const result = await onAppeal(commentId);
    if (!result.ok) setState({ kind: "failed", problem: result.problem });
  };
  if (state.kind === "failed") {
    return (
      <View style={{ width: "100%" }}>
        <ProblemNotice
          testID="appeal-problem"
          problem={state.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void act(),
            ref: retry,
          }}
        />
      </View>
    );
  }
  if (confirming) {
    return (
      <View style={{ width: "100%" }}>
        <Confirm
          question={intl.formatMessage({ id: "comments.appealConfirm" })}
          confirmLabel={intl.formatMessage({ id: "comments.appeal" })}
          cancelLabel={intl.formatMessage({ id: "common.cancel" })}
          onConfirm={() => void act()}
          onCancel={cancel}
          busy={state.kind === "running"}
        />
      </View>
    );
  }
  return (
    <PillButton
      ref={trigger}
      testID="appeal-comment"
      label={intl.formatMessage({ id: "comments.appeal" })}
      {...(label !== "" && {
        name: intl.formatMessage({ id: "comments.appealName" }, { text: isolate(label) }),
      })}
      disabled={state.kind === "running"}
      onPress={ask}
    />
  );
}

/**
 * The own comments that others do not see, under a heading, each with its
 * state in words and, for one sent back or held, the reason's sentence.
 * Each has the menu that deletes it. A comment in the state `rephrase` or
 * `unreviewable` offers a control beside its menu to write it in other
 * words or send it again; the comment being replaced shows a sentence in
 * place of that control. A comment in the state `held` or `rephrase`
 * without an appeal offers a control to ask a person to look again. When
 * the hub listed own comments that did not open on this device, a sentence
 * says so, without a number.
 */
export function OwnComments({
  state,
  retry,
  onDelete,
  onAppeal,
  mode,
  closed = false,
}: {
  state: OwnCommentsState;
  retry: () => void;
  onDelete: (id: string) => Promise<{ ok: true } | { ok: false; problem: Problem }>;
  onAppeal: (id: string) => Promise<{ ok: true } | { ok: false; problem: Problem }>;
  mode: CommentMode;
  closed?: boolean;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const isSending = mode.sending.kind === "sending";
  switch (state.kind) {
    case "loading":
      return null;
    case "error":
      return (
        <ProblemNotice
          testID="own-comments-problem"
          problem={state.problem}
          action={{ label: intl.formatMessage({ id: "common.tryAgain" }), onPress: retry }}
        />
      );
    case "ready":
      if (state.comments.length === 0 && !state.failed) return null;
      return (
        <View style={{ gap: theme.space.md }} testID="own-comments">
          <Text variant="caption" tone="muted" level={2}>
            {intl.formatMessage({ id: "comments.ownRule" })}
          </Text>
          {state.failed && (
            <Notice
              testID="own-comments-failed"
              text={intl.formatMessage({ id: "comments.ownFailed" })}
            />
          )}
          {state.comments.map((comment) => {
            const isReplacing = mode.replacing?.id === comment.id;
            const canReplace =
              !closed &&
              !isReplacing &&
              (comment.state === "rephrase" || comment.state === "unreviewable");
            const canAppeal =
              comment.appeal === null &&
              (comment.state === "held" || comment.state === "rephrase");
            return (
              <Panel key={comment.id} gap="sm" testID="own-comment">
                <View
                  style={{
                    flexDirection: "row",
                    flexWrap: "wrap",
                    alignItems: "center",
                    gap: theme.space.sm,
                  }}
                >
                  <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: 0, minWidth: 0 }}>
                    <Text variant="caption" tone="muted">
                      {closed && comment.state === "waiting"
                        ? intl.formatMessage({ id: "comments.closedWaiting" })
                        : intl.formatMessage({ id: STATES[comment.state] })}
                    </Text>
                  </View>
                  {isReplacing && (
                    <Text variant="caption" tone="muted" testID="replacing-mark">
                      {intl.formatMessage({ id: "comments.replacingMark" })}
                    </Text>
                  )}
                  {canReplace && (
                    <PillButton
                      testID="replace-comment"
                      label={intl.formatMessage({
                        id: comment.state === "rephrase" ? "comments.rephrase" : "comments.resend",
                      })}
                      {...(commentLabel(comment.text) !== "" && {
                        name: intl.formatMessage(
                          {
                            id:
                              comment.state === "rephrase"
                                ? "comments.rephraseName"
                                : "comments.resendName",
                          },
                          { text: isolate(commentLabel(comment.text)) },
                        ),
                      })}
                      disabled={isSending}
                      onPress={() => mode.replace(comment)}
                    />
                  )}
                  {canAppeal && (
                    <AppealControl
                      commentId={comment.id}
                      label={commentLabel(comment.text)}
                      onAppeal={onAppeal}
                    />
                  )}
                  <PostMenu subject="comment" onDelete={() => onDelete(comment.id)} />
                </View>
                {comment.appeal === "open" && (
                  <Text testID="appeal-open">
                    {intl.formatMessage({ id: "comments.appealOpen" })}
                  </Text>
                )}
                {comment.appeal === "rejected" && (
                  <View style={{ gap: theme.space.sm }} testID="appeal-rejected">
                    <Text>{intl.formatMessage({ id: "comments.appealRejected" })}</Text>
                    <PillButton
                      testID="appeal-decisions-link"
                      label={intl.formatMessage({ id: "comments.appealDecisionsLink" })}
                      {...linkTo("/decisions")}
                    />
                  </View>
                )}
                {comment.reason !== null && (
                  <Text>{intl.formatMessage({ id: REASONS[comment.reason] })}</Text>
                )}
                <Text variant="body">{comment.text}</Text>
              </Panel>
            );
          })}
        </View>
      );
  }
}
