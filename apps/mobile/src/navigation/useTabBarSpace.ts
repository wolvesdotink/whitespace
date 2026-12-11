import { BottomTabBarHeightContext } from "expo-router/js-tabs";
import { useContext } from "react";

/**
 * The height the floating tab bar covers at the bottom of the screen, safe
 * area included. Screens in the tabs pad their end by this much, so their
 * last item can scroll clear of the bar. Outside the tabs it is 0.
 */
export function useTabBarSpace(): number {
  return useContext(BottomTabBarHeightContext) ?? 0;
}
