import type { MessageId } from "@whitespace/i18n";
import { excerptOf, Notice, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { memo, type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { AppState, View } from "react-native";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useLinkTo } from "../navigation/useLinkTo";
import { PostMenu } from "../profile/PostMenu";
import type { AccountApi, OwnComments as Own, OwnComment } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { isBlocked, onceUnblocked } from "../state/afterBlock";
import { REASONS } from "../statements/sentences";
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

/** What `state`, the hub's word for a comment that is not published, says to its writer. */
export const commentState = (state: string): MessageId =>
  new Map<string, MessageId>(Object.entries(STATES)).get(state) ?? STATES.unknown;

/**
 * How long the app waits before each time it asks what became of a comment
 * that waits for review. A review takes seconds; the later waits are for a
 * reviewer that is slow. After the last one only a look at the page asks.
 */
const ASK_AFTER_MS = [3_000, 10_000, 30_000, 60_000, 120_000];

/** Calls `ask` after each of the waits while the app is in front. Coming back to the front starts them anew. */
function askAgain(ask: () => void): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const next = (turn: number) => {
    const wait = ASK_AFTER_MS[turn];
    if (wait === undefined) return;
    timer = setTimeout(() => {
      ask();
      next(turn + 1);
    }, wait);
  };
  // Not known yet at the start on some systems, which then say so with a change.
  if (!["background", "inactive"].includes(String(AppState.currentState))) next(0);
  const changes = AppState.addEventListener("change", (state) => {
    clearTimeout(timer);
    if (state === "active") next(0);
  });
  return () => {
    clearTimeout(timer);
    changes.remove();
  };
}

const isWaiting = (comment: OwnComment) => comment.state === "waiting";

/** Whether the review or a moderator still decides about it. */
const isUndecided = (comment: OwnComment) => isWaiting(comment) || comment.appeal === "open";

/** The start of a comment's text, for the names of its buttons. */
export function namedBy(comment: Pick<OwnComment, "text">) {
  return { text: isolate(excerptOf(comment.text.replace(/\s+/g, " "), 40)) };
}

/** Whether the review decided not to publish an own comment, or could not judge it: the decisions page says why. */
function isDecided(comment: OwnComment): boolean {
  return comment.state === "held" || canReplace(comment);
}

