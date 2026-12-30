import { Notice, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { memo, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { useWindowDimensions, View } from "react-native";
import { PostArea } from "../areas/PostArea";
import { BackButton } from "../components/BackButton";
import { BottomBar } from "../components/BottomBar";
import { type FocusTarget, focus } from "../components/focus";
import { useSystemBack } from "../components/systemBack";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { whenOf } from "../i18n/when";
import { PROJECTS_OFFERED } from "../members/offered";
import { useLinkTo } from "../navigation/useLinkTo";
import { cameBackLine } from "../page/cameBack";
import { useLatest } from "../page/LikeControl";
import { listMore, listStatus } from "../page/lists";
import { MarkLine } from "../page/MarkLine";
import { BylineView, Timeline } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { PostMenu } from "../profile/PostMenu";
import { ReportLink } from "../report/ReportLink";
import type {
  AccountApi,
  CommentsFrom,
  CommentsPage,
  Outcome,
  Post,
  PostComment,
} from "../session/controller";
import {
  authorOf,
  type Byline,
  bylinesOf,
  type FeedEntry,
  type NameReader,
  storesFor,
  useLeaveOut,
  useSnapshot,
} from "../state/accountStores";
import type { BlockStore } from "../state/blocks";
import { PagedList, type PageReader } from "../state/pagedList";
import { PostTopic } from "../topics/PostTopic";
import { AuthorControls } from "./AuthorControls";
import { CommentAction } from "./CommentAction";
import { CommentWriter, useCommentMode } from "./CommentWriter";
import {
  canAppeal,
  canReplace,
  namedBy,
  OwnCard,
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
type Entry = (CommentRow & { readonly byline: Byline }) | FailedRow;
type CommentRow = {
  readonly id: string;
  readonly kind: "comment";
  readonly comment: PostComment;
  readonly pinned: boolean;
  /** Everybody reads the post by now, and this comment only the members of its project. */
  readonly forMembers: boolean;
};
type FailedRow = { readonly id: string; readonly kind: "failed" };

const writerOf = (entry: CommentRow | FailedRow) =>
  entry.kind === "comment" ? entry.comment.writer : null;

/** What a reader of a post for followers' comments reads, by whose post it is. */
export const followersOnly = (above: FeedEntry | null | undefined) =>
  above?.byline.kind === "organisation" ? "comments.voiceFollowersOnly" : "comments.followersOnly";

export const LABELS = {
  loading: "comments.loading",
  loadingMore: "comments.loadingMore",
  loadMore: "comments.loadMore",
} as const;

/**
 * Metadata the list carries from each accepted page, with the post the
 * comments stand under, or `null` where the reader blocks its author.
 */
type CommentsMeta = { readonly from: CommentsFrom; readonly above?: FeedEntry | null };

/**
 * A post's comments in pages, as `read` answers them, each with its
 * writer's line. A post the hub does not serve is the problem `post_gone`.
 * Whose comments the post takes is stored in the list's metadata, so only
 * accepted pages can set it. The pinned comment stands first and not a
 * second time at its place. With `post`, the first page reads that post
 * too, so what the screen shows of both loads, fails and refreshes as one.
 * With `blocks` it leaves out what blocked accounts wrote, that post included.
 *
 * What was written while the post stood in a private project is for its members,
 * and only a signed read answers it. So where a public post names a project,
 * `isMember` says whether the account is in it, and the comments are read again
 * as a member. Asking so under each post would tell the hub who reads what.
 */
export function commentList(
  api: Pick<AccountApi, "readPost"> & NameReader,
  read: (cursor: string | null, asMember: boolean) => Promise<Outcome<CommentsPage | null>>,
  post?: {
    readonly id: string;
    readonly signal: AbortSignal;
    readonly isMember?: (project: string) => Promise<boolean>;
  },
  blocks?: BlockStore,
) {
  let asMember = false;
  const readRows: PageReader<CommentRow | FailedRow, CommentsMeta> = async (cursor) => {
    const answer = await read(cursor, asMember);
    if (!answer.ok) return answer;
    if (answer.value === null) return { ok: false, problem: { kind: "post_gone" } };
    const { comments, pinned, failed, nextCursor, commentsFrom = "everyone" } = answer.value;
    // The hub ends a page early where it may show none of a thousand comments.
    if (comments.length === 0 && !pinned && !failed && nextCursor !== null) {
      return readRows(nextCursor);
    }
    // The list keeps the first row of an id, so the pinned comment does not
    // stand at its place as well.
    const rows = [...(pinned === undefined ? [] : [pinned]), ...comments].map(
      (comment) =>
        ({
          id: comment.id,
          kind: "comment",
          comment,
          pinned: comment.id === pinned?.id,
          forMembers: asMember && comment.membersOnly === true,
        }) as const,
    );
    return {
      ok: true,
      value: {
        items: failed ? [{ id: `failed:${cursor ?? ""}`, kind: "failed" }, ...rows] : rows,
        nextCursor,
        meta: { from: commentsFrom },
      },
    };
  };
  const readPost = async ({ id, signal }: NonNullable<typeof post>) => {
    const one: PageReader<Post> = async () => {
      const answer = await api.readPost(id, signal);
      return answer.ok ? { ok: true, value: { items: [answer.value], nextCursor: null } } : answer;
    };
    return (blocks?.leaveOut(authorOf, one) ?? one)(null);
  };
  const readPage = blocks?.leaveOut(writerOf, readRows) ?? readRows;
  /** Reads a first page as far as the list reached, so a refresh takes no comment off the screen. */
  const readShown: typeof readPage = async (cursor) => {
    const { items, more } = list.getSnapshot();
    let page = await readPage(cursor);
    if (cursor !== null || items.length === 0) return page;
    const reach = more.kind === "end" ? items.length + 1 : items.length;
    while (page.ok && page.value.nextCursor !== null && page.value.items.length < reach) {
      const next = await readPage(page.value.nextCursor);
      if (!next.ok) return next;
      if (next.value.items.length === 0) break;
      page = {
        ok: true,
        value: { ...next.value, items: [...page.value.items, ...next.value.items] },
      };
    }
    return page;
  };
  const list: PagedList<Entry, CommentsMeta> = new PagedList(async (cursor) => {
    // Another read can change it while this one waits.
    const before = asMember;
    let [top, answer] = await Promise.all([
      cursor === null && post !== undefined ? readPost(post) : null,
      readShown(cursor),
    ]);
    if (top?.ok === false) return top;
    const shown = top?.value.items[0];
    if (shown?.kind === "text") {
      const project = shown.readers === "project" ? null : (shown.project ?? null);
      asMember = project !== null && (await post?.isMember?.(project)) === true;
      if (asMember && !before) answer = await readShown(cursor);
    }
    if (!answer.ok) return answer;
    // A writer the list already names costs no request, on a next page or a refresh.
    const known = new Map<string, Byline>();
    for (const entry of list.getSnapshot().items) {
      if (entry.kind === "comment" && entry.byline.kind !== "unknown") {
        known.set(entry.comment.writer, entry.byline);
      }
    }
    const author = shown === undefined ? null : authorOf(shown);
    const bylines = await bylinesOf(
      api,
      [author, ...answer.value.items.map(writerOf)].filter((account) => account !== null),
      known,
    );
    const above =
      top === null
        ? list.getSnapshot().meta?.above
        : shown === undefined
          ? null
          : { id: shown.id, post: shown, byline: bylines.get(author ?? "") ?? UNKNOWN };
    const items = answer.value.items.map(
      (row): Entry =>
        row.kind === "failed"
          ? row
          : { ...row, byline: bylines.get(row.comment.writer) ?? UNKNOWN },
    );
    const from = answer.value.meta?.from ?? "everyone";
    return {
      ok: true,
      value: { ...answer.value, items, meta: { from, ...(above !== undefined && { above }) } },
    };
  });
  return list;
}

const UNKNOWN: Byline = { kind: "unknown" };

/** What a list offers for one comment, given its writer's name and whether it is pinned. */
type RowAction = (
  comment: PostComment,
  writer: string,
  pinned: boolean,
) => {
  /** One round button at the end of the writer's line. */
  readonly corner?: ReactNode;
  /** What else can be done about it, under its text. */
  readonly below?: ReactNode;
};

/** From this width on, in points of text of the usual size, a comment starts under its writer's name. */
const INDENT_FROM = 320;
/** With less room than these, in points, a name and the field take a line of their own. */
const LEAST_NAME = 140;
const LEAST_FIELD = 200;

/**
 * One comment, a row on the panel that all of them share: its writer's line
 * with how long ago it came and what `action` offers for it, whether they got a
 * new key by email, and its text. Drawn again only when its entry, its place
 * on the panel or `action` changes.
 */
const CommentRow = memo(function CommentRow({
  comment,
  pinned,
  forMembers,
  byline,
  join,
  action,
}: {
  comment: PostComment;
  pinned: boolean;
  forMembers: boolean;
  byline: Byline;
  join: "first" | "middle" | "last" | undefined;
  action: RowAction;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const { width, fontScale } = useWindowDimensions();
  const line = bylineOf(byline, intl, (handle) => linkTo(pageHref(handle, comment.writer)));
  const cameBack = cameBackLine(comment, intl);
  const at = whenOf(comment.receivedAt, intl);
  const { corner, below } = action(comment, line.name, pinned);
  const indent =
    width / fontScale < INDENT_FROM ? 0 : theme.avatarSize.small + theme.space.sm + theme.space.xs;
  return (
    <Panel gap="xs" padding="lg" {...(join !== undefined && { join })}>
      {pinned && (
        <View style={{ paddingStart: indent }}>
          <Text variant="caption" tone="muted" testID="pinned">
            {intl.formatMessage({ id: "comments.pinned" })}
          </Text>
        </View>
      )}
      <View style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center" }}>
        <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: LEAST_NAME, minWidth: 0 }}>
          <BylineView byline={line} />
        </View>
        <Text variant="caption" tone="muted" spoken={at.spoken} testID="comment-date">
          {at.text}
        </Text>
        {corner}
      </View>
      <View style={{ paddingStart: indent, gap: theme.space.sm }}>
        {cameBack !== null && <MarkLine text={cameBack} page={line.open} testID="came-back" />}
        <Text variant="body">{comment.text}</Text>
        {forMembers && (
          <Text variant="caption" tone="muted" testID="comment-members-only">
            {intl.formatMessage({ id: "comments.forMembers" })}
          </Text>
        )}
        {below !== undefined && (
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
            {below}
          </View>
        )}
      </View>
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
    const rows = entries.filter((entry) => entry.kind === "comment" || entry === firstFailed);
    const isComment = (index: number) => rows[index]?.kind === "comment";
    return rows.map((entry, index) => {
      const [above, below] = [isComment(index - 1), isComment(index + 1)];
      return {
        id: entry.id,
        kind: "row" as const,
        joined: entry.kind === "comment" && above,
        row:
          entry.kind === "comment" ? (
            <CommentRow
              comment={entry.comment}
              pinned={entry.pinned}
              forMembers={entry.forMembers}
              byline={entry.byline}
              join={above ? (below ? "middle" : "last") : below ? "first" : undefined}
              action={action}
            />
          ) : (
            <Notice testID="comments-failed" text={intl.formatMessage({ id: "comments.failed" })} />
          ),
      };
    });
  }, [entries, intl, action]);
}

/** "Comments", with how they are sorted at the end of the line. */
export function CommentsHeading({ title }: { title: string }) {
  const intl = useIntl();
  const theme = useTheme();
  return (
    <View
      style={{
        flexDirection: "row",
        flexWrap: "wrap",
        alignItems: "baseline",
        justifyContent: "space-between",
        columnGap: theme.space.md,
      }}
    >
      <Text variant="title" role="heading">
        {title}
      </Text>
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: "comments.rule" })}
      </Text>
    </View>
  );
}

