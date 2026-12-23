// The peaks of a sound, drawn behind the slider of its player. They repeat
// in a picture what the slider says, so no screen reader hears of them.

import { useMemo } from "react";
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
  const shape = useMemo(() => {
    const loudest = Math.max(...peaks, 1);
    const tall = [...peaks].map((peak) => Math.max(peak / loudest, LINE));
    const above = tall.map((height, i) => `V${1 - height}H${i + 1}`);
    const below = tall.map((height, i) => `V${1 + height}H${i}`).reverse();
    return `M0 1${above.join("")}${below.join("")}Z`;
  }, [peaks]);
  return (
    <svg
      aria-hidden
      viewBox={`0 0 ${peaks.length} 2`}
      preserveAspectRatio="none"
      style={{ position: "absolute", top: "15%", left: 0, width: "100%", height: "70%" }}
    >
      {/* At least 3:1 against the panel and against the part that was played, in light and dark. */}
      <path d={shape} fill={colors.onPanelMuted} opacity={0.7} />
      <path
        d={shape}
        fill={colors.onPanel}
        style={{ clipPath: `inset(0 ${100 - 100 * played}% 0 0)` }}
      />
    </svg>
  );
}
