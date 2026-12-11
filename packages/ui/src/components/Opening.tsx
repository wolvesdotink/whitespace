import { type ComponentRef, type ReactNode, useEffect, useRef, useState } from "react";
import { Animated, Easing, Platform, StyleSheet, type View } from "react-native";
import { useTheme } from "../theme/ThemeProvider";

type OpeningProps = {
  children: ReactNode;
  /** Absolute time on the performance clock by which to uncover the app. */
  deadline?: number;
  reducedMotion: boolean | undefined;
  onReady: () => void;
  onReveal: () => void;
  onDone: () => void;
};

// The two ends of the horizon settle together. Keep the frame opaque until
// the mark has nearly gone so it never sits on top of a line of text.
const settle = [0, 0.12, 0.5, 0.84, 0.97, 1];
const times = [0, 60, 150, 240, 320, 400];
const scale = settle.map((amount) => 1 + amount * 0.2);
const rotation = settle.map((amount) => `${amount * 6}deg`);

export function Opening({
  children,
  deadline,
  reducedMotion: preference,
  onReady,
  onReveal,
  onDone,
}: OpeningProps) {
  const { colors } = useTheme();
  const [budget, setBudget] = useState<number>();
  const [clock] = useState(() => new Animated.Value(0));
  const frame = useRef<ComponentRef<typeof View>>(null);
  const mark = useRef<ComponentRef<typeof View>>(null);
  // Do not rush the turn on a slow launch. Use the same quiet fade as
  // reduced motion when there is too little time left for the gesture.
  const reducedMotion = preference || (budget !== undefined && budget < 260);
  const reveal = reducedMotion ? 40 : 310;
  const duration = reducedMotion ? 150 : 640;
  const web = Platform.OS === "web";

  useEffect(() => {
    if (budget === undefined || preference === undefined) return;
    const remaining = (deadline ?? Infinity) - performance.now();
    if (remaining < 60) {
      onDone();
      return;
    }
    const factor = Math.min(1, remaining / duration);
    const timer = setTimeout(onReveal, reveal * factor);
    if (web) {
      // Animated's web driver runs in JS. Let the browser composite instead.
      const surface = frame.current as unknown as HTMLElement;
      const ring = mark.current as unknown as HTMLElement;
      if (!surface.animate) {
        clearTimeout(timer);
        onDone();
        return;
      }
      const fade = surface.animate([{ opacity: 1 }, { opacity: 0 }], {
        delay: reveal * factor,
        duration: (duration - reveal) * factor,
        fill: "forwards",
        easing: "ease-in-out",
      });
      const motion = reducedMotion
        ? ring.animate([{ opacity: 1 }, { opacity: 0 }], {
            duration: 65 * factor,
            fill: "forwards",
          })
        : ring.animate(
            times.map((time, i) => ({
              offset: time / 400,
              transform: `rotate(${rotation[i]}) scale(${scale[i]})`,
              opacity: time <= 240 ? 1 : (400 - time) / 160,
            })),
            { duration: 400 * factor, fill: "forwards" },
          );
      fade.onfinish = onDone;
      return () => {
        clearTimeout(timer);
        fade.cancel();
        motion.cancel();
      };
    }

    const animation = Animated.timing(clock, {
      toValue: duration,
      duration: duration * factor,
      easing: Easing.linear,
      useNativeDriver: true,
    });
    animation.start(({ finished }) => {
      if (finished) onDone();
    });
    return () => {
      clearTimeout(timer);
      animation.stop();
    };
  }, [budget, clock, deadline, duration, preference, onDone, onReveal, reducedMotion, reveal, web]);

  return (
    <Animated.View
      ref={frame}
      testID="opening"
      pointerEvents="none"
      aria-hidden
      importantForAccessibility="no-hide-descendants"
      onLayout={() => {
        if (budget !== undefined) return;
        const remaining = (deadline ?? Infinity) - performance.now();
        setBudget(remaining);
        onReady();
      }}
      style={[
        StyleSheet.absoluteFill,
        { backgroundColor: colors.frame, alignItems: "center", justifyContent: "center" },
        !web && {
          opacity: clock.interpolate({
            inputRange: [reveal, duration],
            outputRange: [1, 0],
            extrapolate: "clamp",
          }),
        },
      ]}
    >
      <Animated.View
        ref={mark}
        style={
          !web && {
            opacity: clock.interpolate({
              inputRange: reducedMotion ? [0, 65] : [240, 400],
              outputRange: [1, 0],
              extrapolate: "clamp",
            }),
            transform: reducedMotion
              ? []
              : [
                  {
                    rotate: clock.interpolate({
                      inputRange: times,
                      outputRange: rotation,
                      extrapolate: "clamp",
                    }),
                  },
                  {
                    scale: clock.interpolate({
                      inputRange: times,
                      outputRange: scale,
                      extrapolate: "clamp",
                    }),
                  },
                ],
          }
        }
      >
        {children}
      </Animated.View>
    </Animated.View>
  );
}