/**
 * The published comments under one post, the pinned one first and then
 * oldest first as the hub orders them, in pages. Each shows only once the client core verified it, so the
 * hub cannot put words in a writer's mouth; a comment that fails is left
 * out, and the screen says that some were. Leaving the screen stops what it
 * reads. The post itself stands above them, since a shared address leads here.
 *
 * At the bottom, within thumb reach, the account writes a comment
 * (`CommentWriter`). Above the list it sees its own comments that others do not (`OwnComments`); one that the review
 * publishes meanwhile moves into the list by itself, or stands above it,
 * marked as published, until the pages read so far hold it or the person
 * read that. For the post's
 * `author`, when it is this account, each comment of another account
 * offers "Hide" beside "Report", every one "Pin" or "Unpin", and
 * `AuthorControls` stands above, and `PostTopic` and `PostArea` under the post. The same on a post by `organisation`, of
 * which this account is an editor or above. After
 * an action that takes a comment or its control off the screen, focus goes
 * to the start of the list and the announcements say what happened.
 */
export function CommentsScreen({
  api,
  post,
  author,
  organisation,
}: {
  api: AccountApi;
  post: string;
  author?: string;
  organisation?: string | undefined;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const leave = useLeave();
  const { announcer, images, likes, blockStore, projects } = storesFor(api);
  const [stop] = useState(() => new AbortController());
  useEffect(() => () => stop.abort(), [stop]);
  const start = useRef<FocusTarget>(null);
  const [list] = useState(() =>
    commentList(
      api,
      (cursor, asMember) => api.readComments(post, cursor, stop.signal, asMember),
      {
        id: post,
        signal: stop.signal,
        ...(PROJECTS_OFFERED && { isMember: (project) => projects.includes(project) }),
      },
      blockStore,
    ),
  );
  useLeaveOut(blockStore, list, writerOf);
  const snapshot = useSnapshot(list);
  const from = snapshot.meta?.from ?? "everyone";
  const closed = from === "nobody";
  const above = snapshot.meta?.above;
  // A block made on a page opened from here takes the post away too. Its
  // lift reads it again once this screen is back in view.
  useEffect(
    () =>
      blockStore.onChange((account, on) => {
        const { meta } = list.getSnapshot();
        if (!on && meta?.above === null) list.markStale();
        if (on && meta?.above && authorOf(meta.above.post) === account) {
          list.setMeta({ ...meta, above: null });
        }
      }),
    [blockStore, list],
  );
  // Not `useFocusEffect`: after a sign-in this screen takes the visitor's
  // place in the moment it comes into view, and would miss that event.
  const focused = useIsFocused();
  useEffect(() => {
    if (focused) void list.load();
  }, [focused, list]);
  // A like can learn that the post is gone. The list then says so in its place.
  const inView = useLatest(focused);
  const onReviewed = useCallback(
    async (ids: readonly string[]) => {
      await list.refresh();
      const listed = new Set(list.getSnapshot().items.map(({ id }) => id));
      return ids.filter((id) => listed.has(id));
    },
    [list],
  );
  const own = useOwnComments(api, post, stop.signal, focused && !closed, onReviewed);
  useEffect(
    () =>
      likes.onGone((id) => {
        if (id !== post) return;
        if (inView.current) focus(start.current);
        void list.refresh();
      }),
    [likes, list, post, inView],
  );

  const mode = useCommentMode(
    api,
    post,
    stop.signal,
    (id) => void own.reloadSent(id),
    () => void own.reload(),
  );

  // A send that meets `comments_closed` takes the closed form at once,
  // re-reads the list to confirm, and keeps the text to copy.
  const sendProblem = mode.sending.kind === "open" ? mode.sending.problem : null;
  useEffect(() => {
    if (sendProblem?.kind === "comments_closed") {
      list.setMeta({ ...list.getSnapshot().meta, from: "nobody" });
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
  const by = above ? (authorOf(above.post) ?? author) : author;
  const voice = by === organisation ? organisation : undefined;
  const authored = by === api.account || voice !== undefined;

  const setFrom = useCallback(
    (next: CommentsFrom) => list.setMeta({ ...list.getSnapshot().meta, from: next }),
    [list],
  );
  const setAbout = (about: Pick<Extract<Post, { kind: "text" }>, "topic" | "area">) => {
    const { meta } = list.getSnapshot();
    if (meta?.above?.post.kind !== "text") return;
    list.setMeta({ ...meta, above: { ...meta.above, post: { ...meta.above.post, ...about } } });
  };
  const refresh = useCallback(() => void list.refresh(), [list]);
  const hideComment = useCallback(
    async (id: string) => {
      const answer = await api.setCommentHidden(id, true, voice);
      if (!answer.ok) return answer;
      list.filter((entry) => entry.id !== id);
      focus(start.current);
      announcer.say(answer.value === "gone" ? "comments.notFound" : "comments.hidden");
      return { ok: true } as const;
    },
    [api, voice, list, announcer],
  );

  const pinComment = useCallback(
    async (id: string, on: boolean) => {
      const answer = await api.setCommentPinned(id, on, voice);
      if (!answer.ok) return answer;
      focus(start.current);
      if (answer.value === "gone") {
        list.filter((entry) => entry.id !== id);
        announcer.say("comments.notFound");
        return { ok: true } as const;
      }
      for (const entry of list.getSnapshot().items) {
        const pinned = on && entry.id === id;
        list.update(entry.id, (now) => (now.kind === "comment" ? { ...now, pinned } : now));
      }
      announcer.say(on ? "comments.pinnedNow" : "comments.unpinned");
      // The hub's list puts it in its place. The marks stand if that read fails.
      void list.refresh();
      return { ok: true } as const;
    },
    [api, voice, list, announcer],
  );

  const items = useCommentRows(
    snapshot.items,
    useCallback(
      (comment: PostComment, writer: string, pinned: boolean) => ({
        corner:
          comment.writer === api.account ? (
            <PostMenu subject="comment" onDelete={() => deleteComment(comment.id)} />
          ) : (
            <ReportLink postId={post} commentId={comment.id} author={writer} />
          ),
        ...(authored && {
          below: (
            <>
              {comment.writer !== api.account && (
                <CommentAction
                  labels={NAMED_LABELS.hideComment}
                  values={{ name: isolate(writer) }}
                  question={voice ? "comments.hideForVoice" : "comments.hideConfirm"}
                  run={() => hideComment(comment.id)}
                />
              )}
              <CommentAction
                key={pinned ? "unpin" : "pin"}
                labels={pinned ? NAMED_LABELS.unpinComment : NAMED_LABELS.pinComment}
                values={{ name: isolate(writer) }}
                run={() => pinComment(comment.id, !pinned)}
              />
            </>
          ),
        }),
      }),
      [api, post, authored, voice, deleteComment, hideComment, pinComment],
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
  // comments go off or the post leaves, which takes the field and its
  // "Cancel" away.
  useEffect(() => {
    if (replacing === null) return;
    const found =
      ownShown.kind !== "ready" ||
      ownShown.comments.some((comment) => comment.id === replacing && canReplace(comment));
    if (closed || above === null || !found) endReplace(replacing);
  }, [ownShown, replacing, endReplace, closed, above]);
  useSystemBack(leave, false);
  const title = intl.formatMessage({ id: "comments.title" });
  return (
    <View style={{ flex: 1 }} testID="comments">
      <Timeline
        testID="comments-timeline"
        header={
          <View style={{ gap: theme.space.lg }}>
            {above !== undefined && !gone && <PostAbove above={above} images={images} api={api} />}
            {authored && above?.post.kind === "text" && !gone && (
              <>
                <PostTopic
                  api={api}
                  post={post}
                  topic={above.post.topic ?? null}
                  organisation={voice}
                  onChanged={(topic) => setAbout({ topic })}
                  onFailed={refresh}
                />
                <PostArea
                  api={api}
                  post={post}
                  area={above.post.area ?? null}
                  organisation={voice}
                  onChanged={(area) => setAbout({ area })}
                  onFailed={refresh}
                />
              </>
            )}
            <CommentsHeading title={title} />
            {authored && settled && !gone && (
              <AuthorControls
                api={api}
                post={post}
                organisation={voice}
                from={from}
                onChanged={setFrom}
                signal={stop.signal}
              />
            )}
            {closed && !gone && (
              <Notice testID="closed-notice" text={intl.formatMessage({ id: "comments.closed" })} />
            )}
            {from === "followers" && !authored && !gone && (
              <Notice
                testID="followers-notice"
                text={intl.formatMessage({ id: followersOnly(above) })}
              />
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
            {!gone &&
              // On a list read to its end one that is not there is gone again.
              !(snapshot.first.kind === "ready" && snapshot.more.kind === "end") &&
              own.published
                .filter(({ id }) => !snapshot.items.some((entry) => entry.id === id))
                .map(({ id, text }) => (
                  <OwnCard
                    key={id}
                    testID="published-comment"
                    state="comments.state.published"
                    text={text}
                    onDelete={() => deleteComment(id)}
                  >
                    <View style={{ alignItems: "flex-start" }}>
                      <PillButton
                        label={intl.formatMessage({ id: NAMED_LABELS.seenComment.label })}
                        name={intl.formatMessage(
                          { id: NAMED_LABELS.seenComment.name },
                          namedBy({ text }),
                        )}
                        onPress={() => {
                          own.seen(id);
                          focus(start.current);
                        }}
                      />
                    </View>
                  </OwnCard>
                ))}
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
                gone={gone || above === null}
              />
            )}
          </View>
        }
        startRef={start}
        items={gone ? [] : items}
        // The heading says it.
        rule=""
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
      <BottomBar stays>
        {/* On the middle of a field of one line, which is taller. */}
        <View style={{ paddingBottom: theme.space.xs }}>
          <BackButton onPress={leave} />
        </View>
        {settled && !gone && !closed && above !== null && (
          <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: LEAST_FIELD, minWidth: 0 }}>
            {voice !== undefined && (
              <Text variant="caption" tone="muted">
                {intl.formatMessage({ id: "comments.asYourself" })}
              </Text>
            )}
            <CommentWriter mode={mode} />
          </View>
        )}
      </BottomBar>
    </View>
  );
}
