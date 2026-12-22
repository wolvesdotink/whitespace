import { IconButton, Text, useTheme } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { useEntryItems } from "../feed/useEntryItems";
import { useLatest } from "../page/LikeControl";
import { listMore, listStatus } from "../page/lists";
import { Timeline } from "../page/Timeline";
import { SearchPeople } from "../people/SearchPeople";
import type { AccountApi } from "../session/controller";
import {
  entryAuthor,
  entryList,
  storesFor,
  useLeaveOut,
  useSnapshot,
} from "../state/accountStores";

const EXPLORE_LABELS = {
  loading: "timeline.loading",
  loadingMore: "timeline.loadingMore",
  loadMore: "explore.loadMore",
} as const;

/**
 * The Explore tab: search for people at the top, and under it a sample of
 * recent posts. While search results show, the sample is hidden so the
 * screen does not jump under a person who is reading results. One tree:
 * the search form stays mounted when a search starts or ends.
 */
export function ExploreScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const theme = useTheme();
  const focused = useIsFocused();
  const { images, likes, blockStore } = storesFor(api);
  const start = useRef<FocusTarget>(null);
  const [searching, setSearching] = useState(false);

  const [list] = useState(() => entryList(api, api.readExplore, blockStore));
  useLeaveOut(blockStore, list, entryAuthor);
  const snapshot = useSnapshot(list);

  useEffect(() => {
    void list.load();
  }, [list]);

  // The focused control left with its post only where the sample shows.
  const inView = useLatest(focused && !searching);
  useEffect(
    () =>
      likes.onGone((postId) => {
        list.filter((entry) => entry.id !== postId);
        if (inView.current) focus(start.current);
      }),
    [likes, list, inView],
  );

  const items = useEntryItems(api, snapshot.items);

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
      header={<SearchPeople api={api} onActive={setSearching} idle={sampleHeading} />}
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
