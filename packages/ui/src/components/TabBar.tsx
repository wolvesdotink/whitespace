import { type ComponentRef, useEffect, useEffectEvent, useRef, useState } from "react";
import {
  Animated,
  type FocusEvent,
  Platform,
  Pressable,
  type PressableProps,
  useWindowDimensions,
  View,
  type ViewStyle,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useAccessibilitySetting } from "../accessibility";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { through } from "../theme/through";
import { SURFACES } from "../tokens/colors";
import { tabBarMotion } from "../tokens/motion";
import { borderWidth, type SpaceName, space, tabBar, tabBarCompact } from "../tokens/scale";
import { webElement } from "../web";
import { Glass } from "./Glass";
import { Mark } from "./Mark";

/** The space between the capsule's edge and the tabs. */
const CAPSULE_PADDING: SpaceName = "xs";
/** The gap between the capsule and the bottom safe area. */
const GAP_BELOW: SpaceName = "sm";

/**
 * The height the fallback tab bar covers above the bottom safe area: one
 * tab, the capsule's padding and the fallback's edge above and
 * below, and the gap under it. It comes from the same tokens the bar lays
 * itself out with. Liquid Glass has no edge, so there the bar covers 2 pt
 * less, and the extra space is harmless. Screens reserve this, plus the
 * bottom inset, from the first render, and a larger measured height takes
 * over.
 */
export const TAB_BAR_MIN_CLEARANCE =
  tabBar.slot + 2 * space[CAPSULE_PADDING] + 2 * borderWidth.thin + space[GAP_BELOW];

/** The width and height of the round tab beside the capsule, its edge included. */
const DISC = tabBar.slot + 2 * space[CAPSULE_PADDING];

/**
 * How the tabs share the width of the bar, as flex values for each tab's
 * touch target. The targets sit in a layer above the bar that the
 * compact form does not scale, so they keep their size in both forms and
 * all the way between them.
 *
 * The icons do move: they sit in the bar and scale with it towards its
 * centre. So the border between two targets is not where the full bar's
 * slots meet, but between that point and where the compact slots meet. Each
 * icon then lies inside its own target in the full form, in the compact form
 * and at every step between. The inner targets are `inner`, `(1 + scale) / 2`,
 * of a slot wide, and the two outer ones take the rest, plus the capsule's
 * padding, so the targets cover the bar from edge to edge.
 *
 * With `apart` the last tab stands in a disc of its own beside the capsule.
 * `flexGrow` counts slots of the capsule, and `flexBasis` holds what does not
 * grow with the screen: the padding, the gap and the disc. The target of the
 * disc and that of the tab before it meet in the middle of the gap.
 */
export function tabHitFlex(
  index: number,
  count: number,
  apart = false,
): { flexGrow: number; flexBasis: number } {
  if (count <= 1) return { flexGrow: 1, flexBasis: 0 };
  const inner = (1 + tabBarCompact.scale) / 2;
  const edge = (1 - inner) / 2;
  const padding = space[CAPSULE_PADDING];
  const isLast = index === count - 1;
  if (!apart) {
    if (index > 0 && !isLast) return { flexGrow: inner, flexBasis: 0 };
    return { flexGrow: count * edge + inner, flexBasis: padding };
  }
  const slots = count - 1;
  const fixed = 2 * padding + tabBar.apart + DISC;
  if (isLast) {
    return { flexGrow: slots * edge, flexBasis: fixed * edge + inner * (DISC + tabBar.apart / 2) };
  }
  const first = index === 0;
  const beside = index === slots - 1;
  return {
    flexGrow: inner + (first ? slots * edge : 0),
    flexBasis:
      (first ? fixed * edge + inner * padding : 0) +
      (beside ? inner * (padding + tabBar.apart / 2) : 0),
  };
}

export type TabBarItem = {
  key: string;
  /** The destination's name, already translated. Screen readers read it. */
  label: string;
  icon: IconName;
  /** Draws a dot on the icon: something is new there. `label` must say it too. */
  mark?: boolean;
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
  /**
   * Draws the last tab in a round piece of its own beside the capsule, for
   * the one destination where a person makes something. On a screen narrower
   * than `tabBar.narrow` it joins the others.
   */
  apart?: boolean;
};

