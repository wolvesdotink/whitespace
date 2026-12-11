import { GlassView, isGlassEffectAPIAvailable, isLiquidGlassAvailable } from "expo-glass-effect";
import { type ReactNode, useEffect, useState } from "react";
import { AccessibilityInfo, Platform, View } from "react-native";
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
 * else, and on iOS while Reduce Transparency is on, it is a solid panel with
 * a hairline edge and a soft shadow, so it stays apart from a panel of the
 * same colour that scrolls under it. The children sit on the panel surface
 * in both cases, so they take the panel's foreground colours, which the tint
 * keeps readable over any photo.
 *
 * Use it for controls and navigation only. Content, such as posts, text and
 * photos, sits on a `Panel`.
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

/** Whether to draw Liquid Glass now: available, and Reduce Transparency off. */
export function useLiquidGlass(): boolean {
  const available = liquidGlassAvailable();
  const reduced = useReducedTransparency(available);
  return available && !reduced;
}

/**
 * Follows the iOS Reduce Transparency setting. Only iOS has it, and only the
 * glass needs it, so other platforms and devices without glass skip the
 * subscription and report false.
 */
function useReducedTransparency(enabled: boolean): boolean {
  const [reduced, setReduced] = useState(false);
  useEffect(() => {
    if (!enabled) return;
    let live = true;
    AccessibilityInfo.isReduceTransparencyEnabled().then(
      (value) => {
        if (live) setReduced(value);
      },
      () => {},
    );
    const subscription = AccessibilityInfo.addEventListener(
      "reduceTransparencyChanged",
      setReduced,
    );
    return () => {
      live = false;
      subscription.remove();
    };
  }, [enabled]);
  return reduced;
}
