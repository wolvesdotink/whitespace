import type { MessageId } from "@whitespace/i18n";
import { excerptOf, Notice, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { memo, useCallback, useEffect, useRef, useState } from "react";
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

/** Whether an own comment offers the appeal: held or sent back, and never appealed. */
export function canAppeal(comment: OwnComment): boolean {
  return comment.appeal === null && (comment.state === "held" || comment.state === "rephrase");
}

/** Whether an own comment can be sent in other words, or again: the hub takes it in `replaces`. */
export function canReplace(comment: OwnComment): boolean {
  return comment.state === "rephrase" || comment.state === "unreviewable";
}

/** Whether a refusal allows another try (a transient failure, not a permanent one). */
function canRetry(problem: Problem): boolean {
  return (
    problem.kind !== "appeal_gone" &&
    problem.kind !== "account_deleted" &&
    problem.kind !== "device_not_accepted"
  );
}

/**
 * The own comments under `post` that are not published. The screen owns
 * them for as long as it is open: read when it opens and by `reload`, as
 * after a send; `remove` takes out one the hub deleted, also from the
 * answer of every read, so a read that was under way does not bring it
 * back. An answer to a read that a newer read replaced is dropped.
 * `mark` sets a field on one comment without a read, so the screen can
 * show an accepted appeal before the read returns. `tryReload` reads
 * again but keeps the list as it was if the read fails; it resolves with
 * the comments it read, or `null` when the read failed or a newer read
 * replaced it.
 */
export function useOwnComments(api: AccountApi, post: string, signal: AbortSignal) {
  const [state, setState] = useState<OwnCommentsState>({ kind: "loading" });
  const reads = useRef(0);
  const deleted = useRef(new Set<string>());
  const doReload = useCallback(
    async (quiet: boolean) => {
      reads.current += 1;
      const read = reads.current;
      const answer = await api.readOwnComments(post, signal);
      if (read !== reads.current || signal.aborted) return null;
      if (answer.ok) {
        const comments = answer.value.comments.filter(
          (comment) => !deleted.current.has(comment.id),
        );
        setState({ kind: "ready", comments, failed: answer.value.failed });
        return comments;
      }
      if (!quiet) setState({ kind: "error", problem: answer.problem });
      return null;
    },
    [api, post, signal],
  );
  const reload = useCallback(() => doReload(false), [doReload]);
  const tryReload = useCallback(() => doReload(true), [doReload]);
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
  const mark = useCallback((id: string, appeal: OwnComment["appeal"]) => {
    setState((current) =>
      current.kind === "ready"
        ? {
            ...current,
            comments: current.comments.map((c) => (c.id === id ? { ...c, appeal } : c)),
          }
        : current,
    );
  }, []);
  return { state, reload, tryReload, remove, mark };
}

/**
 * The appeal control for one own comment: a button that asks first, sends
 * to the hub, and shows the result. Unlike `CommentAction`, the
 * confirmation says what still works for this comment, permanent refusals
 * offer no retry, and the screen handles the announcement and focus.
 */
function AppealControl({
  commentId,
  label,
  canReplace,
  onAppeal,
}: {
  commentId: string;
  label: string;
  canReplace: boolean;
  onAppeal: (id: string) => Promise<{ ok: true } | { ok: false; problem: Problem }>;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const [state, setState] = useState<
    { kind: "idle" } | { kind: "running" } | { kind: "failed"; problem: Problem }
  >({ kind: "idle" });
  const retry = useRef<FocusTarget>(null);
  const notice = useRef<FocusTarget>(null);
  const failed = state.kind === "failed";
  useEffect(() => {
    if (!failed) return;
    if (canRetry(state.problem)) refocus(retry.current);
    else refocus(notice.current);
  }, [failed, state]);
  const act = async () => {
    setState({ kind: "running" });
    const result = await onAppeal(commentId);
    if (!result.ok) setState({ kind: "failed", problem: result.problem });
  };
  if (state.kind === "failed") {
    const retriable = canRetry(state.problem);
    return (
      <View
        ref={retriable ? undefined : notice}
        tabIndex={retriable ? undefined : -1}
        style={{ width: "100%" }}
      >
        <ProblemNotice
          testID="appeal-problem"
          problem={state.problem}
          {...(retriable && {
            action: {
              label: intl.formatMessage({ id: "common.tryAgain" }),
              onPress: () => void act(),
              ref: retry,
            },
          })}
        />
      </View>
    );
  }
  if (confirming) {
    return (
      <View style={{ width: "100%" }}>
        <Confirm
          question={intl.formatMessage({
            id: canReplace ? "comments.appealConfirmReplace" : "comments.appealConfirmDelete",
          })}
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
export const OwnComments = memo(function OwnComments({
  state,
  retry,
  onDelete,
  onAppeal,
  onReplace,
  replacing,
  sending,
  closed,
  gone,
}: {
  state: OwnCommentsState;
  retry: () => void;
  onDelete: (id: string) => Promise<{ ok: true } | { ok: false; problem: Problem }>;
  onAppeal: (id: string) => Promise<{ ok: true } | { ok: false; problem: Problem }>;
  onReplace: (comment: OwnComment) => void;
  /** The id of the comment being replaced. */
  replacing: string | null;
  /** While a send runs, no replacing starts. */
  sending: boolean;
  closed: boolean;
  /** The post is gone: nothing can be written under it, whatever `closed` says. */
  gone: boolean;
}) {
  const intl = useIntl();
  const canWrite = !closed && !gone;
  const theme = useTheme();
  const linkTo = useLinkTo();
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
            const isReplacing = replacing === comment.id;
            const offersReplace = canWrite && !isReplacing && canReplace(comment);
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
                  {offersReplace && (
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
                      disabled={sending}
                      onPress={() => onReplace(comment)}
                    />
                  )}
                  {canAppeal(comment) && (
                    <AppealControl
                      commentId={comment.id}
                      label={commentLabel(comment.text)}
                      canReplace={comment.state === "rephrase" && canWrite}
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
});
