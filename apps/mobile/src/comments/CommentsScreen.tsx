import { Notice, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useFocusEffect } from "expo-router";
import { memo, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { BottomBar } from "../components/BottomBar";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useLinkTo } from "../navigation/useLinkTo";
import { listMore, listStatus } from "../page/lists";
import { BylineView, Timeline, type TimelineStatus } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { hiddenCommentsHref, pageHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { PostMenu } from "../profile/PostMenu";
import { ReportLink } from "../report/ReportLink";
import type { AccountApi, CommentsPage, Outcome, PostComment } from "../session/controller";
import type { Problem } from "../session/problems";
import { type Byline, bylinesOf, storesFor, useSnapshot } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { CommentAction } from "./CommentAction";
import { CommentWriter, useCommentMode } from "./CommentWriter";
import {
  canAppeal,
  canReplace,
  OwnComments,
  type OwnCommentsState,
  useOwnComments,
} from "./OwnComments";

/**
 * An entry of the list: a comment that verified, with its writer's line, or
 * the mark of a page that held comments that did not, ahead of that page's
 * comments. The list owns both, so a refresh that replaces the comments
 * replaces the marks too.
 */
type Entry =
  | {
      readonly id: string;
      readonly kind: "comment";
      readonly comment: PostComment;
      readonly byline: Byline;
    }
  | { readonly id: string; readonly kind: "failed" };

export const LABELS = {
  loading: "comments.loading",
  loadingMore: "comments.loadingMore",
  loadMore: "comments.loadMore",
} as const;

/** Metadata the list carries from each accepted page. */
type CommentsMeta = { readonly closed: boolean };

/**
 * A post's comments in pages, as `read` answers them, each with its
 * writer's line. A post the hub does not serve is the problem `post_gone`.
 * The page's `closed` flag is stored in the list's metadata, so only
 * accepted pages can set it.
 */
export function commentList(
  api: AccountApi,
  read: (cursor: string | null) => Promise<Outcome<CommentsPage | null>>,
) {
  const list = new PagedList<Entry, CommentsMeta>(async (cursor) => {
    const answer = await read(cursor);
    if (!answer.ok) return answer;
    if (answer.value === null) return { ok: false, problem: { kind: "post_gone" } };
    const { comments, failed, nextCursor, closed } = answer.value;
    // A next page names a writer the list already shows without a request.
    const known = new Map<string, Byline>();
    if (cursor !== null) {
      for (const entry of list.getSnapshot().items) {
        if (entry.kind === "comment") known.set(entry.comment.writer, entry.byline);
      }
    }
    const bylines = await bylinesOf(
      api,
      comments.map((comment) => comment.writer),
      known,
    );
    const items = comments.map(
      (comment): Entry => ({
        id: comment.id,
        kind: "comment",
        comment,
        byline: bylines.get(comment.writer) ?? { kind: "unknown" },
      }),
    );
    return {
      ok: true,
      value: {
        items: failed ? [{ id: `failed:${cursor ?? ""}`, kind: "failed" }, ...items] : items,
        nextCursor,
        meta: { closed: closed === true },
      },
    };
  });
  return list;
}

/** What a list offers for one comment, given its writer's name. */
type RowAction = (comment: PostComment, writer: string) => ReactNode;

/**
 * One comment: its writer's line, its date, what `action` offers for it,
 * and its text. Drawn again only when its entry or `action` changes.
 */
const CommentRow = memo(function CommentRow({
  comment,
  byline,
  action,
}: {
  comment: PostComment;
  byline: Byline;
  action: RowAction;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const line = bylineOf(byline, intl, (handle) => linkTo(pageHref(handle, comment.writer)));
  return (
    <Panel gap="sm">
      <BylineView byline={line} />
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
            {intl.formatDate(new Date(comment.receivedAt * 1000), { dateStyle: "medium" })}
          </Text>
        </View>
        {action(comment, line.name)}
      </View>
      <Text variant="body">{comment.text}</Text>
    </Panel>
  );
});

/**
 * The rows of a list of comments. The first mark of comments that did not
 * verify is a row with the notice, so a page whose comments all failed is
 * no empty list and still offers the next page.
 */
export function useCommentRows(entries: readonly Entry[], action: RowAction) {
  const intl = useIntl();
  return useMemo(() => {
    const firstFailed = entries.find((entry) => entry.kind === "failed");
    return entries
      .filter((entry) => entry.kind === "comment" || entry === firstFailed)
      .map((entry) => ({
        id: entry.id,
        kind: "row" as const,
        row:
          entry.kind === "comment" ? (
            <CommentRow comment={entry.comment} byline={entry.byline} action={action} />
          ) : (
            <Notice testID="comments-failed" text={intl.formatMessage({ id: "comments.failed" })} />
          ),
      }));
  }, [entries, intl, action]);
}

/**
 * Where the author's switch stands. `failed` holds what the request asked
 * for, so "Try again" asks for the same.
 */
type Switching =
  | { readonly kind: "idle" | "running" | "done" | "gone" }
  | { readonly kind: "failed"; readonly problem: Problem; readonly closed: boolean };

/**
 * The published comments under one post, oldest first as the hub orders
 * them, in pages. Each shows only once the client core verified it, so the
 * hub cannot put words in a writer's mouth; a comment that fails is left
 * out, and the screen says that some were. Leaving the screen stops what it
 * reads.
 *
 * Above the list, the account writes a comment, and sees its own comments
 * under the post that others do not see, with what became of each. It can
 * delete each of its own comments, published or not, after a question, as
 * it deletes a post: focus then goes to the start of the list, and the
 * announcements say that the comment is deleted. A comment in `rephrase`
 * or `unreviewable` offers a control to write it in other words or send it
 * again: pressing it enters replacing mode and puts its text into an empty
 * field.
 *
 * For the post's `author`, when it is this account, each comment of
 * another account offers "Hide" beside "Report", after a question, with
 * the same focus and announcement as a deletion; and a link leads to the
 * comments it hid.
 */
export function CommentsScreen({
  api,
  post,
  author,
}: {
  api: AccountApi;
  post: string;
  author?: string;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const leave = useLeave();
  const { announcer } = storesFor(api);
  const [stop] = useState(() => new AbortController());
  useEffect(() => () => stop.abort(), [stop]);
  const own = useOwnComments(api, post, stop.signal);
  const start = useRef<FocusTarget>(null);
  const [list] = useState(() =>
    commentList(api, (cursor) => api.readComments(post, cursor, stop.signal)),
  );
  const snapshot = useSnapshot(list);
  const closed = snapshot.meta?.closed ?? false;
  useFocusEffect(
    useCallback(() => {
      void list.load();
    }, [list]),
  );

  const mode = useCommentMode(
    api,
    post,
    stop.signal,
    (state) => {
      void own.reload();
      if (state === "published") void list.refresh();
    },
    () => void own.reload(),
  );

  // A send that meets `comments_closed` takes the closed form at once,
  // re-reads the list to confirm, and keeps the text to copy.
  const sendProblem = mode.sending.kind === "open" ? mode.sending.problem : null;
  useEffect(() => {
    if (sendProblem?.kind === "comments_closed") {
      list.setMeta({ closed: true });
      focus(start.current);
      void list.refresh();
    }
  }, [sendProblem, list]);

  const { remove, mark, reload, tryReload } = own;
  const { replacing, endReplace } = mode;
  const deleteComment = useCallback(
    async (id: string) => {
      const answer = await api.deleteComment(id);
      if (!answer.ok) return answer;
      remove(id);
      list.filter((entry) => entry.id !== id);
      endReplace(id);
      // The focused menu left with its comment.
      focus(start.current);
      announcer.say("commentMenu.deleted");
      return { ok: true } as const;
    },
    [api, remove, list, announcer, endReplace],
  );
  const appealComment = useCallback(
    async (id: string) => {
      const answer = await api.appealComment(id);
      if (answer.ok) {
        mark(id, "open");
        announcer.say("comments.appealOpen");
        focus(start.current);
        void tryReload();
        return { ok: true } as const;
      }
      if (answer.problem.kind !== "appeal_gone") return answer;
      // The list was stale. When the read shows the comment gone or past an
      // appeal, its control leaves with it: say why, and move focus first.
      const now = await tryReload();
      if (now === null || now.some((comment) => comment.id === id && canAppeal(comment))) {
        return answer;
      }
      focus(start.current);
      announcer.say("comments.appealGone");
      return { ok: true } as const;
    },
    [api, mark, tryReload, announcer],
  );
  const authored = author === api.account;

  const [switching, setSwitching] = useState<Switching>({ kind: "idle" });
  const toggle = useRef<FocusTarget>(null);
  // The browser drops the focus of a disabled button, and that of "Try
  // again" when its notice leaves: it goes back to the switch.
  useEffect(() => {
    if (switching.kind !== "idle" && switching.kind !== "running") refocus(toggle.current);
  }, [switching]);
  const setClosed = useCallback(
    async (next: boolean) => {
      setSwitching({ kind: "running" });
      const answer = await api.setCommentsClosed(post, next);
      if (stop.signal.aborted) return;
      if (!answer.ok) {
        setSwitching({ kind: "failed", problem: answer.problem, closed: next });
        return;
      }
      setSwitching({ kind: answer.value });
      if (answer.value === "gone") return;
      list.setMeta({ closed: next });
      announcer.say(next ? "comments.turnedOff" : "comments.turnedOn");
    },
    [api, post, stop.signal, list, announcer],
  );
  // A request whose answer was lost may have reached the hub: once the
  // list says what it asked for, nothing is left to try again.
  const failedSwitch =
    switching.kind === "failed" && switching.closed !== closed ? switching : null;

  const hideComment = useCallback(
    async (id: string) => {
      const answer = await api.setCommentHidden(id, true);
      if (!answer.ok) return answer;
      list.filter((entry) => entry.id !== id);
      focus(start.current);
      announcer.say(answer.value === "gone" ? "comments.notFound" : "comments.hidden");
      return { ok: true } as const;
    },
    [api, list, announcer],
  );

  const items = useCommentRows(
    snapshot.items,
    useCallback(
      (comment: PostComment, writer: string) =>
        comment.writer === api.account ? (
          <PostMenu subject="comment" onDelete={() => deleteComment(comment.id)} />
        ) : (
          <>
            <ReportLink postId={post} commentId={comment.id} author={writer} />
            {authored && (
              <CommentAction
                labels={NAMED_LABELS.hideComment}
                writer={writer}
                question="comments.hideConfirm"
                run={() => hideComment(comment.id)}
              />
            )}
          </>
        ),
      [api, post, authored, deleteComment, hideComment],
    ),
  );
  const first = snapshot.first;
  // Reading again cannot bring a post back, so its notice offers no retry.
  const gone = first.kind === "error" && first.problem.kind === "post_gone";
  const status: TimelineStatus = gone
    ? { kind: "error", message: intl.formatMessage({ id: "problem.postGone" }) }
    : listStatus(snapshot, list, intl, LABELS);
  // The two lists are read apart, so the hub can publish a comment between
  // the two answers: one the published list shows is left out here.
  const ownShown = useMemo((): OwnCommentsState => {
    if (own.state.kind !== "ready") return own.state;
    const published = new Set(snapshot.items.map((entry) => entry.id));
    return {
      ...own.state,
      comments: own.state.comments.filter((comment) => !published.has(comment.id)),
    };
  }, [own.state, snapshot.items]);
  // Replacing ends when its comment can no longer be replaced, and when
  // comments go off, which takes the field and its "Cancel" away.
  useEffect(() => {
    if (replacing === null) return;
    const found =
      ownShown.kind !== "ready" ||
      ownShown.comments.some((comment) => comment.id === replacing && canReplace(comment));
    if (closed || !found) endReplace(replacing);
  }, [ownShown, replacing, endReplace, closed]);
  const title = intl.formatMessage({ id: "comments.title" });
  return (
    <View style={{ flex: 1 }} testID="comments">
      <Timeline
        testID="comments-timeline"
        header={
          <View style={{ gap: theme.space.lg }}>
            <Text variant="title" role="heading">
              {title}
            </Text>
            {authored && !gone && (
              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
                <PillButton
                  testID="hidden-comments-link"
                  label={intl.formatMessage({ id: "comments.hiddenTitle" })}
                  {...linkTo(hiddenCommentsHref(post))}
                />
                <PillButton
                  ref={toggle}
                  testID="toggle-closed"
                  label={intl.formatMessage({
                    id: closed ? "comments.turnOn" : "comments.turnOff",
                  })}
                  active={closed}
                  disabled={switching.kind === "running"}
                  onPress={() => void setClosed(!closed)}
                />
              </View>
            )}
            {failedSwitch !== null && (
              <ProblemNotice
                testID="toggle-problem"
                problem={failedSwitch.problem}
                action={{
                  label: intl.formatMessage({ id: "common.tryAgain" }),
                  onPress: () => void setClosed(failedSwitch.closed),
                }}
              />
            )}
            {switching.kind === "gone" && (
              <Notice
                testID="toggle-problem"
                text={intl.formatMessage({ id: "comments.hiddenPostGone" })}
              />
            )}
            {closed && !gone && (
              <Notice testID="closed-notice" text={intl.formatMessage({ id: "comments.closed" })} />
            )}
            {closed && sendProblem?.kind === "comments_closed" && mode.text !== "" && (
              <View style={{ gap: theme.space.sm }} testID="unsent-text">
                <Text variant="caption" tone="muted">
                  {intl.formatMessage({ id: "comments.unsent" })}
                </Text>
                <Text variant="body" selectable>
                  {mode.text}
                </Text>
              </View>
            )}
            {!gone && !closed && <CommentWriter mode={mode} />}
            <OwnComments
              state={ownShown}
              retry={reload}
              onDelete={deleteComment}
              onAppeal={appealComment}
              onReplace={mode.replace}
              replacing={replacing}
              sending={mode.sending.kind === "sending"}
              closed={closed}
              gone={gone}
            />
          </View>
        }
        startRef={start}
        items={items}
        rule={intl.formatMessage({ id: "comments.rule" })}
        label={title}
        readMore={intl.formatMessage({ id: "feed.readMore" })}
        showLess={intl.formatMessage({ id: "feed.showLess" })}
        empty={{
          icon: "comments",
          title: intl.formatMessage({ id: "comments.emptyTitle" }),
          body: intl.formatMessage({ id: "comments.emptyBody" }),
        }}
        status={status}
        more={listMore(snapshot, list, intl, LABELS)}
      />
      <BottomBar>
        <PillButton label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      </BottomBar>
    </View>
  );
}
