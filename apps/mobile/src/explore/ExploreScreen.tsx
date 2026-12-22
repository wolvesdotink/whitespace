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
import {
  authorOf,
  type Byline,
  type FeedEntry,
  storesFor,
  useSnapshot,
  withPostBylines,
} from "../state/accountStores";
import type { Page } from "../state/pagedList";
import { PagedList } from "../state/pagedList";

const EXPLORE_LABELS = {
  loading: "timeline.loading" as const,
  loadingMore: "timeline.loadingMore" as const,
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

  const [list] = useState(() => {
    const l: PagedList<FeedEntry> = new PagedList((cursor) => readExplorePage(api, l, cursor));
    return l;
  });
  const snapshot = useSnapshot(list);

  useEffect(() => {
    void list.load();
  }, [list]);

  const likeable = useMemo(
    () =>
      snapshot.items
        .filter((entry) => entry.post.kind === "text" && entry.post.author !== api.account)
        .map((entry) => entry.id),
    [snapshot.items, api.account],
  );
  useShownPosts(likes, likeable);
  const inView = useLatest(focused);
  const searchingRef = useRef(searching);
  searchingRef.current = searching;
  useEffect(
    () =>
      likes.onGone((postId) => {
        list.filter((entry) => entry.id !== postId);
        if (inView.current && !searchingRef.current) focus(start.current);
      }),
    [likes, list, inView],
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
              {!own && <LikeControl store={likes} postId={entry.id} />}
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
      refresh={{
        refreshing: !searching && snapshot.refreshing,
        onRefresh: () => {
          if (!searching) void list.refresh();
        },
      }}
    />
  );
}

async function readExplorePage(
  api: AccountApi,
  list: PagedList<FeedEntry>,
  cursor: string | null,
): Promise<Outcome<Page<FeedEntry>>> {
  const answer = await api.readExplore(cursor);
  if (!answer.ok) return answer;
  const known = new Map<string, Byline>();
  if (cursor !== null) {
    for (const entry of list.getSnapshot().items) {
      const author = authorOf(entry.post);
      if (author !== null && entry.byline.kind !== "unknown") known.set(author, entry.byline);
    }
  }
  const items = await withPostBylines(api, answer.value.posts, known);
  return { ok: true, value: { items, nextCursor: answer.value.nextCursor } };
}
