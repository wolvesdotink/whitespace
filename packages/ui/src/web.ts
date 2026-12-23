// What React Native's types do not say about the web build: react-native-web
// renders a host component as a DOM element and hands that element out as its
// ref, and it passes some ARIA attributes on that React Native does not list.

import { Platform } from "react-native";

/**
 * The DOM element behind a host component's ref on the web, or `null` on
 * native, where there is no DOM, and for anything that is not an element.
 * React Native has a global `HTMLElement` too, whose elements lack most of
 * the DOM's methods, so the platform decides and not the class.
 */
export function webElement(handle: unknown): HTMLElement | null {
  if (Platform.OS !== "web" || typeof HTMLElement === "undefined") return null;
  return handle instanceof HTMLElement ? handle : null;
}

declare module "react-native" {
  interface TextInputProps {
    /**
     * The ids of the elements that describe the input. react-native-web
     * passes it on to the DOM; native platforms ignore it and read
     * `accessibilityHint` instead.
     */
    "aria-describedby"?: string;
  }

  interface ViewProps {
    /**
     * The ids of the elements that describe this one, such as the sentence
     * under a button. react-native-web passes it on to the DOM; native
     * platforms ignore it.
     */
    "aria-describedby"?: string;
    /**
     * The ids of elements this one owns for assistive technology, though
     * they sit elsewhere in the DOM. Native platforms ignore it.
     */
    "aria-owns"?: string;
    /** The place of an article in its feed, from 1. Native platforms ignore it. */
    "aria-posinset"?: number;
    /** How many articles the feed holds, or -1 when that is not known. Native platforms ignore it. */
    "aria-setsize"?: number;
  }
}
