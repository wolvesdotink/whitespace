import { webElement } from "@whitespace/ui";
import type { ComponentRef } from "react";
import { AccessibilityInfo, Platform, type View } from "react-native";

export type FocusTarget = ComponentRef<typeof View>;

/**
 * Moves keyboard and screen reader focus to `view`. On the web the view
 * needs `tabIndex={-1}` to take it.
 */
export function focus(view: FocusTarget | null): void {
  if (view === null) return;
  if (Platform.OS === "web") webElement(view)?.focus();
  else AccessibilityInfo.sendAccessibilityEvent(view, "focus");
}