export type TabBarProps = {
  /** The destinations, in reading order. The row mirrors in right to left. */
  items: readonly TabBarItem[];
  selectedKey: string;
  onSelect: (key: string) => void;
  /**
   * The name VoiceOver reads for a tab on iOS, already translated, such as
   * "Home, tab, 1 of 4". `position` counts from 1. React Native gives the tab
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
   * The bar stays full anyway while a screen reader runs on iOS or Android,
   * while Reduce Motion is on, until the system reports these settings, and
   * on the web while the keyboard is in use in the tab list.
   */
  compact?: boolean;
  /**
   * Called when the bar drops a request for the compact form, so the caller
   * stops asking until the next scroll asks again: a press on any compact
   * tab, keyboard use in the tab list on the web, and a change of whether
   * the compact form is allowed while the caller asks for it. Reduce Motion
   * and the screen reader decide that together, so a second one turning on
   * while the first already keeps the bar full changes nothing and calls
   * nothing.
   */
  onExpand?: () => void;
  testID?: string;
};

/**
 * The app's tab bar: one row of icon tabs on dark `Glass` that floats over the
 * content, above the home indicator. The selected tab shows its icon filled,
 * on a light disc, and the others show the line icon, so selection shows in
 * the shape and not in colour alone. The last tab can stand `apart`, in a disc
 * beside the capsule, and is a tab like the others in every other way.
 *
 * The bar shows icons only, so up to five destinations fit a 360 pt screen at any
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
 * Structure: the icons sit in the capsule, and the tabs that take touches,
 * focus and the screen reader sit in a layer of the same size over it. The
 * layer is a sibling of the capsule, not a child, so the compact form never
 * scales it. See `tabHitFlex` for how the tabs share the width.
 *
 * Compact form: while `compact` is set, the capsule shrinks around its bottom
 * centre and lowers a little, with every icon still in it, so the content
 * gets more room and every tab is still one tap away. A press on a compact
 * tab grows the bar and opens that tab at once. The change is a transform of
 * the capsule only: a spring on the native driver on iOS and Android, and a
 * CSS transition on the web. The bar's layout does not change, so the height
 * it reports, and the room screens reserve, is the full bar's in both forms.
 * The tab layer keeps the full bar's size, and reaches `tabBarCompact.lower`
 * below it, so each tab's target is at least 44 pt in both forms and between
 * them, on Liquid Glass too, and covers the compact capsule. The layer is a
 * rectangle in both forms, so it also takes touches where no capsule shows:
 * beside the capsule's rounded ends, in the `tabBarCompact.lower` under it,
 * and around the smaller compact capsule. The compact bar has the same tabs,
 * roles, names and selected state as the full one.
 *
 * The bar stays full while a screen reader runs on iOS or Android, so its
 * users always get the full bar, and while Reduce Motion is on, or
 * `prefers-reduced-motion` on the web, so the bar does not move for them at
 * all. Until the system reports these settings, the bar stays full. When one
 * of them turns on, the bar takes the full form at once, without motion. When
 * one changes while `compact` is set, the bar drops that request, so only a
 * new scroll makes it compact again. The first report is not a change: a
 * request made before it takes effect once the settings allow it. Browsers
 * do not say whether a screen reader runs, so the web relies on the tabs
 * keeping their roles and names in both forms, and grows the bar on any key
 * press in the tab list, until focus leaves it.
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
  const { width } = useWindowDimensions();
  const last = items.at(-1);
  const alone = last?.apart === true && items.length > 1 && width >= tabBar.narrow ? last : null;
  const together = alone === null ? items : items.slice(0, -1);
  const inset = bottomInset ?? insets.bottom;
  const status = useCompactStatus(web);
  const stale = useStaleRequest(status, compact, onExpand);
  const [keyboardInside, setKeyboardInside] = useState(false);
  const isCompact = compact && status === "allowed" && !stale && !keyboardInside;
  const motion = useCompactMotion(isCompact, status === "allowed", web);
  const [pressed, setPressed] = useState<string | null>(null);
  const list = useRef<ComponentRef<typeof View>>(null);

  // A tap, Enter and Space all open a tab this way, so the compact bar
  // grows first.
  const activate = (key: string) => {
    if (isCompact) onExpand?.();
    onSelect(key);
  };

  // On the web, the keyboard in use in the tab list grows the bar, so the
  // tab a keyboard user works with is full size. A click also focuses a
  // tab, but the pointer is already there, so it leaves the form to the
  // scroll until a key is pressed.
  const keyboardUsed = () => {
    setKeyboardInside(true);
    if (isCompact) onExpand?.();
  };
  const onFocus = (event: FocusEvent) => {
    if (focusVisible(event.target)) keyboardUsed();
  };
  const onBlur = (event: FocusEvent) => {
    const { nativeEvent } = event;
    const next = "relatedTarget" in nativeEvent ? nativeEvent.relatedTarget : null;
    if (!contains(list.current, next)) setKeyboardInside(false);
  };

  // Moves focus by key, as the tabs pattern of WAI-ARIA describes. Focus
  // moves without opening the tab, so a keyboard user can pass a tab
  // without loading its screen.
  const onKeyDown = (index: number) => (event: KeyEvent) => {
    const { key } = event.nativeEvent;
    const item = items[index];
    if (key === " " || key === "Spacebar") {
      // react-native-web opens a pressable on Enter, but on Space only for
      // buttons, and a tab is not one.
      event.preventDefault();
      setKeyboardInside(true);
      if (item !== undefined) activate(item.key);
      return;
    }
    // Enter reaches `activate` through the press that react-native-web
    // fires on key up, after this has grown the bar.
    keyboardUsed();
    const last = items.length - 1;
    // In right to left the row is mirrored, so the right arrow goes back.
    const forward = theme.direction === "rtl" ? "ArrowLeft" : "ArrowRight";
    const back = theme.direction === "rtl" ? "ArrowRight" : "ArrowLeft";
    let target: number | null = null;
    if (key === forward) target = index === last ? 0 : index + 1;
    else if (key === back) target = index === 0 ? last : index - 1;
    else if (key === "Home") target = 0;
    else if (key === "End") target = last;
    if (target === null) return;
    event.preventDefault();
    const next = items[target];
    if (next !== undefined) refs.current.get(next.key)?.focus();
  };

  // On the web the row takes the theme's direction, which the arrow keys
  // follow too, so the order on screen and the keys agree wherever the bar
  // is mounted. Native rows follow I18nManager. Both rows share it, so each
  // tab stays over its icon.
  const row: ViewStyle = { flexDirection: "row", ...(web && { direction: theme.direction }) };

  return (
    <View
      testID={testID}
      onLayout={(event) => onHeightChange?.(event.nativeEvent.layout.height)}
      style={[
        {
          // Touches outside the tab layer, in the side padding and in the gap
          // and safe area below, reach the content under the bar. The layer
          // itself is a rectangle, so it takes touches beside the capsule's
          // rounded ends and just under it too.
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
        },
        through,
      ]}
    >
      <View
        {...(testID !== undefined && { testID: `${testID}-frame` })}
        style={[
          {
            width: "100%",
            maxWidth: theme.layout.maxContentWidth,
            // On a screen too narrow for the side padding, such as a phone
            // zoomed to 200 percent, the bar grows into it on both sides
            // rather than push its last tab out of the capsule.
            minWidth:
              together.length * theme.touch.min +
              2 * (theme.space[CAPSULE_PADDING] + theme.borderWidth.thin) +
              (alone === null ? 0 : tabBar.apart + DISC),
            alignSelf: "center",
          },
          through,
        ]}
      >
        <Animated.View
          {...(testID !== undefined && { testID: `${testID}-motion` })}
          style={[
            {
              // The tab layer above takes every touch meant for the bar, so
              // the capsule takes none.
              pointerEvents: "none",
              // The capsule shrinks towards the home indicator, and stays
              // centred in both directions of text.
              transformOrigin: "bottom",
            },
            motion,
          ]}
        >
          <View style={{ ...row, gap: tabBar.apart }}>
            <View style={{ flex: 1 }}>
              <Glass
                padding={CAPSULE_PADDING}
                {...(testID !== undefined && { testID: `${testID}-capsule` })}
              >
                <View
                  {...(testID !== undefined && { testID: `${testID}-icons` })}
                  aria-hidden
                  style={row}
                >
                  {together.map((item) => (
                    <IconSlot
                      key={item.key}
                      item={item}
                      selected={item.key === selectedKey}
                      pressed={item.key === pressed}
                    />
                  ))}
                </View>
              </Glass>
            </View>
            {alone !== null && (
              <View style={{ width: DISC + 2 * theme.borderWidth.thin }}>
                <Glass
                  padding={CAPSULE_PADDING}
                  {...(testID !== undefined && { testID: `${testID}-apart` })}
                >
                  <View aria-hidden style={row}>
                    <IconSlot
                      item={alone}
                      selected={alone.key === selectedKey}
                      pressed={alone.key === pressed}
                    />
                  </View>
                </Glass>
              </View>
            )}
          </View>
        </Animated.View>
        <View
          {...(testID !== undefined && { testID: `${testID}-list` })}
          ref={list}
          role="tablist"
          {...(web && { onFocus, onBlur })}
          style={[
            {
              ...row,
              position: "absolute",
              top: 0,
              start: 0,
              end: 0,
              // The compact capsule lowers by this much, and the tabs still
              // cover it.
              bottom: -tabBarCompact.lower,
            },
            through,
          ]}
        >
          {items.map((item, index) => (
            <Tab
              key={item.key}
              item={item}
              selected={item.key === selectedKey}
              flex={tabHitFlex(index, items.length, alone !== null)}
              onPress={() => activate(item.key)}
              onPressIn={() => setPressed(item.key)}
              onPressOut={() => setPressed((key) => (key === item.key ? null : key))}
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
      </View>
    </View>
  );
}

type CompactStatus = "unknown" | "allowed" | "blocked";

/**
 * Whether the bar may take its compact form now. A screen reader keeps it
 * full on iOS and Android, so its users always meet the full bar. Reduce
 * Motion keeps it full everywhere, so it never moves for someone who asked
 * for less motion. A setting the system has not reported yet counts against
 * the compact form. Browsers do not report screen readers, and
 * react-native-web answers yes, so the web skips that check.
 */
