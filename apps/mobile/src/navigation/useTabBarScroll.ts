import { tabBarMotion } from "@whitespace/ui";
import { createContext, useContext, useEffect, useMemo, useRef, useState } from "react";
import type {
  LayoutChangeEvent,
  NativeScrollEvent,
  NativeSyntheticEvent,
  ScrollViewProps,
} from "react-native";
import type { ReportKind, ScrollMetrics, TabBarMinimizer } from "./tabBarMinimizer";

/** The tabs layout's minimizer. Undefined outside the tabs. */
export const TabBarMinimizerContext = createContext<TabBarMinimizer | undefined>(undefined);

/**
 * The tab a screen belongs to, and whether that screen is on screen now. The
 * tabs layout wraps each screen in it, so a list knows which tab's state it
 * changes, and can tell when a screen pushed over the tabs hides it.
 */
export type TabScreen = { name: string; isFocused: () => boolean };

export const TabScreenContext = createContext<TabScreen | undefined>(undefined);

/** The props a scroll view or list spreads to tell the tab bar it scrolls. */
export type TabBarScrollProps = Pick<
  ScrollViewProps,
  | "onScroll"
  | "onScrollBeginDrag"
  | "onScrollEndDrag"
  | "onMomentumScrollEnd"
  | "onLayout"
  | "onContentSizeChange"
  | "scrollEventThrottle"
>;

/**
 * The screen's own handlers for the events the hook listens to, which it
 * calls after its own work, and how the list lies.
 */
export type TabBarScrollOptions = Omit<TabBarScrollProps, "scrollEventThrottle"> & {
  /** Pass the `inverted` you give the list, such as for a chat. */
  inverted?: boolean;
  /**
   * The insets the list really has above and below its content, in points.
   * Pass them when the list lets iOS adjust its insets on its own, with a
   * `contentInsetAdjustmentBehavior` other than "never": the scroll event
   * carries only the `contentInset` prop, not what iOS adds. When set, they
   * replace the event's insets, and are never added to them.
   */
  effectiveInsets?: { top: number; bottom: number };
};

type ScrollEvent = NativeSyntheticEvent<NativeScrollEvent>;

/**
 * What the list last said about itself. Sizes are unknown until it says.
 * The insets are the scroll event's.
 */
type Geometry = {
  offset: number;
  insetStart: number;
  insetEnd: number;
  contentLength?: number;
  viewportLength?: number;
};

/**
 * Lets a scrolling screen shrink the tab bar while the user scrolls down and
 * grow it when they scroll back. Spread the result on the screen's main
 * vertical `ScrollView` or `FlatList`:
 *
 *     const scroll = useTabBarScroll({ onScroll: handleScroll });
 *     return <FlatList {...scroll} ... />;
 *
 * It listens to `onScroll`, to the start and end of each drag, to the end of
 * the momentum, and to the list's layout and content size. Pass the screen's
 * own handlers for these events to the hook, not to the list: the hook calls
 * them after its own work, where a prop of the same name on the list would
 * replace the hook's. It sets `scrollEventThrottle` to
 * `tabBarMotion.scrollEventIntervalMs`. Pass `inverted` if the list is
 * inverted.
 *
 * Insets: it reads `contentInset` from each scroll event, which is the
 * list's `contentInset` prop, plus the room iOS makes for the keyboard when
 * `automaticallyAdjustKeyboardInsets` is set. The event does not carry the
 * insets iOS adds by itself for the safe area and bars. React Native turns
 * that adjustment off unless the list sets `contentInsetAdjustmentBehavior`.
 * A list that turns it on must pass its real top and bottom insets as
 * `effectiveInsets`, which then replace the event's, or its ends are off by
 * the inset iOS added. A list that pads its content instead needs nothing.
 *
 * - A drag's start begins a fresh run from where the list really is, and the
 *   end of a drag and of the momentum count like scroll events, since on iOS
 *   the last offset of a gesture may come only with them.
 * - A change of the list's height, its content's height or its insets is
 *   checked again from where the list is, so a list left at its end, or too
 *   short to scroll far, grows the bar. It never counts as a gesture, even
 *   when a scroll event or the end of a gesture brings the new size before
 *   the size callback does, or when the callback comes first and the list
 *   shifts its offset afterwards, as it does for content added above what
 *   the user sees. A layout or content size callback that brings
 *   no new height, such as a change of width, changes nothing, so a run
 *   down the list carries on.
 * - While its screen is not on screen, such as under a screen pushed over the
 *   tabs, the list only notes where it is.
 * - When the list unmounts, the bar grows if that list was the one driving
 *   it.
 *
 * Each event only updates a few numbers; the bar renders only when its form
 * changes, and the native driver moves it. Outside the tabs it passes the
 * screen's handlers through unchanged. A screen that does not use it never
 * shrinks the bar. It reads vertical scrolling only.
 */
