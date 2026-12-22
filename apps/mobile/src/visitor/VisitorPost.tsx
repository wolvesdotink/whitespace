import { PillButton, Text, useTheme } from "@whitespace/ui";
import { useCallback, useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { commentList, LABELS, useCommentRows } from "../comments/CommentsScreen";
import { PostAbove } from "../comments/PostAbove";
import { BottomBar } from "../components/BottomBar";
import { listMore, listStatus } from "../page/lists";
import { Timeline, type TimelineStatus } from "../page/Timeline";
import { commentsHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { ReportLink } from "../report/ReportLink";
import type { PostComment, VisitorApi } from "../session/controller";
import { useSnapshot } from "../state/accountStores";
import { useVisitorImages } from "./useVisitorImages";
import { VisitorLine } from "./VisitorLine";

/** A post and its published comments, to read, for a person without an account. */
export function VisitorPost({ api, post }: { api: VisitorApi; post: string }) {
  const intl = useIntl();
  const theme = useTheme();
  const leave = useLeave();
  const images = useVisitorImages(api);
  const [stop] = useState(() => new AbortController());
  useEffect(() => () => stop.abort(), [stop]);
  const [list] = useState(() =>
    commentList(api, (cursor) => api.readComments(post, cursor, stop.signal), post),
  );
  useEffect(() => void list.load(), [list]);
  const snapshot = useSnapshot(list);
  const items = useCommentRows(
    snapshot.items,
    useCallback(
      (comment: PostComment, writer: string) => (
        <ReportLink postId={post} commentId={comment.id} author={writer} visitor />
      ),
      [post],
    ),
  );
  const { first, meta } = snapshot;
  const problem = first.kind === "error" ? first.problem.kind : null;
  // Reading again changes neither answer, so neither offers a retry.
  const said =
    problem === "sign_in_required"
      ? "visitor.signedInOnly"
      : problem === "post_gone"
        ? "problem.postGone"
        : null;
  const status: TimelineStatus =
    said === null
      ? listStatus(snapshot, list, intl, LABELS)
      : { kind: "error", message: intl.formatMessage({ id: said }) };
  const title = intl.formatMessage({ id: "comments.title" });
  return (
    <View style={{ flex: 1 }} testID="visitor-post">
      <Timeline
        testID="comments-timeline"
        header={
          <View style={{ gap: theme.space.lg }}>
            {meta?.above !== undefined && <PostAbove above={meta.above} images={images} />}
            <VisitorLine {...(problem !== "post_gone" && { page: commentsHref(post) })} />
            <Text variant="title" role="heading">
              {title}
            </Text>
            {meta?.closed === true && <Text>{intl.formatMessage({ id: "comments.closed" })}</Text>}
          </View>
        }
        items={items}
        rule={intl.formatMessage({ id: "comments.rule" })}
        label={title}
        readMore={intl.formatMessage({ id: "feed.readMore" })}
        showLess={intl.formatMessage({ id: "feed.showLess" })}
        empty={{ icon: "comments", title: intl.formatMessage({ id: "comments.emptyTitle" }) }}
        status={status}
        more={listMore(snapshot, list, intl, LABELS)}
      />
      <BottomBar>
        <PillButton label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      </BottomBar>
    </View>
  );
}
