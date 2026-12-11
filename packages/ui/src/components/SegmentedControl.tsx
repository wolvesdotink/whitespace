import { useRef } from "react";
import { Platform, Pressable, type PressableProps, View } from "react-native";

import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { SURFACES } from "../tokens/colors";

export type SegmentItem = {
  key: string;
  /** The destination's name, already translated. Screen readers read it. */
  label: string;
  icon: IconName;
  /** Draws the item as the primary action: a larger round button. */
  primary?: boolean;
  /**
   * The id of the tab element on the web, for a panel's `aria-labelledby`.
   * Ids are unique in the document. Native platforms ignore it.
   */
  tabId?: string;
  /**
   * The id of the panel this tab shows, for `aria-controls` on the web. Pass
   * it only while that panel is in the document, so the tab never names a
   * missing element. Native platforms ignore it.
   */
  panelId?: string;
};

export type SegmentedControlProps = {
  /** The destinations, in reading order. The row mirrors in right to left. */
  items: readonly SegmentItem[];
  selectedKey: string;
  onSelect: (key: string) => void;
  /**
   * The name VoiceOver reads for a tab on iOS, already translated, such as
   * "Home, tab, 1 of 5". `position` counts from 1. React Native gives the tab
   * role no meaning on iOS, so tabs are buttons there and this name says what
   * the role would. Android and the web announce the role and use `label`.
   */
  positionLabel: (item: SegmentItem, position: number, count: number) => string;
  testID?: string;
};
/**
 * A controlled row of icon tabs on the current surface. Each destination is a tab with its name
 * for screen readers. The selected one shows its icon filled.
 *
 * The bar shows icons only, so five destinations fit a 360 pt screen at any
 * text size and in any language. The names are on each tab for screen
 * readers.
 *
 * Screen readers: on Android and the web each item is a tab with its selected
 * state. On iOS it is a button with its selected state, and `positionLabel`
 * names it, as the tab bar of React Navigation does. On the web only the
 * selected tab is in the tab order. The arrow keys move focus along the row,
 * in the reading direction, Home and End move to the first and last tab, and
 * Enter or Space opens the focused one. The row takes the theme's direction
 * on the web, so the keys and the order on screen agree.
 */
export function SegmentedControl({
  items,
  selectedKey,
  onSelect,
  positionLabel,

  testID,
}: SegmentedControlProps) {
  const theme = useTheme();
  const surface = useSurface();
  const refs = useRef(new Map<string, Focusable>());
  const web = Platform.OS === "web";

  // Moves focus by key, as the tabs pattern of WAI-ARIA describes. Focus
  // moves without opening the tab, so a keyboard user can pass a tab
  // without loading its screen.
  const onKeyDown = (index: number) => (event: KeyEvent) => {
    const { key } = event.nativeEvent;
    const last = items.length - 1;
    // In right to left the row is mirrored, so the right arrow goes back.
    const forward = theme.direction === "rtl" ? "ArrowLeft" : "ArrowRight";
    const back = theme.direction === "rtl" ? "ArrowRight" : "ArrowLeft";
    let target: number | null = null;
    if (key === forward) target = index === last ? 0 : index + 1;
    else if (key === back) target = index === 0 ? last : index - 1;
    else if (key === "Home") target = 0;
    else if (key === "End") target = last;
    else if (key === " " || key === "Spacebar") {
      // react-native-web opens a pressable on Enter, but on Space only for
      // buttons, and a tab is not one.
      event.preventDefault();
      const item = items[index];
      if (item !== undefined) onSelect(item.key);
      return;
    }
    if (target === null) return;
    event.preventDefault();
    const next = items[target];
    if (next !== undefined) refs.current.get(next.key)?.focus();
  };

  return (
    <View
      testID={testID}
      role="tablist"
      style={{
        flexDirection: "row",
        // On the web the row takes the theme's direction, which the arrow
        // keys follow too, so the order on screen and the keys agree
        // wherever the bar is mounted. Native rows follow I18nManager.
        ...(web && { direction: theme.direction }),
        alignItems: "center",
        backgroundColor: surface.pressed,
        borderRadius: theme.radius.pill,
        padding: theme.space.xs,
      }}
    >
      {items.map((item, index) => (
        <Tab
          key={item.key}
          item={item}
          selected={item.key === selectedKey}
          onPress={() => onSelect(item.key)}
          spokenLabel={
            Platform.OS === "ios" ? positionLabel(item, index + 1, items.length) : item.label
          }
          setRef={(view) => {
            if (view === null) refs.current.delete(item.key);
            else refs.current.set(item.key, view);
          }}
          {...(web && { onKeyDown: onKeyDown(index) })}
        />
      ))}
    </View>
  );
}

// React Native and react-native-web both put the key on the native event.
type KeyEvent = Parameters<NonNullable<PressableProps["onKeyDown"]>>[0];
type Focusable = { focus: () => void };

function Tab({
  item,
  selected,
  onPress,
  spokenLabel,
  setRef,
  onKeyDown,
}: {
  item: SegmentItem;
  selected: boolean;
  onPress: () => void;
  spokenLabel: string;
  setRef: (view: Focusable | null) => void;
  onKeyDown?: (event: KeyEvent) => void;
}) {
  const theme = useTheme();
  const surface = useSurface();
  const primary = item.primary === true;
  const icon = (
    <Icon
      name={item.icon}
      active={selected}
      decorative
      testID={`tab-${item.key}-icon`}
      {...(selected && { color: SURFACES[surface.surface].background })}
    />
  );
  return (
    <Pressable
      ref={setRef}
      testID={`tab-${item.key}`}
      // React Native gives the tab role no trait on iOS, so VoiceOver would
      // not say that it can be pressed. React Navigation uses a button there
      // for the same reason. The label then says that it is a tab.
      role={Platform.OS === "ios" ? "button" : "tab"}
      aria-label={spokenLabel}
      // The tab role allows aria-selected on the web, and Pressable turns it
      // into the selected state on iOS and Android, so one prop serves all.
      aria-selected={selected}
      // On the web the tab names itself and its panel by id, so a screen
      // reader can relate the two. Native output stays as it was.
      {...(Platform.OS === "web" && {
        ...(item.tabId !== undefined && { id: item.tabId }),
        ...(item.panelId !== undefined && { "aria-controls": item.panelId }),
      })}
      // On the web only the selected tab is in the tab order. The arrow keys
      // reach the others.
      {...(onKeyDown !== undefined && {
        tabIndex: selected ? 0 : -1,
        onKeyDown,
      })}
      onPress={onPress}
      style={({ pressed }) => ({
        flex: 1,
        minWidth: theme.touch.min,
        minHeight: theme.touch.min,
        alignItems: "center",
        justifyContent: "center",
        borderRadius: theme.radius.pill,
        backgroundColor:
          selected && !primary ? surface.foreground : pressed ? surface.pressed : undefined,
      })}
    >
      {primary ? (
        <View
          testID={`tab-${item.key}-primary`}
          style={{
            width: theme.tabBar.primarySize,
            height: theme.tabBar.primarySize,
            borderRadius: theme.radius.pill,
            backgroundColor: selected ? surface.foreground : surface.background,
            alignItems: "center",
            justifyContent: "center",
          }}
        >
          {icon}
        </View>
      ) : (
        icon
      )}
    </Pressable>
  );
}
