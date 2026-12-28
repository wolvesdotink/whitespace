import { useSurface, useTheme } from "@whitespace/ui";
import { View } from "react-native";

/** How far something is, in the colours of the surface it lies on. `state` says the same in words. */
export function ProgressBar({
  label,
  percent,
  state,
}: {
  label: string;
  percent: number;
  state: string;
}) {
  const theme = useTheme();
  const { foreground } = useSurface();
  return (
    <View
      accessible
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={percent}
      aria-valuetext={state}
      style={{
        height: theme.space.md,
        borderRadius: theme.radius.pill,
        borderWidth: theme.borderWidth.thin,
        borderColor: foreground,
        overflow: "hidden",
      }}
    >
      <View style={{ height: "100%", width: `${percent}%`, backgroundColor: foreground }} />
    </View>
  );
}
