import { TAB_BAR_MIN_CLEARANCE } from "@whitespace/ui";
import { createContext, useContext } from "react";
import { useSafeAreaInsets } from "react-native-safe-area-context";

/**
 * The height the tab bar reported for itself, or 0 before it has. The tabs
 * layout provides it around the navigator, so it is undefined outside the
 * tabs. The navigator's own height context does not serve: on the web the
 * layout places the bar before the panels in the document, and the
 * navigator then reports 0 to the screens.
 */
export const TabBarHeightContext = createContext<number | undefined>(undefined);

/**
 * The height the floating tab bar covers at the bottom of the screen, safe
 * area included. Screens in the tabs pad their end by this much, so their
 * last item can scroll clear of the bar. Outside the tabs it is 0.
 *
 * Screens reserve the height of the fallback bar, `TAB_BAR_MIN_CLEARANCE`,
 * plus the bottom inset from the first render. A larger measured height
 * takes over.
 *
 * It is the full bar's height in both forms. The compact bar is a transform
 * of the full one, so its layout and its measured height do not change, and
 * the bar grows again at the end of a list, where this room matters.
 */
export function useTabBarSpace(): number {
  const reported = useContext(TabBarHeightContext);
  const insets = useSafeAreaInsets();
  if (reported === undefined) return 0;
  return Math.max(reported, TAB_BAR_MIN_CLEARANCE + insets.bottom);
}
