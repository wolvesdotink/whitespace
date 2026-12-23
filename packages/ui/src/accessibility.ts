import { useEffect, useState } from "react";
import { AccessibilityInfo, Platform } from "react-native";

/** The system settings that change how the design system draws or moves. */
export type AccessibilitySetting = "reduceTransparency" | "reduceMotion" | "screenReader";

const SETTINGS = {
  reduceTransparency: {
    event: "reduceTransparencyChanged",
    query: () => AccessibilityInfo.isReduceTransparencyEnabled(),
  },
  reduceMotion: {
    event: "reduceMotionChanged",
    query: () => AccessibilityInfo.isReduceMotionEnabled(),
  },
  screenReader: {
    event: "screenReaderChanged",
    query: () => AccessibilityInfo.isScreenReaderEnabled(),
  },
} as const;

/**
 * Follows one accessibility setting of the system. It is `null` until the
 * system reports the setting, and stays `null` if the lookup fails, so a
 * caller can keep its safe form until the answer is known. A change event
 * wins over a lookup that resolves after it, because the event is newer.
 *
 * With `enabled` false it skips the subscription and stays `null`. When the
 * subscription ends, the value is forgotten: the setting can change while
 * nothing listens, so a new subscription starts from unknown.
 */
export function useAccessibilitySetting(
  setting: AccessibilitySetting,
  enabled = true,
): boolean | null {
  const [value, setValue] = useState<boolean | null>(null);
  useEffect(() => {
    if (!enabled) return;
    const { event, query } = SETTINGS[setting];
    let live = true;
    let changed = false;
    const subscription = AccessibilityInfo.addEventListener(event, (next: boolean) => {
      // An event that was already on its way when the subscription ended
      // must not undo the reset in the cleanup below.
      if (!live) return;
      changed = true;
      setValue(next);
    });
    query().then(
      (next) => {
        if (live && !changed) setValue(next);
      },
      // A failed lookup leaves the setting unknown.
      () => {},
    );
    return () => {
      live = false;
      // react-native-web returns nothing for events it does not know.
      subscription?.remove();
      setValue(null);
    };
  }, [setting, enabled]);
  return value;
}

/**
 * Reads `text` out when it appears or changes, on iOS and Android. A browser
 * does that for every element with the role `alert`; there the role alone
 * says nothing.
 */
export function useSpokenAlert(text: string | null): void {
  useEffect(() => {
    if (Platform.OS !== "web" && text !== null) AccessibilityInfo.announceForAccessibility(text);
  }, [text]);
}
