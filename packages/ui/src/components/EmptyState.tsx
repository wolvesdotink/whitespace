import { View } from "react-native";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { PillButton } from "./PillButton";
import { Text } from "./Text";

export type EmptyStateProps = {
  /** Repeats what the title says, so screen readers skip it. */
  icon: IconName;
  /** Already translated, like every text here. */
  title: string;
  body?: string;
  /** A button that leads somewhere useful. */
  action?: { label: string; onPress: () => void };
  testID?: string;
};

/**
 * What a screen or list shows when it has nothing yet: one icon on a quiet disc, a title, a
 * sentence and an optional way forward, centred with room around them. It
 * draws no surface of its own and takes the colours of the one it sits on.
 */
export function EmptyState({ icon, title, body, action, testID }: EmptyStateProps) {
  const { space, radius, rowTile } = useTheme();
  const surface = useSurface();
  return (
    <View
      testID={testID}
      style={{
        alignItems: "center",
        gap: space.sm,
        paddingHorizontal: space.lg,
        paddingVertical: space.xxxl,
      }}
    >
      <View
        style={{
          marginBottom: space.md,
          width: rowTile.size + space.lg,
          height: rowTile.size + space.lg,
          borderRadius: radius.pill,
          alignItems: "center",
          justifyContent: "center",
          backgroundColor: surface.control,
        }}
      >
        <Icon name={icon} decorative />
      </View>
      <Text variant="title" role="heading" align="center">
        {title}
      </Text>
      {body !== undefined && (
        <Text tone="muted" align="center">
          {body}
        </Text>
      )}
      {action !== undefined && (
        <View style={{ marginTop: space.xl, maxWidth: "100%" }}>
          <PillButton variant="primary" arrow {...action} />
        </View>
      )}
    </View>
  );
}
