import { Pressable, View } from "react-native";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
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
  return (
    <View
      testID={testID}
      style={{
        alignItems: "center",
        gap: theme.space.md,
        paddingVertical: theme.space.xxl,
        paddingHorizontal: theme.space.xl,
      }}
    >
      <View
        style={{
          width: theme.touch.min,
          height: theme.touch.min,
          borderRadius: theme.radius.pill,
          backgroundColor: surface.hairline,
          alignItems: "center",
          justifyContent: "center",
        }}
      >
        <Icon name={icon} decorative />
      </View>
      <Text variant="title" role="heading" align="center">
        {title}
      </Text>
      <Text tone="muted" align="center">
        {body}
      </Text>
      {action !== undefined && (
        <Pressable
          role="button"
          onPress={action.onPress}
          style={({ pressed }) => ({
            minHeight: theme.touch.min,
            justifyContent: "center",
            marginTop: theme.space.sm,
            paddingHorizontal: theme.space.xl,
            paddingVertical: theme.space.sm,
            borderRadius: theme.radius.pill,
            borderWidth: theme.borderWidth.thin,
            borderColor: surface.foreground,
            backgroundColor: pressed ? surface.pressed : undefined,
          })}
        >
          <Text variant="label" align="center">
            {action.label}
          </Text>
        </Pressable>
      )}
    </View>
  );
}
