import { View } from "react-native";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { SURFACES } from "../tokens/colors";
import { PillButton } from "./PillButton";
import { Text } from "./Text";

export type EmptyStateProps = {
  /** Repeats what the title says, so screen readers skip it. */
  icon: IconName;
  /** Already translated, like every text here. */
  title: string;
  body: string;
  /** A button that leads somewhere useful. */
  action?: { label: string; onPress: () => void };
  testID?: string;
};

/**
 * What a screen or list shows when it has nothing yet: an icon, a title, a
 * sentence and an optional way forward. It takes the colours of its surface.
 */
export function EmptyState({ icon, title, body, action, testID }: EmptyStateProps) {
  const theme = useTheme();
  const surface = useSurface();
  const { space, radius, layout } = theme;
  return (
    <View testID={testID} style={{ gap: space.xl }}>
      <View
        aria-hidden
        style={{
          width: "100%",
          aspectRatio: layout.emptyAspect,
          borderRadius: radius.card,
          overflow: "hidden",
          alignItems: "center",
          justifyContent: "center",
          backgroundColor: surface.pressed,
        }}
      >
        {layout.orbits.map(({ size, angle }) => (
          <View
            key={size}
            style={{
              position: "absolute",
              width: size,
              height: size,
              borderRadius: radius.pill,
              borderWidth: theme.borderWidth.thin,
              borderColor: surface.hairline,
              alignItems: "center",
              justifyContent: "center",
              transform: [{ rotate: angle }],
            }}
          >
            <View
              style={{
                width: space.sm,
                height: space.sm,
                borderRadius: radius.pill,
                backgroundColor: surface.muted,
                transform: [{ translateY: size / 2 }],
              }}
            />
          </View>
        ))}
        <View
          style={{
            width: layout.emptyDisc,
            height: layout.emptyDisc,
            borderRadius: radius.pill,
            backgroundColor: surface.foreground,
            alignItems: "center",
            justifyContent: "center",
          }}
        >
          <Icon name={icon} color={SURFACES[surface.surface].background} decorative />
        </View>
      </View>
      <View
        style={{
          alignItems: "center",
          gap: space.sm,
          paddingHorizontal: space.lg,
          paddingBottom: space.xl,
        }}
      >
        <Text variant="title" role="heading" align="center">
          {title}
        </Text>
        <Text tone="muted" align="center">
          {body}
        </Text>
        {action !== undefined && (
          <View style={{ marginTop: space.lg, maxWidth: "100%" }}>
            <PillButton variant="primary" {...action} />
          </View>
        )}
      </View>
    </View>
  );
}
