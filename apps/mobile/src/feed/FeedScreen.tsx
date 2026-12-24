import { IconButton, StoryRow, Text, useTheme } from "@whitespace/ui";
import { useFocusEffect, useIsFocused, useRouter } from "expo-router";
import { useCallback, useEffect, useRef } from "react";
import { useIntl } from "react-intl";
import { AppState, View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { isolate } from "../i18n/isolate";
import { useLatest } from "../page/LikeControl";
import { listMore, listStatus } from "../page/lists";
import { Timeline } from "../page/Timeline";
import { nameOf } from "../people/PeopleList";
import { storiesHref } from "../people/routes";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { endOfNew, newestOf } from "./rules";
import { useEntryItems } from "./useEntryItems";

/**
 * The following feed: the posts of the accounts this account follows,
 * newest first, as the hub orders them. Nothing is inserted, nothing is
 * ranked. The list draws at once; its first page loads when the tab first
 * comes into view, and again only on refresh or after a follow on this tab.
 */
export function FeedScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const router = useRouter();
  const theme = useTheme();
  const { feed, images, likes, seen, storyRow, opened } = storesFor(api);
  const focused = useIsFocused();
  const snapshot = useSnapshot(feed);
  const row = useSnapshot(storyRow);
  const openedIds = useSnapshot(opened);
  const start = useRef<FocusTarget>(null);
  // The store takes a post that is gone out of the feed. On the screen in
  // view, the focused control left with it.
  const inView = useLatest(focused);
  useEffect(
    () =>
      likes.onGone(() => {
        if (inView.current) focus(start.current);
      }),
    [likes, inView],
  );

  // The first page loads when the screen mounts. Coming back to the tab
  // or to the app reads again only when a follow made the list stale or the
  // last read failed: `load` reads nothing otherwise. The focus event alone
  // is not enough, because a tab that appears with the signed-in layout can
  // be focused before it mounts.
  useEffect(() => {
    void feed.load();
  }, [feed]);
  useFocusEffect(
    useCallback(() => {
      const back = () =>
        void (feed.getSnapshot().first.kind === "error" ? feed.refresh() : feed.load());
      back();
      const front = AppState.addEventListener("change", (state) => {
        if (state === "active") back();
      });
      return () => front.remove();
    }, [feed]),
  );

  const items = useEntryItems(api, snapshot.items);
  const end = endOfNew(snapshot);
  const newest = newestOf(snapshot.items);
  // The time never goes back, also when another tab has seen more.
  const onReached = useCallback(() => {
    const storage = api.feedSeenStorage();
    if (newest !== null && newest > (storage.read() ?? 0)) storage.write(newest);
  }, [api, newest]);

  return (
    <Timeline
      testID="home-feed"
      images={{ store: images, active: focused }}
      onSeen={(id) => seen.saw("posts", id)}
      startRef={start}
      header={
        <View style={{ gap: theme.space.md }}>
          <View style={{ flexDirection: "row", alignItems: "center", gap: theme.space.sm }}>
            <View style={{ flex: 1, minWidth: 0 }}>
              <Text variant="title" role="heading">
                {intl.formatMessage({ id: "feed.title" })}
              </Text>
            </View>
            <IconButton
              icon="refresh"
              label={intl.formatMessage({ id: "feed.refresh" })}
              onPress={() => void feed.refresh()}
            />
          </View>
          <StoryRow
            testID="story-row"
            label={intl.formatMessage({ id: "storyRow.label" })}
            items={row.shown.map(({ account, newestStoryId, byline }) => {
              const name = nameOf(byline, intl);
              // The ring shows a new story to the eye only, so the name says it too.
              const seen = openedIds.has(newestStoryId);
              return {
                key: account,
                name,
                state: seen ? "opened" : "unopened",
                label: intl.formatMessage(
                  { id: seen ? "storyRow.open" : "storyRow.openNew" },
                  { name: isolate(name) },
                ),
              };
            })}
            onOpen={(account) => router.push(storiesHref(account))}
            {...(row.rest.length > 0 && {
              more: {
                label: intl.formatMessage({ id: "storyRow.more" }),
                onPress: () => void storyRow.more(),
                disabled: row.loadingMore,
              },
            })}
          />
        </View>
      }
      items={items}
      rule={intl.formatMessage({ id: "feed.rule" })}
      label={intl.formatMessage({ id: "feed.label" })}
      readMore={intl.formatMessage({ id: "feed.readMore" })}
      showLess={intl.formatMessage({ id: "feed.showLess" })}
      empty={{
        icon: "users",
        title: intl.formatMessage({ id: "feed.emptyTitle" }),
        body: intl.formatMessage({ id: "feed.emptyBody" }),
        action: {
          label: intl.formatMessage({ id: "feed.emptyAction" }),
          onPress: () => router.navigate("/explore"),
        },
      }}
      status={listStatus(snapshot, feed, intl)}
      more={listMore(snapshot, feed, intl)}
      {...(end !== null && {
        mark: {
          text: intl.formatMessage({ id: end.before === null ? "feed.end" : "feed.endBefore" }),
          before: end.before,
          onReached,
        },
      })}
      refresh={{ refreshing: snapshot.refreshing, onRefresh: () => void feed.refresh() }}
    />
  );
}
