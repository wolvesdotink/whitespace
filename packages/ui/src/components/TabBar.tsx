import { Pressable, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { SurfaceProvider, useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";

export type TabBarItem = {
  key: string;
  /** The destination's name, already translated. Screen readers read it. */
  label: string;
  icon: IconName;
  /** Draws the item as the primary action: a larger round button. */
  primary?: boolean;
};

export type TabBarProps = {
  /** The destinations, in reading order. The row mirrors in right to left. */
  items: readonly TabBarItem[];
  selectedKey: string;
  onSelect: (key: string) => void;
  /**
   * The bottom safe area inset in points. Leave it out to read it from the
   * safe area provider. A navigator that already knows it can pass it.
   */
  bottomInset?: number;
  testID?: string;
};

/**
 * The bottom bar of the app. It sits on the frame, below the screens, and
 * keeps clear of the home indicator. Each destination is a tab with its name
 * for screen readers. The selected one shows its icon filled.
 *
 * The bar shows icons only, so five destinations fit a 360 pt screen at any
 * text size and in any language. The names are on each tab for screen
 * readers.
 */
export function TabBar({ items, selectedKey, onSelect, bottomInset, testID }: TabBarProps) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const bottom = bottomInset ?? insets.bottom;
  return (
    <SurfaceProvider surface="frame">
      <View
        testID={testID}
        role="tablist"
        style={{
          flexDirection: "row",
          alignItems: "center",
          backgroundColor: theme.colors.frame,
          paddingTop: theme.space.sm,
          paddingBottom: bottom + theme.space.sm,
          paddingHorizontal: theme.space.sm,
        }}
      >
        {items.map((item) => (
          <Tab
            key={item.key}
            item={item}
            selected={item.key === selectedKey}
            onPress={() => onSelect(item.key)}
          />
        ))}
      </View>
    </SurfaceProvider>
  );
}

function Tab({
  item,
  selected,
  onPress,
}: {
  item: TabBarItem;
  selected: boolean;
  onPress: () => void;
}) {
  const theme = useTheme();
  const surface = useSurface();
  const primary = item.primary === true;
  return (
    <Pressable
      testID={`tab-${item.key}`}
      role="tab"
      aria-label={item.label}
      // The tab role allows aria-selected on the web, and Pressable turns it
      // into the selected state on iOS and Android, so one prop serves all.
      aria-selected={selected}
      onPress={onPress}
      style={({ pressed }) => ({
        flex: 1,
        minWidth: theme.touch.min,
        minHeight: theme.touch.min,
        alignItems: "center",
        justifyContent: "center",
        borderRadius: theme.radius.pill,
        backgroundColor: pressed && !primary ? surface.pressed : undefined,
      })}
    >
      {primary ? (
        <View
          testID={`tab-${item.key}-primary`}
          style={{
            width: theme.tabBar.primarySize,
            height: theme.tabBar.primarySize,
            borderRadius: theme.radius.pill,
            backgroundColor: theme.colors.panel,
            alignItems: "center",
            justifyContent: "center",
          }}
        >
          <SurfaceProvider surface="panel">
            <Icon name={item.icon} active={selected} decorative testID={`tab-${item.key}-icon`} />
          </SurfaceProvider>
        </View>
      ) : (
        <Icon name={item.icon} active={selected} decorative testID={`tab-${item.key}-icon`} />
      )}
    </Pressable>
  );
}
