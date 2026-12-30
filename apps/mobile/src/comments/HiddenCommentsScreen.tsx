import { Text } from "@whitespace/ui";
import { useFocusEffect } from "expo-router";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { BackButton } from "../components/BackButton";
import { BottomBar } from "../components/BottomBar";
import { type FocusTarget, focus } from "../components/focus";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { listMore, listStatus } from "../page/lists";
import { Timeline, type TimelineStatus } from "../page/Timeline";
import { useLeave } from "../people/useLeave";
import type { AccountApi, PostComment } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { CommentAction } from "./CommentAction";
import { commentList, LABELS, useCommentRows } from "./CommentsScreen";

/**
 * The comments hidden under the account's post, or under one by
 * `organisation`, of which it is an editor or above, oldest first, in pages,
 * each verified as the public list's are. Each offers "Show again": on the
 * hub's answer it leaves this list, focus goes to the start of the list,
 * and the announcements say so. The public list shows it again when it is
 * next read. The hub answers another account's post as a post it does not
 * serve.
 */
export function HiddenCommentsScreen({
  api,
  post,
  organisation,
}: {
  api: AccountApi;
  post: string;
  organisation?: string | undefined;
}) {
  const intl = useIntl();
  const leave = useLeave();
  const { announcer } = storesFor(api);
  const [stop] = useState(() => new AbortController());
  useEffect(() => () => stop.abort(), [stop]);
  const start = useRef<FocusTarget>(null);
  const [list] = useState(() =>
    commentList(api, (cursor) => api.readHiddenComments(post, cursor, stop.signal, organisation)),
  );
  const snapshot = useSnapshot(list);
  useFocusEffect(
    useCallback(() => {
      void list.load();
    }, [list]),
  );
  const items = useCommentRows(
    snapshot.items,
    useCallback(
      (comment: PostComment, writer: string) => ({
        below: (
          <CommentAction
            labels={NAMED_LABELS.showComment}
            values={{ name: isolate(writer) }}
            run={async () => {
              const answer = await api.setCommentHidden(comment.id, false, organisation);
              if (!answer.ok) return answer;
              list.filter((entry) => entry.id !== comment.id);
              focus(start.current);
              announcer.say(answer.value === "gone" ? "comments.notFound" : "comments.shownAgain");
              return { ok: true };
            }}
          />
        ),
      }),
      [api, organisation, list, announcer],
    ),
  );
  const first = snapshot.first;
  const status: TimelineStatus =
    first.kind === "error" && first.problem.kind === "post_gone"
      ? { kind: "error", message: intl.formatMessage({ id: "comments.hiddenPostGone" }) }
      : listStatus(snapshot, list, intl, LABELS);
  const title = intl.formatMessage({ id: "comments.hiddenTitle" });
  return (
    <View style={{ flex: 1 }} testID="hidden-comments">
      <Timeline
        testID="hidden-comments-timeline"
        header={
          <Text variant="headline" role="heading">
            {title}
          </Text>
        }
        startRef={start}
        items={items}
        rule={intl.formatMessage({ id: "comments.rule" })}
        label={title}
        readMore={intl.formatMessage({ id: "feed.readMore" })}
        showLess={intl.formatMessage({ id: "feed.showLess" })}
        empty={{
          icon: "comments",
          title: intl.formatMessage({ id: "comments.hiddenEmptyTitle" }),
          body: intl.formatMessage({ id: "comments.hiddenEmptyBody" }),
        }}
        status={status}
        more={listMore(snapshot, list, intl, LABELS)}
      />
      <BottomBar>
        <BackButton onPress={leave} />
      </BottomBar>
    </View>
  );
}
