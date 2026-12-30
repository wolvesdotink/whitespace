import { useSurface, useTheme } from "@whitespace/ui";
import { View } from "react-native";

/** How tall a piece of the line is. */
const HEIGHT = 3;

/**
 * Where the story on screen stands among the others: one piece of a line for
 * each, filled up to this one. It repeats what the announcements say, so
 * screen readers skip it. It does not run with the time, since a bar that
 * fills up hurries the reader. A single story has none.
 */
export function StoryProgress({ index, pieces }: { index: number; pieces: number }) {
  const theme = useTheme();
  const surface = useSurface();
  if (pieces < 2) return null;
  return (
    <View
      aria-hidden
      testID="story-progress"
      style={{ flexDirection: "row", gap: theme.space.xs, height: HEIGHT }}
    >
      {Array.from({ length: pieces }, (_, at) => (
        <View
          // biome-ignore lint/suspicious/noArrayIndexKey: The pieces are nothing but their places.
          key={at}
          style={{
            flex: 1,
            borderRadius: theme.radius.pill,
            backgroundColor: at <= index ? surface.foreground : surface.control,
          }}
        />
      ))}
    </View>
  );
}
