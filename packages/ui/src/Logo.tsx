import { View } from "react-native";
import Svg, { Path } from "react-native-svg";
import { useSurface } from "./theme/surface";
import { useTheme } from "./theme/ThemeProvider";
import type { ColorName } from "./tokens/colors";

/**
 * The ring mark. assets/logo.svg at the repository root holds the same path
 * and view box, and assets/icon.svg the same path. Keep the three in step; a
 * test checks that they match.
 */
const LOGO_BOX = { x: 102, y: 402, width: 796, height: 198 } as const;

export const LOGO_VIEWBOX = `${LOGO_BOX.x} ${LOGO_BOX.y} ${LOGO_BOX.width} ${LOGO_BOX.height}`;

/** The mark's height divided by its width. */
export const LOGO_ASPECT = LOGO_BOX.height / LOGO_BOX.width;

export const LOGO_PATH =
  "M897.808758,458.295475 C903.01058,507.787505 729.122442,566.628316 509.418732,589.720107 C289.715021,612.811897 107.393064,591.410275 102.191242,541.918246 C99.1080998,512.584109 158.938966,479.96576 253.933976,453.453285 C250.939216,464.877692 249.036386,476.648421 248.320835,488.682957 C217.481591,502.746571 200.185643,517.595473 201.643431,531.4654 C205.544798,568.584422 342.286266,584.635638 507.064049,567.316795 C671.841832,549.997952 802.257935,505.867344 798.356569,468.748322 C796.851149,454.425212 775.566435,443.239004 740.523854,435.896514 C736.270088,424.462499 730.906418,413.442844 724.534897,402.929713 C826.557971,408.65544 894.658736,428.325019 897.808758,458.295475 Z";

export type LogoProps = {
  /** Width in points. The height follows from `LOGO_ASPECT`. */
  width: number;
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

/** The ring mark in the foreground colour of its surface. */
export function Logo({ width, color, label }: LogoProps) {
  const theme = useTheme();
  const surface = useSurface();
  const height = width * LOGO_ASPECT;
  const accessibility =
    label !== undefined
      ? ({ accessible: true, role: "img", "aria-label": label } as const)
      : ({
          accessible: false,
          "aria-hidden": true,
          importantForAccessibility: "no-hide-descendants",
        } as const);
  return (
    <View {...accessibility} style={{ width, height }}>
      <Svg
        width={width}
        height={height}
        viewBox={LOGO_VIEWBOX}
        fill={color === undefined ? surface.foreground : theme.colors[color]}
      >
        <Path d={LOGO_PATH} />
      </Svg>
    </View>
  );
}
