import type { ReactNode } from "react";
import { ScrollView, type ScrollViewProps, View } from "react-native";
import { type Edge, useSafeAreaInsets } from "react-native-safe-area-context";
import { SurfaceProvider } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";

export type ScreenProps = {
  children: ReactNode;
  /**
   * The screen edges that keep clear of notches, rounded corners and system
   * bars. Leave out an edge only when something else already covers it,
   * such as a navigation header at the top.
   */
  edges?: readonly Edge[];
  /**
   * Room at the end of the content for chrome that floats over the screen,
   * such as the tab bar, so the last item can scroll clear of it.
   */
  endSpace?: number;
  /**
   * Scroll handling for the screen's scroll view, such as the props that let
   * the tab bar shrink while the screen scrolls down.
   */
  scroll?: Pick<
    ScrollViewProps,
    | "onScroll"
    | "onScrollBeginDrag"
    | "onScrollEndDrag"
    | "onMomentumScrollEnd"
    | "onLayout"
    | "onContentSizeChange"
    | "scrollEventThrottle"
  >;
  testID?: string;
};

const ALL_EDGES: readonly Edge[] = ["top", "right", "bottom", "left"];

/**
 * The frame of a screen: the near-black background, edge to edge, with
 * content that scrolls inside the safe area at a readable width. Text, icons
 * and the logo inside it take the frame's foreground colours.
 */
export function Screen({ children, edges = ALL_EDGES, endSpace = 0, scroll, testID }: ScreenProps) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const inset = (edge: Edge) => (edges.includes(edge) ? insets[edge] : 0);
  const gutter = theme.layout.gutter;
  // The left and right insets are physical edges of the device. Start and end
  // padding swap in a right-to-left layout, and React Native can swap left and
  // right style props there too. Equal padding on both sides, from the larger
  // inset, cannot end up on the wrong edge.
  const side = Math.max(inset("left"), inset("right")) + gutter;
  return (
    <SurfaceProvider surface="frame">
      <View testID={testID} style={{ flex: 1, backgroundColor: theme.colors.frame }}>
        <ScrollView
          {...scroll}
          {...(testID !== undefined && { testID: `${testID}-scroll` })}
          // The padding below keeps the content inside the safe area. iOS
          // adding its own insets on top would move it twice, and the scroll
          // event would not report them to the tab bar.
          contentInsetAdjustmentBehavior="never"
          // By default the first tap on a button only closes the keyboard.
          keyboardShouldPersistTaps="handled"
          contentContainerStyle={{
            flexGrow: 1,
            paddingTop: inset("top") + gutter,
            paddingBottom: inset("bottom") + gutter + endSpace,
            paddingHorizontal: side,
          }}
        >
          <View
            style={{
              width: "100%",
              maxWidth: theme.layout.maxContentWidth,
              alignSelf: "center",
              gap: theme.space.lg,
            }}
          >
            {children}
          </View>
        </ScrollView>
      </View>
    </SurfaceProvider>
  );
}
