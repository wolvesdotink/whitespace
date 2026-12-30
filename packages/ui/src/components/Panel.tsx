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
  /** Takes all the height it is given, for a card beside a taller one. */
  fill?: boolean;
  /** `ink` for the dark card that stands out among others, such as an own message. */
  surface?: "panel" | "ink";
  /**
   * Its place among panels that lie edge to edge and read as one surface, such
   * as the comments of a list whose rows are drawn one by one.
   */
  join?: "first" | "middle" | "last";
  testID?: string;
};

/**
 * A rounded surface on the frame that holds a group of content. Text, icons
 * and the logo inside it take the panel's foreground colours.
 */
export function Panel({
  children,
  gap = "md",
  padding,
  fill = false,
  surface = "panel",
  join,
  testID,
}: PanelProps) {
  const theme = useTheme();
  const { width, fontScale } = useWindowDimensions();
  const inside = padding ?? (width / fontScale < NARROW ? "lg" : "xl");
  return (
    <View
      testID={testID}
      style={{
        backgroundColor: theme.colors[surface],
        borderRadius: theme.radius.panel,
        padding: theme.space[inside],
        gap: theme.space[gap],
        ...(fill && { flexGrow: 1 }),
        ...((join === "middle" || join === "last") && {
          paddingTop: theme.space.md,
          borderTopStartRadius: 0,
          borderTopEndRadius: 0,
        }),
        ...((join === "first" || join === "middle") && {
          paddingBottom: theme.space.md,
          borderBottomStartRadius: 0,
          borderBottomEndRadius: 0,
        }),
      }}
    >
      <SurfaceProvider surface={surface}>{children}</SurfaceProvider>
    </View>
  );
}
