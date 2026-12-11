import type { ComponentType } from "react";
import { StyleSheet, View } from "react-native";
import type { SvgProps } from "react-native-svg";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import type { ColorName } from "../tokens/colors";
import type { IconSize } from "../tokens/scale";
import { GLYPHS } from "./generated";
import { ICON_LIST, type IconName, type IconSource, type IconStyle } from "./icon-list";

// Fails to compile when the generated set and the list differ, for example
// after a list change without a generator run.
const glyphs: Record<IconName, Record<IconStyle, ComponentType<SvgProps>>> = GLYPHS;

type IconBaseProps = {
  name: IconName;
  /** Shows the filled style, for the active state of a control. */
  active?: boolean;
  size?: IconSize;
  /**
   * A colour token, for a special case such as an icon on a scrim. Leave it
   * out to use the foreground colour of the surface the icon sits on.
   */
  color?: ColorName;
  testID?: string;
};

/**
 * An icon either means something on its own and has a label, or it repeats
 * what text next to it says and is hidden from screen readers. There is no
 * third case, so the props demand one of the two.
 */
export type IconProps = IconBaseProps &
  (
    | {
        /** Read by screen readers. Pass text that is already translated. */
        label: string;
        decorative?: never;
      }
    | {
        /** Hides the icon from screen readers. */
        decorative: true;
        label?: never;
      }
  );

export function Icon({ name, active = false, size = "medium", color, testID, ...a11y }: IconProps) {
  const theme = useTheme();
  const surface = useSurface();
  const Glyph = glyphs[name][active ? "fill" : "line"];
  const points = theme.iconSize[size];
  const entry: IconSource = ICON_LIST[name];
  const mirrored = entry.mirrorInRtl === true && theme.direction === "rtl";

  const accessibility =
    a11y.label !== undefined
      ? ({ accessible: true, role: "img", "aria-label": a11y.label } as const)
      : ({
          accessible: false,
          "aria-hidden": true,
          importantForAccessibility: "no-hide-descendants",
        } as const);

  return (
    <View
      testID={testID}
      {...accessibility}
      style={[{ width: points, height: points }, mirrored && styles.mirrored]}
    >
      <Glyph
        width={points}
        height={points}
        color={color === undefined ? surface.foreground : theme.colors[color]}
      />
    </View>
  );
}

const styles = StyleSheet.create({
  mirrored: { transform: [{ scaleX: -1 }] },
});
