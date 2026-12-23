import { useFocusEffect, usePreventRemove } from "expo-router";
import { useCallback, useState } from "react";
import { BackHandler, Platform } from "react-native";
import { useLatest } from "../page/LikeControl";

/**
 * Makes the phone's own way back, Android's button and gesture and the
 * iPhone's swipe, do what `back` does, the screen's own way back. `stays`
 * says that `back` does not leave the screen at once, because it asks first or
 * goes one step back; only then is the swipe held. In a browser it does nothing.
 *
 * Returns what leaves the screen for good, once the person confirmed.
 */
export function useSystemBack(back: () => void, stays: boolean): (leave: () => void) => void {
  const [left, setLeft] = useState(false);
  const latest = useLatest(back);
  const release = usePreventRemove(stays && !left && Platform.OS === "ios", () => latest.current());
  // Only Android calls it, also for a step that is no page of its own.
  useFocusEffect(
    useCallback(() => {
      if (Platform.OS === "web") return;
      const press = BackHandler.addEventListener("hardwareBackPress", () => {
        latest.current();
        return true;
      });
      return () => press.remove();
    }, [latest]),
  );
  return (leave) => {
    setLeft(true);
    release();
    leave();
  };
}
