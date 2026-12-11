import { Pressable, View } from "react-native";
import { Icon } from "../icons/Icon";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { SURFACES } from "../tokens/colors";
import { Text } from "./Text";

export type PillButtonProps = {
  label: string;
  onPress: () => void;
  variant?: "outline" | "primary";
  role?: "button" | "link";
  expanded?: boolean;
};

/** The label and arrow form one target, even when the label wraps. */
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
  const shape = {
    minHeight: theme.touch.min,
    minWidth: theme.touch.min,
    borderRadius: theme.radius.pill,
    justifyContent: "center",
    alignItems: "center",
    backgroundColor: primary ? surface.foreground : undefined,
  } as const;
  return (
    <Pressable
      role={role}
      aria-label={label}
      {...(expanded !== undefined && { "aria-expanded": expanded })}
      onPress={onPress}
      style={({ pressed }) => ({
        flexDirection: "row",
        alignItems: "center",
        maxWidth: "100%",
        minHeight: theme.touch.min,
        minWidth: theme.touch.min,
        opacity: pressed ? theme.layout.pressedOpacity : 1,
      })}
    >
      <View
        style={{
          ...shape,
          flexShrink: 1,
          minWidth: 0,
          paddingHorizontal: theme.space.xl,
          paddingVertical: theme.space.sm,
          borderWidth: theme.borderWidth.thin,
          borderColor: surface.foreground,
        }}
      >
        <Text variant="label" align="center" tone={primary ? "inverse" : "default"}>
          {label}
        </Text>
      </View>
      {primary && (
        <View style={{ ...shape, marginStart: -theme.space.xs }}>
          <Icon name="forward" color={SURFACES[surface.surface].background} decorative />
        </View>
      )}
    </Pressable>
  );
}
