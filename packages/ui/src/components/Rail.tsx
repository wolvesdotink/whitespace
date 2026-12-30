import type { ReactNode } from "react";
import { ScrollView } from "react-native";
import { useTheme } from "../theme/ThemeProvider";
import type { SpaceName } from "../tokens/scale";

export type RailProps = {
  children: ReactNode;
  gap?: SpaceName;
  /** `stretch` makes every child as tall as the tallest, for cards. */
  align?: "center" | "stretch";
  /** What the pieces are, for a rail that has no heading. */
  label?: string;
  testID?: string;
};

/**
 * One row that scrolls sideways, for stories, topics and cards. It reaches
 * over the gutter to the edge of the screen on both sides, so a piece that is
 * cut off there says that more follows. Its first piece still lines up with
 * the text above it, and a focus ring has room.
 */
export function Rail({ children, gap = "sm", align = "center", label, testID }: RailProps) {
  const { layout, space } = useTheme();
  return (
    <ScrollView
      testID={testID}
      {...(label !== undefined && { role: "group", "aria-label": label })}
      horizontal
      showsHorizontalScrollIndicator={false}
      style={{ marginHorizontal: -layout.gutter, marginVertical: -space.xs }}
      contentContainerStyle={{
        paddingHorizontal: layout.gutter,
        paddingVertical: space.xs,
        gap: space[gap],
        alignItems: align,
      }}
    >
      {children}
    </ScrollView>
  );
}
