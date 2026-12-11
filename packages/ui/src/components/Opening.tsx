import { type ComponentRef, type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { Animated, Easing, Platform, StyleSheet, type View } from "react-native";
import { useTheme } from "../theme/ThemeProvider";
import {
  type Animatable,
  animateOnWeb,
  OPENING_MIN_BUDGET,
  type OpeningPlan,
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
  const [plan, setPlan] = useState<OpeningPlan>();
  const [clock] = useState(() => new Animated.Value(0));
  const frame = useRef<ComponentRef<typeof View>>(null);
  const mark = useRef<ComponentRef<typeof View>>(null);
  // A new callback from the parent must not restart a running animation.
  const handlers = useRef({ onReveal, onDone });
  useEffect(() => {
    handlers.current = { onReveal, onDone };
  });
  const web = Platform.OS === "web";

  // Fix the plan from one sample once the preference is known. It never
  // changes after that, so the native interpolations stay put while the
  // animation runs.
  useEffect(() => {
    if (!laidOut || preference === undefined || plan) return;
    const next = planOpening(remainingUntil(deadline), preference);
    if (next) setPlan(next);
    else handlers.current.onDone();
  }, [deadline, laidOut, plan, preference]);

  useEffect(() => {
    if (!plan) return;
    const { reveal, duration } = openingTiming(plan);
    const timer = setTimeout(() => handlers.current.onReveal(), reveal * plan.factor);
    const done = () => handlers.current.onDone();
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
    // Only this cleanup may stop the animation without lifting the overlay.
    let stopping = false;
    const animation = Animated.timing(clock, {
      toValue: duration,
      duration: duration * plan.factor,
      easing: Easing.linear,
      useNativeDriver: true,
    });
    animation.start(({ finished }) => {
      if (finished || !stopping) done();
    });
    return () => {
      stopping = true;
      clearTimeout(timer);
      animation.stop();
    };
  }, [clock, plan, web]);

  // Until the plan exists the clock stays at zero, where both variants look
  // the same.
  const reduced = plan?.reduced ?? true;
  const motion = useMemo(() => {
    if (web) return null;
    const { reveal, duration } = openingTiming({ reduced });
    return {
      frame: {
        opacity: clock.interpolate({
          inputRange: [reveal, duration],
          outputRange: [1, 0],
          extrapolate: "clamp",
        }),
      },
      mark: {
        opacity: clock.interpolate({
          inputRange: [...(reduced ? STILL_FADE : TURN_FADE)],
          outputRange: [1, 0],
          extrapolate: "clamp",
        }),
        transform: reduced
          ? []
          : [
              {
                rotate: clock.interpolate({
                  inputRange: TURN_TIMES,
                  outputRange: TURN_ROTATION,
                  extrapolate: "clamp",
                }),
              },
              {
                scale: clock.interpolate({
                  inputRange: TURN_TIMES,
                  outputRange: TURN_SCALE,
                  extrapolate: "clamp",
                }),
              },
            ],
      },
    };
  }, [clock, reduced, web]);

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
