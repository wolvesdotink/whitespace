import { IconButton, PillButton, Text, useTheme } from "@whitespace/ui";
import { useIsFocused, useRouter } from "expo-router";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { areasHref } from "../areas/areas";
import { ExploreCollections, useCollections } from "../collections/ExploreCollections";
import type { FocusTarget } from "../components/focus";
import { OrderButtons } from "../components/OrderButtons";
import { useEntryItems } from "../feed/useEntryItems";
import { useLinkTo } from "../navigation/useLinkTo";
import { useDropGone } from "../page/LikeControl";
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
import type { SearchText } from "../state/useFoundList";
import { TOPIC_NAMES, TOPICS, topicHref } from "../topics/topics";
import { useFoundPosts } from "./useFoundPosts";

const EXPLORE_LABELS = {
  loading: "timeline.loading",
  loadingMore: "timeline.loadingMore",
  loadMore: "explore.loadMore",
} as const;
const SEARCH_LABELS = { ...EXPLORE_LABELS, loading: "postSearch.loading" } as const;

const ORDERS = [
  ["newest", "postSearch.sortNewest"],
  ["oldest", "postSearch.sortOldest"],
] as const;

/**
 * The Explore tab: the search at the top, under it the running collections and
 * the topics and the way to the places, and then a sample of recent posts. While a search shows, the posts it found stand in place of the
 * sample, so the screen does not jump under a person who is reading results.
 * One tree: the search form stays mounted when a search starts or ends.
 *
 * What was found stays out of signed requests, the views and the likes: they
 * name the posts, and would tell the hub who searched.
 */
export function ExploreScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const router = useRouter();
  const focused = useIsFocused();
  const { images, likes, seen, blockStore } = storesFor(api);
  const start = useRef<FocusTarget>(null);
  const [search, setSearch] = useState<SearchText | null>(null);
  const searching = search !== null;
  const [ruleOpen, setRuleOpen] = useState(false);

  const [list] = useState(() => entryList(api, api.readExplore, blockStore));
  useLeaveOut(blockStore, list, entryAuthor);
  const snapshot = useSnapshot(list);
  const found = useFoundPosts(api, search);
  const foundSnapshot = useSnapshot(found.list);

  const { collections, read: readCollections } = useCollections(api);
  // After the sample, which waits for the signed read of the blocked accounts:
  // no unsigned list is read beside that one, see accountStores.
  useEffect(() => {
    void list.load().then(readCollections);
  }, [list, readCollections]);

  // The focused control left with its post only where the sample shows.
  useDropGone(likes, list, focused && !searching, start);
  useDropGone(likes, found.list, focused && searching, start);

  const items = useEntryItems(api, snapshot.items);
  const foundItems = useEntryItems(api, foundSnapshot.items, undefined, undefined, true);

  const refreshSample = () => list.refresh().then(readCollections);
  const sampleHeading = (
    <View style={{ gap: theme.space.lg }}>
      <ExploreCollections collections={collections} />
      <Text variant="title" role="heading">
        {intl.formatMessage({ id: "explore.topics" })}
      </Text>
      <View
        testID="explore-topics"
        style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}
      >
        {TOPICS.map((topic) => (
          <PillButton
            key={topic}
            label={intl.formatMessage({ id: TOPIC_NAMES[topic] })}
            {...linkTo(topicHref(topic))}
          />
        ))}
      </View>
      <View style={{ alignItems: "flex-start" }}>
        <PillButton label={intl.formatMessage({ id: "area.title" })} {...linkTo(areasHref())} />
      </View>
      <View style={{ flexDirection: "row", alignItems: "center", gap: theme.space.sm }}>
        <View style={{ flex: 1, minWidth: 0 }}>
          <Text variant="title" role="heading">
            {intl.formatMessage({ id: "explore.heading" })}
          </Text>
        </View>
        <IconButton
          icon="refresh"
          label={intl.formatMessage({ id: "explore.refresh" })}
          onPress={() => void refreshSample()}
        />
      </View>
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: "explore.ruleShort" })}
      </Text>
      <View style={{ alignItems: "flex-start" }}>
        <PillButton
          label={intl.formatMessage({ id: "explore.ruleOpen" })}
          expanded={ruleOpen}
          onPress={() => setRuleOpen(!ruleOpen)}
        />
      </View>
      {ruleOpen && (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "explore.rule" })}
        </Text>
      )}
    </View>
  );

  const foundHeading = (
    <View style={{ gap: theme.space.sm }}>
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "postSearch.heading" })}
      </Text>
      {(foundSnapshot.first.kind !== "ready" || foundItems.length > 0) && (
        <OrderButtons orders={ORDERS} chosen={found.order} onChoose={found.setOrder} />
      )}
    </View>
  );
  const rule =
    found.order === "newest" ? ("postSearch.ruleNewest" as const) : "postSearch.ruleOldest";
  const shown = searching
    ? {
        testID: "found-posts",
        items: foundItems,
        rule: intl.formatMessage({ id: rule }),
        label: intl.formatMessage({ id: "postSearch.label" }),
        empty: { title: intl.formatMessage({ id: "postSearch.empty" }) },
        status: listStatus(foundSnapshot, found.list, intl, SEARCH_LABELS),
        more: listMore(foundSnapshot, found.list, intl, SEARCH_LABELS),
        refreshing: foundSnapshot.refreshing,
        refresh: () => found.list.refresh(),
      }
    : {
        testID: "explore-sample",
        items,
        // The heading states it, with the whole of it a press away.
        rule: "",
        label: intl.formatMessage({ id: "explore.label" }),
        empty: {
          title: intl.formatMessage({ id: "explore.empty" }),
          action: {
            label: intl.formatMessage({ id: "timeline.emptyAction" }),
            onPress: () => router.push("/create"),
          },
        },
        status: listStatus(snapshot, list, intl, EXPLORE_LABELS),
        more: listMore(snapshot, list, intl, EXPLORE_LABELS),
        refreshing: snapshot.refreshing,
        refresh: refreshSample,
        onSeen: (id: string) => seen.saw("posts", id),
      };
  const { refresh, refreshing, ...props } = shown;

  return (
    <Timeline
      {...props}
      images={{ store: images, active: focused }}
      startRef={start}
      header={
        <SearchPeople
          api={api}
          onSearch={setSearch}
          below={searching ? foundHeading : sampleHeading}
        />
      }
      readMore={intl.formatMessage({ id: "feed.readMore" })}
      showLess={intl.formatMessage({ id: "feed.showLess" })}
      refresh={{ refreshing, onRefresh: () => void refresh() }}
    />
  );
}
