import { Pressable } from "react-native";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { Text } from "./Text";

export type PillButtonProps = {
  /** What the button does, already translated. */
  label: string;
  onPress: () => void;
  /**
   * `primary` fills the pill with the surface's foreground colour, for the
   * one main action of a screen. `outline` draws only its edge, for the
   * rest. A screen has at most one primary button.
   */
  variant?: "outline" | "primary";
  /** `link` for a control that goes somewhere else. */
  role?: "button" | "link";
  /** Whether the content it controls is open, for a button that toggles it. */
  expanded?: boolean;
};

/**
 * A button with a text label in a pill. It is one target of at least 44 by
 * 44 pt, and its label wraps instead of being cut off.
 */
export function PillButton({
  label,
  onPress,
  variant = "outline",
  role = "button",
  expanded,
}: PillButtonProps) {
  const theme = useTheme();
  const surface = useSurface();
  const primary = variant === "primary";
  return (
    <Pressable
      role={role}
      aria-label={label}
      {...(expanded !== undefined && { "aria-expanded": expanded })}
      onPress={onPress}
      style={({ pressed }) => ({
        maxWidth: "100%",
        minHeight: theme.touch.min,
        minWidth: theme.touch.min,
        justifyContent: "center",
        alignItems: "center",
        paddingHorizontal: theme.space.xl,
        paddingVertical: theme.space.sm,
        borderRadius: theme.radius.pill,
        borderWidth: theme.borderWidth.thin,
        borderColor: primary && pressed ? surface.muted : surface.foreground,
        // A press darkens the primary fill towards the muted colour, and lays
        // the pressed layer under an outline button.
        backgroundColor: primary
          ? pressed
            ? surface.muted
            : surface.foreground
          : pressed
            ? surface.pressed
            : undefined,
      })}
    >
      <Text variant="label" align="center" tone={primary ? "inverse" : "default"}>
        {label}
      </Text>
    </Pressable>
  );
}
