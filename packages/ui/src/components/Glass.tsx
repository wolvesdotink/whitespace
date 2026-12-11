import { GlassView, isGlassEffectAPIAvailable, isLiquidGlassAvailable } from "expo-glass-effect";
import type { ReactNode } from "react";
import { Platform, View } from "react-native";
import { useAccessibilitySetting } from "../accessibility";
import { SurfaceProvider } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import type { SpaceName } from "../tokens/scale";

export type GlassProps = {
  children: ReactNode;
  /** The space between the edge and the children. */
  padding?: SpaceName;
  testID?: string;
};

/**
 * A surface for chrome that floats over content, such as the tab bar. It is
 * the one place that decides between Liquid Glass and its fallback, so no
 * component checks the platform for it.
 *
 * On iOS 26 and later it is Liquid Glass, tinted with `glassTint`. Everywhere
 * else it is a solid panel with a hairline edge and a soft shadow, so it
 * stays apart from a panel of the same colour that scrolls under it. The children sit on the panel surface
 * in both cases, so they take the panel's foreground colours, which the tint
 * keeps readable over any photo.
 *
 * On iOS it also stays the solid panel while Reduce Transparency is on, while
 * the setting is still unknown, and when the system cannot report it, so
 * glass appears only once the setting is known to be off.
 *
 * Use it for controls and navigation only. Content, such as posts, text and
 * photos, sits on a `Panel`.
 *
 * To animate a glass, move or scale it, or a view around it, with a
 * transform, and keep its opacity and every view above it at 1. Apple advises
 * against opacity below 1 on a glass view or its parents, and UIKit leaves
 * the effect out while the combined opacity is near zero. Do not change its
 * size or its glass props while it moves either: `expo-glass-effect` sets the
 * effect again on every prop change. The fallback panel takes the same
 * transforms, so a caller animates both paths the same way.
 */
export function Glass({ children, padding = "none", testID }: GlassProps) {
  const theme = useTheme();
  const glass = useLiquidGlass();
  const shape = {
    borderRadius: theme.radius.pill,
    padding: theme.space[padding],
  };
  const content = <SurfaceProvider surface="panel">{children}</SurfaceProvider>;
  if (glass) {
    return (
      <GlassView
        testID={testID}
        glassEffectStyle="regular"
        // The glass follows the app's theme, not the system's, so the tint
        // and the foreground colours on it always belong to the same theme.
        colorScheme={theme.scheme}
        tintColor={theme.colors.glassTint}
        style={shape}
      >
        {content}
      </GlassView>
    );
  }
  return (
    <View
      testID={testID}
      style={{
        ...shape,
        backgroundColor: theme.colors.panel,
        borderWidth: theme.borderWidth.thin,
        borderColor: theme.colors.panelHairline,
        boxShadow: `0 ${theme.space.sm}px ${theme.space.xl}px ${theme.colors.floatShadow}`,
      }}
    >
      {content}
    </View>
  );
}

/**
 * Whether this device draws Liquid Glass: iOS 26 or later, with the glass API
 * present. Some iOS 26 betas lack the API and crash on it, so both checks
 * must pass. A failing native module counts as no glass.
 */
export function liquidGlassAvailable(): boolean {
  if (Platform.OS !== "ios") return false;
  try {
    return isLiquidGlassAvailable() && isGlassEffectAPIAvailable();
  } catch {
    return false;
  }
}

/**
 * Whether to draw Liquid Glass now: available, and Reduce Transparency
 * confirmed off. Until the system answers, and if it cannot answer, the
 * fallback shows, so a user who turned glass off never sees it flash.
 */
export function useLiquidGlass(): boolean {
  const available = liquidGlassAvailable();
  // Only iOS has the setting, and only the glass needs it, so other
  // platforms and devices without glass skip the subscription.
  const reduced = useAccessibilitySetting("reduceTransparency", available);
  return available && reduced === false;
}
