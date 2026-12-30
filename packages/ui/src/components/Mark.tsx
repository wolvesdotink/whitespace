import { View } from "react-native";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import type { ColorName } from "../tokens/colors";

/**
 * A dot at the top end of the icon it follows: there is something new. The
 * control around it says so in its name, since screen readers find no dot.
 * It lies over the icon and moves nothing.
 */
export function Mark({ testID, color }: { testID?: string; color?: ColorName }) {
  const theme = useTheme();
  const { foreground } = useSurface();
  return (
    <View
      testID={testID}
      aria-hidden
      style={{
        position: "absolute",
        top: -theme.space.xs,
        end: -theme.space.xs,
        width: theme.space.sm,
        height: theme.space.sm,
        borderRadius: theme.radius.pill,
        backgroundColor: color === undefined ? foreground : theme.colors[color],
      }}
    />
  );
}
