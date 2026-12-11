import type { ReactNode } from "react";
import { View } from "react-native";
import { SurfaceProvider } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import type { SpaceName } from "../tokens/scale";

export type PanelProps = {
  children: ReactNode;
  /** The space between the children. */
  gap?: SpaceName;
  testID?: string;
};

/**
 * A rounded surface on the frame that holds a group of content. Text, icons
 * and the logo inside it take the panel's foreground colours.
 */
export function Panel({ children, gap = "md", testID }: PanelProps) {
  const theme = useTheme();
  return (
    <View
      testID={testID}
      style={{
        backgroundColor: theme.colors.panel,
        borderRadius: theme.radius.panel,
        padding: theme.space.xl,
        gap: theme.space[gap],
      }}
    >
      <SurfaceProvider surface="panel">{children}</SurfaceProvider>
    </View>
  );
}
