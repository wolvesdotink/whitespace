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
  const reduced = useReducedTransparency(available);
  return available && reduced === false;
}

/**
 * Follows the iOS Reduce Transparency setting. It is `null` until the system
 * reports the setting, and stays `null` if the lookup fails. A change event
 * wins over a lookup that resolves after it, because the event is newer.
 * Only iOS has the setting, and only the glass needs it, so other platforms
 * and devices without glass skip the subscription and stay `null`. When the
 * subscription ends, the value is forgotten: the setting can change while
 * nothing listens, so a new subscription starts from unknown.
 */
function useReducedTransparency(enabled: boolean): boolean | null {
  const [reduced, setReduced] = useState<boolean | null>(null);
  useEffect(() => {
    if (!enabled) return;
    let live = true;
    let changed = false;
    const subscription = AccessibilityInfo.addEventListener(
      "reduceTransparencyChanged",
      (value: boolean) => {
        // An event that was already on its way when the subscription ended
        // must not undo the reset in the cleanup below.
        if (!live) return;
        changed = true;
        setReduced(value);
      },
    );
    AccessibilityInfo.isReduceTransparencyEnabled().then(
      (value) => {
        if (live && !changed) setReduced(value);
      },
      // A failed lookup leaves the setting unknown, so the fallback stays.
      () => {},
    );
    return () => {
      live = false;
      subscription.remove();
      setReduced(null);
    };
  }, [enabled]);
  return reduced;
}
