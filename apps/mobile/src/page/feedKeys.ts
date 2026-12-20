// The keys that move through a timeline on the web, after the feed pattern
// of the WAI-ARIA Authoring Practices: Page Down and Page Up from entry to
// entry, Control+End and Control+Home out of the list. Tab stays as it is.

import type { ViewProps } from "react-native";

type KeyEvent = Parameters<NonNullable<ViewProps["onKeyDown"]>>[0];

/** Where a key pressed inside an entry asks focus to go. */
export type FeedMove = "next" | "previous" | "after" | "before";

/**
 * The move a key asks for, or `null` for any other key. Only an entry
 * listens, and no entry holds a text field, so a person who types in the
 * composer or in a field below the list never reaches this. A key with any
 * further modifier stays the browser's: Shift extends a selection, Alt and
 * Meta belong to the browser or the system.
 */
export function feedMove(event: KeyEvent): FeedMove | null {
  const { key, ctrlKey, shiftKey, altKey, metaKey } = event.nativeEvent;
  if (shiftKey || altKey || metaKey) return null;
  if (key === "PageDown" && !ctrlKey) return "next";
  if (key === "PageUp" && !ctrlKey) return "previous";
  if (key === "End" && ctrlKey) return "after";
  if (key === "Home" && ctrlKey) return "before";
  return null;
}

const CONTROLS = "a[href], button, input, select, textarea, [tabindex]";

/**
 * The control Tab reaches first after `last`, or Shift+Tab first before
 * `first`, outside both: the next page's control, the bar below the list,
 * or the controls of the page header. Like Tab, it wraps round the page
 * when nothing follows, as when the tab bar comes first in the document.
 */
export function controlBeside(
  first: HTMLElement,
  last: HTMLElement,
  side: "before" | "after",
): HTMLElement | null {
  const controls = Array.from(document.querySelectorAll<HTMLElement>(CONTROLS)).filter(
    (element) =>
      element.tabIndex >= 0 && !element.matches(":disabled") && element.getClientRects().length > 0,
  );
  if (side === "after") {
    return (
      controls.find(
        (element) =>
          !last.contains(element) &&
          (element.compareDocumentPosition(last) & Node.DOCUMENT_POSITION_PRECEDING) !== 0,
      ) ??
      controls.at(0) ??
      null
    );
  }
  return (
    controls.findLast(
      (element) =>
        !element.contains(first) &&
        (first.compareDocumentPosition(element) & Node.DOCUMENT_POSITION_PRECEDING) !== 0,
    ) ??
    controls.at(-1) ??
    null
  );
}
