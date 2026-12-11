import { tabBarMotion } from "@whitespace/ui";
import { createContext, useContext, useMemo } from "react";
import type { NativeScrollEvent, NativeSyntheticEvent } from "react-native";
import type { TabBarMinimizer } from "./tabBarMinimizer";

/** The tabs layout's minimizer. Undefined outside the tabs. */
export const TabBarMinimizerContext = createContext<TabBarMinimizer | undefined>(undefined);

/**
 * The name of the tab a screen belongs to. The tabs layout wraps each screen
 * in it, so a list knows which tab's state it changes.
 */
export const TabScreenContext = createContext<string | undefined>(undefined);

/** The props a scroll view or list spreads to tell the tab bar it scrolls. */
export type TabBarScrollProps = {
  onScroll?: (event: NativeSyntheticEvent<NativeScrollEvent>) => void;
  scrollEventThrottle?: number;
};

const NONE: TabBarScrollProps = {};

/**
 * Lets a scrolling screen shrink the tab bar while the user scrolls down and
 * grow it when they scroll back. Spread the result on the screen's main
 * `ScrollView` or `FlatList`:
 *
 *     const scroll = useTabBarScroll();
 *     return <FlatList {...scroll} ... />;
 *
 * The scroll event carries the offset and both heights, so nothing else is
 * needed. Events arrive every `tabBarMotion.scrollEventIntervalMs` and only
 * update a few numbers; the bar renders only when its form changes, and the
 * native driver moves it. Outside the tabs it returns no props. A screen that
 * does not use it never shrinks the bar.
 */
export function useTabBarScroll(): TabBarScrollProps {
  const minimizer = useContext(TabBarMinimizerContext);
  const tab = useContext(TabScreenContext);
  return useMemo(() => {
    if (minimizer === undefined || tab === undefined) return NONE;
    return {
      scrollEventThrottle: tabBarMotion.scrollEventIntervalMs,
      onScroll: ({ nativeEvent }: NativeSyntheticEvent<NativeScrollEvent>) =>
        minimizer.report(tab, {
          offset: nativeEvent.contentOffset.y,
          contentLength: nativeEvent.contentSize.height,
          viewportLength: nativeEvent.layoutMeasurement.height,
        }),
    };
  }, [minimizer, tab]);
}
