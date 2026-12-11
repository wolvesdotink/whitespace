import { useTheme } from "@whitespace/ui";
import { type ReactElement, useCallback, useState } from "react";
import { FlatList, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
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
 * The bottom safe area belongs to the tab bar, so the list pads only the top.
 *
 * The list remembers which long posts are open by item id. It holds that
 * state above the rows, so a row the list recycles shows the right state.
 */
export function Feed({ items, header, empty, label, testID }: FeedProps) {
  const theme = useTheme();
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(() => new Set());
  const toggle = useCallback((id: string) => {
    setExpanded((current) => {
      const next = new Set(current);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  }, []);
  const insets = useSafeAreaInsets();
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
      testID={testID}
      aria-label={label}
      style={{ flex: 1, backgroundColor: theme.colors.frame }}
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
        gap: theme.space.lg,
        paddingTop: insets.top + theme.space.lg,
        paddingBottom: theme.layout.gutter,
      }}
    />
  );
}