function useCompactStatus(web: boolean): CompactStatus {
  const reduceMotion = useAccessibilitySetting("reduceMotion");
  const screenReader = useAccessibilitySetting("screenReader", !web);
  if (reduceMotion === true || (!web && screenReader === true)) return "blocked";
  if (reduceMotion === null || (!web && screenReader === null)) return "unknown";
  return "allowed";
}

/**
 * Whether the caller's compact request predates a change of whether the
 * settings allow the compact form, in either direction. A setting that
 * changes without changing that answer does not count. Such a request is
 * dropped: the bar shows full
 * and asks the caller, through `onExpand`, to stop asking. Otherwise Reduce
 * Motion turned on and off again would bring back a compact bar that no new
 * scroll asked for. The first report of the settings at start is not a
 * change.
 */
function useStaleRequest(
  status: CompactStatus,
  compact: boolean,
  onExpand: (() => void) | undefined,
): boolean {
  const [seen, setSeen] = useState(status);
  const [stale, setStale] = useState(false);
  if (status !== seen) {
    setSeen(status);
    if (seen !== "unknown" && compact) setStale(true);
  }
  if (stale && !compact) setStale(false);
  const drop = useEffectEvent(() => onExpand?.());
  useEffect(() => {
    if (stale) drop();
  }, [stale]);
  return stale;
}

