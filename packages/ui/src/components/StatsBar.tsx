import { View } from "react-native";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { Text } from "./Text";

export type StatsBarProps = {
  /** Translated content details. Never pass public engagement counts. */
  items: readonly { key: string; icon: IconName; label: string }[];
};

export function StatsBar({ items }: StatsBarProps) {
  const theme = useTheme();
  const surface = useSurface();
  if (!items.length) return null;
  return (
    <View
      style={{
        flexDirection: "row",
        flexWrap: "wrap",
        justifyContent: "space-evenly",
        alignItems: "center",
        gap: theme.space.md,
        padding: theme.space.md,
        borderRadius: theme.radius.card,
        backgroundColor: surface.pressed,
      }}
    >
      {items.map((item) => (
        <View
          key={item.key}
          style={{
            flexDirection: "row",
            alignItems: "center",
            gap: theme.space.xs,
            maxWidth: "100%",
          }}
        >
          <Icon name={item.icon} size="small" decorative />
          <View style={{ flexShrink: 1 }}>
            <Text variant="caption">{item.label}</Text>
          </View>
        </View>
      ))}
    </View>
  );
}
