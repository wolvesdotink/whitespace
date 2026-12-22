import { Notice, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { memo, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { BottomBar } from "../components/BottomBar";
import { type FocusTarget, focus } from "../components/focus";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useLinkTo } from "../navigation/useLinkTo";
import { listMore, listStatus } from "../page/lists";
import { BylineView, Timeline } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { PostMenu } from "../profile/PostMenu";
import { ReportLink } from "../report/ReportLink";
import type { AccountApi, CommentsPage, Outcome, PostComment } from "../session/controller";
import {
  authorOf,
  type Byline,
  bylinesOf,
  type FeedEntry,
  storesFor,
  useSnapshot,
} from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { AuthorControls } from "./AuthorControls";
import { CommentAction } from "./CommentAction";
import { CommentWriter, useCommentMode } from "./CommentWriter";
import {
  canAppeal,
  canReplace,
  OwnComments,
  type OwnCommentsState,
  useOwnComments,
} from "./OwnComments";
import { PostAbove } from "./PostAbove";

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

/** Metadata the list carries from each accepted page, with the post the comments stand under. */
type CommentsMeta = { readonly closed: boolean; readonly above?: FeedEntry };

/**
 * A post's comments in pages, as `read` answers them, each with its
 * writer's line. A post the hub does not serve is the problem `post_gone`.
 * The page's `closed` flag is stored in the list's metadata, so only
 * accepted pages can set it. With `post`, the first page reads that post
 * too, so what the screen shows of both loads, fails and refreshes as one.
 */
export function commentList(
  api: Pick<AccountApi, "readPost" | "readProfileOf">,
  read: (cursor: string | null) => Promise<Outcome<CommentsPage | null>>,
  post?: { readonly id: string; readonly signal: AbortSignal },
) {
  const list: PagedList<Entry, CommentsMeta> = new PagedList(async (cursor) => {
    const [above, answer] = await Promise.all([
      cursor === null && post !== undefined ? api.readPost(post.id, post.signal) : null,
      read(cursor),
    ]);
    if (above?.ok === false) return above;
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
    const shown = above?.value;
    const author = shown === undefined ? null : authorOf(shown);
    const bylines = await bylinesOf(
      api,
      [...(author === null ? [] : [author]), ...comments.map((comment) => comment.writer)],
      known,
    );
    const entry: FeedEntry | undefined =
      shown === undefined
        ? list.getSnapshot().meta?.above
        : { id: shown.id, post: shown, byline: bylines.get(author ?? "") ?? { kind: "unknown" } };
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
        meta: { closed: closed === true, ...(entry !== undefined && { above: entry }) },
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
 * The published comments under one post, oldest first as the hub orders
 * them, in pages. Each shows only once the client core verified it, so the
 * hub cannot put words in a writer's mouth; a comment that fails is left
 * out, and the screen says that some were. Leaving the screen stops what it
 * reads. The post itself stands above them, since a shared address leads here.
 *
 * Above the list, the account writes a comment (`CommentWriter`) and sees
 * its own comments that others do not (`OwnComments`). For the post's
 * `author`, when it is this account, each comment of another account
 * offers "Hide" beside "Report", and `AuthorControls` stands above. After
 * an action that takes a comment or its control off the screen, focus goes
 * to the start of the list and the announcements say what happened.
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
  const leave = useLeave();
  const { announcer, images } = storesFor(api);
  const [stop] = useState(() => new AbortController());
  useEffect(() => () => stop.abort(), [stop]);
  const own = useOwnComments(api, post, stop.signal);
  const start = useRef<FocusTarget>(null);
  const [list] = useState(() =>
    commentList(api, (cursor) => api.readComments(post, cursor, stop.signal), {
      id: post,
      signal: stop.signal,
    }),
  );
  const snapshot = useSnapshot(list);
  const closed = snapshot.meta?.closed ?? false;
  const above = snapshot.meta?.above;
  // Not `useFocusEffect`: after a sign-in this screen takes the visitor's
  // place in the moment it comes into view, and would miss that event.
  const focused = useIsFocused();
  useEffect(() => {
    if (focused) void list.load();
  }, [focused, list]);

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
      list.setMeta({ ...list.getSnapshot().meta, closed: true });
      focus(start.current);
      void list.refresh();
    }
  }, [sendProblem, list]);

  const { remove, markAppealed, reload, tryReload } = own;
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
        markAppealed(id);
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
    [api, markAppealed, tryReload, announcer],
  );
  // A shared address names no author, so the post does once it is there.
  const authored =
    (above === undefined ? author : (authorOf(above.post) ?? author)) === api.account;

  const setClosed = useCallback(
    (next: boolean) => list.setMeta({ ...list.getSnapshot().meta, closed: next }),
    [list],
  );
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
                values={{ name: isolate(writer) }}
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
  const gone = first.kind === "error" && first.problem.kind === "post_gone";
  // What stands under the post waits for it, so nothing moves down in use.
  const settled = snapshot.meta !== undefined || first.kind === "error";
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
            {above !== undefined && !gone && <PostAbove above={above} images={images} />}
            <Text variant="title" role="heading">
              {title}
            </Text>
            {authored && settled && !gone && (
              <AuthorControls
                api={api}
                post={post}
                closed={closed}
                onClosed={setClosed}
                signal={stop.signal}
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
            {settled && !gone && !closed && <CommentWriter mode={mode} />}
            {settled && (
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
            )}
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
        status={listStatus(snapshot, list, intl, LABELS)}
        more={listMore(snapshot, list, intl, LABELS)}
      />
      <BottomBar>
        <PillButton label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      </BottomBar>
    </View>
  );
}
