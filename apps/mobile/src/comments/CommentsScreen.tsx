import { Notice, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useFocusEffect } from "expo-router";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { BottomBar } from "../components/BottomBar";
import { type FocusTarget, focus } from "../components/focus";
import { useLinkTo } from "../navigation/useLinkTo";
import { listMore, listStatus } from "../page/lists";
import { BylineView, Timeline, type TimelineStatus } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { PostMenu } from "../profile/PostMenu";
import type { AccountApi, PostComment } from "../session/controller";
import { type Byline, bylinesOf, storesFor, useSnapshot } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { CommentWriter } from "./CommentWriter";
import { OwnComments, type OwnCommentsState, useOwnComments } from "./OwnComments";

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

const LABELS = {
  loading: "comments.loading",
  loadingMore: "comments.loadingMore",
  loadMore: "comments.loadMore",
} as const;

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
 * announcements say that the comment is deleted.
 */
export function CommentsScreen({ api, post }: { api: AccountApi; post: string }) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const leave = useLeave();
  const { announcer } = storesFor(api);
  const [stop] = useState(() => new AbortController());
  useEffect(() => () => stop.abort(), [stop]);
  const own = useOwnComments(api, post, stop.signal);
  const start = useRef<FocusTarget>(null);
  const [list] = useState(
    () =>
      new PagedList<Entry>(async (cursor) => {
        const answer = await api.readComments(post, cursor, stop.signal);
        if (!answer.ok) return answer;
        if (answer.value === null) return { ok: false, problem: { kind: "post_gone" } };
        const { comments, failed, nextCursor } = answer.value;
        const bylines = await bylinesOf(
          api,
          comments.map((comment) => comment.writer),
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
          },
        };
      }),
  );
  const snapshot = useSnapshot(list);
  useFocusEffect(
    useCallback(() => {
      void list.load();
    }, [list]),
  );

  const { remove } = own;
  const deleteComment = useCallback(
    async (id: string) => {
      const answer = await api.deleteComment(id);
      if (!answer.ok) return answer;
      remove(id);
      list.filter((entry) => entry.id !== id);
      // The focused menu left with its comment.
      focus(start.current);
      announcer.say("commentMenu.deleted");
      return { ok: true } as const;
    },
    [api, remove, list, announcer],
  );

  // The first mark is a row with the notice, so a page whose comments all
  // failed is no empty list and still offers the next page.
  const firstFailed = snapshot.items.find((entry) => entry.kind === "failed");
  const items = useMemo(
    () =>
      snapshot.items.flatMap((entry) =>
        entry.kind === "failed"
          ? entry === firstFailed
            ? [
                {
                  id: entry.id,
                  kind: "row" as const,
                  row: (
                    <Notice
                      testID="comments-failed"
                      text={intl.formatMessage({ id: "comments.failed" })}
                    />
                  ),
                },
              ]
            : []
          : [
              {
                id: entry.id,
                kind: "row" as const,
                row: (
                  <Panel gap="sm">
                    <BylineView
                      byline={bylineOf(entry.byline, intl, (handle) =>
                        linkTo(pageHref(handle, entry.comment.writer)),
                      )}
                    />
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
                          {intl.formatDate(new Date(entry.comment.receivedAt * 1000), {
                            dateStyle: "medium",
                          })}
                        </Text>
                      </View>
                      {entry.comment.writer === api.account && (
                        <PostMenu
                          subject="comment"
                          onDelete={() => deleteComment(entry.comment.id)}
                        />
                      )}
                    </View>
                    <Text variant="body">{entry.comment.text}</Text>
                  </Panel>
                ),
              },
            ],
      ),
    [snapshot.items, firstFailed, intl, linkTo, theme, api, deleteComment],
  );
  const first = snapshot.first;
  // Reading again cannot bring a post back, so its notice offers no retry.
  const gone = first.kind === "error" && first.problem.kind === "post_gone";
  const status: TimelineStatus = gone
    ? { kind: "error", message: intl.formatMessage({ id: "problem.postGone" }) }
    : listStatus(snapshot, list, intl, LABELS);
  // The two lists are read apart, so the hub can publish a comment between
  // the two answers: one the published list shows is left out here.
  const ownShown: OwnCommentsState =
    own.state.kind === "ready"
      ? {
          kind: "ready",
          comments: own.state.comments.filter(
            (comment) => !snapshot.items.some((entry) => entry.id === comment.id),
          ),
        }
      : own.state;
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
            {!gone && (
              <CommentWriter
                api={api}
                post={post}
                signal={stop.signal}
                onSent={(state) => {
                  void own.reload();
                  if (state === "published") void list.refresh();
                }}
              />
            )}
            <OwnComments
              state={ownShown}
              retry={() => void own.reload()}
              onDelete={deleteComment}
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
