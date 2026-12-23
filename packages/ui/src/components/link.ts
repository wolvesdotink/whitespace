import { type GestureResponderEvent, Platform } from "react-native";

/** Where a link goes, from one destination. */
export type LinkTarget = {
  /**
   * Where it goes, as a path of the app or an https address outside it. On the web the pressable is an
   * anchor with this address, so Enter opens it, and a click with a
   * modifier key is left to the browser.
   */
  readonly href: string;
  /**
   * Goes there, in the app with its router. On the web it runs instead of
   * the browser's own page load.
   */
  readonly onPress: () => void;
};

/**
 * Whether a click asks the browser for something of its own: a new tab or
 * window (Ctrl, Cmd, Shift), or a button other than the main one. A click
 * with Alt never reaches `onPress`: react-native-web leaves it to the
 * browser.
 */
function asksTheBrowser(event: object): boolean {
  return (
    ("metaKey" in event && event.metaKey === true) ||
    ("ctrlKey" in event && event.ctrlKey === true) ||
    ("shiftKey" in event && event.shiftKey === true) ||
    ("button" in event && typeof event.button === "number" && event.button !== 0)
  );
}

/**
 * The props that make a `Pressable` a link to `target`. On the web
 * react-native-web renders a view with an address as an anchor; a plain
 * click or Enter on it prevents the page load and calls `onPress`. On iOS
 * and Android it is a pressable with the link role that calls `onPress`.
 * An anchor that leaves the app tells the site it leads to nothing about
 * where it stood, and search engines that nobody here vouches for the site.
 */
export function linkPressable(target: LinkTarget): {
  role: "link";
  href?: string;
  hrefAttrs?: { rel: string };
  onPress: (event: GestureResponderEvent) => void;
} {
  if (Platform.OS !== "web") return { role: "link", onPress: target.onPress };
  return {
    role: "link",
    href: target.href,
    ...(target.href.startsWith("https:") && {
      hrefAttrs: { rel: "nofollow noopener noreferrer" },
    }),
    onPress: (event) => {
      if (asksTheBrowser(event)) return;
      event.preventDefault();
      target.onPress();
    },
  };
}
