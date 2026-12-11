import { useContext } from "react";
import { View } from "react-native";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { useTheme } from "../theme/ThemeProvider";
import { OverlayLines } from "./overlay-lines";
import { Text } from "./Text";

export type PillProps = {
  /** The text of the pill, already translated. */
  children: string;
  /**
   * The translucent layer behind the text. Pick `dark` over light content and
   * `light` over dark content. The caller decides, because only it knows what
   * lies underneath, such as a photo.
   */
  scrim: "light" | "dark";
  /** An icon before the text. It repeats the text, so screen readers skip it. */
  icon?: IconName;
  testID?: string;
};

/**
 * A small translucent label, made to sit on photos. On the overlay of a
 * `MediaCard` its text truncates to `MEDIA_OVERLAY_LINES`, and screen readers
 * still read the full text. Elsewhere it wraps.
 */
export function Pill({ children, scrim, icon, testID }: PillProps) {
  const theme = useTheme();
  const lines = useContext(OverlayLines);
  const onScrim = scrim === "dark" ? "onScrimDark" : "onScrimLight";
  return (
    <View
      testID={testID}
      style={{
        flexDirection: "row",
        alignItems: "center",
        alignSelf: "flex-start",
        flexShrink: 1,
        maxWidth: "100%",
        gap: theme.space.xs,
        paddingVertical: theme.space.xs,
        paddingHorizontal: theme.space.md,
        borderRadius: theme.radius.pill,
        borderWidth: theme.borderWidth.thin,
        borderColor: scrim === "dark" ? theme.colors.frameHairline : theme.colors.panelHairline,
        backgroundColor: scrim === "dark" ? theme.colors.scrimDark : theme.colors.scrimLight,
      }}
    >
      {icon !== undefined && <Icon name={icon} size="small" color={onScrim} decorative />}
      <View style={{ flexShrink: 1 }}>
        <Text
          variant="label"
          tone={onScrim}
          {...(lines !== null && { numberOfLines: lines, "aria-label": children })}
        >
          {children}
        </Text>
      </View>
    </View>
  );
}
