import { useIsFocused } from "expo-router";
import { type ReactNode, useEffect } from "react";
import { Platform } from "react-native";

/**
 * Names the browser tab after the screen on screen: its `title` option. The
 * navigators render it around every screen through `screenLayout`, so a
 * screen sets no title of its own. The navigation container of this
 * expo-router version writes no `document.title`, so without this the tab
 * kept the export's `<title>` on every screen.
 *
 * A screen that holds a navigator, such as the tabs, has no title: the
 * screen focused inside it names the tab. Native platforms have no tab to
 * name.
 */
export function DocumentTitle({
  title,
  children,
}: {
  title: string | undefined;
  children: ReactNode;
}) {
  const focused = useIsFocused();
  useEffect(() => {
    if (Platform.OS === "web" && focused && title !== undefined) document.title = title;
  }, [focused, title]);
  return children;
}
