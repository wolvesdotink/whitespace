import type { ReactNode } from "react";
import { ScrollView, View } from "react-native";
import { type Edge, useSafeAreaInsets } from "react-native-safe-area-context";
import { SurfaceProvider } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";

export type ScreenProps = {
  children: ReactNode;
  /**
   * The screen edges that keep clear of notches, rounded corners and system
   * bars. Leave out `top` when a navigation header already covers it.
   */
  edges?: readonly Edge[];
  testID?: string;
};

const ALL_EDGES: readonly Edge[] = ["top", "right", "bottom", "left"];

/**
 * The frame of a screen: the near-black background, edge to edge, with
 * content that scrolls inside the safe area at a readable width. Text, icons
 * and the logo inside it take the frame's foreground colours.
 */
export function Screen({ children, edges = ALL_EDGES, testID }: ScreenProps) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const inset = (edge: Edge) => (edges.includes(edge) ? insets[edge] : 0);
  const gutter = theme.layout.gutter;
  return (
    <SurfaceProvider surface="frame">
      <View testID={testID} style={{ flex: 1, backgroundColor: theme.colors.frame }}>
        <ScrollView
          contentContainerStyle={{
            flexGrow: 1,
            paddingTop: inset("top") + gutter,
            paddingBottom: inset("bottom") + gutter,
            paddingStart: inset("left") + gutter,
            paddingEnd: inset("right") + gutter,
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
