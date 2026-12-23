import type { MessageId } from "@whitespace/i18n";
import { excerptOf, Notice, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { memo, useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useLinkTo } from "../navigation/useLinkTo";
import { PostMenu } from "../profile/PostMenu";
import type { AccountApi, OwnComments as Own, OwnComment } from "../session/controller";
import type { Problem } from "../session/problems";
import { type ActionResult, CommentAction } from "./CommentAction";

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

/** The start of a comment's text, for the names of its buttons. */
function namedBy(comment: OwnComment) {
  return { text: isolate(excerptOf(comment.text.replace(/\s+/g, " "), 40)) };
}

/** Whether an own comment offers the appeal: held or sent back, and never appealed. */
export function canAppeal(comment: OwnComment): boolean {
  return comment.appeal === null && (comment.state === "held" || comment.state === "rephrase");
}

/** Whether an own comment can be sent in other words, or again: the hub takes it in `replaces`. */
export function canReplace(comment: OwnComment): boolean {
  return comment.state === "rephrase" || comment.state === "unreviewable";
}

/**
 * The own comments under `post` that are not published. The screen owns
 * them for as long as it is open: read when it opens and by `reload`, as
 * after a send; `remove` takes out one the hub deleted, also from the
 * answer of every read, so a read that was under way does not bring it
 * back. An answer to a read that a newer read replaced is dropped.
 * `markAppealed` shows an accepted appeal before a read returns.
 * `tryReload` reads again but keeps the list as it was if the read fails;
 * it resolves with the comments it read, or `null` when the read failed or
 * a newer read replaced it.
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
  const markAppealed = useCallback((id: string) => {
    setState((current) =>
      current.kind === "ready"
        ? {
            ...current,
            comments: current.comments.map((c) => (c.id === id ? { ...c, appeal: "open" } : c)),
          }
        : current,
    );
  }, []);
  return { state, reload, tryReload, remove, markAppealed };
}

/**
 * The own comments that others do not see, under a heading, each with its
 * state and reason in words, its text, the menu that deletes it, and what
 * its state allows: to replace it, or to ask a person to look again. When
 * the hub listed own comments that did not open on this device, a sentence
 * says so, without a number. Drawn again only when its props change.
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
  onDelete: (id: string) => Promise<ActionResult>;
  onAppeal: (id: string) => Promise<ActionResult>;
  onReplace: (comment: OwnComment) => void;
  /** The id of the comment being replaced. */
  replacing: string | null;
  /** While a send runs, no replacing starts. */
  sending: boolean;
  closed: boolean;
  /** The post is gone, or its author is blocked: nothing can be written under it, whatever `closed` says. */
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
            const replaceWords =
              comment.state === "rephrase"
                ? NAMED_LABELS.rephraseComment
                : NAMED_LABELS.resendComment;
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
                      label={intl.formatMessage({ id: replaceWords.label })}
                      name={intl.formatMessage({ id: replaceWords.name }, namedBy(comment))}
                      disabled={sending}
                      onPress={() => onReplace(comment)}
                    />
                  )}
                  {canAppeal(comment) && (
                    <CommentAction
                      testID="appeal-comment"
                      labels={NAMED_LABELS.appealComment}
                      values={namedBy(comment)}
                      question={
                        canWrite && comment.state === "rephrase"
                          ? "comments.appealConfirmReplace"
                          : "comments.appealConfirmDelete"
                      }
                      run={() => onAppeal(comment.id)}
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
