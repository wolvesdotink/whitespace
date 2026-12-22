import { IconButton, Text, useTheme } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { CommentsLink } from "../comments/CommentsLink";
import { type FocusTarget, focus } from "../components/focus";
import { bylineOf } from "../feed/FeedScreen";
import { useLinkTo } from "../navigation/useLinkTo";
import { LikeControl, useLatest, useShownPosts } from "../page/LikeControl";
import { listMore, listStatus, postItem } from "../page/lists";
import { Timeline } from "../page/Timeline";
import { pageHref } from "../people/routes";
import { SearchPeople } from "../people/SearchPeople";
import { ReportLink } from "../report/ReportLink";
import type { AccountApi, Outcome } from "../session/controller";
import { type FeedEntry, storesFor, useSnapshot, withPostBylines } from "../state/accountStores";
import type { Page } from "../state/pagedList";
import { PagedList } from "../state/pagedList";

const EXPLORE_LABELS = {
  loading: "explore.loading" as const,
  loadingMore: "explore.loadingMore" as const,
  loadMore: "explore.loadMore" as const,
};

/**
 * The Explore tab: search for people at the top, and under it a sample of
 * recent posts. While search results show, the sample is hidden so the
 * screen does not jump under a person who is reading results. One tree:
 * the search form stays mounted when a search starts or ends.
 */
export function ExploreScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const focused = useIsFocused();
  const { images, likes } = storesFor(api);
  const start = useRef<FocusTarget>(null);
  const [searching, setSearching] = useState(false);

  const [list] = useMemo(
    () => [new PagedList<FeedEntry>((cursor) => readExplorePage(api, cursor))],
    [api],
  );
  const snapshot = useSnapshot(list);

  useEffect(() => {
    void list.load();
  }, [list]);

  const likeable = useMemo(
    () => snapshot.items.filter((entry) => entry.post.kind === "text").map((entry) => entry.id),
    [snapshot.items],
  );
  useShownPosts(likes, likeable);
  const inView = useLatest(focused);
  useEffect(
    () =>
      likes.onGone(() => {
        if (inView.current) focus(start.current);
      }),
    [likes, inView],
  );

  const items = useMemo(
    () =>
      snapshot.items.map((entry) => {
        const byline = bylineOf(entry.byline, intl, (handle, account) =>
          linkTo(pageHref(handle, account)),
        );
        const own = entry.post.kind !== "unverified" && entry.post.author === api.account;
        return postItem(entry.post, intl, {
          byline,
          menu: (
            <>
              <LikeControl store={likes} postId={entry.id} />
              <CommentsLink
                postId={entry.id}
                {...(entry.post.kind !== "unverified" && {
                  author: entry.post.author,
                })}
              />
              {!own && <ReportLink postId={entry.id} author={byline.name} />}
            </>
          ),
        });
      }),
    [snapshot.items, intl, linkTo, likes, api],
  );

  const onSearchActive = useCallback((active: boolean) => setSearching(active), []);

  const sampleHeading = (
    <View style={{ flexDirection: "row", alignItems: "center", gap: theme.space.sm }}>
      <View style={{ flex: 1, minWidth: 0 }}>
        <Text variant="title" role="heading">
          {intl.formatMessage({ id: "explore.heading" })}
        </Text>
      </View>
      <IconButton
        icon="refresh"
        label={intl.formatMessage({ id: "explore.refresh" })}
        onPress={() => void list.refresh()}
      />
    </View>
  );

  return (
    <Timeline
      testID="explore-sample"
      images={{ store: images, active: focused }}
      startRef={start}
      header={<SearchPeople api={api} onActive={onSearchActive} idle={sampleHeading} />}
      items={searching ? [] : items}
      rule={searching ? "" : intl.formatMessage({ id: "explore.rule" })}
      label={intl.formatMessage({ id: "explore.label" })}
      readMore={intl.formatMessage({ id: "feed.readMore" })}
      showLess={intl.formatMessage({ id: "feed.showLess" })}
      {...(!searching && {
        empty: { title: intl.formatMessage({ id: "explore.empty" }) },
      })}
      status={searching ? { kind: "ready" } : listStatus(snapshot, list, intl, EXPLORE_LABELS)}
      more={searching ? { kind: "end" } : listMore(snapshot, list, intl, EXPLORE_LABELS)}
      {...(!searching && {
        refresh: {
          refreshing: snapshot.refreshing,
          onRefresh: () => void list.refresh(),
        },
      })}
    />
  );
}

async function readExplorePage(
  api: AccountApi,
  cursor: string | null,
): Promise<Outcome<Page<FeedEntry>>> {
  const answer = await api.readExplore(cursor);
  if (!answer.ok) return answer;
  const items = await withPostBylines(api, answer.value.posts);
  return { ok: true, value: { items, nextCursor: answer.value.nextCursor } };
}
