import { View } from "react-native";
import Svg, { Circle, Path } from "react-native-svg";
import { useSurface } from "./theme/surface";
import { useTheme } from "./theme/ThemeProvider";
import type { ColorName } from "./tokens/colors";

/**
 * The planet mark, drawn on a 400 by 400 grid. The same shapes are in
 * assets/logo.svg at the repository root. Keep the two in step.
 */
export const LOGO_VIEWBOX = 400;

export const LOGO_SHAPES = {
  planet: { cx: 200, cy: 200, r: 130 },
  rings: [
    "M233.38866 74.7742881c24.446671-24.7341392 45.544407-36.6845843 57.323276-29.8900488 23.151786 13.3554173 1.531517 94.0775327-48.291005 180.2977877-49.822522 86.220255-108.980565 145.288853-132.132351 131.933851-12.0703227-6.963154-11.9717837-32.235182-2.051969-67.050953",
    "M168.544101 75.722828c-24.8422-25.3761023-46.32714-37.719393-58.255892-30.8386054-23.1521202 13.35542-1.531516 94.0773434 48.290977 180.2976154 49.822493 86.220272 108.980501 145.289576 132.132274 131.933878 11.556109-6.666408 11.957898-30.115666 3.266355-62.654535",
    "M329.512077 176.851815C360.771154 183.131029 380 191.676705 380 201.093461 380 220.372147 299.411231 236 200 236S20 220.372147 20 201.093461C20 191.243916 41.0390231 182.346643 74.8780538 176",
  ],
} as const;

export type LogoProps = {
  /** Width and height in points. */
  size: number;
  /**
   * A colour token, for a special case such as the logo on a scrim. Leave it
   * out to use the foreground colour of the surface the logo sits on.
   */
  color?: ColorName;
  /**
   * The name of the app, already translated, when the logo stands for it.
   * Leave it out when text next to the logo already says the name.
   */
  label?: string;
};

/**
 * The planet mark. Its strokes are 2 pt wide at every size, the same weight
 * as the icons.
 */
export function Logo({ size, color, label }: LogoProps) {
  const theme = useTheme();
  const surface = useSurface();
  // The mark is drawn on a 400 unit grid, so a 2 pt stroke at `size` points
  // is this many units wide.
  const stroke = (theme.strokeWidth * LOGO_VIEWBOX) / size;
  const accessibility =
    label !== undefined
      ? ({ accessible: true, role: "img", "aria-label": label } as const)
      : ({
          accessible: false,
          "aria-hidden": true,
          importantForAccessibility: "no-hide-descendants",
        } as const);
  return (
    <View {...accessibility} style={{ width: size, height: size }}>
      <Svg
        width={size}
        height={size}
        viewBox={`0 0 ${LOGO_VIEWBOX} ${LOGO_VIEWBOX}`}
        fill="none"
        stroke={color === undefined ? surface.foreground : theme.colors[color]}
        strokeWidth={stroke}
        strokeLinecap="round"
        strokeLinejoin="round"
      >
        <Circle {...LOGO_SHAPES.planet} />
        {LOGO_SHAPES.rings.map((d) => (
          <Path key={d} d={d} />
        ))}
      </Svg>
    </View>
  );
}