/**
 * The transform of the compact or full form, and how it gets there. On iOS
 * and Android a spring on the native driver moves it, so no JavaScript runs
 * per frame. On the web the style changes at once and a CSS transition on the
 * transform moves it, which the browser runs on the compositor. Opacity
 * stays at 1 on both: see `Glass`.
 *
 * Without `animate`, which is while the compact form is not allowed, the bar
 * jumps to its form: a running spring stops, and the web transition lasts 0
 * ms. So turning Reduce Motion on mid-way never plays the rest of the motion.
 */
function useCompactMotion(compact: boolean, animate: boolean, web: boolean): ViewStyle | object {
  const [progress] = useState(() => new Animated.Value(compact ? 1 : 0));
  useEffect(() => {
    if (web) return;
    const toValue = compact ? 1 : 0;
    if (!animate) {
      progress.stopAnimation();
      progress.setValue(toValue);
      return;
    }
    const animation = Animated.spring(progress, {
      toValue,
      ...tabBarMotion.spring,
      useNativeDriver: true,
    });
    animation.start();
    return () => animation.stop();
  }, [compact, animate, web, progress]);
  if (web) {
    return {
      transform: compact
        ? [{ translateY: tabBarCompact.lower }, { scale: tabBarCompact.scale }]
        : [{ translateY: 0 }, { scale: 1 }],
      // react-native-web passes these on as CSS. React Native has no type
      // for them, so the object is typed loosely.
      transitionProperty: "transform",
      transitionDuration: `${animate ? tabBarMotion.durationMs : 0}ms`,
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
  const element = webElement(target);
  if (element === null) return true;
  try {
    return element.matches(":focus-visible");
  } catch {
    return true;
  }
}

function contains(parent: unknown, child: unknown): boolean {
  const node = webElement(parent);
  return node !== null && child instanceof Node && node.contains(child);
}

// React Native and react-native-web both put the key on the native event.
type KeyEvent = Parameters<NonNullable<PressableProps["onKeyDown"]>>[0];
type Focusable = { focus: () => void };

/**
 * One icon in the bar, with the disc behind it: light while its tab is
 * selected, and the surface's pressed colour while a finger is on another.
 */
function IconSlot({
  item,
  selected,
  pressed,
}: {
  item: TabBarItem;
  selected: boolean;
  pressed: boolean;
}) {
  const theme = useTheme();
  const surface = useSurface();
  const roles = SURFACES[surface.surface];
  return (
    <View
      testID={`tab-${item.key}-slot`}
      style={{
        flex: 1,
        minWidth: theme.touch.min,
        minHeight: tabBar.slot,
        alignItems: "center",
        justifyContent: "center",
      }}
    >
      <View
        testID={`tab-${item.key}-disc`}
        style={{
          width: "100%",
          maxWidth: tabBar.slot,
          height: tabBar.slot,
          alignItems: "center",
          justifyContent: "center",
          borderRadius: theme.radius.pill,
          backgroundColor: selected ? surface.foreground : pressed ? surface.pressed : undefined,
        }}
      >
        <View>
          <Icon
            name={item.icon}
            active={selected}
            {...(selected && { color: roles.background })}
            decorative
            testID={`tab-${item.key}-icon`}
          />
          {item.mark === true && (
            <Mark testID={`tab-${item.key}-mark`} {...(selected && { color: roles.background })} />
          )}
        </View>
      </View>
    </View>
  );
}

/**
 * One tab's target in the layer over the capsule. It holds no icon: the icon
 * is in the capsule, under it. It fills the layer's height, which is the
 * full capsule's plus `tabBarCompact.lower`, and never less than 44 pt.
 */
function Tab({
  item,
  selected,
  flex,
  onPress,
  onPressIn,
  onPressOut,
  spokenLabel,
  setRef,
  onKeyDown,
}: {
  item: TabBarItem;
  selected: boolean;
  flex: { flexGrow: number; flexBasis: number };
  onPress: () => void;
  onPressIn: () => void;
  onPressOut: () => void;
  spokenLabel: string;
  setRef: (view: Focusable | null) => void;
  onKeyDown?: (event: KeyEvent) => void;
}) {
  const theme = useTheme();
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
      onPressIn={onPressIn}
      onPressOut={onPressOut}
      style={{
        ...flex,
        minWidth: theme.touch.min,
        minHeight: theme.touch.min,
        borderRadius: theme.radius.pill,
      }}
    />
  );
}
