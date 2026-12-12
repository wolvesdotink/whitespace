import { type ComponentRef, type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { Animated, Easing, Platform, StyleSheet, type View } from "react-native";
import { useTheme } from "../theme/ThemeProvider";
import {
  type Animatable,
  animateOnWeb,
  OPENING_MIN_BUDGET,
  openingTiming,
  planOpening,
  remainingUntil,
  STILL_FADE,
  TURN_FADE,
  TURN_ROTATION,
  TURN_SCALE,
  TURN_TIMES,
} from "./openingPlan";

type OpeningProps = {
  children: ReactNode;
  /** Absolute time on the performance clock by which to uncover the app. */
  deadline?: number;
  reducedMotion: boolean | undefined;
  onReady: () => void;
  onReveal: () => void;
  onDone: () => void;
};

export function Opening({
  children,
  deadline,
  reducedMotion: preference,
  onReady,
  onReveal,
  onDone,
}: OpeningProps) {
  const { colors } = useTheme();
  const [laidOut, setLaidOut] = useState(false);
  // One clock per variant. The one that does not run stays at zero, where it
  // changes nothing, so the styles never depend on which variant plays.
  const [clocks] = useState(() => ({ turn: new Animated.Value(0), still: new Animated.Value(0) }));
  const frame = useRef<ComponentRef<typeof View>>(null);
  const mark = useRef<ComponentRef<typeof View>>(null);
  // A new prop from the parent must not restart a running animation.
  const latest = useRef({ onReveal, onDone, preference });
  useEffect(() => {
    latest.current = { onReveal, onDone, preference };
  });
  const web = Platform.OS === "web";
  const known = preference !== undefined;

  // Take the sample and start in the same effect, so no render sits between
  // the time the plan assumes and the time the animation gets.
  useEffect(() => {
    if (!laidOut || !known) return;
    const done = () => latest.current.onDone();
    const plan = planOpening(remainingUntil(deadline), latest.current.preference === true);
    if (!plan) {
      done();
      return;
    }
    const { reveal, duration } = openingTiming(plan);
    const timer = setTimeout(() => latest.current.onReveal(), reveal * plan.factor);
    if (web) {
      // Animated's web driver runs in JS. Let the browser composite instead.
      const stop = animateOnWeb(
        frame.current as unknown as Animatable | null,
        mark.current as unknown as Animatable | null,
        plan,
        done,
      );
      return () => {
        clearTimeout(timer);
        stop();
      };
    }
    // Only this cleanup may end the animation without lifting the overlay.
    let stopping = false;
    const animation = Animated.timing(plan.reduced ? clocks.still : clocks.turn, {
      toValue: duration,
      duration: duration * plan.factor,
      easing: Easing.linear,
      useNativeDriver: true,
    });
    animation.start(() => {
      if (!stopping) done();
    });
    return () => {
      stopping = true;
      clearTimeout(timer);
      animation.stop();
    };
  }, [clocks, deadline, known, laidOut, web]);

  const motion = useMemo(() => {
    if (web) return null;
    const fade = (clock: Animated.Value, [from, to]: readonly [number, number]) =>
      clock.interpolate({ inputRange: [from, to], outputRange: [1, 0], extrapolate: "clamp" });
    const turn = openingTiming({ reduced: false });
    const still = openingTiming({ reduced: true });
    return {
      frame: {
        opacity: Animated.multiply(
          fade(clocks.turn, [turn.reveal, turn.duration]),
          fade(clocks.still, [still.reveal, still.duration]),
        ),
      },
      mark: {
        opacity: Animated.multiply(fade(clocks.turn, TURN_FADE), fade(clocks.still, STILL_FADE)),
        transform: [
          {
            rotate: clocks.turn.interpolate({
              inputRange: TURN_TIMES,
              outputRange: TURN_ROTATION,
              extrapolate: "clamp",
            }),
          },
          {
            scale: clocks.turn.interpolate({
              inputRange: TURN_TIMES,
              outputRange: TURN_SCALE,
              extrapolate: "clamp",
            }),
          },
        ],
      },
    };
  }, [clocks, web]);

  return (
    <Animated.View
      ref={frame}
      testID="opening"
      pointerEvents="none"
      aria-hidden
      importantForAccessibility="no-hide-descendants"
      onLayout={() => {
        if (laidOut) return;
        onReady();
        if (remainingUntil(deadline) < OPENING_MIN_BUDGET) onDone();
        else setLaidOut(true);
      }}
      style={[
        StyleSheet.absoluteFill,
        { backgroundColor: colors.frame, alignItems: "center", justifyContent: "center" },
        motion?.frame,
      ]}
    >
      <Animated.View ref={mark} style={motion?.mark}>
        {children}
      </Animated.View>
    </Animated.View>
  );
}
