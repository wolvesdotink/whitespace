import type { MessageId } from "@whitespace/i18n";
import { Panel, Text, useTheme } from "@whitespace/ui";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ProblemNotice } from "../components/ProblemNotice";
import { PostMenu } from "../profile/PostMenu";
import type { AccountApi, OwnComment } from "../session/controller";
import type { Problem } from "../session/problems";

/** The account's own comments under a post that are not published, as the hub last listed them. */
export type OwnCommentsState =
  | { readonly kind: "loading" }
  | { readonly kind: "ready"; readonly comments: readonly OwnComment[] }
  | { readonly kind: "error"; readonly problem: Problem };

const STATES: Record<OwnComment["state"], MessageId> = {
  waiting: "comments.state.waiting",
  rephrase: "comments.state.rephrase",
  held: "comments.state.held",
  unreviewable: "comments.state.unreviewable",
  hidden: "comments.state.hidden",
};

const REASONS: Record<NonNullable<OwnComment["reason"]>, MessageId> = {
  personal_attack: "comments.reason.personal_attack",
  mockery: "comments.reason.mockery",
  demeaning_language: "comments.reason.demeaning_language",
  threat: "comments.reason.threat",
  sexual_remark: "comments.reason.sexual_remark",
};

/**
 * The own comments under `post` that are not published. The screen owns
 * them for as long as it is open: read when it opens and by `reload`, as
 * after a send; `remove` takes out one the hub deleted. An answer to a
 * read that a newer read replaced is dropped.
 */
export function useOwnComments(api: AccountApi, post: string, signal: AbortSignal) {
  const [state, setState] = useState<OwnCommentsState>({ kind: "loading" });
  const reads = useRef(0);
  const reload = useCallback(async () => {
    reads.current += 1;
    const read = reads.current;
    const answer = await api.readOwnComments(post, signal);
    if (read !== reads.current || signal.aborted) return;
    setState(
      answer.ok
        ? { kind: "ready", comments: answer.value }
        : { kind: "error", problem: answer.problem },
    );
  }, [api, post, signal]);
  useEffect(() => {
    void reload();
  }, [reload]);
  const remove = useCallback((id: string) => {
    reads.current += 1;
    setState((current) =>
      current.kind === "ready"
        ? { kind: "ready", comments: current.comments.filter((comment) => comment.id !== id) }
        : current,
    );
  }, []);
  return { state, reload, remove };
}

/**
 * The own comments that others do not see, each with its state in words
 * and, for one sent back or held, the reason's sentence. Each has the menu
 * that deletes it.
 */
export function OwnComments({
  state,
  retry,
  onDelete,
}: {
  state: OwnCommentsState;
  retry: () => void;
  onDelete: (id: string) => Promise<{ ok: true } | { ok: false; problem: Problem }>;
}) {
  const intl = useIntl();
  const theme = useTheme();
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
      if (state.comments.length === 0) return null;
      return (
        <View style={{ gap: theme.space.md }} testID="own-comments">
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "comments.ownRule" })}
          </Text>
          {state.comments.map((comment) => (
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
                    {intl.formatMessage({ id: STATES[comment.state] })}
                  </Text>
                </View>
                <PostMenu subject="comment" onDelete={() => onDelete(comment.id)} />
              </View>
              {comment.reason !== null && (
                <Text>{intl.formatMessage({ id: REASONS[comment.reason] })}</Text>
              )}
              <Text variant="body">{comment.text}</Text>
            </Panel>
          ))}
        </View>
      );
  }
}
