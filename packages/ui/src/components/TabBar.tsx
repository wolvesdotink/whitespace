import { useEffect, useRef, useState } from "react";
import {
  Animated,
  type FocusEvent,
  Platform,
  Pressable,
  type PressableProps,
  View,
  type ViewStyle,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useAccessibilitySetting } from "../accessibility";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { tabBarMotion } from "../tokens/motion";
import { borderWidth, type SpaceName, space, tabBarCompact, touch } from "../tokens/scale";
import { Glass } from "./Glass";

/** The space between the capsule's edge and the tabs. */
const CAPSULE_PADDING: SpaceName = "xs";
/** The gap between the capsule and the bottom safe area. */
const GAP_BELOW: SpaceName = "sm";

/**
 * The height the fallback tab bar covers above the bottom safe area: one
 * touch target, the capsule's padding and the fallback's edge above and
 * below, and the gap under it. It comes from the same tokens the bar lays
 * itself out with. Liquid Glass has no edge, so there the bar covers 2 pt
 * less, and the extra space is harmless. Screens reserve this, plus the
 * bottom inset, from the first render, and a larger measured height takes
 * over.
 */
export const TAB_BAR_MIN_CLEARANCE =
  touch.min + 2 * space[CAPSULE_PADDING] + 2 * borderWidth.thin + space[GAP_BELOW];

/**
 * How far each tab's touch target reaches past its edges in the compact
 * form, in the tab's own points. The compact bar scales the tab, and its
 * target with it, so this brings a 44 pt target back to at least 44 pt.
 */
export const COMPACT_HIT_SLOP = Math.ceil((touch.min / tabBarCompact.scale - touch.min) / 2);

