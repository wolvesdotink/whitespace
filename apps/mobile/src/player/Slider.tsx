// The slider of the phones' player: where it plays, and a way to go elsewhere.

import { useSurface, useTheme } from "@whitespace/ui";
import { useRef, useState } from "react";
import { type GestureResponderEvent, View } from "react-native";

export type SliderProps = {
  /** Its name for screen readers, already translated. */
  label: string;
  /** The position in words. */
  text: string;
  /** The position and the length in seconds. */
  at: number;
  length: number;
  /** Whether a waveform behind it shows how much was played. */
  bare: boolean;
  onSeek: (seconds: number) => void;
};

const HANDLE = 16;
const BAR = 4;

/**
 * A finger moves the handle, and the player goes there once it lifts: each
 * place on the way would load a piece of its own. A screen reader moves it by
 * a twentieth, and by a second at least. It runs from left to right in every
 * language, as the waveform does and as the systems' own players do.
 */
export function Slider({ label, text, at, length, bare, onSeek }: SliderProps) {
  const theme = useTheme();
  const width = useRef(0);
  /** Where the finger holds it. */
  const [held, setHeld] = useState<number | null>(null);
  const within = (seconds: number) => Math.min(Math.max(seconds, 0), length);
  const under = ({ nativeEvent }: GestureResponderEvent) => {
    const room = width.current - HANDLE;
    return room > 0 ? within(((nativeEvent.locationX - HANDLE / 2) / room) * length) : at;
  };
  const part = length > 0 ? within(held ?? at) / length : 0;
  const { foreground, muted } = useSurface();
  const step = Math.max(1, length / 20);
  return (
    <View
      accessible
      accessibilityRole="adjustable"
      accessibilityLabel={label}
      accessibilityValue={{ text }}
      accessibilityActions={[{ name: "increment" }, { name: "decrement" }]}
      onAccessibilityAction={({ nativeEvent }) =>
        onSeek(within(at + (nativeEvent.actionName === "increment" ? step : -step)))
      }
      onLayout={({ nativeEvent }) => {
        width.current = nativeEvent.layout.width;
      }}
      onStartShouldSetResponder={() => true}
      // The page does not scroll away under the finger.
      onResponderTerminationRequest={() => false}
      onResponderGrant={(event) => setHeld(under(event))}
      onResponderMove={(event) => setHeld(under(event))}
      onResponderRelease={(event) => {
        setHeld(null);
        onSeek(under(event));
      }}
      onResponderTerminate={() => setHeld(null)}
      style={{ height: theme.touch.min, justifyContent: "center", direction: "ltr" }}
    >
      {/* `locationX` counts from what the finger touches, so nothing in here may take it. */}
      <View style={{ pointerEvents: "none", marginHorizontal: HANDLE / 2 }}>
        {!bare && (
          <View style={{ height: BAR, borderRadius: BAR / 2, backgroundColor: muted }}>
            <View
              style={{
                width: `${100 * part}%`,
                height: BAR,
                borderRadius: BAR / 2,
                backgroundColor: foreground,
              }}
            />
          </View>
        )}
        <View
          style={{
            position: "absolute",
            top: ((bare ? 0 : BAR) - HANDLE) / 2,
            left: `${100 * part}%`,
            marginLeft: -HANDLE / 2,
            width: HANDLE,
            height: HANDLE,
            borderRadius: HANDLE / 2,
            backgroundColor: foreground,
          }}
        />
      </View>
    </View>
  );
}
