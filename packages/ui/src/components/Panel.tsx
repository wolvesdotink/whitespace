import type { ReactNode } from "react";
import { useWindowDimensions, View } from "react-native";
import { SurfaceProvider } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import type { SpaceName } from "../tokens/scale";

/**
 * Below this width, counted in text of the usual size, a panel is a step
 * closer to its text: 195 is a phone whose text is twice as large, where the
 * usual space leaves some words one letter too little.
 */
const NARROW = 240;

export type PanelProps = {
  children: ReactNode;
  /** The space between the children. */
  gap?: SpaceName;
  padding?: SpaceName;
  testID?: string;
};

/**
 * A rounded surface on the frame that holds a group of content. Text, icons
 * and the logo inside it take the panel's foreground colours.
 */
export function Panel({ children, gap = "md", padding, testID }: PanelProps) {
  const theme = useTheme();
  const { width, fontScale } = useWindowDimensions();
  const inside = padding ?? (width / fontScale < NARROW ? "lg" : "xl");
  return (
    <View
      testID={testID}
      style={{
        backgroundColor: theme.colors.panel,
        borderRadius: theme.radius.panel,
        padding: theme.space[inside],
        gap: theme.space[gap],
      }}
    >
      <SurfaceProvider surface="panel">{children}</SurfaceProvider>
    </View>
  );
}