export function useTabBarScroll(options: TabBarScrollOptions = {}): TabBarScrollProps {
  const minimizer = useContext(TabBarMinimizerContext);
  const screen = useContext(TabScreenContext);
  const [id] = useState(() => ({}));
  const caller = useRef(options);
  useEffect(() => {
    caller.current = options;
  });
  const tab = screen?.name;

  useEffect(() => {
    if (minimizer === undefined || tab === undefined) return;
    return () => minimizer.detach({ tab, id });
  }, [minimizer, tab, id]);

  const tracked = useMemo((): TabBarScrollProps | undefined => {
    if (minimizer === undefined || screen === undefined) return undefined;
    const geometry: Geometry = { offset: 0, insetStart: 0, insetEnd: 0 };
    // A scroll event may bring a new frame. The minimizer compares each
    // report with the frame of the last one and rebases when they differ,
    // so a change of frame never counts as distance.
    const send = (kind: ReportKind) => {
      const { contentLength, viewportLength } = geometry;
      if (contentLength === undefined || viewportLength === undefined) return;
      const effective = caller.current.effectiveInsets;
      const metrics: ScrollMetrics = {
        offset: geometry.offset,
        contentLength,
        viewportLength,
        insetStart: effective?.top ?? geometry.insetStart,
        insetEnd: effective?.bottom ?? geometry.insetEnd,
        inverted: caller.current.inverted === true,
      };
      // A hidden list only notes its place, and keeps the mark of a resize.
      const hidden = kind === "resize" ? "track-resize" : "track";
      minimizer.report({ tab: screen.name, id }, metrics, screen.isFocused() ? kind : hidden);
    };
    const read = ({ nativeEvent }: ScrollEvent) => {
      geometry.offset = nativeEvent.contentOffset.y;
      geometry.contentLength = nativeEvent.contentSize.height;
      geometry.viewportLength = nativeEvent.layoutMeasurement.height;
      geometry.insetStart = nativeEvent.contentInset?.top ?? 0;
      geometry.insetEnd = nativeEvent.contentInset?.bottom ?? 0;
    };
    return {
      scrollEventThrottle: tabBarMotion.scrollEventIntervalMs,
      onScroll: (event: ScrollEvent) => {
        read(event);
        send("scroll");
        caller.current.onScroll?.(event);
      },
      onScrollBeginDrag: (event: ScrollEvent) => {
        read(event);
        send("rebase");
        caller.current.onScrollBeginDrag?.(event);
      },
      onScrollEndDrag: (event: ScrollEvent) => {
        read(event);
        send("scroll");
        caller.current.onScrollEndDrag?.(event);
      },
      onMomentumScrollEnd: (event: ScrollEvent) => {
        read(event);
        send("scroll");
        caller.current.onMomentumScrollEnd?.(event);
      },
      // Only a new height changes the frame. A change of width, or the
      // same height again, leaves the run as it is. The offset here is the
      // last event's, so the minimizer starts the run again at the next one.
      onLayout: (event: LayoutChangeEvent) => {
        const { height } = event.nativeEvent.layout;
        if (height !== geometry.viewportLength) {
          geometry.viewportLength = height;
          send("resize");
        }
        caller.current.onLayout?.(event);
      },
      onContentSizeChange: (width: number, height: number) => {
        if (height !== geometry.contentLength) {
          geometry.contentLength = height;
          send("resize");
        }
        caller.current.onContentSizeChange?.(width, height);
      },
    };
  }, [minimizer, screen, id]);

  if (tracked !== undefined) return tracked;
  const { inverted: _inverted, effectiveInsets: _effectiveInsets, ...handlers } = options;
  return handlers;
}
