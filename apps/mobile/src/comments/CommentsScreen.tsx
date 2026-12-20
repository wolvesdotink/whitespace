import { Notice, Panel, PillButton, Text } from "@whitespace/ui";
import { useFocusEffect } from "expo-router";
import { useCallback, useEffect, useMemo, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { BottomBar } from "../components/BottomBar";
import { useLinkTo } from "../navigation/useLinkTo";
import { listMore, listStatus } from "../page/lists";
import { BylineView, Timeline, type TimelineStatus } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import type { AccountApi, PostComment } from "../session/controller";
import { type Byline, bylinesOf, useSnapshot } from "../state/accountStores";
import { PagedList } from "../state/pagedList";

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
 */
export function CommentsScreen({ api, post }: { api: AccountApi; post: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave();
  const [stop] = useState(() => new AbortController());
  useEffect(() => () => stop.abort(), [stop]);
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
                    <Text variant="caption" tone="muted">
                      {intl.formatDate(new Date(entry.comment.receivedAt * 1000), {
                        dateStyle: "medium",
                      })}
                    </Text>
                    <Text variant="body">{entry.comment.text}</Text>
                  </Panel>
                ),
              },
            ],
      ),
    [snapshot.items, firstFailed, intl, linkTo],
  );
  const first = snapshot.first;
  // Reading again cannot bring a post back, so its notice offers no retry.
  const status: TimelineStatus =
    first.kind === "error" && first.problem.kind === "post_gone"
      ? { kind: "error", message: intl.formatMessage({ id: "problem.postGone" }) }
      : listStatus(snapshot, list, intl, LABELS);
  const title = intl.formatMessage({ id: "comments.title" });
  return (
    <View style={{ flex: 1 }} testID="comments">
      <Timeline
        testID="comments-timeline"
        header={
          <Text variant="title" role="heading">
            {title}
          </Text>
        }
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