export type TabBarItem = {
  key: string;
  /** The destination's name, already translated. Screen readers read it. */
  label: string;
  icon: IconName;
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

export type TabBarProps = {
  /** The destinations, in reading order. The row mirrors in right to left. */
  items: readonly TabBarItem[];
  selectedKey: string;
  onSelect: (key: string) => void;
  /**
   * The name VoiceOver reads for a tab on iOS, already translated, such as
   * "Home, tab, 1 of 5". `position` counts from 1. React Native gives the tab
   * role no meaning on iOS, so tabs are buttons there and this name says what
   * the role would. Android and the web announce the role and use `label`.
   */
  positionLabel: (item: TabBarItem, position: number, count: number) => string;
  /** The bottom safe area. Leave it out to read it from the safe area context. */
  bottomInset?: number;
  /**
   * Called with the height the bar covers at the bottom of the screen, safe
   * area included. The bar floats over content, so screens pad their end by
   * this much to keep their last item clear of it. Until it reports, use
   * `TAB_BAR_MIN_CLEARANCE` plus the bottom inset.
   */
  onHeightChange?: (height: number) => void;
  /**
   * Asks for the compact form, such as while the user scrolls down a list.
   * The bar stays full anyway while a screen reader runs, while Reduce Motion
   * is on or not yet known, and on the web while keyboard focus is in it.
   */
  compact?: boolean;
  /**
   * Called when the user brings the compact bar back to full: a press on any
   * of its tabs, or keyboard focus entering it on the web. The caller then
   * stops asking for the compact form until the next scroll asks again.
   */
  onExpand?: () => void;
  testID?: string;
};

/**
 * The app's tab bar: one row of icon tabs on a single `Glass` capsule that
 * floats over the content, above the home indicator. The selected tab shows
 * its icon filled and the others show the line icon, so selection shows in
 * the shape and not in colour alone. Nothing else marks it.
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
 *
 * Compact form: while `compact` is set, the capsule shrinks around its bottom
 * centre and lowers a little, with all five tabs still in it, so the content
 * gets more room and every tab is still one tap away. A press on a compact
 * tab grows the bar and opens that tab at once. The change is a transform
 * only: a spring on the native driver on iOS and Android, and a CSS
 * transition on the web. The bar's layout does not change, so the height it
 * reports, and the room screens reserve, is the full bar's in both forms.
 * Each tab's touch target stays at least 44 pt in the compact form, through
 * hit slop. The compact bar has the same tabs, roles, names and selected
 * state as the full one.
 *
 * The bar stays full while a screen reader runs on iOS or Android, so its
 * users always get the full bar, and while Reduce Motion is on, or
 * `prefers-reduced-motion` on the web, so the bar does not move for them at
 * all. Until the system reports these settings, the bar stays full. Browsers
 * do not say whether a screen reader runs, so the web relies on the tabs
 * keeping their roles and names in both forms, and grows the bar while
 * keyboard focus is in the tab list.
 */
export function TabBar({
  items,
  selectedKey,
  onSelect,
  positionLabel,
  bottomInset,
  onHeightChange,
  compact = false,
  onExpand,
  testID,
}: TabBarProps) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const refs = useRef(new Map<string, Focusable>());
  const web = Platform.OS === "web";
  const inset = bottomInset ?? insets.bottom;
  const allowed = useCompactAllowed(web);
  const shown = compact && allowed;
  const [keyboardInside, setKeyboardInside] = useState(false);
  const isCompact = shown && !keyboardInside;
  const motion = useCompactMotion(isCompact, web);
  const list = useRef<unknown>(null);

  // On the web, keyboard focus entering the tab list grows the bar, so the
  // tab a keyboard user lands on is full size. A click also focuses a tab,
  // but the pointer is already there, so it leaves the form to the scroll.
  const onFocus = (event: FocusEvent) => {
    if (!focusVisible(event.target)) return;
    setKeyboardInside(true);
    if (compact) onExpand?.();
  };
  const onBlur = (event: FocusEvent) => {
    const next = (event.nativeEvent as { relatedTarget?: unknown }).relatedTarget;
    if (!contains(list.current, next)) setKeyboardInside(false);
  };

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
      onLayout={(event) => onHeightChange?.(event.nativeEvent.layout.height)}
      style={{
        // Touches beside the capsule reach the content under the bar.
        pointerEvents: "box-none",
        position: "absolute",
        start: 0,
        end: 0,
        bottom: 0,
        // On the web the caller may place the bar before the content in the
        // document, so the tab list comes first in the focus order. It still
        // draws above that content.
        ...(web && { zIndex: 1 }),
        paddingHorizontal: theme.space.xl,
        paddingBottom: inset + theme.space[GAP_BELOW],
      }}
    >
      <Animated.View
        {...(testID !== undefined && { testID: `${testID}-motion` })}
        style={[
          {
            width: "100%",
            maxWidth: theme.layout.maxContentWidth,
            alignSelf: "center",
            // The capsule shrinks towards the home indicator, and stays
            // centred in both directions of text.
            transformOrigin: "bottom",
          },
          motion,
        ]}
      >
        <Glass
          padding={CAPSULE_PADDING}
          {...(testID !== undefined && { testID: `${testID}-capsule` })}
        >
          <View
            {...(testID !== undefined && { testID: `${testID}-list` })}
            ref={list as never}
            role="tablist"
            {...(web && { onFocus, onBlur })}
            style={{
              flexDirection: "row",
              // On the web the row takes the theme's direction, which the
              // arrow keys follow too, so the order on screen and the keys
              // agree wherever the bar is mounted. Native rows follow
              // I18nManager.
              ...(web && { direction: theme.direction }),
            }}
          >
            {items.map((item, index) => (
              <Tab
                key={item.key}
                item={item}
                selected={item.key === selectedKey}
                compact={isCompact}
                onPress={() => {
                  if (isCompact) onExpand?.();
                  onSelect(item.key);
                }}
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
        </Glass>
      </Animated.View>
    </View>
  );
}

/**
 * Whether the bar may take its compact form now. A screen reader keeps it
 * full on iOS and Android, so its users always meet the full bar. Reduce
 * Motion keeps it full everywhere, so it never moves for someone who asked
 * for less motion. A setting the system has not reported yet counts against
 * the compact form. Browsers do not report screen readers, and
 * react-native-web answers yes, so the web skips that check.
 */
function useCompactAllowed(web: boolean): boolean {
  const reduceMotion = useAccessibilitySetting("reduceMotion");
  const screenReader = useAccessibilitySetting("screenReader", !web);
  return reduceMotion === false && (web || screenReader === false);
}

/**
 * The transform of the compact or full form, and how it gets there. On iOS
 * and Android a spring on the native driver moves it, so no JavaScript runs
 * per frame. On the web the style changes at once and a CSS transition on the
 * transform moves it, which the browser runs on the compositor. Opacity
 * stays at 1 on both: see `Glass`.
 */
function useCompactMotion(compact: boolean, web: boolean): ViewStyle | object {
  const [progress] = useState(() => new Animated.Value(compact ? 1 : 0));
  useEffect(() => {
    if (web) return;
    const animation = Animated.spring(progress, {
      toValue: compact ? 1 : 0,
      ...tabBarMotion.spring,
      useNativeDriver: true,
    });
    animation.start();
    return () => animation.stop();
  }, [compact, web, progress]);
  if (web) {
    return {
      transform: compact
        ? [{ translateY: tabBarCompact.lower }, { scale: tabBarCompact.scale }]
        : [{ translateY: 0 }, { scale: 1 }],
      // react-native-web passes these on as CSS. React Native has no type
      // for them, so the object is typed loosely.
      transitionProperty: "transform",
      transitionDuration: `${tabBarMotion.durationMs}ms`,
      transitionTimingFunction: tabBarMotion.easing,
    };
  }
  return {
    transform: [
      {
        translateY: progress.interpolate({
          inputRange: [0, 1],
          outputRange: [0, tabBarCompact.lower],
        }),
      },
      {
        scale: progress.interpolate({ inputRange: [0, 1], outputRange: [1, tabBarCompact.scale] }),
      },
    ],
  };
}

/**
 * Whether focus came from the keyboard: the browser shows a focus ring for
 * it. A browser without `:focus-visible` counts as keyboard, so the bar errs
 * towards full.
 */
function focusVisible(target: unknown): boolean {
  const element = target as { matches?: (selector: string) => boolean } | null;
  try {
    return element?.matches?.(":focus-visible") ?? true;
  } catch {
    return true;
  }
}

function contains(parent: unknown, child: unknown): boolean {
  const node = parent as { contains?: (other: unknown) => boolean } | null;
  return child != null && (node?.contains?.(child) ?? false);
}

// React Native and react-native-web both put the key on the native event.
type KeyEvent = Parameters<NonNullable<PressableProps["onKeyDown"]>>[0];
type Focusable = { focus: () => void };

function Tab({
  item,
  selected,
  compact,
  onPress,
  spokenLabel,
  setRef,
  onKeyDown,
}: {
  item: TabBarItem;
  selected: boolean;
  compact: boolean;
  onPress: () => void;
  spokenLabel: string;
  setRef: (view: Focusable | null) => void;
  onKeyDown?: (event: KeyEvent) => void;
}) {
  const theme = useTheme();
  const surface = useSurface();
  const web = Platform.OS === "web";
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
      // The compact bar scales the tab and its target. Hit slop brings the
      // target back to 44 pt on iOS and Android. react-native-web has no hit
      // slop, so there a wider box inside the tab takes the touches.
      {...(compact && !web && { hitSlop: COMPACT_HIT_SLOP })}
      style={({ pressed }) => ({
        flex: 1,
        minWidth: theme.touch.min,
        minHeight: theme.touch.min,
        alignItems: "center",
        justifyContent: "center",
        borderRadius: theme.radius.pill,
        // Only a press shows a shape behind the icon, while the finger is
        // down. Selection shows in the icon.
        backgroundColor: pressed ? surface.pressed : undefined,
      })}
    >
      {compact && web && (
        <View
          testID={`tab-${item.key}-slop`}
          aria-hidden
          style={{
            position: "absolute",
            top: -COMPACT_HIT_SLOP,
            bottom: -COMPACT_HIT_SLOP,
            start: -COMPACT_HIT_SLOP,
            end: -COMPACT_HIT_SLOP,
          }}
        />
      )}
      <Icon name={item.icon} active={selected} decorative testID={`tab-${item.key}-icon`} />
    </Pressable>
  );
}
