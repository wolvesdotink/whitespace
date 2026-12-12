import { useTheme } from "@whitespace/ui";
import { type ReactElement, useCallback, useState } from "react";
import { FlatList, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useTabBarScroll } from "../navigation/useTabBarScroll";
import { useTabBarSpace } from "../navigation/useTabBarSpace";
import { FeedItemView } from "./FeedItemView";
import type { FeedItem } from "./types";

export type FeedProps = {
  /** The items in the order to show them. The list does not sort. */
  items: readonly FeedItem[];
  /** Content above the items that spans the full width, such as the story row. */
  header?: ReactElement;
  /** What the list shows when there are no items. */
  empty: ReactElement;
  /** Names the list for screen readers, already translated. */
  label: string;
  testID?: string;
};

/**
 * The following feed as a virtualised list on the frame. The header spans
 * the full width, so the story row can scroll to the screen's edge. Items
 * and the empty state sit inside the gutter at a readable width.
 *
 * The tab bar floats over the bottom of the list and covers the bottom safe
 * area, so the list pads its end by the bar's height. The list tells the bar
 * when it scrolls, so the bar shrinks while the user reads down the feed.
 *
 * The list remembers which long posts are open by item id. It holds that
 * state above the rows, so a row the list recycles shows the right state,
 * and a post stays open while its row is outside the viewport. A post that
 * leaves `items` is forgotten, and comes back closed.
 */
export function Feed({ items, header, empty, label, testID }: FeedProps) {
  const theme = useTheme();
  // The open ids, with the items they were last checked against.
  const [expansion, setExpansion] = useState<Expansion>(() => ({ items, ids: new Set() }));
  let expanded = expansion.ids;
  if (expansion.items !== items) {
    // New items: forget the posts that left the data, so the set stays as
    // small as the data and a post that comes back starts closed. Setting
    // state while rendering makes React render again at once, before
    // anything below renders, and with no effect.
    expanded = withinItems(expanded, items);
    setExpansion({ items, ids: expanded });
  }
  const toggle = useCallback((id: string) => {
    setExpansion((current) => {
      const ids = new Set(current.ids);
      if (!ids.delete(id)) ids.add(id);
      return { items: current.items, ids };
    });
  }, []);
  const insets = useSafeAreaInsets();
  const tabBar = useTabBarSpace();
  const scroll = useTabBarScroll();
  const side = Math.max(insets.left, insets.right) + theme.layout.gutter;
  const inset = (child: ReactElement) => (
    <View
      style={{
        paddingHorizontal: side,
        width: "100%",
        maxWidth: theme.layout.maxContentWidth + 2 * side,
        alignSelf: "center",
      }}
    >
      {child}
    </View>
  );
  return (
    <FlatList
      {...scroll}
      testID={testID}
      aria-label={label}
      style={{ flex: 1, backgroundColor: theme.colors.frame }}
      // The padding below keeps the content clear of the safe area and the
      // tab bar. iOS adding its own insets on top would move it twice, and
      // the scroll event would not report them to the tab bar.
      contentInsetAdjustmentBehavior="never"
      data={items}
      keyExtractor={(item) => item.id}
      // Rows render again when a post opens or closes.
      extraData={expanded}
      renderItem={({ item }) =>
        inset(
          <FeedItemView
            item={item}
            expanded={expanded.has(item.id)}
            onToggleExpanded={() => toggle(item.id)}
          />,
        )
      }
      ListHeaderComponent={header}
      ListEmptyComponent={inset(empty)}
      contentContainerStyle={{
        flexGrow: 1,
        gap: theme.space.sm,
        paddingTop: insets.top + theme.space.lg,
        paddingBottom: tabBar + theme.layout.gutter,
      }}
    />
  );
}

type Expansion = { items: readonly FeedItem[]; ids: ReadonlySet<string> };

/** The ids that are still in `items`. Returns `ids` itself when all are. */
function withinItems(ids: ReadonlySet<string>, items: readonly FeedItem[]): ReadonlySet<string> {
  if (ids.size === 0) return ids;
  const present = new Set(items.map((item) => item.id));
  const kept = [...ids].filter((id) => present.has(id));
  return kept.length === ids.size ? ids : new Set(kept);
}
