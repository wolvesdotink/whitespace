// The peaks of a sound, drawn behind the slider of its player. They repeat
// in a picture what the slider says, so no screen reader hears of them.

import { useId, useMemo } from "react";
import { View } from "react-native";
import Svg, { ClipPath, Defs, Path, Rect } from "react-native-svg";
import { useTheme } from "../theme/ThemeProvider";

export type WaveformProps = {
  /** How loud each part is, from 0 to 255. */
  peaks: Uint8Array;
  /** How much of it was played, from 0 to 1. */
  played: number;
};

/** The height of a silent part, so that the sound keeps a line from end to end. */
const LINE = 0.04;

/** Fills its box, with the loudest part at the full height: a quiet recording shows its shape too. */
export function Waveform({ peaks, played }: WaveformProps) {
  const { colors } = useTheme();
  const part = useId();
  const shape = useMemo(() => {
    const loudest = Math.max(...peaks, 1);
    const tall = [...peaks].map((peak) => Math.max(peak / loudest, LINE));
    const above = tall.map((height, i) => `V${1 - height}H${i + 1}`);
    const below = tall.map((height, i) => `V${1 + height}H${i}`).reverse();
    return `M0 1${above.join("")}${below.join("")}Z`;
  }, [peaks]);
  return (
    <View
      aria-hidden
      style={{
        position: "absolute",
        top: "15%",
        left: 0,
        width: "100%",
        height: "70%",
        pointerEvents: "none",
      }}
    >
      <Svg width="100%" height="100%" viewBox={`0 0 ${peaks.length} 2`} preserveAspectRatio="none">
        <Defs>
          <ClipPath id={part}>
            <Rect width={peaks.length * played} height={2} />
          </ClipPath>
        </Defs>
        {/* At least 3:1 against the panel and against the part that was played, in light and dark. */}
        <Path d={shape} fill={colors.onPanelMuted} opacity={0.7} />
        <Path d={shape} fill={colors.onPanel} clipPath={`url(#${part})`} />
      </Svg>
    </View>
  );
}
