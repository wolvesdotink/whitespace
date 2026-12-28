import { webElement } from "@whitespace/ui";
import type { ComponentRef } from "react";
import { AccessibilityInfo, Platform, type TextInput, type View } from "react-native";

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

/**
 * Moves focus to `view` on the web if it fell to the page, as when the
 * focused element left the screen. Focus that a person moved elsewhere
 * stays. Native platforms keep their own focus.
 */
export function refocus(view: FocusTarget | null): void {
  if (Platform.OS !== "web" || view === null) return;
  const active = document.activeElement;
  if (active === null || active === document.body) webElement(view)?.focus();
}

/**
 * Puts the cursor back into a field that was off while the app worked. A
 * phone takes the focus from a field that turns off, and React Native hears
 * of it late: until then it takes the field for focused and does nothing. It
 * can also ask for the focus before the field is on again, so it waits for
 * the next frame.
 */
export function focusField(field: ComponentRef<typeof TextInput> | null): void {
  if (Platform.OS === "web") {
    field?.focus();
    return;
  }
  field?.blur();
  requestAnimationFrame(() => field?.focus());
}
