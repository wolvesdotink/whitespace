import { Icon, SURFACES, Text, useSurface, useTheme } from "@whitespace/ui";
import { type ReactNode, useState } from "react";
import { Pressable, View } from "react-native";

/**
 * How a list is sorted, one press away: a quiet line that opens the rule
 * under it, so every list says how it is made and no wall of small print
 * stands between a person and the posts.
 */
export function RuleLine({ label, children }: { label: string; children: ReactNode }) {
  const theme = useTheme();
  const surface = useSurface();
  const [open, setOpen] = useState(false);
  return (
    <View style={{ gap: theme.space.xs }}>
      <Pressable
        role="button"
        aria-label={label}
        aria-expanded={open}
        onPress={() => setOpen(!open)}
        style={({ pressed }) => ({
          flexDirection: "row",
          alignItems: "center",
          alignSelf: "flex-start",
          maxWidth: "100%",
          gap: theme.space.xs,
          minHeight: theme.touch.min,
          borderRadius: theme.radius.pill,
          // The words line up with the text around them, and the pressed shape has room.
          marginHorizontal: -theme.space.sm,
          paddingHorizontal: theme.space.sm,
          backgroundColor: pressed ? surface.pressed : undefined,
        })}
      >
        <View style={{ flexShrink: 1 }}>
          <Text variant="caption" tone="muted">
            {label}
          </Text>
        </View>
        <View style={open && { transform: [{ rotate: "180deg" }] }}>
          <Icon name="open" size="small" color={SURFACES[surface.surface].muted} decorative />
        </View>
      </Pressable>
      {open && children}
    </View>
  );
}