/** Whether an own comment offers the appeal: the review did not publish it, and it was never appealed. */
export function canAppeal(comment: OwnComment): boolean {
  return comment.appeal === null && isDecided(comment);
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
 * a newer read replaced it. `reloadSent` reads after a send, whose review
 * may be over before the read.
 *
 * While `asking` and one waits for review, it asks again (`ASK_AFTER_MS`).
 * Whichever read finds that one no longer waits, or that a moderator decided
 * its appeal, it says so once.
 * `onReviewed` hears of those that left the list, before the list shows it,
 * so that they can take their place among the published ones first, and
 * answers which did. The hub is asked for each of the others, since it may
 * stand on a page not read yet: `published` keeps those it has published.
 * `seen` takes one from there once the person read that.
 * One that was deleted on another device or removed leaves without a word,
 * and one the hub gave no answer about is asked for again with the next read.
 */
export function useOwnComments(
  api: AccountApi,
  post: string,
  signal: AbortSignal,
  asking: boolean,
  onReviewed: (ids: readonly string[]) => Promise<readonly string[]>,
) {
  const { announcer } = storesFor(api);
  const [state, setState] = useState<OwnCommentsState>({ kind: "loading" });
  const [published, setPublished] = useState<readonly Pick<OwnComment, "id" | "text">[]>([]);
  const reads = useRef(0);
  const deleted = useRef(new Set<string>());
  /** The ids that waited for review or a moderator when the hub last answered, to a read or to a send. */
  const waited = useRef<readonly string[]>([]);
  const doReload = useCallback(
    async function read(quiet: boolean): Promise<readonly OwnComment[] | null> {
      reads.current += 1;
      const turn = reads.current;
      const answer = await api.readOwnComments(post, signal);
      if (turn !== reads.current || signal.aborted) return null;
      if (answer.ok) {
        const kept = () => answer.value.comments.filter(({ id }) => !deleted.current.has(id));
        let comments = kept();
        const gone = waited.current.filter(
          (id) => !deleted.current.has(id) && !comments.some((comment) => comment.id === id),
        );
        const listed = gone.length > 0 ? await onReviewed(gone) : [];
        const asked = await Promise.all(
          gone
            .filter((id) => !listed.includes(id))
            .map(async (id) => ({ id, answer: await api.readPublishedComment(id, signal) })),
        );
        if (turn !== reads.current || signal.aborted) return null;
        // One can be deleted while the hub is asked.
        comments = kept();
        const reviewed = comments.filter(
          (comment) => !isUndecided(comment) && waited.current.includes(comment.id),
        );
        const news = new Set(
          reviewed.map(({ appeal, state }) =>
            appeal === "rejected" ? "comments.appealRejected" : STATES[state],
          ),
        );
        const found = asked.flatMap(({ id, answer }) =>
          answer.ok && answer.value !== null && !deleted.current.has(id) ? [answer.value] : [],
        );
        if (listed.length + found.length > 0) news.add("comments.published");
        const unanswered = asked.filter(({ answer }) => !answer.ok);
        waited.current = [...comments.filter(isUndecided), ...unanswered].map(({ id }) => id);
        // What this read lists is no longer published, such as one the post's author hid.
        // One sent again after a lost answer can be found twice.
        setPublished((current) => {
          const known = current.filter(({ id }) => !found.some((one) => one.id === id));
          return [...found, ...known].filter(({ id }) => !comments.some((own) => own.id === id));
        });
        // One region reads out the last sentence alone, so two results take one of their own.
        const [only, ...more] = news;
        if (only !== undefined) announcer.say(more.length > 0 ? "comments.reviewed" : only);
        setState({ kind: "ready", comments, failed: answer.value.failed });
        return comments;
      }
      if (!quiet) setState({ kind: "error", problem: answer.problem });
      if (isBlocked(answer)) {
        onceUnblocked(() => {
          if (turn === reads.current && !signal.aborted) void read(quiet);
        });
      }
      return null;
    },
    [api, post, signal, onReviewed, announcer],
  );
  const reload = useCallback(() => doReload(false), [doReload]);
  const tryReload = useCallback(() => doReload(true), [doReload]);
  useEffect(() => {
    void reload();
  }, [reload]);
  const reloadSent = useCallback(
    (id: string) => {
      waited.current = [...waited.current.filter((one) => one !== id), id];
      return doReload(false);
    },
    [doReload],
  );
  const remove = useCallback((id: string) => {
    deleted.current.add(id);
    setPublished((current) => current.filter((comment) => comment.id !== id));
    setState((current) =>
      current.kind === "ready"
        ? { ...current, comments: current.comments.filter((comment) => comment.id !== id) }
        : current,
    );
  }, []);
  const seen = useCallback(
    (id: string) => setPublished((current) => current.filter((comment) => comment.id !== id)),
    [],
  );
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
  const waiting =
    asking && state.kind === "ready"
      ? state.comments
          .filter(isWaiting)
          .map((comment) => comment.id)
          .join()
      : "";
  useEffect(() => {
    if (waiting === "") return;
    return askAgain(() => void tryReload());
  }, [waiting, tryReload]);
  return { state, published, seen, reload, reloadSent, tryReload, remove, markAppealed };
}

/**
 * The card of an own comment: its state in words with the menu that deletes
 * it at the end of the same row, then `children`, then its text.
 */
export function OwnCard({
  state,
  text,
  onDelete,
  children,
  testID,
}: {
  state: MessageId;
  text: string;
  onDelete: () => Promise<ActionResult>;
  children?: ReactNode;
  testID: string;
}) {
  const intl = useIntl();
  const theme = useTheme();
  return (
    <Panel gap="sm" testID={testID}>
      <View
        style={{
          flexDirection: "row",
          flexWrap: "wrap",
          alignItems: "center",
          gap: theme.space.sm,
        }}
      >
        <View
          // Room for the longest word of a state: a screen too narrow for it gives the menu a line of its own.
          style={{ flexGrow: 1, flexShrink: 1, flexBasis: 120, minWidth: 0 }}
        >
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: state })}
          </Text>
        </View>
        <PostMenu subject="comment" onDelete={onDelete} />
      </View>
      {children}
      <Text variant="body">{text}</Text>
    </Panel>
  );
}

/**
 * The own comments that others do not see, under a heading, each with its
 * state and reason in words, its text, the menu that deletes it, and what
 * its state allows: to replace it, or to ask a person to look again. When
 * the hub listed own comments that did not verify, a sentence says so,
 * without a number. Drawn again only when its props change.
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
              <OwnCard
                key={comment.id}
                testID="own-comment"
                state={
                  closed && comment.state === "waiting"
                    ? "comments.closedWaiting"
                    : STATES[comment.state]
                }
                text={comment.text}
                onDelete={() => onDelete(comment.id)}
              >
                {(isReplacing || isDecided(comment)) && (
                  <View
                    style={{
                      flexDirection: "row",
                      flexWrap: "wrap",
                      alignItems: "center",
                      gap: theme.space.sm,
                    }}
                  >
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
                          canWrite && canReplace(comment)
                            ? "comments.appealConfirmReplace"
                            : "comments.appealConfirmDelete"
                        }
                        run={() => onAppeal(comment.id)}
                      />
                    )}
                    {isDecided(comment) && (
                      <PillButton
                        testID="appeal-decisions-link"
                        label={intl.formatMessage({ id: "comments.appealDecisionsLink" })}
                        {...linkTo("/decisions")}
                      />
                    )}
                  </View>
                )}
                {comment.appeal === "open" && (
                  <Text testID="appeal-open">
                    {intl.formatMessage({ id: "comments.appealOpen" })}
                  </Text>
                )}
                {comment.appeal === "rejected" && (
                  <Text testID="appeal-rejected">
                    {intl.formatMessage({ id: "comments.appealRejected" })}
                  </Text>
                )}
                {comment.reason !== null && (
                  <Text>{intl.formatMessage({ id: REASONS[comment.reason] })}</Text>
                )}
              </OwnCard>
            );
          })}
        </View>
      );
  }
});
