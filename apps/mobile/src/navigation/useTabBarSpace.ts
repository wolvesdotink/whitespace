import { TAB_BAR_MIN_CLEARANCE } from "@whitespace/ui";
import { BottomTabBarHeightContext } from "expo-router/js-tabs";
import { useContext } from "react";
import { useSafeAreaInsets } from "react-native-safe-area-context";

/**
 * The height the floating tab bar covers at the bottom of the screen, safe
 * area included. Screens in the tabs pad their end by this much, so their
 * last item can scroll clear of the bar. Outside the tabs it is 0.
 *
 * Until the bar reports its measured height, the navigator supplies a guess
 * made for its own, shorter bar. So the space is never less than the bar's
 * least height, `TAB_BAR_MIN_CLEARANCE`, plus the bottom inset, and the
 * measured height takes over when it is larger.
 */
export function useTabBarSpace(): number {
  const reported = useContext(BottomTabBarHeightContext);
  const insets = useSafeAreaInsets();
  if (reported === undefined) return 0;
  return Math.max(reported, TAB_BAR_MIN_CLEARANCE + insets.bottom);
}
